// SPDX-License-Identifier: PolyForm-Noncommercial-1.0.0
//! 非 Android 主机的 getprop 兼容层。Android 仍直接使用 bionic。
#![forbid(unsafe_code)]

use std::collections::VecDeque;
use std::io::Read;
use std::process::{Command, Stdio};
use std::sync::{Mutex, OnceLock};
use std::time::Instant;

const CACHE_N: usize = 8;
const PROP_VALUE_MAX: usize = 92;

#[derive(Default)]
struct Cache(VecDeque<(String, String, u64)>);

impl Cache {
    fn get(&mut self, name: &str, now: u64, read: impl FnOnce(&str) -> Option<Vec<u8>>) -> String {
        if name.is_empty() || name.len() >= 64 || name.as_bytes().contains(&0) {
            return String::new();
        }
        let ttl = if name.starts_with("ro.") { 3600 } else { 3 };
        for (key, value, at) in &self.0 {
            if key == name && now.checked_sub(*at).is_some_and(|age| age < ttl) {
                return value.clone();
            }
        }
        let Some(raw) = read(name).filter(|s| !s.is_empty()) else {
            return String::new();
        };
        let line = raw.split(|b| matches!(*b, 0 | b'\n')).next().unwrap_or_default();
        let value = String::from_utf8_lossy(&line[..line.len().min(PROP_VALUE_MAX - 1)]).into_owned();
        // 只缓存成功读取的首行；过期后按原来的环形顺序淘汰。
        if self.0.len() == CACHE_N {
            self.0.pop_front();
        }
        self.0.push_back((name.to_owned(), value.clone(), now));
        value
    }
}

fn command_getprop(name: &str) -> Option<Vec<u8>> {
    for path in ["/system/bin/getprop", "/system/xbin/getprop"] {
        // Avoid a fork for missing host tools. Before exec, even CLOEXEC
        // descriptors can transiently pin unrelated fixture flock leases.
        if !std::path::Path::new(path).is_file(){continue;}
        let Ok(mut child) = Command::new(path)
            .arg(name)
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .spawn()
        else {
            continue;
        };
        let mut buf = [0; PROP_VALUE_MAX * 2 - 1];
        let n = child.stdout.take().and_then(|mut out| out.read(&mut buf).ok());
        let _ = child.wait();
        return n.map(|end| buf[..end].to_vec());
    }
    None
}

pub(super) fn getprop_fallback(name: &str) -> String {
    static CACHE: OnceLock<Mutex<Cache>> = OnceLock::new();
    static START: OnceLock<Instant> = OnceLock::new();
    let Ok(mut cache) = CACHE.get_or_init(Mutex::default).lock() else {
        return String::new();
    };
    cache.get(name, START.get_or_init(Instant::now).elapsed().as_secs(), command_getprop)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn key_and_output_limits() {
        let mut c = Cache::default();
        for key in ["", "x\0y", &"x".repeat(64)] {
            assert!(c.get(key, 0, |_| unreachable!()).is_empty());
        }
        assert_eq!(c.get("ro.long", 0, |_| Some(vec![b'x'; 128])).len(), 91);
        assert_eq!(c.get("ro.a", 0, |_| Some(b"abc\ndef".to_vec())), "abc");
        assert_eq!(c.get("ro.b", 0, |_| Some(b"abc\0def".to_vec())), "abc");
    }

    #[test]
    fn ttl_and_read_failure() {
        for (name, ttl) in [("ro.test", 3600), ("sys.test", 3)] {
            let mut c = Cache::default();
            assert!(c.get(name, 0, |_| None).is_empty());
            assert_eq!(c.get(name, 0, |_| Some(vec![b'1'])), "1");
            assert_eq!(c.get(name, ttl - 1, |_| unreachable!()), "1");
            assert_eq!(c.get(name, ttl, |_| Some(vec![b'2'])), "2");
        }
    }

    #[test]
    fn bounded_rotation() {
        let mut c = Cache::default();
        for i in 0..=CACHE_N {
            c.get(&format!("ro.{i}"), 0, |_| Some(vec![b'x']));
        }
        assert_eq!(c.0.len(), CACHE_N);
        assert_eq!(c.get("ro.0", 1, |_| Some(vec![b'y'])), "y");
    }
}
