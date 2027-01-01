// SPDX-License-Identifier: PolyForm-Noncommercial-1.0.0
//! 仅内存的日用整机能量积分器（只读观测，不参与任何控制，也不代替主测量）。
//!
//! 输入是既有每轮采样已经算好的三个标量：CLOCK_BOOTTIME 毫秒、场景标签、
//! 可信功率 mW，以及由独立电量计在部分采样轮上单独给出的 (charge_uah, voltage_uv)。
//! 输出只有一行 `eff_daily=...`，十项非负 u64。本模块不读文件、不写文件、
//! 不访问系统属性、不含任何可以影响频率或调度决策的状态，也不回显场景文本。
//!
//! 语义要点：
//! * `on_ms` 是“可能日用总亮屏放电时间”，包含 `unknown_ms`，不含确定游戏，
//!   场景切换、供电切换、漏样与断层一律保守地不计入；
//! * `valid_ms`/`mj`/`reserved` 只在两端同为 `daily` 且电流有效、间隔 <= 2 s 时
//!   按时间加权梯形积分累计，小数余数保留；
//! * 电量计只用于长窗交叉核验，窗口必须落在同一段连续 `daily` 内，
//!   满足 >= 60 s、<= 10 分钟、电量变化足够、量纲与电压可靠、主测量完整覆盖
//!   同一窗口时才提交 `gauge_ms`/`gauge_mj`/`paired_mj`。

use std::fmt::Write as _;

/// 连续采样的最大间隔：超过即视为漏样断层，不跨断层积分。
const MAX_STEP_MS: i64 = 2_000;
/// 可信功率上限（mW）；只有 1..=120000 之间明确单位的值才参与积分。
const MAX_POWER_MW: i64 = 120_000;
/// 电量计窗口下限与上限：至少 60 s，最多 10 分钟。
const MIN_GAUGE_MS: u64 = 60_000;
const MAX_GAUGE_MS: u64 = 600_000;
/// 电量计窗口最小净放电量（µAh）；低于此值视为变化量不足以对照。
const MIN_GAUGE_DELTA_UAH: i128 = 1_000;
/// 电量计读数可信范围：电压 2.5..10 V，电荷 0 < x <= 30 Ah。
const MIN_VOLTAGE_UV: i64 = 2_500_000;
const MAX_VOLTAGE_UV: i64 = 10_000_000;
const MAX_CHARGE_UAH: i64 = 30_000_000;
/// 功率积分单位：1/2000 mJ（即 0.5 µJ）。1 mW × 1 ms = 1 µJ = 2 个积分单位。
const MJ_SCALE: u128 = 2_000;
/// 电量计积分单位：1/10^7 mJ。µAh × µV × 36 / 10^7 = mJ，分子保留余数。
const GAUGE_SCALE: u128 = 10_000_000;

/// 场景分类。字符串只做精确匹配，任何未知标签都按状态失效处理。
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
enum Class {
    #[default]
    Off,
    Plugged,
    Daily,
    Game,
    Unknown,
    Lost,
}

impl Class {
    fn parse(scene: &str) -> Self {
        match scene {
            "daily" => Self::Daily,
            "game" => Self::Game,
            "unknown" => Self::Unknown,
            "off" => Self::Off,
            "plugged" => Self::Plugged,
            _ => Self::Lost,
        }
    }

    /// 亮屏记账相关（包括失效的 `lost`）：这些场景之间出现长间隔才算一次断层。
    fn accountable(self) -> bool {
        matches!(self, Self::Daily | Self::Game | Self::Unknown | Self::Lost)
    }
}

/// 当前电量计长窗的锚点与同一窗口内主测量的累计量。
#[derive(Clone, Copy, Debug, Default)]
struct Gauge {
    t0: i64,
    uah0: i64,
    last_uah: i64,
    uv0: i64,
    /// 主测量在本窗口内的累计能量分子（单位 1/2000 mJ）。
    pair_q: u128,
    /// 主测量在本窗口内有效覆盖的毫秒数，用于校验“同一窗口”。
    pair_ms: u64,
}

/// 日用整机能量积分器。全部字段为纯内存标量，`Default` 即全零。
#[derive(Debug, Default)]
pub(super) struct Daily {
    seen: bool,
    at: i64,
    class: Class,
    mw: Option<i64>,
    gauge: Option<Gauge>,
    /// 当前中断是否已经记过一次 `breaks`，保证同一次中断只记一次。
    broken: bool,
    on_ms: u64,
    valid_ms: u64,
    mj_q: u128,
    game_ms: u64,
    unknown_ms: u64,
    gauge_ms: u64,
    gauge_num: u128,
    paired_q: u128,
    breaks: u64,
}

impl Daily {
    /// 一次既有采样轮的观测。
    ///
    /// * `now`：CLOCK_BOOTTIME 毫秒；`<= 0` 视为无效时钟，只切断锚点；
    /// * `scene`：`daily`（已确认非游戏亮屏，含相机、切应用、交权段）、`game`、
    ///   `unknown`（亮屏身份不明）、`off`、`plugged`、`lost`；其他文本按 `lost`；
    /// * `mw`：明确单位且 1..=120000 之间才可信，其余按“没有可信功率”处理；
    /// * `gauge`：独立电量计的 (charge_uah, voltage_uv)，可以只在部分轮次给出。
    pub(super) fn sample(
        &mut self,
        now: i64,
        scene: &str,
        mw: Option<i64>,
        gauge: Option<(i64, i64)>,
    ) {
        let class = Class::parse(scene);
        let power = mw.filter(|&v| (1..=MAX_POWER_MW).contains(&v));
        let trusted = gauge.and_then(Self::trusted_gauge);
        if gauge.is_some() && trusted.is_none() {
            // 电量计量纲/电压不可靠：只作废电量计窗口，主测量不受影响。
            self.gauge = None;
        }
        if now <= 0 {
            self.cut();
            self.seen = false;
            self.at = 0;
            self.class = Class::Off;
            self.mw = None;
            return;
        }
        if class == Class::Lost {
            // 状态无效：不记任何时间，只切断锚点并计一次断层。
            self.cut();
            self.at = now;
            self.class = Class::Lost;
            self.mw = None;
            self.seen = true;
            return;
        }
        if !self.seen {
            self.begin(now, class, power, trusted);
            return;
        }
        let dt = now - self.at;
        if dt <= 0 {
            // 重复时间或时钟回退：不能当作 0 间隔，也不能负积分。
            self.cut();
            self.begin(now, class, power, trusted);
            return;
        }
        if dt > MAX_STEP_MS {
            // 漏样/断层：区间两端不可信，绝不跨过去积分。
            if self.class.accountable() || class.accountable() {
                self.cut();
            } else {
                self.gauge = None;
            }
            self.begin(now, class, power, trusted);
            return;
        }
        let step = dt as u64;
        match (self.class, class) {
            (Class::Daily, Class::Daily) => {
                // 可能日用亮屏放电时间：只要场景确认是日用亮屏就记入。
                self.on_ms = self.on_ms.saturating_add(step);
                if let (Some(a), Some(b)) = (self.mw, power) {
                    self.valid_ms = self.valid_ms.saturating_add(step);
                    // 梯形积分：1 mW × 1 ms = 1 µJ = 2 个 1/2000 mJ 积分单位。
                    let add = (a as u128 + b as u128) * step as u128;
                    self.mj_q = self.mj_q.saturating_add(add);
                    if let Some(g) = self.gauge.as_mut() {
                        g.pair_q = g.pair_q.saturating_add(add);
                        g.pair_ms = g.pair_ms.saturating_add(step);
                    }

                }
            }
            (Class::Game, Class::Game) => {
                self.game_ms = self.game_ms.saturating_add(step);
            }
            (Class::Unknown, Class::Unknown | Class::Daily | Class::Game)
            | (Class::Daily | Class::Game, Class::Unknown) => {
                // 亮屏身份不明：单独记 unknown_ms，并计入可能日用总时间。
                self.unknown_ms = self.unknown_ms.saturating_add(step);
                self.on_ms = self.on_ms.saturating_add(step);
            }
            _ => {
                // 跨场景的边界区间语义不明确，保守地什么都不记。
            }
        }
        self.broken = false;
        match class {
            Class::Daily => {
                if let Some((uah, uv)) = trusted {
                    let open = self.gauge;
                    match open {
                        Some(g) => self.gauge_step(g, now, uah, uv),
                        None => self.anchor_gauge(now, uah, uv),
                    }
                }
            }
            _ => self.gauge = None,
        }
        self.at = now;
        self.class = class;
        self.mw = power;
    }

    /// 输出一行：`eff_daily=on_ms,valid_ms,mj,reserved,game_ms,unknown_ms,gauge_ms,gauge_mj,paired_mj,breaks`。
    pub(super) fn render(&self, out: &mut String) {
        let _ = writeln!(
            out,
            "eff_daily={},{},{},{},{},{},{},{},{},{}",
            self.on_ms,
            self.valid_ms,
            scale(self.mj_q, MJ_SCALE),
            0, // reserved for wire compatibility; no product power target
            self.game_ms,
            self.unknown_ms,
            self.gauge_ms,
            scale(self.gauge_num, GAUGE_SCALE),
            scale(self.paired_q, MJ_SCALE),
            self.breaks,
        );
    }

    /// 外部来源（配置/根/时钟）失效：切断锚点与电量计窗口，不清任何累计总数。
    pub(super) fn reset_source(&mut self) {
        self.cut();
        self.seen = false;
        self.at = 0;
        self.class = Class::Off;
        self.mw = None;
    }

    /// 只接受量纲与范围都可靠的读数；`auto`、缺失、越界一律不可用。
    fn trusted_gauge(g: (i64, i64)) -> Option<(i64, i64)> {
        let (uah, uv) = g;
        ((1..=MAX_CHARGE_UAH).contains(&uah) && (MIN_VOLTAGE_UV..=MAX_VOLTAGE_UV).contains(&uv))
            .then_some((uah, uv))
    }

    /// 一次中断或断层：作废电量计窗口，同一次只记一次 `breaks`。
    fn cut(&mut self) {
        self.gauge = None;
        if !self.broken {
            self.breaks = self.breaks.saturating_add(1);
            self.broken = true;
        }
    }

    /// 以本次采样为新锚点（不产生任何积分）。
    fn begin(&mut self, now: i64, class: Class, power: Option<i64>, trusted: Option<(i64, i64)>) {
        self.seen = true;
        self.at = now;
        self.class = class;
        self.mw = power;
        self.gauge = None;
        if class == Class::Daily {
            if let Some((uah, uv)) = trusted {
                self.anchor_gauge(now, uah, uv);
            }
        }
    }

    fn anchor_gauge(&mut self, now: i64, uah: i64, uv: i64) {
        self.gauge = Some(Gauge { t0: now, uah0: uah, last_uah: uah, uv0: uv, pair_q: 0, pair_ms: 0 });
    }

    /// 同一连续 `daily` 段内的一次电量计读数：窗口够长、量纲可靠、
    /// 电量变化足够且主测量完整覆盖同一窗口时才提交，否则只作废/重新开窗。
    fn gauge_step(&mut self, g: Gauge, now: i64, uah: i64, uv: i64) {
        let window = now.saturating_sub(g.t0);
        if window <= 0 {
            return;
        }
        let window_ms = window as u64;
        let delta = i128::from(g.uah0) - i128::from(uah);
        // 反向累计（电荷上升）或不可能的跳变：当前窗口作废并从本次读数重新开窗，
        // 绝不把反向段跨过去累计。
        let ceiling = 2_000_i128 + i128::from(window_ms) * 3_000 / 3_600;
        // Quantized gauges may stay on the same step for many seconds.
        // A reversal against the preceding sample breaks the entire window,
        // even if still below the original anchor.
        if uah>g.last_uah || delta > ceiling {
            self.anchor_gauge(now, uah, uv);
            return;
        }
        if let Some(active) = self.gauge.as_mut(){active.last_uah=uah;}
        if window_ms < MIN_GAUGE_MS {
            return;
        }
        if window_ms > MAX_GAUGE_MS || g.pair_ms != window_ms {
            // 超过 10 分钟，或主测量没有完整覆盖同一窗口：该窗口不能对照。
            self.anchor_gauge(now, uah, uv);
            return;
        }
        if delta < MIN_GAUGE_DELTA_UAH {
            // 变化量还不足，继续等到 10 分钟上限再作废。
            return;
        }
        let avg_uv = (g.uv0 + uv) / 2;
        let numerator = (delta as u128) * (avg_uv as u128) * 36;
        self.gauge_ms = self.gauge_ms.saturating_add(window_ms);
        self.gauge_num = self.gauge_num.saturating_add(numerator);
        self.paired_q = self.paired_q.saturating_add(g.pair_q);
        self.anchor_gauge(now, uah, uv);
    }
}

/// 以 `unit` 为单位向下取整，保留的余数仍在累加器里；溢出饱和到 `u64::MAX`。
fn scale(value: u128, unit: u128) -> u64 {
    u64::try_from(value / unit).unwrap_or(u64::MAX)
}

#[cfg(test)]
mod tests {
    use super::*;

    const T: i64 = 60_000;

    /// 取渲染后的十项，同时校验格式：一行、以换行结束、恰好十个十进制字段。
    fn fields(d: &Daily) -> [u64; 10] {
        let mut out = String::new();
        d.render(&mut out);
        assert!(out.starts_with("eff_daily="), "prefix: {out:?}");
        assert!(out.ends_with('\n'));
        assert_eq!(out.matches('\n').count(), 1, "must be one line: {out:?}");
        let body = out.trim_end().strip_prefix("eff_daily=").expect("prefix");
        let mut v = [0u64; 10];
        let mut n = 0;
        for part in body.split(',') {
            assert!(n < 10, "too many fields");
            assert!(!part.is_empty() && part.bytes().all(|b| b.is_ascii_digit()));
            v[n] = part.parse::<u64>().expect("u64");
            n += 1;
        }
        assert_eq!(n, 10, "field count");
        v
    }

    /// 连续投喂 `n` 个相同样本（间隔 `step`），返回下一个空闲时刻。
    fn run_seg(
        d: &mut Daily,
        start: i64,
        n: usize,
        step: i64,
        scene: &str,
        mw: Option<i64>,
    ) -> i64 {
        let mut t = start;
        for _ in 0..n {
            d.sample(t, scene, mw, None);
            t += step;
        }
        t
    }

    #[test]
    fn trapezoid_average_is_time_weighted() {
        let mut d = Daily::default();
        d.sample(T, "daily", Some(1_000), None);
        d.sample(T + 1_000, "daily", Some(3_000), None);
        d.sample(T + 2_000, "daily", Some(1_000), None);
        let f = fields(&d);
        assert_eq!(f[0], 2_000); // on_ms
        assert_eq!(f[1], 2_000); // valid_ms
        // (1000+3000)/2*1s + (3000+1000)/2*1s = 4 J；三个样本的简单平均只有 3.33 J。
        assert_eq!(f[2], 4_000);
        assert_eq!(f[3], 0); // reserved
        assert_eq!(f[4], 0);
        assert_eq!(f[5], 0);
        assert_eq!(f[6], 0);
        assert_eq!(f[7], 0);
        assert_eq!(f[8], 0);
        assert_eq!(f[9], 0);
    }

    #[test]
    fn intervals_preserve_exact_energy_without_a_target() {
        let mut d = Daily::default();
        d.sample(T, "daily", Some(1_000), None);
        d.sample(T + 1_000, "daily", Some(2_999), None);
        d.sample(T + 2_000, "daily", Some(1_000), None);
        let f = fields(&d);
        assert_eq!(f[1], 2_000);
        assert_eq!(f[3], 0); // reserved
        assert_eq!(f[2], 3_999); // 3999*1000*2/2000 精确为整数 mJ

        let mut e = Daily::default();
        e.sample(T, "daily", Some(1_500), None);
        e.sample(T + 2_000, "daily", Some(2_500), None);
        let f = fields(&e);
        assert_eq!(f[1], 2_000);
        assert_eq!(f[2], 4_000);
        assert_eq!(f[3], 0); // reserved
    }

    #[test]
    fn fractional_remainder_is_kept_instead_of_truncated() {
        let mut d = Daily::default();
        d.sample(T, "daily", Some(1), None);
        d.sample(T + 500, "daily", Some(1), None);
        let a = fields(&d);
        assert_eq!(a[2], 0, "0.5 mJ is only a remainder so far");
        assert_eq!(a[1], 500);
        d.sample(T + 1_000, "daily", Some(1), None);
        let b = fields(&d);
        assert_eq!(b[2], 1, "two half millijoule intervals complete one");
        assert_eq!(b[1], 1_000);
        d.sample(T + 1_500, "daily", Some(1), None);
        assert_eq!(fields(&d)[2], 1, "remainder survives rendering");

        // 1 ms 间隔的极小能量也必须攒成整数，而不是每一步都被截成 0。
        let mut e = Daily::default();
        for i in 0..=1_000 {
            e.sample(T + i, "daily", Some(1), None);
        }
        let f = fields(&e);
        assert_eq!(f[0], 1_000);
        assert_eq!(f[1], 1_000);
        assert_eq!(f[2], 1);
    }

    #[test]
    fn switching_daily_apps_never_loses_time() {
        let mut d = Daily::default();
        let mut t = T;
        for i in 0..61 {
            // 同一次会话里不停换应用：场景始终是 daily，功耗逐轮抖动。
            d.sample(t, "daily", Some(300 + (i % 5) * 100), None);
            t += 500;
        }
        let f = fields(&d);
        assert_eq!(f[0], 30_000);
        assert_eq!(f[1], 30_000);
        assert_eq!(f[3], 0);
        assert_eq!(f[4], 0);
        assert_eq!(f[5], 0);
        assert_eq!(f[9], 0, "app switches inside the daily scene are not breaks");
    }

    #[test]
    fn unknown_is_counted_but_never_as_game_and_charging_is_not_on() {
        let mut d = Daily::default();
        let mut t = T;
        t = run_seg(&mut d, t, 11, 1_000, "daily", Some(400)); // 10 s 日用
        t = run_seg(&mut d, t, 6, 1_000, "unknown", None); // 5 s 身份不明
        t = run_seg(&mut d, t, 21, 1_000, "plugged", None); // 充电不计
        t = run_seg(&mut d, t, 6, 1_000, "off", None); // 息屏不计
        run_seg(&mut d, t, 11, 1_000, "daily", Some(400)); // 再 10 s 日用
        let f = fields(&d);
        assert_eq!(f[0], 26_000, "includes the uncertain leading edge of the focus gap");
        assert_eq!(f[1], 20_000);
        assert_eq!(f[2], 8_000);
        assert_eq!(f[4], 0, "unknown is not game");
        assert_eq!(f[5], 6_000);
        assert_eq!(f[6], 0);
        assert_eq!(f[7], 0);
        assert_eq!(f[8], 0);
        assert_eq!(f[9], 0, "normal scene changes are boundaries, not faults");
    }

    #[test]
    fn game_time_is_separate_from_daily_on_time() {
        let mut d = Daily::default();
        let mut t = T;
        t = run_seg(&mut d, t, 11, 1_000, "daily", Some(400));
        t = run_seg(&mut d, t, 61, 1_000, "game", Some(3_000));
        run_seg(&mut d, t, 11, 1_000, "daily", Some(400));
        let f = fields(&d);
        assert_eq!(f[0], 20_000, "daily on_ms excludes the game lease");
        assert_eq!(f[1], 20_000);
        assert_eq!(f[2], 8_000, "game power never enters the daily energy");
        assert_eq!(f[3], 0);
        assert_eq!(f[4], 60_000);
        assert_eq!(f[5], 0);
        assert_eq!(f[9], 0);
    }

    #[test]
    fn long_gap_is_never_bridged() {
        let mut d = Daily::default();
        let t = run_seg(&mut d, T, 11, 1_000, "daily", Some(500));
        // 30 s 漏样：断层两侧的样本都不参与积分，只从断层后的样本重新起锚。
        d.sample(t + 30_000, "daily", Some(500), None);
        run_seg(&mut d, t + 31_000, 11, 1_000, "daily", Some(500));
        let f = fields(&d);
        assert_eq!(f[0], 21_000, "the 30 s gap itself is never added");
        assert_eq!(f[1], 21_000);
        assert_eq!(f[2], 10_500);
        assert_eq!(f[5], 0);
        assert_eq!(f[9], 1, "one gap counts one break");
    }

    #[test]
    fn lost_scene_breaks_once_per_incident() {
        let mut d = Daily::default();
        let mut t = run_seg(&mut d, T, 11, 1_000, "daily", Some(500));
        t = run_seg(&mut d, t, 5, 1_000, "lost", None);
        run_seg(&mut d, t, 11, 1_000, "daily", Some(500));
        let f = fields(&d);
        assert_eq!(f[0], 20_000, "lost samples contribute nothing");
        assert_eq!(f[1], 20_000);
        assert_eq!(f[5], 0);
        assert_eq!(f[4], 0);
        assert_eq!(f[9], 1, "a persistent lost incident counts once");

        // 未知标签与状态失效同等对待。
        let mut e = Daily::default();
        e.sample(T, "daily", Some(500), None);
        e.sample(T + 1_000, "daily", Some(500), None);
        e.sample(T + 2_000, "bogus", Some(500), None);
        let g = fields(&e);
        assert_eq!(g[0], 1_000);
        assert_eq!(g[2], 500);
        assert_eq!(g[9], 1);
    }

    #[test]
    fn duplicate_and_backwards_time_are_rejected() {
        let mut d = Daily::default();
        d.sample(T, "daily", Some(500), None);
        d.sample(T, "daily", Some(500), None); // 重复时间
        let a = fields(&d);
        assert_eq!(a[0], 0);
        assert_eq!(a[1], 0);
        assert_eq!(a[9], 1);
        d.sample(T + 1_000, "daily", Some(500), None);
        assert_eq!(fields(&d)[0], 1_000, "the anchor is refreshed, not bridged");

        // 时钟回退。
        let mut e = Daily::default();
        e.sample(T, "daily", Some(500), None);
        e.sample(T - 5_000, "daily", Some(500), None);
        assert_eq!(fields(&e)[0], 0);
        assert_eq!(fields(&e)[9], 1);
        e.sample(T - 4_000, "daily", Some(500), None);
        assert_eq!(fields(&e)[0], 1_000);
    }

    #[test]
    fn invalid_clock_and_reset_source_cut_anchors_but_keep_totals() {
        let mut d = Daily::default();
        d.sample(0, "daily", Some(500), None);
        d.sample(-7, "daily", Some(500), None);
        let z = fields(&d);
        assert_eq!([z[0], z[1], z[2]], [0, 0, 0]);
        assert_eq!(z[9], 1, "one incident, one break");

        let mut e = Daily::default();
        let t = run_seg(&mut e, T, 11, 1_000, "daily", Some(500));
        let before = fields(&e);
        assert_eq!([before[0], before[1], before[2]], [10_000, 10_000, 5_000]);
        e.reset_source();
        e.reset_source(); // 连续切断不再多记
        let cut = fields(&e);
        assert_eq!(cut[0], before[0], "totals are never cleared");
        assert_eq!(cut[2], before[2]);
        assert_eq!(cut[9], before[9] + 1);
        e.sample(t, "daily", Some(500), None); // 只建立新锚点
        assert_eq!(fields(&e)[0], before[0]);
        run_seg(&mut e, t + 1_000, 10, 1_000, "daily", Some(500));
        let after = fields(&e);
        assert_eq!(after[0], before[0] + 10_000);
        assert_eq!(after[2], before[2] + 5_000);
        assert_eq!(after[9], before[9] + 1);
    }

    #[test]
    fn untrusted_power_keeps_on_time_but_no_energy() {
        let mut d = Daily::default();
        d.sample(T, "daily", Some(0), None);
        d.sample(T + 1_000, "daily", Some(120_001), None);
        d.sample(T + 2_000, "daily", Some(-5), None);
        d.sample(T + 3_000, "daily", None, None);
        let f = fields(&d);
        assert_eq!(f[0], 3_000, "scene is daily so possible on time keeps growing");
        assert_eq!(f[1], 0);
        assert_eq!(f[2], 0);
        assert_eq!(f[3], 0);
        assert_eq!(f[9], 0, "a missing power reading is not a fault");
    }

    #[test]
    fn off_samples_at_slow_cadence_are_not_breaks() {
        let mut d = Daily::default();
        let mut last = T;
        for i in 0..10_i64 {
            last = T + i * 10_000;
            d.sample(last, "off", None, None);
        }
        assert_eq!(fields(&d)[9], 0, "slow off sampling is not a fault");
        // 息屏到亮屏的边界样本与最后一次息屏采样连续，边界区间不记账也不计断层。
        run_seg(&mut d, last + 1_000, 11, 1_000, "daily", Some(500));
        let f = fields(&d);
        assert_eq!(f[0], 10_000);
        assert_eq!(f[1], 10_000);
        assert_eq!(f[2], 5_000);
        assert_eq!(f[9], 0);
    }

    #[test]
    fn gauge_long_window_compares_with_the_main_measurement() {
        let mut d = Daily::default();
        let base = 100_000;
        // 1 s 一轮的稳定日用：1000 mW；电量计每 5 s 单独给一次，0.1 µAh/ms。
        for k in 0..=300_i64 {
            let gauge = if k % 5 == 0 {
                Some((2_000_000 - k * 100, 3_800_000))
            } else {
                None
            };
            d.sample(base + k * 1_000, "daily", Some(1_000), gauge);
        }
        let f = fields(&d);
        assert_eq!(f[0], 300_000);
        assert_eq!(f[1], 300_000);
        assert_eq!(f[2], 300_000);
        assert_eq!(f[3], 0);
        assert_eq!(f[9], 0);
        // 每 60 s 提交一个窗口，共 5 个，互不重叠。
        assert_eq!(f[6], 300_000);
        // 6 mAh * 3.8 V * 3.6 = 82.08 J = 82080 mJ 每个窗口。
        assert_eq!(f[7], 410_400);
        assert_eq!(f[8], 300_000, "paired main energy over the same windows");
    }

    #[test]
    fn plateau_preserves_time_and_partial_recharge_invalidates_pair() {
        let mut a=Daily::default();let mut b=Daily::default();
        for k in 0..=60 {
            let v=2_000_000 - (k/20)*2000;
            a.sample(T+k*1000,"daily",Some(1440),Some((v,4_000_000)));
            b.sample(T+k*1000,"daily",Some(1440),Some((if k==41 {v+1000}else{v},4_000_000)));
        }
        assert_eq!(&fields(&a)[6..9],&[60000,86400,86400]);
        assert_eq!(fields(&b)[6],0);
    }
    #[test]
    fn gauge_without_enough_change_never_concludes() {
        let mut d = Daily::default();
        let base = 100_000;
        // 电荷变化太慢：60 s 只有 60 µAh，远低于最小变化量。
        for k in 0..=780_i64 {
            let gauge = if k % 5 == 0 {
                Some((2_000_000 - k, 3_800_000))
            } else {
                None
            };
            d.sample(base + k * 1_000, "daily", Some(800), gauge);
        }
        let f = fields(&d);
        assert_eq!(f[0], 780_000);
        assert_eq!(f[1], 780_000);
        assert_eq!(f[6], 0, "no window may be published without a usable delta");
        assert_eq!(f[7], 0);
        assert_eq!(f[8], 0);
    }

    #[test]
    fn gauge_reverse_accumulation_is_never_crossed() {
        let mut d = Daily::default();
        let base = 100_000;
        for k in 0..=120_i64 {
            let gauge = if k % 5 != 0 {
                None
            } else if k == 60 {
                // 第 60 s 电荷上升：反向累计必须作废当前窗口。
                Some((2_001_000, 3_800_000))
            } else if k < 60 {
                Some((2_000_000 - k * 100, 3_800_000))
            } else {
                Some((2_001_000 - (k - 60) * 100, 3_800_000))
            };
            d.sample(base + k * 1_000, "daily", Some(1_000), gauge);
        }
        let f = fields(&d);
        assert_eq!(f[0], 120_000);
        assert_eq!(f[1], 120_000);
        assert_eq!(f[2], 120_000);
        assert_eq!(f[6], 60_000, "only the window after the reverse counts");
        assert_eq!(f[7], 82_080);
        assert_eq!(f[8], 60_000);
    }

    #[test]
    fn gauge_requires_full_main_coverage_of_the_same_window() {
        let mut d = Daily::default();
        let base = 100_000;
        for k in 0..=120_i64 {
            let gauge = if k % 5 == 0 {
                Some((2_000_000 - k * 100, 3_800_000))
            } else {
                None
            };
            let mw = if k == 30 { None } else { Some(1_000) };
            d.sample(base + k * 1_000, "daily", mw, gauge);
        }
        let f = fields(&d);
        assert_eq!(f[0], 120_000);
        assert_eq!(f[1], 118_000, "two links around the hole are not valid");
        assert_eq!(f[2], 118_000);
        assert_eq!(f[6], 60_000, "the window spanning the hole is discarded");
        assert_eq!(f[7], 82_080);
        assert_eq!(f[8], 60_000);
    }

    #[test]
    fn gauge_never_crosses_game_or_a_break() {
        let mut d = Daily::default();
        let mut t = 100_000;
        // 第一段日用只有 55 s：不满 60 s，不下结论。
        for k in 0..56_i64 {
            let gauge = if k % 5 == 0 {
                Some((2_000_000 - k * 100, 3_800_000))
            } else {
                None
            };
            d.sample(t, "daily", Some(800), gauge);
            t += 1_000;
        }
        let mut g = t;
        for _ in 0..11 {
            d.sample(g, "game", Some(3_000), None);
            g += 1_000;
        }
        let mid = fields(&d);
        assert_eq!(mid[6], 0);
        for k in 0..66_i64 {
            let gauge = if k % 5 == 0 {
                Some((2_000_000 - k * 100, 3_800_000))
            } else {
                None
            };
            d.sample(g, "daily", Some(800), gauge);
            g += 1_000;
        }
        let f = fields(&d);
        assert_eq!(f[0], 120_000);
        assert_eq!(f[1], 120_000);
        assert_eq!(f[2], 96_000);
        assert_eq!(f[4], 10_000);
        assert_eq!(f[6], 60_000, "only the second daily segment provides a window");
        assert_eq!(f[7], 82_080);
        assert_eq!(f[8], 48_000);
        assert_eq!(f[9], 0);
    }

    #[test]
    fn gauge_with_unreliable_units_is_ignored() {
        let base = 100_000;
        for (charge, voltage) in [(2_000_000_i64, 100_i64), (0, 3_800_000), (-9, 3_800_000)] {
            let mut d = Daily::default();
            for k in 0..=120_i64 {
                let gauge = if k % 5 == 0 {
                    Some((charge - k * 100, voltage))
                } else {
                    None
                };
                d.sample(base + k * 1_000, "daily", Some(1_000), gauge);
            }
            let f = fields(&d);
            assert_eq!(f[1], 120_000, "main measurement is unaffected");
            assert_eq!(f[2], 120_000);
            assert_eq!([f[6], f[7], f[8]], [0, 0, 0]);
        }
    }

    #[test]
    fn render_is_one_line_per_call_and_appends() {
        let mut d = Daily::default();
        d.sample(T, "daily", Some(500), None);
        d.sample(T + 1_000, "daily", Some(500), None);
        let mut out = String::from("head ");
        d.render(&mut out);
        d.render(&mut out);
        assert_eq!(out.matches('\n').count(), 2);
        assert!(out.starts_with("head eff_daily="));
        let f = fields(&d);
        assert_eq!(f, [1_000, 1_000, 500, 0, 0, 0, 0, 0, 0, 0]);
    }
}
