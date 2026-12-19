// SPDX-License-Identifier: PolyForm-Noncommercial-1.0.0
//! cap-probe runs independently of daemon locks, configuration and actuators.
use crate::{sys, Events, Result, N};
use std::ffi::CString;
use std::fs::File;
use std::io::{self, Read, Write};

fn args(argv: &[String]) -> Option<(&str, i32, u64)> {
    let [requested, text] = argv else {
        return None;
    };
    let mode = match requested.as_str() {
        "poll" => 0,
        "auto" => 1,
        "ebpf" => 2,
        "perf" => 3,
        _ => return None,
    };
    // strtol(base 10) accepts leading C whitespace and '+' but no suffix.
    let text = text.trim_start_matches([' ', '\t', '\r', '\n', '\x0b', '\x0c']);
    let seconds = text.parse::<u64>().ok()?;
    (1..=30).contains(&seconds).then_some((requested, mode, seconds))
}

fn read_num(data: &[u8]) -> i64 {
    if !data.first().is_some_and(u8::is_ascii_digit) {
        return -1;
    }
    data.iter().take_while(|c| c.is_ascii_digit()).fold(0, |n, &c| {
        n.saturating_mul(10).saturating_add(i64::from(c - b'0'))
    })
}

trait Host {
    fn ms(&self) -> Result<u64>;
    fn usage(&self) -> (i64, i64);
    fn maximum(&self, policy: usize, check_access: bool) -> Option<i64>;
    fn wait(&mut self, fd: i32, timeout: i32) -> Result<bool>;
}

struct Native;

impl Host for Native {
    fn ms(&self) -> Result<u64> {
        Ok(sys::clock()? / 1_000_000)
    }

    fn usage(&self) -> (i64, i64) {
        sys::usage()
    }

    fn maximum(&self, policy: usize, check_access: bool) -> Option<i64> {
        let path = format!("/sys/devices/system/cpu/cpufreq/policy{policy}/scaling_max_freq");
        if check_access && !sys::readable(&CString::new(path.as_bytes()).ok()?) {
            return None;
        }
        let mut buf = [0; 63];
        let n = File::open(path).and_then(|mut f| f.read(&mut buf));
        Some(n.map_or(-1, |n| read_num(&buf[..n])))
    }

    fn wait(&mut self, fd: i32, timeout: i32) -> Result<bool> {
        sys::wait(fd, timeout)
    }
}

fn run(host: &mut impl Host, events: &mut Events, requested: &str, mode: i32, secs: u64) -> String {
    let backend = events.backend();
    let mut error = events.error();
    let unavailable = |err: i32| format!("requested={requested} backend=unavailable errno={err}");
    if backend == 0 && mode >= 2 {
        return unavailable(error);
    }
    if backend != 0 {
        for cpu in 0..N {
            events.target(cpu as i32, 1);
        }
        if events.fd() < 0 {
            return unavailable(events.error());
        }
    }
    let start = match host.ms() {
        Ok(t) => t,
        Err(e) => return unavailable(e),
    };
    let stop = start.saturating_add(secs * 1000);
    let mut next = start;
    let (mut mask, mut wakes, mut checks, mut changes) = (0u32, 0u32, 0u32, 0u32);
    let mut last = [0i64; N];
    let before = host.usage();
    loop {
        let now = match host.ms() {
            Ok(t) if t >= stop => break,
            Ok(t) => t,
            Err(e) => {
                error = e;
                break;
            }
        };
        if now >= next {
            next = now.saturating_add(if backend != 0 { 1600 } else { 350 });
            for (policy, previous) in last.iter_mut().enumerate() {
                if let Some(value) = host.maximum(policy, *previous == 0) {
                    checks += 1;
                    if *previous > 0 && value > 0 && *previous != value {
                        changes += 1;
                    }
                    *previous = value;
                }
            }
        }
        match host.wait(events.fd(), (next.min(stop) - now) as i32) {
            Ok(false) | Err(libc::EINTR) => continue,
            Err(e) => {
                error = e;
                break;
            }
            Ok(true) => {
                wakes += 1;
                mask |= events.drain();
                if events.fd() < 0 {
                    error = events.error();
                    break;
                }
                if wakes > 10_000 {
                    error = libc::EOVERFLOW;
                    break;
                }
            }
        }
    }
    let after = host.usage();
    let ms = host.ms().unwrap_or(start).saturating_sub(start);
    let name = match backend {
        1 => "ebpf",
        2 => "perf",
        _ => "poll",
    };
    let (seen, lost) = (events.seen(), events.lost());
    let (task_us, vcsw) = (after.0 - before.0, after.1 - before.1);
    format!(
        "requested={requested} backend={name} errno={error} ms={ms} seen={seen} lost={lost} \
         mask={mask:x} event_wakes={wakes} checks={checks} poll_changes={changes} \
         task_us={task_us} vcsw={vcsw}"
    )
}

/// Arguments exclude the executable name and `cap-probe`. Invalid arguments
/// return 2 silently. Availability and observations are reported to stdout.
pub fn probe(argv: &[String]) -> i32 {
    let Some((requested, mode, secs)) = args(argv) else {
        return 2;
    };
    let mut events = Events::start(mode);
    let line = run(&mut Native, &mut events, requested, mode, secs);
    let _ = writeln!(io::stdout().lock(), "{line}");
    events.stop();
    0
}
