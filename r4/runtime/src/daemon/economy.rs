// SPDX-License-Identifier: PolyForm-Noncommercial-1.0.0
//! Read-only EM comparison and safety feedback. Never owns a hardware node.
use super::{energy_map::EnergyMap, receipt::Cpu, Input, Policy};
use std::fmt::Write;

#[derive(Default)]
pub(super) struct Economy {
    pub(super) map: EnergyMap,
    pub(super) pairing: super::pairing::Pairing,
    pub(super) fast_denials: u64,
    pub(super) dark: u64,
    pub(super) early: u64,
    pub(super) exits: u64,
    pub(super) key_edges: u64,
    pub(super) retried: u64,
    pub(super) protected_until: i64,
    rebounds: u8,
    shape: u16,
    worthwhile: u16,
    effective: u16,
    checked: u64,
    wide: u64,
    held: u16,
    last: i64,
    streak: [u8; 16],
    pressure: [u8; 16],
    previous: [i64; 16],
    previous_max: [i64; 16],
    projected: u64,
    touched: u64,
    starved: u64,
    no_work: u64,
    // Confirm each suggestion only after multiple non-duplicate observations.
    next_observation: i64,
}
impl Economy {
    pub(super) fn boundary(&mut self) {
        self.streak.fill(0);
        self.pressure.fill(0);
        self.previous.fill(0);
        self.previous_max.fill(0);
        self.last = 0;
        self.next_observation = 0;
        self.effective = 0;
        self.held = 0;
        self.shape = 0;
        self.worthwhile = 0;
        self.protected_until = 0;
        self.pairing.boundary();
        self.rebounds = 0;
    }
    pub(super) fn guard(&mut self, now: i64) {
        self.protected_until = now.saturating_add(1200);
        self.streak.fill(0);
        self.touched = self.touched.saturating_add(1);
    }
    pub(super) fn report(
        &mut self,
        x: &Input,
        policies: &[Policy],
        rows: &[Cpu],
        settled: u32,
        gate: Option<&str>,
    ) {
        let now = x.now;
        let timed = self.last > 0 && (1..=1500).contains(&now.saturating_sub(self.last));
        if !timed || gate.is_some() {
            self.streak.fill(0);
            self.pressure.fill(0);
            self.effective = 0;
        }
        self.last = now;
        self.held = settled as u16;
        self.shape = 0;
        self.worthwhile = 0;
        if x.screen != Some(true)
            || !x.confirmed
            || x.sample.charging
            || x.sample.stat_power != "on"
            || x.camera
            || x.frame.camera
            || policies.len() != rows.len()
            || now <= 0
        {
            self.effective = 0;
            self.previous.fill(0);
            self.streak.fill(0);
            return;
        }
        let sample = now >= self.next_observation || !timed;
        if sample {
            self.next_observation = now.saturating_add(500);
        }
        let mut seen = 0u16;
        for (p, row) in policies.iter().zip(rows) {
            let i = p.id as usize;
            if i >= 16 || p.id != row.state.id || row.goal <= 0 {
                continue;
            }
            let bit = 1u16 << i;
            seen |= bit;
            let base = row.goal;
            let max = row.state.max_khz.unwrap_or(0);
            if self.previous[i] != base || self.previous_max[i] != max {
                self.streak[i] = 0;
                self.pressure[i] = 0;
            }
            self.previous[i] = base;
            self.previous_max[i] = max;
            let at_top = row.state.cur_khz == Some(max) && max > 0;
            if sample {
                // A saturated, capped CPU is *not* spare capacity. For fixed mode
                // peak is usually unavailable, so use queue pressure as a veto.
                let busy = x.sample.peak >= 80 || x.sample.avg10x100 >= 500 || x.sample.stall >= 50;
                if at_top && max < p.hw_max && busy {
                    self.pressure[i] = self.pressure[i].saturating_add(1);
                    if self.pressure[i] == 3 {
                        self.starved += 1;
                    }
                } else {
                    self.pressure[i] = self.pressure[i].saturating_sub(1);
                }
            }
            let low = row.state.min_khz.unwrap_or(0);
            let step = crate::limiter::step(p, base, low, base)
                .ok()
                .filter(|n| !p.boost.contains(n) && !p.boost.contains(&base));
            let Some(next) = step else {
                self.streak[i] = 0;
                continue;
            };
            self.shape |= bit;
            if self.map.assess(p.id, base, next) != Some(true) {
                self.streak[i] = 0;
                continue;
            }
            self.worthwhile |= bit;
            if sample {
                self.projected += 1;
            }
            if gate.is_some()
                || !timed
                || now < self.protected_until
                || self.held & bit == 0
                || row.result != "matched"
                || max != base
                || self.pressure[i] > 0
                || !at_top
            {
                self.streak[i] = 0;
            } else if sample {
                self.streak[i] = self.streak[i].saturating_add(1);
            }
        }
        self.effective = 0;
        for i in 0..16 {
            let b = 1u16 << i;
            if seen & b == 0 {
                self.streak[i] = 0;
                self.pressure[i] = 0;
                self.previous[i] = 0;
            }
            if self.streak[i] >= 3 {
                self.effective |= b;
            }
        }
        if sample && seen != 0 {
            self.checked += 1;
            if self.shape == 0 {
                self.wide += 1;
            }
            if self.worthwhile == 0 || self.worthwhile & self.held == 0 {
                self.no_work += 1;
            }
        }
    }
    pub(super) fn render(&self, s: &mut String) {
        let _ = writeln!(
            s,
            "eff_eco={},{},{},{},{},{},{},{},{},{},{},{},{},{},{},{}",
            self.map.ready_mask(),
            self.shape,
            self.worthwhile,
            self.effective,
            self.checked,
            self.wide,
            self.projected,
            self.no_work,
            self.starved,
            self.fast_denials,
            self.dark,
            self.early,
            self.exits,
            self.touched,
            self.key_edges,
            self.retried
        );
        let a = &self.pairing;
        let _ = writeln!(s, "eff_pair={},{},{}", a.windows, a.pairs, a.vetoes);
    }
}

impl Economy {
    pub(super) fn can_try(&self, id: u32, now: i64) -> bool {
        id < 16
            && self.rebounds < 3
            && self.pairing.allows(id as usize, now)
            && now >= self.protected_until
            && self.pressure[id as usize] == 0
    }
}
impl super::Daemon {
    pub(crate) fn active_trial(&self) -> bool {
        self.temporary.iter().flatten().any(|v| !v.park)
    }

    // The physical input descriptor is used only on the previously opted-in
    // limiter path. Poll readiness is negative evidence, not permission.
    pub(super) fn check_interaction(&mut self, p: &crate::Paths, x: &Input) -> bool {
        if p.root != std::path::Path::new("/") {
            return true;
        }
        if self.eff.eco.map.ready_mask() == 0
            || !self
                .topology
                .iter()
                .any(|pol| self.e.owns_cpu_request(pol.id))
        {
            self.contact.reset();
            return false;
        }
        let ok = self.contact.check(p,x.now);
        if self.contact.recent_touch(x.now){self.limiter.touch_edge();}
        if !ok
            || x.sample.psi_steps != 0
            || x.sample.thermal_steps != 0
            || x.sample.relief_mask != 0
            || !x.sample.measured_ms.is_some_and(|t| {
                t > 0 && (0..=6000).contains(&crate::service::elapsed_ms().saturating_sub(t))
            })
            || x.frame.camera
            || x.camera
            || x.boot
            || !x.confirmed
            || x.screen != Some(true)
            || !x.overlay_valid
            || !matches!(x.source.as_str(), "window" | "top")
            || !matches!(x.frame.mode, super::Mode::Global)
            || matches!(x.frame.category, Some(0 | 5))
            || x.sample.avg10x100 < 0 || x.sample.avg10x100 >= 500
            || x.sample.power_mw<=0 || x.sample.adpf>0 || x.sample.skin_c>=40 || x.frame.ai!=[0;3]
            || x.sample.stall >= 50
            || x.sample.temperature_milli <= 0
            || x.sample.temperature_milli >= 75_000
            || x.sample.battery_cut != 0
            || x.sample.charging
            || x.sample.stat_power != "on"
            || self.cfg.cpumax_half_step
            || self.cfg.cpumax_random_drop_pct > 0
            || self.cfg.enabled("BIG_MIN")
            || self.cfg.enabled("BIG_OFFLINE")
            || x.package.as_ref().is_none_or(|name| self.cfg.is_game(name))
        {
            self.eff.eco.guard(x.now);
            return false;
        }
        x.now >= self.eff.eco.protected_until
    }
    /// Short trials have a separate, non-renewable deadline. An ordinary
    /// observation always begins with no extra step, including on errors.
    pub(super) fn arm_fence(&mut self,p:&crate::Paths,x:&Input)->bool{
        let Some(name)=x.package.as_deref() else{return false;};
        let keep=||self.contact.quiet() && (0..=180).contains(&crate::mono_ms().saturating_sub(x.now));
        self.fence=sf_foreground::FocusFence::acquire(&p.root,name,|n|self.cfg.is_game(n)||self.cfg.has_app_mode(n),keep);
        self.fence.is_some()
    }
    pub(crate) fn dynamic_wait(&self)->i32{
        let left=self.limiter.remaining(crate::mono_ms()).min(crate::limiter::PROBE_MS.saturating_sub(crate::service::elapsed_ms().saturating_sub(self.trial_boot)));
        // Leave space for the 70 ms cancellable focus check. Never extend an
        // expired trial simply because a normal sampling deadline is later.
        left.clamp(0,i64::from(crate::limiter::GUARD_POLL_MS)) as i32
    }
    pub(super) fn end_dynamic(&mut self,p:&crate::Paths,why:&'static str,ceiling:i64)->std::io::Result<()>{
        let Some((i,old))=self.temporary.iter().enumerate().find_map(|(i,o)|o.filter(|v|!v.park).map(|v|(i,v)))else{return Ok(());};
        let now=crate::mono_ms();self.fence=None;
        self.limiter.lost(now,why);self.eff.eco.guard(now);
        if why=="touch" {self.limiter.touch_edge();self.eff.eco.key_edges=self.eff.eco.key_edges.saturating_add(1);}
        if matches!(why,"pressure"|"busy"){self.eff.eco.rebounds=self.eff.eco.rebounds.saturating_add(1);}
        if !self.owner.alive(){return Err(std::io::ErrorKind::AlreadyExists.into());}
        let same=self.e.topology()?.iter().any(|q|q.id==i as u32 && q.members==old.members && q.frequencies.contains(&old.baseline)
            && q.snap(old.baseline-1)==Some(old.applied) && !q.boost.contains(&old.baseline) && !q.boost.contains(&old.applied));
        // On a changed generation don't invent a restorative goal. The next
        // prepare() can bind the withdrawal to the tighter of both policies.
        if !self.permitted(p) && !self.owner.should_stop(){return Ok(());}
        let back=old.baseline.min(ceiling);
        if same && !self.owner.should_stop() && !self.retry_handoff && back>0
            && self.e.withdraw_cpu(i as u32,old.applied,back)? {
            self.temporary[i]=None;self.plans[i]=Default::default();self.eff.eco.exits+=1;
            return Ok(());
        }
        self.eff.eco.retried+=1;
        // Escalate a blocked rollback to the original writer's normal
        // recovery path. Never erase its intent, restore by value or re-arm.
        self.release_all(p)?;Ok(())
    }
    pub(crate) fn retire_short_trial(&mut self,p:&crate::Paths)->std::io::Result<()>{
        self.end_dynamic(p,"guard",i64::MAX)
    }
    pub(crate) fn continue_dynamic(&mut self,p:&crate::Paths,observer:&sf_foreground::Observer,sensors:&mut sf_sensors::Monitor,edge:bool)->std::io::Result<bool>{
        let Some((i,old))=self.temporary.iter().enumerate().find_map(|(i,o)|o.filter(|v|!v.park).map(|v|(i,v)))else{return Ok(false);};
        let now=crate::mono_ms();let boot=crate::service::elapsed_ms();
        let due=|| self.limiter.remaining(crate::mono_ms())>0 && (0..crate::limiter::PROBE_MS).contains(&crate::service::elapsed_ms().saturating_sub(self.trial_boot));
        let veto=if !self.contact.quiet() {Some("touch")}
            else if edge || self.scene!=super::Scene::Normal || self.retry_handoff || self.sleeping() || !self.permitted(p) || !self.cfg.enabled("LIMITER") {Some("guard")}
            else if !due(){Some("trial_expired")}
            else if sf_sensors::charging_now(&p.root)!=Some(false) {Some("charging")}
            else if self.limiter.stale(i as u32,old.baseline) || !self.e.holding_cpu(i as u32,old.applied) || !self.limiter.unchanged(&self.e.topology()?,self.e.cpu_min(i as u32).unwrap_or(0)) {Some("external")}
            else if !sensors.ceiling_safe(&p.root,boot) {Some("guard")}
            else if observer.changed(&p.root) || !self.fence.as_ref().zip(self.session.as_deref()).is_some_and(|(f,app)|{
                f.stable(&p.root) && f.same_window(&p.root,app,|| self.contact.quiet() && due())
            }) {Some(if self.contact.quiet(){"focus"}else{"touch"})}
            else if !due(){Some("trial_expired")}
            else if !self.permitted(p) || !self.e.holding_cpu(i as u32,old.applied){Some("external")}
            else if self.limiter.active_pressure(p,now){Some("pressure")}
            else if !self.contact.quiet(){Some("touch")}
            else {None};
        if let Some(reason)=veto {self.end_dynamic(p,reason,i64::MAX)?;return Ok(false);}
        Ok(true)
    }
}
