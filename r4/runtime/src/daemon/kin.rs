// SPDX-License-Identifier: PolyForm-Noncommercial-1.0.0
//! Kin samples physical bounds and permission last. Rendering cannot refresh
//! a stale permission, infer ownership from a label, or access a device.
use super::{receipt::Cpu, Daemon, Input, Mode, Paths, Policy, Scene};
use sf_device::GpuSnapshot;
use std::fmt::Write;

struct Axis {
    id: u32,
    lo: i64,
    hi: i64,
    goal: i64,
    got: i64,
    pending: bool,
    clamped: bool,
    matched: bool,
}
impl Axis {
    fn sample(row: &Cpu, p: &Policy, paths: &Paths, votes: Option<&[i64; 16]>) -> Self {
        use std::os::unix::fs::MetadataExt;
        let (id, lo, hi, goal) = (p.id, p.hw_min, p.hw_max, row.goal);
        let got = row.state.max_khz.unwrap_or(0);
        let floor = row.state.min_khz.unwrap_or(0);
        let dir = paths.cpus().join(format!("cpufreq/policy{id}"));
        let writable = dir
            .join("scaling_max_freq")
            .symlink_metadata()
            .is_ok_and(|m| m.is_file() && m.mode() & 0o222 != 0);
        // Engine may fall back to max(OPP) when cpuinfo_max is missing.
        // Such a fallback is not a confirmed hardware axis for Kin.
        let bound = |name: &str| {
            crate::read_small(&dir.join(name), 63)
                .ok()
                .and_then(|b| std::str::from_utf8(&b).ok()?.trim_end().parse::<i64>().ok())
        };
        let table = (3..=256).contains(&p.frequencies.len())
            && p.frequencies.first() == Some(&lo)
            && (100_000..hi).contains(&lo)
            && hi <= 8_000_000
            && p.frequencies.contains(&goal)
            && bound("cpuinfo_min_freq") == Some(lo)
            && bound("cpuinfo_max_freq") == Some(hi);
        let pending = !writable
            || !table
            || floor < lo
            || floor >= goal
            || got <= floor
            || got > hi
            || !matches!(row.result, "matched" | "lower");
        let clamped = (got > 0 && got < goal)
            || votes.is_some_and(|v| {
                v.iter().enumerate().any(|(cpu, &cap)| {
                    p.members & (1 << cpu) != 0 && cap > 0 && cap < hi && cap <= goal
                })
            });
        let matched = !pending && !clamped && got == goal && row.result == "matched";
        Self {
            id,
            lo,
            hi,
            goal,
            got,
            pending,
            clamped,
            matched,
        }
    }
    fn append(&self, out: &mut String, axis: usize) {
        let Self {
            id,
            lo,
            hi,
            goal,
            got,
            pending,
            clamped,
            ..
        } = *self;
        let _ = writeln!(
            out,
            "kin_cpu{axis}={id},{lo},{hi},{goal},{got},{},{},{}",
            u8::from(got <= 0),
            u8::from(pending),
            u8::from(clamped)
        );
    }
}

pub(super) struct Kin {
    stamp: Option<(String, u64)>,
    profile: bool,
    hr: i32,
    soft: bool,
    hard: bool,
    axes: Option<[Axis; 2]>,
    curves: Option<[[i32; 3]; 5]>,
    alpha: i32,
    age: i64,
    fresh: bool,
    external: bool,
    tune: bool,
    smart_protocol: bool,
}
impl Daemon {
    pub(super) fn sample_kin(
        &self,
        paths: &Paths,
        input: &Input,
        policies: &[Policy],
        rows: &[Cpu],
        gpu: Option<&GpuSnapshot>,
        blocked: bool,
    ) -> Kin {
        let c = &self.cfg;
        let s = &input.sample;
        let f = &input.frame;
        let stamp = self
            .stamp
            .and_then(|id| c.kin_loaded(id).map(|v| (v, c.overlay_stamp(id))));
        let selected = c.fields.contains("KIN_PROFILE_active")
            && c.fields.get("KIN_PROFILE_active") != Some("off");
        let profile = f.profile_ok
            && !c.profile_id.is_empty()
            && crate::overrides::profile_hardware_ok(c, policies, gpu);
        let peak = policies.iter().map(|p| p.hw_max).max().unwrap_or(0);
        let vote = s
            .vendor
            .as_ref()
            .and_then(|v| v.iter().copied().filter(|&n| n > 0).min());
        let hr = vote
            .filter(|_| peak > 0)
            .map_or(-1, |v| (v * 100 / peak).min(100) as i32);
        // R3 disables legacy overrides. Unknown headroom (-1) is not a vote.
        let soft = (0..70).contains(&hr);
        let hard = (0..45).contains(&hr);
        let mut axes = None;
        let mut curves = None;
        if let ([lp, bp], [l, b]) = (policies, rows) {
            if lp.tier == 3
                && bp.tier == 0
                && lp.id < bp.id
                && lp.hw_max < bp.hw_max
                && lp.members & bp.members == 0
            {
                axes = Some([
                    Axis::sample(l, lp, paths, s.vendor.as_ref()),
                    Axis::sample(b, bp, paths, s.vendor.as_ref()),
                ]);
                let domains = [lp, bp].map(|p| (p.id, p.hw_min, p.hw_max));
                if c.smart && s.domains == Some(domains) && s.tuning.is_some_and(|t| t.bounds) {
                    curves = sf_sensors::kin_curves(domains.map(|(_, lo, hi)| (lo, hi)), s.alpha);
                }
            }
        }
        let loaded =
            stamp.is_some() && self.failures == 0 && input.overlay_valid && self.permitted(paths);
        let now = crate::service::elapsed_ms();
        let age = s
            .measured_ms
            .filter(|&at| at > 0 && at <= now)
            .map_or(-1, |at| now - at);
        let fresh = loaded
            && (0..=15_000).contains(&age)
            && self.scene == Scene::Normal
            && input.confirmed
            && input.screen == Some(true)
            && s.tuning.is_some()
            && s.temperature_milli >= 1000
            && (0..=100).contains(&s.capacity)
            && s.stat_power != "unknown";
        let external = blocked
            || !loaded
            || self.scene != Scene::Normal
            || f.camera
            || f.mode != Mode::Global
            || f.ai != [0; 3]
            || s.vendor.is_none()
            || (selected && !profile)
            || s.relief_mask != 0;
        let alpha = if c.smart && s.measured_ms.is_some() {
            s.alpha
        } else {
            -1
        };
        let matched = axes
            .as_ref()
            .is_some_and(|pair| pair.iter().all(|axis| axis.matched));
        let safe = fresh
            && matched
            && !external
            && !soft
            && !hard
            && s.battery_cut == 0
            && s.thermal_steps == 0
            && s.temperature_milli < 54_000
            && s.capacity > 20
            && s.tuning.is_some_and(|t| !t.hot && !t.low_battery);
        let smart = curves.is_some()
            && (0..=3).contains(&s.fsm)
            && s.wait == 0
            && s.cpu_busy >= 0
            && s.smart_temp >= 0
            && c.fields.get("FSM_BOUNDS") == Some("1")
            && c.fields.get("FSM_LEARN") == Some("1")
            && s.tuning.is_some_and(|t| t.bounds && t.learn);
        let tune = safe && c.fields.contains("STRATEGY") && (!c.smart || smart);
        Kin {
            stamp,
            profile,
            hr,
            soft,
            hard,
            axes,
            curves,
            alpha,
            age,
            fresh,
            external,
            tune,
            smart_protocol: tune && c.smart && c.learning_fields(),
        }
    }
}
impl Kin {
    pub(super) fn append(&self, out: &mut String, c: &super::Config) {
        let Self {
            hr,
            soft,
            hard,
            alpha,
            age,
            fresh,
            external,
            profile,
            ..
        } = *self;
        if let Some((loaded, overlay)) = &self.stamp {
            let _ = writeln!(out, "kin_loaded={loaded}\nkin_overlay={overlay:x}");
        }
        let name = if profile {
            c.profile_id.as_str()
        } else {
            "off"
        };
        let _ = writeln!(
            out,
            "kin_app_profile={}\nkin_profile={name}",
            u8::from(c.app_profile)
        );

        let _ = writeln!(
            out,
            "hr={hr}\nhrv={}\nhrs={}\nhrh={}",
            u8::from(hr >= 0),
            u8::from(soft),
            u8::from(hard)
        );
        if let Some(axes) = &self.axes {
            for (i, axis) in axes.iter().enumerate() {
                axis.append(out, i);
            }
        }
        if let Some(rows) = &self.curves {
            for (i, [little, big, gpu]) in rows.iter().enumerate() {
                let _ = writeln!(out, "kin_curve{i}={little},{big},{gpu}");
            }
        }
        let _ = writeln!(
            out,
            "alpha={alpha}\ntelemetry_ms={age}\nkin_fresh={}\nkin_external={}",
            u8::from(fresh),
            u8::from(external)
        );
        if self.tune {
            out.push_str("kin_tune_axes=1\n");
        }
        if self.smart_protocol {
            out.push_str("smart_tuning_protocol=2\n");
        }
    }
}
