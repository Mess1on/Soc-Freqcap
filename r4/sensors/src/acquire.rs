// SPDX-License-Identifier: PolyForm-Noncommercial-1.0.0
//! Own the sampler's counter baselines and topology. The policy receives
//! borrowed data, never a filesystem, handle, writer or clock source.
use crate::{config::Config, cpu::Cpu, read::{Pressure, Root},
            smart::{Context, Demand, Smart, Topology}, Sample};

#[derive(Default)]
pub(crate) struct Sampler {
    cpu: Cpu,
}

impl Sampler {
    pub fn domains(&self) -> Option<[(u32, i64, i64); 2]> {
        let [little, big] = self.cpu.policies.as_slice() else { return None };
        if little.tier != 3 || big.tier != 0 { return None; }
        Some([little, big].map(|p| (p.id as u32, p.min, p.hw)))
    }

    fn collect(&mut self, root: &Root<'_>, c: &Config, x: Context, s: &mut Sample,
               check_half: bool) -> Demand {
        let busy = self.cpu.sample(root, x.now_ms, c.interval, c.psi_mod, s);
        s.gpu_busy = root.gpu_busy();
        // Preserve the two fallback observations used by the legacy FSM.
        Demand {
            busy, prime: self.cpu.prime, pressure: self.cpu.pressure,
            fallback: if busy < 0 { root.load() } else { -1 },
            again: if busy < 0 { root.load() } else { -1 },
            below: busy >= 0 && s.peak < 70 && check_half && self.cpu.below_half(root),
        }
    }

    pub fn step(&mut self, root: &Root<'_>, c: &Config, x: Context, s: &mut Sample,
                smart: &mut Smart) {
        if x.screen_off || !x.daily || x.waking { self.cpu = Cpu::default(); }
        smart.begin(c, x, s);
        if !x.daily { return; }
        self.cpu.discover(root);
        let demand = smart.needs_sample(x).then(|| self.collect(root, c, x, s, smart.check_half()));
        let memory = if c.bounds && c.learn && !x.screen_off {
            root.read("proc/pressure/memory", 1024).and_then(|v| Pressure::parse(&v)).map(|p| p.avg)
        } else { None };
        let topology = Topology { policies: &self.cpu.policies, clusters: self.cpu.clusters };
        smart.project(c, x, s, topology, demand, memory);
    }
}
