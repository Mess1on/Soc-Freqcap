// SPDX-License-Identifier: PolyForm-Noncommercial-1.0.0
//! 按线程的执行和排队增量判断，不把等待 CPU 当作空闲。
use super::{Candidate, Role, Runtime, Stat};

impl Role {
    pub(super) fn key(self) -> &'static str {
        match self {
            Self::Maint => "THREAD_MAINT",
            Self::Io => "THREAD_IO",
            Self::Render => "THREAD_RENDER",
            Self::Work => "THREAD_WORK",
            Self::Custom => unreachable!("自定义规则不使用角色参数"),
        }
    }
    fn accepts(self, held: bool, run: u128, wait: u128, span: u128) -> bool {
        if run > span || wait > span {
            return false;
        }
        let total = (run + wait) * 100;
        let limit = match self {
            Self::Custom => return false,
            Self::Maint => {
                if held {
                    9
                } else {
                    4
                }
            }
            Self::Io => {
                if held {
                    15
                } else {
                    7
                }
            }
            Self::Work => {
                if held {
                    8
                } else {
                    3
                }
            }
            Self::Render => {
                let (min, max) = if held { (4, 80) } else { (8, 65) };
                return run * 100 >= span * min && total <= span * max;
            }
        };
        total <= span * limit
    }
}

impl Candidate {
    pub(super) fn sample(
        &mut self,
        st: Stat,
        next: Runtime,
        now: i64,
        hz: u64,
        held: bool,
    ) -> bool {
        let dt = now.saturating_sub(self.last_now);
        let prev = self.runtime;
        let ticks = st.ticks.checked_sub(self.stat.ticks);
        self.stat = st;
        self.last_now = now;
        self.runtime = next;
        if !(250..=1500).contains(&dt) || ticks.is_none() || prev.valid != next.valid {
            return false;
        }
        let dt = dt as u128;
        if next.valid {
            let (Some(run), Some(wait)) = (
                next.run.checked_sub(prev.run),
                next.wait.checked_sub(prev.wait),
            ) else {
                return false;
            };
            self.role
                .accepts(held, run.into(), wait.into(), dt * 1_000_000)
        } else {
            hz > 0
                && self.role.accepts(
                    held,
                    u128::from(ticks.unwrap_or_default()) * 1000,
                    0,
                    dt * u128::from(hz),
                )
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn role_bands_and_wait_are_independent() {
        for (role, enter, keep) in [(Role::Maint, 4, 9), (Role::Io, 7, 15), (Role::Work, 3, 8)] {
            assert!(role.accepts(false, enter, 0, 100));
            assert!(!role.accepts(false, enter, 1, 100));
            assert!(role.accepts(true, keep, 0, 100));
            assert!(!role.accepts(true, 0, keep + 1, 100));
        }
        assert!(!Role::Render.accepts(false, 0, 20, 100));
        assert!(Role::Render.accepts(false, 8, 57, 100));
        assert!(!Role::Render.accepts(false, 8, 58, 100));
        assert!(Role::Render.accepts(true, 4, 76, 100));
        assert!(!Role::Render.accepts(true, 3, 0, 100));
        assert!(!Role::Render.accepts(true, 55, 26, 100));
    }
}
