// SPDX-License-Identifier: PolyForm-Noncommercial-1.0.0
//! Fixed storage owned by the daemon's single policy thread. The index contains
//! only 1-based row numbers, never a pointer or a second copy of the names.
use std::collections::hash_map::DefaultHasher;
use std::ffi::{c_char, CStr};
use std::hash::Hasher;

const ROWS: usize = 512;
const WIDTH: usize = 256;
const SLOTS: usize = 2048;
type Names = [[u8; WIDTH]; ROWS];
#[repr(C)]
struct Games {
    slots: [u16; SLOTS],
}

fn root(s: &[u8]) -> &[u8] {
    let n = s.iter().position(|&c| c == b':').unwrap_or(s.len());
    &s[..n]
}

fn start(name: &[u8]) -> usize {
    let mut h = DefaultHasher::new();
    h.write(name);
    h.finish() as usize & (SLOTS - 1)
}

impl Games {
    // Full names are distinct at load time, including two different process suffixes.
    // Queries compare the process-independent name. Equal hashes alone never match.
    fn search(&self, names: &Names, key: &[u8], full: Option<&[u8]>) -> Result<usize, usize> {
        let first = start(key);
        for i in 0..=ROWS {
            let index = (first + i) & (SLOTS - 1);
            let row = self.slots[index] as usize;
            if row == 0 { return Err(index); }
            let s = &names[row - 1];
            let hit = match full {
                Some(f) => s.get(f.len()) == Some(&0) && s.starts_with(f),
                None => matches!(s.get(key.len()), Some(0 | b':')) && s.starts_with(key),
            };
            if hit { return Ok(row - 1); }
        }
        // Impossible with <=512 rows and 2048 slots, even under full collision.
        Err(SLOTS)
    }

    fn add(&mut self, names: &Names, n: usize, line: &[u8]) -> i32 {
        if n >= ROWS || line.len() >= WIDTH { return -1; }
        match self.search(names, root(line), Some(line)) {
            Ok(_) => 0,
            Err(slot) if slot < SLOTS => { self.slots[slot] = (n + 1) as u16; 1 }
            Err(_) => -1,
        }
    }
}

#[no_mangle]
unsafe extern "C" fn rs_game_add(index: &mut Games, rows: &Names, n: i32, line: *const c_char) -> i32 {
    // SAFETY: the caller passes a NUL-terminated fgets buffer distinct from the static rows.
    index.add(rows, n as usize, unsafe { CStr::from_ptr(line) }.to_bytes())
}

#[no_mangle]
unsafe extern "C" fn rs_is_game(index: &Games, rows: &Names, pkg: *const c_char) -> i32 {
    if pkg.is_null() {return 0;}
    // SAFETY: pkg is a NUL-terminated package or process name, as for pkg_base_eq.
    let s = unsafe { CStr::from_ptr(pkg) }.to_bytes();
    i32::from(index.search(rows, root(s), None).is_ok())
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn real_collisions_do_not_become_game_hits() {
        let mut inputs = vec![String::new(); SLOTS];
        let mut table = Games {slots:[0; SLOTS]};
        let mut rows = [[0;WIDTH];ROWS];
        for n in 0..=SLOTS {
            let second = format!("org.demo.app{n}");
            let key = start(second.as_bytes());
            let first = &mut inputs[key];
            if first.is_empty() { *first=second; continue; }
            assert_eq!(table.add(&rows,0,first.as_bytes()),1);
            rows[0][..first.len()].copy_from_slice(first.as_bytes());
            assert!(table.search(&rows,second.as_bytes(),None).is_err());
            assert_eq!(table.add(&rows,1,second.as_bytes()),1);
            rows[1][..second.len()].copy_from_slice(second.as_bytes());
            assert_eq!(table.add(&rows,2,second.as_bytes()),0);
            assert_eq!(table.search(&rows,second.as_bytes(),None),Ok(1));
            assert_eq!(table.search(&rows,first.as_bytes(),None),Ok(0));
            return;
        }
        unreachable!("more names than buckets");
    }
}
