// SPDX-License-Identifier: PolyForm-Noncommercial-1.0.0
//! 仅内存、无 IO 的“本次守护用电分账”（只读观测，不参与任何控制，也不代替主测量）。
//!
//! 输入只有每轮既有采样已经拿到的标量：CLOCK_BOOTTIME 毫秒、场景标签、前台包名、
//! 电量百分比、可信整机功率 mW、可信放电电流 mA、电池温度（0.1 ℃）。输出是若干行
//! `key=value`：本次守护用电的整机分账（已确认非游戏 / 已确认游戏）、每个有实体
//! 前台时长的包名行，以及一条有界稀疏压缩的电量曲线（带代表性前台包名标记）。
//! 本模块不读文件、不写文件、不访问系统属性、不打日志、不含任何可以影响频率或
//! 调度决策的状态，不保存除包名以外的任何身份信息，也不回显任何未知文本。
//!
//! 语义要点（与 `daily.rs` 保持同一套保守口径）：
//! * 只有两端同为 `daily`（已确认非游戏亮屏）或同为 `game`（已确认游戏）的区间才可能
//!   计入；`plugged`（充电）、`off`（熄屏）、`unknown`（亮屏身份不明）、`lost`
//!   （状态失效）以及任何未知文本都不计时间与能耗——因此“两端同类”同时已经意味着
//!   “两端都在放电”：充电段永远进不了 `daily`/`game`；
//! * 时钟异常一律不积分：`now <= 0` 整轮丢弃，`now` 回退整轮丢弃并切断锚点，
//!   `now == 上一轮` 切断锚点不产生零间隔积分，`dt > 2 s` 视为漏样断层不跨断层积分；
//! * 有效时长 `ms` 与整机 `mJ` 共用同一个口径：只有两端功率都可信（1..=120000 mW）
//!   时才累计，因此 `mJ / ms` 恰是该类别的时间加权平均功率；功率缺失时毫秒数不计，
//!   绝不用“有场景但没功率”的时间去冲淡平均功率；
//! * `mA·ms` 只要求两端电流都可信（1..=20000 mA）；温度只要求两端温度都可信
//!   （-300..=1100 即 -30.0..=110.0 ℃），单独累计 `温度有效ms`、`温度decic乘ms`
//!   （梯形积分，1/2 余数保留在累加器里）与最高 decic，平均值 = 后两项相除；
//! * 三个积分量都是梯形法（两端点平均），小数余数保留在 u128 分子里，渲染时才按
//!   整数向下取整；
//! * 跨包的区间只进类别总计，绝不分摊给某个应用；包名不合严格过滤规则的样本、
//!   以及名字为空的样本同样只进类别总计；
//! * 电量曲线与场景确认/放电无关：只要有可用电量读数（0..=100）就记点，因此充电与
//!   熄屏也在曲线里；但同一时刻只留一个点，`pkg` 字段只在已确认（daily/game）且包名
//!   通过过滤时给出包名，其余一律 `-`；
//! * 全部容量固定（无堆分配）：曲线 180 点、包名 32 槽、包名长度 64 字节；曲线满了
//!   就隔点抽稀并把最小间隔翻倍，因此始终覆盖最近若干小时而不是被早期样本占满；
//! * 渲染保证本模块追加的字节块严格小于 48000 字节、曲线单行严格小于 18000 字节
//!   （超限时曲线保留最新的点，行按顺序丢弃尾部，绝不截断半行）；
//! * 累加器随本次开机累计，不提供重置；进程重启后自然从零开始。

use std::fmt::Write as _;

/// 连续采样的最大间隔：超过即视为漏样断层，不跨断层积分。
const MAX_STEP_MS: i64 = 2_000;
/// 可信整机功率上限（mW）：只有 1..=120000 之间明确单位的值才参与积分。
const MAX_POWER_MW: i64 = 120_000;
/// 可信放电电流上限（mA）：只有 1..=20000 之间明确单位的值才参与积分。
const MAX_CURRENT_MA: i64 = 20_000;
/// 可信电池温度范围（0.1 ℃）：-30.0..=110.0 ℃。
const MIN_TEMP_DECIC: i64 = -300;
const MAX_TEMP_DECIC: i64 = 1_100;
/// 可信电量百分比上限（含）。
const MAX_PCT: i64 = 100;
/// 功率积分单位：1 mW × 1 ms = 1 µJ = 2 个 1/2000 mJ 单位。
const MJ_SCALE: u128 = 2_000;
/// 电流与温度梯形积分的公共分母：分子存的是两端点之和乘毫秒。
const PAIR_SCALE: u128 = 2;
const PAIR_SCALE_I: i128 = 2;
/// 包名长度上限与被跟踪的包槽数量（内存上界）。
const MAX_PKG: usize = 64;
const PKG_CAP: usize = 32;
/// 曲线容量、起始最小间隔与间隔上限（内存上界与压缩参数）。
const CURVE_CAP: usize = 180;
const CURVE_STEP_MIN_MS: i64 = 10_000;
const CURVE_STEP_MAX_MS: i64 = 3_600_000;
/// 本模块追加的输出上限与曲线单行上限，均为“严格小于”。
const OUT_LIMIT: usize = 48_000;
const CURVE_LIMIT: usize = 18_000;
const CURVE_KEY: &str = "usage_curve=";
/// 包槽/曲线点里表示“没有可用包名”的哨兵；合法包名不可能等于它。
const NO_PKG: u8 = u8::MAX;

/// 场景分类。字符串只做精确匹配，任何未知标签都按状态失效（`lost`）处理。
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

    /// 已确认（身份可信）的类别：只有这两种才计时间、能耗与温度。
    fn confirmed(self) -> bool {
        matches!(self, Self::Daily | Self::Game)
    }
}

/// 一类累计量（非游戏/游戏各一份，每个包各一份）。
///
/// `ms` 与 `mj_q` 同口径（两端功率可信）；`ma_q` 要求两端电流可信；
/// `tms`/`t_q`/`tmax` 要求两端温度可信。没有温度数据时 `tmax == i64::MIN`，
/// 渲染成 `-1`。
#[derive(Clone, Copy, Debug)]
struct Acc {
    ms: u64,
    mj_q: u128,
    ma_q: u128,
    tms: u64,
    t_q: i128,
    tmax: i64,
}

impl Default for Acc {
    fn default() -> Self {
        Self { ms: 0, mj_q: 0, ma_q: 0, tms: 0, t_q: 0, tmax: i64::MIN }
    }
}

impl Acc {
    fn touched(&self) -> bool {
        self.ms != 0 || self.mj_q != 0 || self.ma_q != 0 || self.tms != 0
    }

    /// 一次已确认同类区间的梯形累加；每个量各自要求两端有效。
    fn step(
        &mut self,
        step: u64,
        mw: (Option<i64>, Option<i64>),
        ma: (Option<i64>, Option<i64>),
        temp: (Option<i64>, Option<i64>),
    ) {
        let s = u128::from(step);
        if let (Some(a), Some(b)) = mw {
            self.ms = self.ms.saturating_add(step);
            self.mj_q = self.mj_q.saturating_add((a as u128 + b as u128).saturating_mul(s));
        }
        if let (Some(a), Some(b)) = ma {
            self.ma_q = self.ma_q.saturating_add((a as u128 + b as u128).saturating_mul(s));
        }
        if let (Some(a), Some(b)) = temp {
            self.tms = self.tms.saturating_add(step);
            self.t_q = self
                .t_q
                .saturating_add((i128::from(a) + i128::from(b)).saturating_mul(step as i128));
            self.tmax = self.tmax.max(a).max(b);
        }
    }

    /// 六项渲染数值：有效ms, mJ, mA·ms, 温度有效ms, 温度decic乘ms, 最高decic(-1)。
    fn fields(&self) -> (u64, u64, u64, u64, i64, i64) {
        let tmax = if self.tms == 0 { -1 } else { self.tmax };
        // 温度分子未做饱和：溢出时按符号饱和到 i64 极值而不是回绕。
        let tq = i64::try_from(self.t_q / PAIR_SCALE_I)
            .unwrap_or(if self.t_q < 0 { i64::MIN } else { i64::MAX });
        (
            self.ms,
            scale(self.mj_q, MJ_SCALE),
            scale(self.ma_q, PAIR_SCALE),
            self.tms,
            tq,
            tmax,
        )
    }
}

/// 一个包槽：定长内联名字 + 两类累计量。`seq` 用于让位时的先后判定。
#[derive(Clone, Copy, Debug)]
struct Slot {
    len: u8,
    name: [u8; MAX_PKG],
    seq: u64,
    daily: Acc,
    game: Acc,
}

impl Default for Slot {
    fn default() -> Self {
        Self { len: 0, name: [0; MAX_PKG], seq: 0, daily: Acc::default(), game: Acc::default() }
    }
}

impl Slot {
    fn text(&self) -> &str {
        let n = usize::from(self.len).min(MAX_PKG);
        std::str::from_utf8(&self.name[..n]).unwrap_or("")
    }

    fn load(&self) -> u64 {
        self.daily.ms.saturating_add(self.game.ms)
    }
}

/// 曲线点：相对毫秒、电量百分比、代表性前台包槽。
#[derive(Clone, Copy, Debug)]
struct Point {
    t: u64,
    pct: i16,
    pkg: u8,
}

impl Default for Point {
    fn default() -> Self {
        Self { t: 0, pct: 0, pkg: NO_PKG }
    }
}

/// 本次守护用电分账器。全部字段为纯内存定长标量/定长数组，无堆分配。
pub(super) struct Usage {
    /// 时间轴原点（首个有效时钟）与最近一次有效时钟，`span = last - t0`。
    t0: i64,
    last: i64,
    /// 区间锚点。
    seen: bool,
    at: i64,
    class: Class,
    pkg: u8,
    mw: Option<i64>,
    ma: Option<i64>,
    temp: Option<i64>,
    /// 类别总计与包槽。
    daily: Acc,
    game: Acc,
    slots: [Slot; PKG_CAP],
    used: usize,
    seq: u64,
    /// 有界稀疏曲线。
    pts: [Point; CURVE_CAP],
    n: usize,
    step: i64,
    last_pt: i64,
    last_pct: i16,
    last_pkg: u8,
}

impl Default for Usage {
    fn default() -> Self {
        Self {
            t0: 0,
            last: 0,
            seen: false,
            at: 0,
            class: Class::Off,
            pkg: NO_PKG,
            mw: None,
            ma: None,
            temp: None,
            daily: Acc::default(),
            game: Acc::default(),
            slots: [Slot::default(); PKG_CAP],
            used: 0,
            seq: 0,
            pts: [Point::default(); CURVE_CAP],
            n: 0,
            step: CURVE_STEP_MIN_MS,
            last_pt: 0,
            last_pct: 0,
            last_pkg: NO_PKG,
        }
    }
}

impl Usage {
    /// 一次既有采样轮的观测。
    ///
    /// * `now`：CLOCK_BOOTTIME 毫秒；`<= 0` 整轮丢弃；
    /// * `scene`：`daily`/`game`/`off`/`unknown`/`plugged`/`lost`，其他文本按 `lost`；
    /// * `pkg`：前台包名，必须通过严格过滤才会被记账或写进曲线标记；
    /// * `pct`：电量百分比，`0..=100` 才可用于曲线；
    /// * `mw`：整机功率 mW，`1..=120000` 才可信；
    /// * `ma`：放电电流 mA，`1..=20000` 才可信；
    /// * `temp_decic`：电池温度 0.1 ℃，`-300..=1100` 才可信。
    #[allow(clippy::too_many_arguments)]
    pub(super) fn sample(
        &mut self,
        now: i64,
        scene: &str,
        pkg: &str,
        pct: Option<i64>,
        mw: Option<i64>,
        ma: Option<i64>,
        temp_decic: Option<i64>,
    ) {
        let class = Class::parse(scene);
        let name = pkg_name(pkg);
        let power = mw.filter(|&v| (1..=MAX_POWER_MW).contains(&v));
        let current = ma.filter(|&v| (1..=MAX_CURRENT_MA).contains(&v));
        let temp = temp_decic.filter(|&v| (MIN_TEMP_DECIC..=MAX_TEMP_DECIC).contains(&v));
        let level = pct.filter(|&v| (0..=MAX_PCT).contains(&v));

        // 异常时钟：非正值整轮丢弃；时钟回退整轮丢弃并切断锚点，绝不回写时间轴。
        if now <= 0 {
            self.cut();
            return;
        }
        if self.t0 == 0 {
            self.t0 = now;
            self.last = now;
        } else if now < self.last {
            self.cut();
            return;
        } else {
            self.last = now;
        }

        // 已确认场景才认包名（严格过滤后分配/复用包槽），其余场景一律无包名。
        let idx = if class.confirmed() { self.slot_for(name) } else { NO_PKG };

        // 电量曲线：只要有可用电量读数，任何场景（含充电、熄屏）都记点。
        if let Some(p) = level {
            self.curve_push(now, p as i16, idx);
        }

        if class == Class::Lost {
            // 状态失效：不计任何时间与能耗，只切断锚点。
            self.begin(now, Class::Lost, NO_PKG, None, None, None);
            return;
        }
        if !self.seen {
            self.begin(now, class, idx, power, current, temp);
            return;
        }
        let dt = now - self.at;
        if dt <= 0 || dt > MAX_STEP_MS {
            // 重复时间/时钟回退/漏样断层：不跨过去积分，以本次为新锚点。
            self.begin(now, class, idx, power, current, temp);
            return;
        }
        let step = dt as u64;
        let same_kind = matches!(
            (self.class, class),
            (Class::Daily, Class::Daily) | (Class::Game, Class::Game)
        );
        if same_kind {
            let (a, b) = (self.mw, power);
            let (c, d) = (self.ma, current);
            let (e, f) = (self.temp, temp);
            let total = if class == Class::Daily { &mut self.daily } else { &mut self.game };
            total.step(step, (a, b), (c, d), (e, f));
            // 跨包（或任一端没有可用包名）不分摊给某个应用，只进类别总计。
            if idx != NO_PKG && self.pkg == idx {
                let slot = &mut self.slots[usize::from(idx)];
                let acc = if class == Class::Daily { &mut slot.daily } else { &mut slot.game };
                acc.step(step, (a, b), (c, d), (e, f));
            }
        }
        self.begin(now, class, idx, power, current, temp);
    }

    /// 输出若干行 `key=value`，追加到 `out`：
    ///
    /// ```text
    /// usage_v=1
    /// usage_span=<ms>
    /// usage_curve=<相对ms>:<pct>:<包名或->[,<...>]
    /// usage_daily=<有效ms>,<mJ>,<mA·ms>,<温度有效ms>,<温度decic乘ms>,<最高decic>
    /// usage_game=<同上>
    /// usage_row_0=<包名>,<daily|game>,<同上六个数>
    /// ...
    /// ```
    pub(super) fn render(&self, out: &mut String) {
        let start = out.len();
        let _ = writeln!(out, "usage_v=1");
        let _ = writeln!(out, "usage_span={}", self.span());
        self.write_curve(out);
        let (ms, mj, ma, tms, tq, tmax) = self.daily.fields();
        let _ = writeln!(out, "usage_daily={ms},{mj},{ma},{tms},{tq},{tmax}");
        let (ms, mj, ma, tms, tq, tmax) = self.game.fields();
        let _ = writeln!(out, "usage_game={ms},{mj},{ma},{tms},{tq},{tmax}");
        let mut row = 0usize;
        for slot in self.slots.iter() {
            if slot.len == 0 {
                continue;
            }
            for (kind, acc) in [("daily", &slot.daily), ("game", &slot.game)] {
                if !acc.touched() {
                    continue;
                }
                let (ms, mj, ma, tms, tq, tmax) = acc.fields();
                let before = out.len();
                let _ = writeln!(
                    out,
                    "usage_row_{row}={},{kind},{ms},{mj},{ma},{tms},{tq},{tmax}",
                    slot.text()
                );
                if out.len() - start > OUT_LIMIT - 1 {
                    // 预算不够：整行回退，绝不输出半行或超限块。
                    out.truncate(before);
                    return;
                }
                row += 1;
            }
        }
    }

    /// 经过的毫秒数：首个有效时钟到最近一次有效时钟。
    pub(super) fn has_estimate(&self)->bool{self.daily.ms.saturating_add(self.game.ms)>=1000}
    fn span(&self) -> u64 {
        if self.last <= self.t0 {
            return 0;
        }
        (self.last - self.t0) as u64
    }

    /// 切断区间锚点（不产生任何积分，不清任何累计）。
    pub(super) fn cut(&mut self) {
        self.seen = false;
        self.at = 0;
        self.class = Class::Off;
        self.pkg = NO_PKG;
        self.mw = None;
        self.ma = None;
        self.temp = None;
    }

    /// 以本次采样为新锚点（不产生任何积分）。
    fn begin(
        &mut self,
        now: i64,
        class: Class,
        idx: u8,
        mw: Option<i64>,
        ma: Option<i64>,
        temp: Option<i64>,
    ) {
        self.seen = true;
        self.at = now;
        self.class = class;
        self.pkg = idx;
        self.mw = mw;
        self.ma = ma;
        self.temp = temp;
    }

    /// 取得（必要时新建）一个包槽。表满时让给“累计时长最少、且最晚加入”的槽，
    /// 同时把指向该槽的曲线标记与锚点作废，保证历史点不会被重新解释成别的包。
    fn slot_for(&mut self, name: Option<&str>) -> u8 {
        let Some(name) = name else {
            return NO_PKG;
        };
        let bytes = name.as_bytes();
        if bytes.is_empty() || bytes.len() > MAX_PKG {
            return NO_PKG;
        }
        for (i, slot) in self.slots[..self.used].iter().enumerate() {
            if slot.len as usize == bytes.len() && &slot.name[..bytes.len()] == bytes {
                return i as u8;
            }
        }
        let victim = if self.used < PKG_CAP {
            let i = self.used;
            self.used += 1;
            i
        } else {
            let mut pick = 0usize;
            let mut key = (u64::MAX, 0u64);
            for (i, slot) in self.slots.iter().enumerate() {
                let load = slot.load();
                // 负载小者先让位；负载相同时让位给更晚加入的（seq 更大）槽。
                if load < key.0 || (load == key.0 && slot.seq >= key.1) {
                    key = (load, slot.seq);
                    pick = i;
                }
            }
            let gone = pick as u8;
            for p in self.pts[..self.n].iter_mut() {
                if p.pkg == gone {
                    p.pkg = NO_PKG;
                }
            }
            if self.pkg == gone {
                self.pkg = NO_PKG;
            }
            if self.last_pkg == gone {
                self.last_pkg = NO_PKG;
            }
            pick
        };
        self.seq = self.seq.wrapping_add(1);
        let slot = &mut self.slots[victim];
        *slot = Slot::default();
        slot.len = bytes.len() as u8;
        slot.name[..bytes.len()].copy_from_slice(bytes);
        slot.seq = self.seq;
        victim as u8
    }

    /// 记一个曲线点：同一时刻只留一个；缺省按最小间隔限流，电量或前台包名变化
    /// 立即记点。缓冲满了就隔点抽稀并把最小间隔翻倍，于是时间窗持续向最近扩张。
    fn curve_push(&mut self, now: i64, pct: i16, pkg: u8) {
        let t = now.saturating_sub(self.t0);
        if t < 0 {
            return;
        }
        if self.n > 0 {
            let gap = t - self.last_pt;
            if gap <= 0 {
                return;
            }
            if gap < self.step && pct == self.last_pct && pkg == self.last_pkg {
                return;
            }
        }
        if self.n == CURVE_CAP {
            let mut w = 0usize;
            let mut i = 0usize;
            while i < self.n {
                self.pts[w] = self.pts[i];
                w += 1;
                i += 2;
            }
            self.n = w;
            self.step = self.step.saturating_mul(2).min(CURVE_STEP_MAX_MS);
        }
        self.pts[self.n] = Point {
            t: t as u64,
            pct,
            pkg,
        };
        self.n += 1;
        self.last_pt = t;
        self.last_pct = pct;
        self.last_pkg = pkg;
    }

    /// 曲线单行：只保留能塞进 18000 字节的“最新一段”点，按时间升序写出。
    fn write_curve(&self, out: &mut String) {
        let _ = out.write_str(CURVE_KEY);
        // 行内可用字节 = 上限 - 1（严格小于）- key - 结尾换行。
        let budget = CURVE_LIMIT - 1 - CURVE_KEY.len() - 1;
        let mut used = 0usize;
        let mut keep = 0usize;
        while keep < self.n {
            let p = &self.pts[self.n - 1 - keep];
            let add = self.point_len(p) + if keep == 0 { 0 } else { 1 };
            if used + add > budget {
                break;
            }
            used += add;
            keep += 1;
        }
        for (k, p) in self.pts[self.n - keep..self.n].iter().enumerate() {
            if k > 0 {
                out.push(',');
            }
            let _ = write!(out, "{}:{}:", p.t, p.pct);
            match self.point_slot(p) {
                Some(name) => out.push_str(name),
                None => out.push('-'),
            }
        }
        out.push('\n');
    }

    /// 曲线点里包槽的合法名字：哨兵、越界、空槽都当成“无包名”。
    fn point_slot(&self, p: &Point) -> Option<&str> {
        if p.pkg == NO_PKG {
            return None;
        }
        let slot = self.slots.get(usize::from(p.pkg))?;
        if slot.len == 0 {
            return None;
        }
        Some(slot.text())
    }

    /// 一个曲线点的渲染字节数（`t:pct:name`，不含分隔逗号）。
    fn point_len(&self, p: &Point) -> usize {
        let name = self.point_slot(p).map_or(1, |s| s.len());
        digits(p.t) + 1 + digits(p.pct.max(0) as u64) + 1 + name
    }
}

/// 严格包名过滤：只接受形如 Android 包名的 ASCII 标识符。
///
/// 规则：长度 1..=64；只允许 `A-Za-z0-9_.`；以 `.` 分段，每段非空（因此前导点、
/// 连续点与结尾点都被拒绝）且首字符必须是字母；其余字符只允许字母、数字与 `_`。
/// 于是空白、控制字符、`-`（也就是曲线里的“无包名”占位）、`:`、`,`、`=`、`/`、
/// 非 ASCII 文本以及数字开头的段全部被拒绝，原始字符串绝不会被回显。
fn pkg_name(pkg: &str) -> Option<&str> {
    let bytes = pkg.as_bytes();
    if bytes.is_empty() || bytes.len() > MAX_PKG {
        return None;
    }
    let mut head = true;
    for &c in bytes {
        if c == b'.' {
            if head {
                return None;
            }
            head = true;
            continue;
        }
        if head {
            if !c.is_ascii_alphabetic() {
                return None;
            }
            head = false;
        } else if !(c.is_ascii_alphanumeric() || c == b'_') {
            return None;
        }
    }
    (!head).then_some(pkg)
}

/// 以 `unit` 为单位向下取整，保留的余数仍在累加器里；溢出饱和到 `u64::MAX`。
fn scale(value: u128, unit: u128) -> u64 {
    u64::try_from(value / unit).unwrap_or(u64::MAX)
}

/// 十进制位数（0 也算一位）。
fn digits(mut v: u64) -> usize {
    let mut n = 1usize;
    while v >= 10 {
        v /= 10;
        n += 1;
    }
    n
}

#[cfg(test)]
mod tests {
    use super::*;

    const T: i64 = 60_000;

    fn rendered(u: &Usage) -> String {
        let mut out = String::new();
        u.render(&mut out);
        out
    }

    fn lines(u: &Usage) -> Vec<String> {
        rendered(u).lines().map(str::to_string).collect()
    }

    /// 取某个 key 的值；`usage_row_i` 这种带序号的用前缀加序号精确匹配。
    fn field(u: &Usage, key: &str) -> String {
        let out = rendered(u);
        let want = format!("{key}=");
        let mut found = None;
        for line in out.lines() {
            if let Some(rest) = line.strip_prefix(&want) {
                assert!(found.is_none(), "duplicate key {key}");
                found = Some(rest.to_string());
            }
        }
        found.unwrap_or_else(|| panic!("missing key {key} in {out:?}"))
    }

    fn nums6(v: &str) -> [i64; 6] {
        let mut out = [0i64; 6];
        let mut n = 0;
        for part in v.split(',') {
            assert!(n < 6, "too many numbers: {v:?}");
            assert!(!part.is_empty(), "empty number: {v:?}");
            out[n] = part.parse::<i64>().unwrap_or_else(|_| panic!("number: {part:?}"));
            n += 1;
        }
        assert_eq!(n, 6, "six numbers expected: {v:?}");
        out
    }

    fn curve_points(u: &Usage) -> Vec<(u32, i16, String)> {
        let s = field(u, "usage_curve");
        if s.is_empty() {
            return Vec::new();
        }
        s.split(',')
            .map(|p| {
                let mut it = p.split(':');
                let t = it.next().expect("t").parse::<u32>().expect("t");
                let pct = it.next().expect("pct").parse::<i16>().expect("pct");
                let pkg = it.next().expect("pkg").to_string();
                assert!(it.next().is_none(), "three fields per point: {p:?}");
                (t, pct, pkg)
            })
            .collect()
    }

    fn row(u: &Usage, i: usize) -> (String, String, [i64; 6]) {
        let v = field(u, &format!("usage_row_{i}"));
        let mut it = v.splitn(3, ',');
        let pkg = it.next().expect("pkg").to_string();
        let kind = it.next().expect("kind").to_string();
        let rest = it.next().expect("numbers");
        assert!(kind == "daily" || kind == "game", "kind: {kind}");
        (pkg, kind, nums6(rest))
    }

    #[test]
    fn header_layout_is_key_value_in_the_agreed_order() {
        let mut u = Usage::default();
        u.sample(T, "daily", "com.a", Some(80), Some(1_000), Some(100), Some(300));
        let l = lines(&u);
        assert_eq!(l[0], "usage_v=1");
        assert_eq!(l[1], "usage_span=0");
        assert!(l[2].starts_with("usage_curve="));
        assert!(l[3].starts_with("usage_daily="));
        assert!(l[4].starts_with("usage_game="));
        assert_eq!(l.len(), 5, "no row before any accrual: {l:?}");
        assert!(rendered(&u).ends_with('\n'));
        // 每行都恰好一个 `=`（曲线与行里也不含 `=`）。
        for line in &l {
            assert_eq!(line.matches('=').count(), 1, "one separator: {line:?}");
        }
    }

    #[test]
    fn trapezoid_energy_current_and_temperature_are_time_weighted() {
        let mut u = Usage::default();
        u.sample(T, "daily", "com.a", Some(80), Some(1_000), Some(100), Some(300));
        u.sample(T + 1_000, "daily", "com.a", Some(80), Some(3_000), Some(300), Some(400));
        let d = nums6(&field(&u, "usage_daily"));
        assert_eq!(d[0], 1_000); // 有效 ms
        assert_eq!(d[1], 2_000); // (1000+3000)/2 * 1 s = 2000 mJ
        assert_eq!(d[2], 200_000); // (100+300)/2 * 1000 ms
        assert_eq!(d[3], 1_000); // 温度有效 ms
        assert_eq!(d[4], 350_000); // (300+400)/2 * 1000 = 350 decic * 1000 ms
        assert_eq!(d[5], 400); // 最高 decic
        assert_eq!(u.span(), 1_000);
        let (pkg, kind, r) = row(&u, 0);
        assert_eq!((pkg.as_str(), kind.as_str()), ("com.a", "daily"));
        assert_eq!(r, d, "the only package row mirrors the class totals");
        assert!(lines(&u).iter().all(|l| !l.starts_with("usage_row_1=")));
        // 平均温度 = 温度decic乘ms / 温度有效ms = 350 decic = 35.0 ℃。
        assert_eq!(d[4] / d[3], 350);
    }

    #[test]
    fn missing_power_keeps_seconds_out_of_the_power_average() {
        let mut u = Usage::default();
        u.sample(T, "daily", "com.a", None, Some(1_000), None, None);
        u.sample(T + 1_000, "daily", "com.a", None, Some(1_000), None, None);
        // 只有功率：ms 与 mJ 同步。
        let d = nums6(&field(&u, "usage_daily"));
        assert_eq!(d, [1_000, 1_000, 0, 0, 0, -1]);
        // 电流在两个端点上，但功率不可信：只进 mA·ms，不冲淡平均功率。
        u.sample(T + 2_000, "daily", "com.a", None, None, Some(200), None);
        u.sample(T + 3_000, "daily", "com.a", None, None, Some(200), None);
        let d = nums6(&field(&u, "usage_daily"));
        assert_eq!(d[0], 1_000, "no power on either end means no valid ms");
        assert_eq!(d[1], 1_000);
        assert_eq!(d[2], 200_000, "200 mA over 1000 ms");
        assert_eq!(d[3], 0);
        assert_eq!(d[5], -1, "no temperature reading at all");
        assert_eq!(d[4], 0);
        // 只有一端有功率：该区间不计能耗。
        u.sample(T + 4_000, "daily", "com.a", None, Some(1_000), None, None);
        let d = nums6(&field(&u, "usage_daily"));
        assert_eq!(d[0], 1_000);
        assert_eq!(d[1], 1_000);
    }

    #[test]
    fn temperature_needs_both_ends_and_average_matches_the_accumulator() {
        let mut u = Usage::default();
        u.sample(T, "daily", "com.a", None, None, None, Some(300));
        u.sample(T + 1_000, "daily", "com.a", None, None, None, None);
        u.sample(T + 2_000, "daily", "com.a", None, None, None, None);
        u.sample(T + 3_000, "daily", "com.a", None, None, None, Some(-50));
        let d = nums6(&field(&u, "usage_daily"));
        assert_eq!(d[3], 0, "temperature never present on both ends");
        assert_eq!(d[4], 0);
        assert_eq!(d[5], -1);
        let mut v = Usage::default();
        v.sample(T, "daily", "com.a", None, None, None, Some(-50));
        v.sample(T + 1_000, "daily", "com.a", None, None, None, Some(100));
        let d = nums6(&field(&v, "usage_daily"));
        assert_eq!(d[3], 1_000);
        assert_eq!(d[4], 25_000, "(-50+100)/2 = 25 decic over 1 s");
        assert_eq!(d[5], 100);
        // 越界温度按不可信处理。
        let mut w = Usage::default();
        w.sample(T, "daily", "com.a", None, None, None, Some(9_999));
        w.sample(T + 1_000, "daily", "com.a", None, None, None, Some(300));
        let d = nums6(&field(&w, "usage_daily"));
        assert_eq!([d[3], d[4], d[5]], [0, 0, -1]);
    }

    #[test]
    fn cross_package_intervals_never_go_to_a_single_app() {
        let mut u = Usage::default();
        u.sample(T, "daily", "com.a", None, Some(1_000), None, None);
        u.sample(T + 1_000, "daily", "com.b", None, Some(1_000), None, None);
        let d = nums6(&field(&u, "usage_daily"));
        assert_eq!(d[0], 1_000, "the shared interval still counts for daily");
        assert_eq!(d[1], 1_000);
        assert!(
            lines(&u).iter().all(|l| !l.starts_with("usage_row_")),
            "neither package owns the shared interval"
        );
        u.sample(T + 2_000, "daily", "com.b", None, Some(1_000), None, None);
        let (pkg, kind, r) = row(&u, 0);
        assert_eq!((pkg.as_str(), kind.as_str()), ("com.b", "daily"));
        assert_eq!(r[0], 1_000);
        assert_eq!(r[1], 1_000);
        assert!(lines(&u).iter().all(|l| !l.starts_with("usage_row_1=")));
        // 没有可用包名（过滤失败）同样只进类别总计。
        u.sample(T + 3_000, "daily", "com.c d", None, Some(1_000), None, None);
        u.sample(T + 4_000, "daily", "com.c d", None, Some(1_000), None, None);
        let d = nums6(&field(&u, "usage_daily"));
        assert_eq!(d[0], 4_000);
        assert!(lines(&u).iter().all(|l| !l.starts_with("usage_row_1=")));
    }

    #[test]
    fn gaps_duplicates_and_bad_clocks_are_never_bridged() {
        let mut u = Usage::default();
        let ms = |u: &Usage| nums6(&field(u, "usage_daily"))[0];
        u.sample(T, "daily", "com.a", None, Some(1_000), None, None); // 锚点
        u.sample(T + 1_000, "daily", "com.a", None, Some(1_000), None, None); // +1000
        assert_eq!(ms(&u), 1_000);
        u.sample(T + 4_000, "daily", "com.a", None, Some(1_000), None, None); // 断层 3 s
        assert_eq!(ms(&u), 1_000, "a 3 s gap is never bridged");
        u.sample(T + 5_000, "daily", "com.a", None, Some(1_000), None, None); // +1000
        assert_eq!(ms(&u), 2_000);
        u.sample(T + 5_000, "daily", "com.a", None, Some(1_000), None, None); // 重复时间
        assert_eq!(ms(&u), 2_000, "a duplicate time never becomes a zero-length step");
        // 重复时间的样本仍然是当刻的有效锚点，所以下一格照常计入。
        u.sample(T + 6_000, "daily", "com.a", None, Some(1_000), None, None);
        assert_eq!(ms(&u), 3_000);
        u.sample(T + 7_000, "daily", "com.a", None, Some(1_000), None, None);
        assert_eq!(ms(&u), 4_000);
        u.sample(T + 7_000, "daily", "com.a", None, Some(1_000), None, None); // 重复 → 断点
        u.sample(0, "daily", "com.a", None, Some(1_000), None, None); // 无效时钟
        u.sample(-5, "daily", "com.a", None, Some(1_000), None, None); // 无效时钟
        u.sample(T + 8_000, "daily", "com.a", None, Some(1_000), None, None); // 新锚点
        assert_eq!(ms(&u), 4_000, "invalid clocks accrue nothing and never bridge");
        u.sample(T + 9_000, "daily", "com.a", None, Some(1_000), None, None);
        assert_eq!(ms(&u), 5_000);
        // 恰好 2 s 仍然计入。
        let mut v = Usage::default();
        v.sample(T, "daily", "com.a", None, Some(1_500), None, None);
        v.sample(T + 2_000, "daily", "com.a", None, Some(2_500), None, None);
        let d = nums6(&field(&v, "usage_daily"));
        assert_eq!(d[0], 2_000);
        assert_eq!(d[1], 4_000);
        // 超过 2 s 一格都不计。
        let mut w = Usage::default();
        w.sample(T, "daily", "com.a", None, Some(1_500), None, None);
        w.sample(T + 2_001, "daily", "com.a", None, Some(2_500), None, None);
        let d = nums6(&field(&w, "usage_daily"));
        assert_eq!((d[0], d[1]), (0, 0));
    }

    #[test]
    fn backwards_clock_never_moves_the_axis_or_the_curve() {
        let mut u = Usage::default();
        u.sample(T, "daily", "com.a", Some(80), Some(1_000), None, None);
        u.sample(T + 1_000, "daily", "com.a", Some(79), Some(1_000), None, None);
        let before = curve_points(&u);
        let d0 = nums6(&field(&u, "usage_daily"));
        // 回退：整轮丢弃，锚点切断，时间轴与曲线都不动。
        u.sample(T + 500, "daily", "com.a", Some(70), Some(1_000), None, None);
        assert_eq!(curve_points(&u), before);
        assert_eq!(nums6(&field(&u, "usage_daily")), d0);
        assert_eq!(u.span(), 1_000);
        // 之后正常推进：相对时间仍以最初的原点为 0。
        u.sample(T + 2_000, "daily", "com.a", Some(78), Some(1_000), None, None);
        assert_eq!(u.span(), 2_000);
        let pts = curve_points(&u);
        assert_eq!(pts.last().expect("latest point").0, 2_000);
        assert_eq!(nums6(&field(&u, "usage_daily"))[0], 1_000, "回退后的首点只是新锚点");
    }

    #[test]
    fn charging_off_unknown_and_lost_never_accrue_but_do_shape_the_curve() {
        let mut u = Usage::default();
        u.sample(T, "plugged", "com.a", Some(50), Some(5_000), Some(1_000), Some(350));
        u.sample(T + 1_000, "plugged", "com.a", Some(50), Some(5_000), Some(1_000), Some(350));
        u.sample(T + 2_000, "off", "com.a", Some(49), Some(300), Some(50), Some(300));
        u.sample(T + 3_000, "off", "com.a", Some(49), Some(300), Some(50), Some(300));
        u.sample(T + 4_000, "unknown", "com.a", Some(49), Some(900), Some(120), Some(310));
        u.sample(T + 5_000, "lost", "com.a", Some(48), Some(900), Some(120), Some(310));
        u.sample(T + 6_000, "bogus-scene", "com.a", None, Some(900), Some(120), Some(310));
        let d = nums6(&field(&u, "usage_daily"));
        let g = nums6(&field(&u, "usage_game"));
        assert_eq!(d, [0, 0, 0, 0, 0, -1], "no confirmed interval yet");
        assert_eq!(g, [0, 0, 0, 0, 0, -1]);
        u.sample(T + 7_000, "daily", "com.a", Some(48), Some(1_000), Some(200), Some(320));
        u.sample(T + 8_000, "daily", "com.a", Some(47), Some(1_000), Some(200), Some(320));
        let d = nums6(&field(&u, "usage_daily"));
        assert_eq!(d[0], 1_000, "only the confirmed daily interval counts");
        assert_eq!(d[1], 1_000);
        let pts = curve_points(&u);
        assert_eq!(
            pts,
            vec![
                (0, 50, "-".to_string()),
                (2_000, 49, "-".to_string()),
                (5_000, 48, "-".to_string()),
                (7_000, 48, "com.a".to_string()),
                (8_000, 47, "com.a".to_string()),
            ],
            "curve covers charging and screen-off, package only when confirmed"
        );
    }

    #[test]
    fn game_is_accounted_separately_from_daily() {
        let mut u = Usage::default();
        u.sample(T, "game", "com.g", None, Some(4_000), Some(900), Some(400));
        u.sample(T + 1_000, "game", "com.g", None, Some(4_000), Some(900), Some(400));
        u.sample(T + 2_000, "daily", "com.a", None, Some(1_000), None, None);
        u.sample(T + 3_000, "daily", "com.a", None, Some(1_000), None, None);
        let g = nums6(&field(&u, "usage_game"));
        let d = nums6(&field(&u, "usage_daily"));
        assert_eq!(g, [1_000, 4_000, 900_000, 1_000, 400_000, 400]);
        assert_eq!(d, [1_000, 1_000, 0, 0, 0, -1]);
        let (pkg, kind, r) = row(&u, 0);
        assert_eq!((pkg.as_str(), kind.as_str()), ("com.g", "game"));
        assert_eq!(r, g);
        let (pkg, kind, r) = row(&u, 1);
        assert_eq!((pkg.as_str(), kind.as_str()), ("com.a", "daily"));
        assert_eq!(r, d);
        // 跨游戏/日用的边界区间谁也不计。
        u.sample(T + 4_000, "game", "com.g", None, Some(4_000), Some(900), Some(400));
        let g = nums6(&field(&u, "usage_game"));
        assert_eq!(g[0], 1_000, "daily -> game boundary is not attributeable");
        let d = nums6(&field(&u, "usage_daily"));
        assert_eq!(d[0], 1_000);
    }

    #[test]
    fn package_filter_is_strict_and_never_echoes_raw_text() {
        for good in ["com.a", "android", "com.example.app", "A.B1.c_9", "com.a_b.c9"] {
            assert_eq!(pkg_name(good), Some(good), "must accept {good:?}");
        }
        let long = "a".repeat(MAX_PKG);
        assert_eq!(pkg_name(&long), Some(long.as_str()));
        let too_long = "a".repeat(MAX_PKG + 1);
        let bad: Vec<String> = vec![
            String::new(),
            ".".to_string(),
            "-".to_string(),
            "--".to_string(),
            "com".to_string() + "..a",
            ".com.a".to_string(),
            "com.a.".to_string(),
            "com.1a".to_string(),
            "1com.a".to_string(),
            "com.a-b".to_string(),
            "com.a b".to_string(),
            "com.a\tb".to_string(),
            "com.a\nb".to_string(),
            "com.a=b".to_string(),
            "com.a,b".to_string(),
            "com.a:b".to_string(),
            "com.a/b".to_string(),
            "com.中文".to_string(),
            "/data/app/com.a".to_string(),
            too_long,
        ];
        for name in &bad {
            assert_eq!(pkg_name(name), None, "must reject {name:?}");
        }
        // 过滤失败的名字既不进包名行、也不进曲线标记、也不被回显。
        let mut u = Usage::default();
        for (i, name) in ["com.a b", com_bad(), "com.a=b"].iter().enumerate() {
            let now = T + i as i64 * 1_000;
            u.sample(now, "daily", name, Some(50), Some(1_000), None, None);
        }
        let out = rendered(&u);
        assert!(!out.contains("com.a b"), "raw text leaked: {out:?}");
        assert!(!out.contains("com.a=b"));
        assert!(out.contains("usage_curve=0:50:-"),
            "package marker must be dropped: {out:?}");
        assert!(lines(&u).iter().all(|l| !l.starts_with("usage_row_")));
        assert_eq!(nums6(&field(&u, "usage_daily"))[0], 2_000, "time still counts for daily");
    }

    fn com_bad() -> &'static str {
        "com.x y.z"
    }

    #[test]
    fn curve_stays_bounded_and_keeps_the_most_recent_window() {
        let mut u = Usage::default();
        let n = 4_000usize;
        let step = 30_000i64;
        for i in 0..n {
            let now = T + i as i64 * step;
            let pct = 100 - (i as i64 / 500).min(100);
            u.sample(now, "daily", "com.a", Some(pct), Some(1_000), None, None);
        }
        let pts = curve_points(&u);
        assert!(pts.len() <= CURVE_CAP, "bounded: {}", pts.len());
        assert!(pts.len() > 8, "still representative: {}", pts.len());
        let mut last = None;
        for (t, _, _) in &pts {
            if let Some(p) = last {
                assert!(*t > p, "curve must be strictly increasing: {p} then {t}");
            }
            last = Some(*t);
        }
        let newest = (n as i64 - 1) * step;
        let last_t = i64::from(pts.last().expect("newest").0);
        assert!(
            newest - last_t <= 2 * CURVE_STEP_MAX_MS,
            "the newest point stays close to now: {newest} vs {last_t}"
        );
        assert!(last_t > newest / 2, "the recent window is never dropped");
        let covered = last_t - i64::from(pts[0].0);
        assert!(covered >= 1_800_000, "must still cover at least half an hour: {covered}");
        assert!(pts.len() * 10 < n, "dense samples must be thinned out: {}", pts.len());
        assert!(u.step >= CURVE_STEP_MIN_MS);
        assert!(u.step <= CURVE_STEP_MAX_MS);
        // 结构性上界：即使每个点都带满 64 字节包名，曲线单行也进得了 18000 字节。
        const { assert!(CURVE_CAP * (20 + 1 + 3 + 1 + MAX_PKG + 1) < CURVE_LIMIT,
            "structural curve bound holds even with maximal names"); }
    }

    #[test]
    fn dense_samples_do_not_push_points_out() {
        let mut u = Usage::default();
        for i in 0..2_000i64 {
            u.sample(T + i * 250, "daily", "com.a", Some(80), Some(1_000), None, None);
        }
        let pts = curve_points(&u);
        assert!(
            (49..=51).contains(&pts.len()),
            "one point per minimum interval, not one per sample: {}",
            pts.len()
        );
        assert_eq!(pts[0].0, 0);
        for w in pts.windows(2) {
            assert_eq!(w[1].0 - w[0].0, CURVE_STEP_MIN_MS as u32, "uniform minimum spacing");
        }
        // 电量变化立即记点，但同一时刻只留一个。
        let mut v = Usage::default();
        for i in 0..500i64 {
            let pct = 90 - (i / 5);
            v.sample(T + i * 250, "daily", "com.a", Some(pct), Some(1_000), None, None);
            v.sample(T + i * 250, "daily", "com.a", Some(pct), Some(1_000), None, None);
        }
        let pts = curve_points(&v);
        assert!(pts.len() <= CURVE_CAP);
        assert!(pts.len() >= 90, "each percent step is recorded: {}", pts.len());
        let mut last = None;
        for (t, _, _) in &pts {
            if let Some(p) = last {
                assert!(*t > p, "same instant never appears twice: {p} then {t}");
            }
            last = Some(*t);
        }
    }

    #[test]
    fn render_stays_under_the_byte_limits_with_maximal_names() {
        let mut u = Usage::default();
        let long = "a".repeat(MAX_PKG - 2);
        let mut now = T;
        for i in 0..PKG_CAP {
            let name = format!("{long}{i:02}");
            for kind in ["daily", "game"] {
                for _ in 0..2 {
                    u.sample(now, kind, &name, Some((i * 3) as i64 % 100), Some(1_000), Some(100), Some(350));
                    now += 1_000;
                }
            }
        }
        assert_eq!(u.used, PKG_CAP);
        let out = rendered(&u);
        assert!(out.len() < OUT_LIMIT, "total block too large: {}", out.len());
        let curve = field(&u, "usage_curve");
        assert!(curve.len() + CURVE_KEY.len() + 1 < CURVE_LIMIT, "curve line too large: {}", curve.len());
        let rows: Vec<_> = out.lines().filter(|l| l.starts_with("usage_row_")).collect();
        assert_eq!(rows.len(), PKG_CAP * 2, "both kinds reported per package");
        // 行号从 0 连续递增，不跳号。
        for (i, line) in rows.iter().enumerate() {
            assert!(line.starts_with(&format!("usage_row_{i}=")), "row numbering: {line}");
        }
        // 每个包名都完整且没有被截断。
        for (i, line) in rows.iter().enumerate() {
            assert!(line.starts_with(&format!("usage_row_{i}={long}")), "name intact: {line}");
        }
    }

    #[test]
    fn extra_output_already_in_the_buffer_is_not_counted_against_us() {
        let mut u = Usage::default();
        u.sample(T, "daily", "com.a", Some(80), Some(1_000), None, None);
        u.sample(T + 1_000, "daily", "com.a", Some(79), Some(1_000), None, None);
        let mut out = String::from("other=1\n");
        let before = out.len();
        u.render(&mut out);
        assert!(out.starts_with("other=1\n"));
        assert!(out.len() - before < OUT_LIMIT);
        assert!(out.contains("\nusage_v=1\n"), "block is appended, never overwritten");
        assert!(out.ends_with('\n'));
    }

    #[test]
    fn full_package_table_hands_the_slot_over_without_misattributing_history() {
        let mut u = Usage::default();
        let mut now = T;
        // 前 32 个包各占 1 s，全部有实体时长。
        for i in 0..PKG_CAP {
            let name = format!("com.p{i}");
            u.sample(now, "daily", &name, Some(50), Some(1_000), None, None);
            now += 1_000;
            u.sample(now, "daily", &name, Some(50), Some(1_000), None, None);
        }
        assert_eq!(u.used, PKG_CAP);
        let first = row(&u, 0);
        assert_eq!(first.0, "com.p0");
        assert_eq!(first.2[0], 1_000);
        // 第 33 个包：让位给负载最小的槽，历史曲线点不得被重新解释成新包。
        u.sample(now, "daily", "com.new", Some(40), Some(1_000), None, None);
        now += 1_000;
        u.sample(now, "daily", "com.new", Some(40), Some(1_000), None, None);
        assert_eq!(u.used, PKG_CAP, "table stays bounded");
        let rows: Vec<_> = lines(&u);
        let new_rows: Vec<_> = rows
            .iter()
            .filter(|l| l.starts_with("usage_row_") && l.contains("com.new"))
            .collect();
        assert_eq!(new_rows.len(), 1, "the newcomer owns exactly one row: {rows:?}");
        // 曲线里每个点要么是 "-"，要么是某个仍然在册的完整包名。
        for (_, _, pkg) in curve_points(&u) {
            if pkg == "-" {
                continue;
            }
            assert!(
                (0..PKG_CAP).any(|i| format!("com.p{i}") == pkg || pkg == "com.new"),
                "curve points only name packages still in the table: {pkg}"
            );
            assert!(u.slots.iter().any(|s| s.text() == pkg), "stale slot reference: {pkg}");
        }
        // 类别总计不受表满影响。
        let d = nums6(&field(&u, "usage_daily"));
        assert_eq!(d[0], (PKG_CAP as i64 + 1) * 1_000);
    }

    #[test]
    fn totals_saturate_instead_of_wrapping() {
        let mut acc = Acc::default();
        acc.step(
            u64::MAX,
            (Some(MAX_POWER_MW), Some(MAX_POWER_MW)),
            (Some(MAX_CURRENT_MA), Some(MAX_CURRENT_MA)),
            (Some(MAX_TEMP_DECIC), Some(MAX_TEMP_DECIC)),
        );
        assert_eq!(acc.ms, u64::MAX);
        assert_eq!(acc.tms, u64::MAX);
        acc.step(
            u64::MAX,
            (Some(MAX_POWER_MW), Some(MAX_POWER_MW)),
            (Some(MAX_CURRENT_MA), Some(MAX_CURRENT_MA)),
            (Some(MAX_TEMP_DECIC), Some(MAX_TEMP_DECIC)),
        );
        assert_eq!(acc.ms, u64::MAX);
        assert_eq!(acc.tmax, MAX_TEMP_DECIC);
        let (ms, mj, ma, tms, tq, tmax) = acc.fields();
        assert_eq!(ms, u64::MAX);
        assert_eq!(tms, u64::MAX);
        assert!(mj > 0 && ma > 0 && tq > 0 && tmax == MAX_TEMP_DECIC);
    }

    #[test]
    fn everything_invalid_is_reported_as_empty_not_as_zero_confidence() {
        let mut u = Usage::default();
        // 场景文本未知、功率/电流/温度/电量全部越界：什么都不该记。
        u.sample(T, "??", "com.a", Some(999), Some(0), Some(0), Some(-999));
        u.sample(T + 1_000, "??", "com.a", Some(-1), Some(999_999), Some(999_999), Some(9_999));
        let out = rendered(&u);
        assert!(out.contains("usage_daily=0,0,0,0,0,-1\n"), "{out:?}");
        assert!(out.contains("usage_game=0,0,0,0,0,-1\n"), "{out:?}");
        assert!(out.contains("usage_curve=\n"), "no usable level, no point: {out:?}");
        assert!(out.contains("usage_span=1000\n"), "span still advances: {out:?}");
        assert!(out.lines().all(|l| !l.starts_with("usage_row_")));
    }
}
