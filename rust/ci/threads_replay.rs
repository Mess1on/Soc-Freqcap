// SPDX-License-Identifier: PolyForm-Noncommercial-1.0.0
//! Test-only instrumentation. Installed by threads_replay.py in a scratch copy.
use super::*;
use std::time::Instant;

#[derive(Default)]
struct Samples {
    times: BTreeMap<&'static str, Vec<u128>>,
    counts: BTreeMap<&'static str, usize>,
}
thread_local! { static SAMPLES: RefCell<Samples> = RefCell::new(Samples::default()); }

pub(crate) struct Probe(&'static str, Instant);
impl Drop for Probe {
    fn drop(&mut self) {
        let ns = self.1.elapsed().as_nanos();
        SAMPLES.with(|m| m.borrow_mut().times.entry(self.0).or_default().push(ns));
    }
}
pub(crate) fn timer(name: &'static str) -> Probe {
    Probe(name, Instant::now())
}
pub(crate) fn count(name: &'static str) {
    SAMPLES.with(|m| *m.borrow_mut().counts.entry(name).or_default() += 1);
}
// Linux test process only, no target /proc or device task is touched. These
// are read/write calls (including the probe itself), not a total syscall count.
struct IoProbe(&'static str, i32, Option<(u64, u64)>);
impl IoProbe {
    fn counts() -> Option<(u64, u64)> {
        let text = fs::read_to_string("/proc/self/io").ok()?;
        let field = |key: &str| -> Option<u64> {
            text.lines()
                .find_map(|s| s.strip_prefix(key))?
                .trim()
                .parse()
                .ok()
        };
        Some((field("syscr:")?, field("syscw:")?))
    }
    fn begin(name: &'static str, n: i32) -> Self {
        Self(name, n, Self::counts())
    }
    fn finish(self) {
        if let (Some((r0, w0)), Some((r, w))) = (self.2, Self::counts()) {
            println!(
                "IO_CALLS {} {} syscr={} syscw={}",
                self.0,
                self.1,
                r - r0,
                w - w0
            );
        }
    }
}
fn report(scenario: &str, n: i32) {
    let Samples { times, counts } = SAMPLES.take();
    for (key, mut values) in times {
        values.sort_unstable();
        let p = |rank: usize| values[(rank * values.len()).div_ceil(100) - 1] / 1000;
        println!(
            "TIME_US {scenario} {n} {key} {} {} {} {}",
            values.len(),
            p(50),
            p(95),
            p(100)
        );
    }
    // SAFETY: zero initialization is valid for plain rusage counters; getrusage
    // only fills this object and never accesses the simulated device tree.
    let mut usage: libc::rusage = unsafe { std::mem::zeroed() };
    assert_eq!(unsafe { libc::getrusage(libc::RUSAGE_SELF, &mut usage) }, 0);
    println!(
        "COUNTS {scenario} {n} rss_peak_kib={} {counts:?}",
        usage.ru_maxrss
    );
}
fn layout(r: &Rig) -> pressure::Layout {
    let policies = [0, 6].map(|id| sf_device::Policy {
        id,
        members: 0,
        tier: 0,
        hw_min: 0,
        hw_max: 0,
        opps: String::new(),
        frequencies: vec![],
        boost: vec![],
    });
    pressure::Layout::read(&r.p, &policies).unwrap()
}
fn task(r: &Rig, tid: i32, start: u64) {
    r.task(
        tid,
        if tid == 502 { "RenderThread" } else { "worker" },
        start,
    );
    let d = format!("proc/500/task/{tid}");
    if tid == 500 {
        let st = fs::read_to_string(r.p.root.join("proc/500/stat")).unwrap();
        r.put(&format!("{d}/stat"), &st);
    }
    r.put(
        &format!("{d}/time_in_state"),
        "cpu0\n1000000 1\ncpu6\n2000000 2\n",
    );
    r.put(&format!("{d}/schedstat"), "1000000 50000 1\n");
}
fn cycle(r: &mut Rig, now: i64) {
    let _cycle = timer("cycle");
    for i in 0..4096 {
        let _tick = timer("tick");
        r.input.now = now + i;
        r.worker.refresh_rules(&r.p).unwrap();
        let _step = timer("step");
        r.worker
            .step(&r.p, &r.cfg, &r.input, r.gen, || true)
            .unwrap();
        if r.worker.pass.queue.is_empty() {
            return;
        }
    }
    panic!("unfinished sweep");
}

#[test]
#[ignore = "isolated synthetic file workload; explicit invocation only"]
fn isolated_replay() {
    let rounds: usize = std::env::var("SF_ROUNDS")
        .unwrap_or_else(|_| "3".into())
        .parse()
        .unwrap();
    assert!((1..=50).contains(&rounds));
    for n in [64, 256, 512, 1024] {
        let mut r = Rig::new();
        assert_ne!(r.p.root, Path::new("/"));
        let mut ids = String::from("dev.example 10046 0\n");
        for i in 0..2048 {
            writeln!(ids, "dev.unrelated{i} {} 0", 12000 + i).unwrap();
        }
        r.put("data/system/packages.list", &ids);
        for i in 0..128 {
            r.put(&format!("proc/{}/cmdline", 9000 + i), "dev.unrelated\0");
        }
        for i in 0..n {
            task(&r, 500 + i, 1 + i as u64);
        }
        r.rules("dev.example|all|low\n");
        let map = layout(&r);
        SAMPLES.take();
        let io = IoProbe::begin("fas", n);
        for _ in 0..rounds {
            let mut meter = pressure::Meter::default();
            let _sample = timer("sample");
            match meter.sample(&r.p, 500, 1, &map, 1000) {
                Ok(None) if n <= 512 => count("complete"),
                Err("scan_budget") => count("rejected"),
                result => panic!("unexpected sample {result:?}"),
            }
        }
        io.finish();
        report("fas", n);
        let io = IoProbe::begin("bind_release", n);
        for i in 0..rounds {
            cycle(&mut r, 10000 + 3000 * i as i64);
            assert_eq!(r.worker.owned.len(), n as usize);
            let _restore = timer("release");
            r.worker.release(&r.p).unwrap();
            assert!(r.worker.owned.is_empty());
        }
        io.finish();
        report("bind_release", n);
        cycle(&mut r, 200000);
        SAMPLES.take();
        let io = IoProbe::begin("steady", n);
        for i in 1..=rounds * 2 {
            cycle(&mut r, 200000 + 3000 * i as i64);
        }
        io.finish();
        report("steady", n);
        if n == 256 {
            let io = IoProbe::begin("churn64", n);
            let mut offset = 0;
            for i in 1..=rounds * 2 {
                for j in 0..64 {
                    let old = 503 + j + offset;
                    let d = r.p.root.join(format!("proc/500/task/{old}"));
                    assert!(d
                        .canonicalize()
                        .unwrap()
                        .starts_with(r.p.root.canonicalize().unwrap()));
                    fs::remove_dir_all(d).unwrap();
                    task(&r, 503 + j + 1000 - offset, 5000 + i as u64);
                }
                offset = 1000 - offset;
                cycle(&mut r, 600000 + 3000 * i as i64);
                assert_eq!(r.worker.owned.len(), n as usize);
            }
            io.finish();
            report("churn64", n);
        }
        r.put("dev/cpuset/top-app/effective_cpus", "unknown");
        r.worker.yield_tasks(&r.p).unwrap();
        assert!(r.worker.has_pending());
        SAMPLES.take();
        let io = IoProbe::begin("pending", n);
        for _ in 0..rounds {
            let _retry = timer("retry");
            r.worker.yield_tasks(&r.p).unwrap();
            assert!(r.worker.has_pending());
        }
        io.finish();
        report("pending", n);
        r.put("dev/cpuset/top-app/effective_cpus", "0-7");
        r.worker.release(&r.p).unwrap();
        assert!(!r.p.runtime.join("affinity.saved").exists());
    }
}
