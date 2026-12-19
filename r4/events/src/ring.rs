// SPDX-License-Identifier: PolyForm-Noncommercial-1.0.0
//! Kernel-published snapshots only. No shared slices, no common_pid, no
//! tracing metadata in the returned mask. All cursors wrap modulo 2^64.
use crate::{schema::Layout, sys::Mapping, Result, State};
use libc::{ENOBUFS, EOVERFLOW, EPROTO};

// Fixed offsets of the perf_event_mmap_page data control block (Linux UAPI).
const HEAD: usize = 1024;
const TAIL: usize = HEAD + 8;
const DATA_OFFSET: usize = HEAD + 16;
const DATA_SIZE: usize = HEAD + 24;
const SAMPLE: u32 = 9;
const LOST: u32 = 2;
const LOST_SAMPLES: u32 = 13;
const THROTTLE: u32 = 5;

pub(crate) fn validate(map: &Mapping, page: usize) -> Result<()> {
    if map.cursor(DATA_OFFSET)? != page as u64 || map.cursor(DATA_SIZE)? != page as u64 {
        return Err(EPROTO);
    }
    Ok(())
}

pub(crate) fn bpf(
    consumer: &mut Mapping,
    producer: &Mapping,
    page: usize,
    state: &mut State,
    mask: &mut u32,
    now: u64,
) -> Result<()> {
    let mut rd = consumer.cursor(0)?;
    let wr = producer.cursor(0)?;
    if (wr | rd) & 15 != 0 || wr.wrapping_sub(rd) > page as u64 {
        return Err(EPROTO);
    }
    while rd != wr {
        let pos = page + (rd as usize & (page - 1));
        let len = producer.header(pos)?;
        if len & (1 << 31) != 0 {
            break; // busy, retry from this position on a later wake
        }
        if len != 8 {
            return Err(EPROTO);
        }
        let mut cpu = [0; 4];
        let mut maximum = [0; 4];
        producer.copy(pos + 8, &mut cpu)?;
        producer.copy(pos + 12, &mut maximum)?;
        *mask |= state.filter(u32::from_ne_bytes(cpu), u32::from_ne_bytes(maximum), now, false);
        rd = rd.wrapping_add(16);
    }
    consumer.release(0, rd)
}

struct Data<'a> {
    map: &'a Mapping,
    page: usize,
}

impl Data<'_> {
    fn word<const LEN: usize>(&self, pos: u64) -> Result<[u8; LEN]> {
        let start = pos as usize & (self.page - 1);
        let first = LEN.min(self.page - start);
        let mut out = [0; LEN];
        self.map.copy(self.page + start, &mut out[..first])?;
        if first < LEN {
            self.map.copy(self.page, &mut out[first..])?;
        }
        Ok(out)
    }

    fn u32(&self, pos: u64) -> Result<u32> {
        Ok(u32::from_ne_bytes(self.word(pos)?))
    }
}

pub(crate) fn perf(
    map: &mut Mapping,
    page: usize,
    layout: Layout,
    state: &mut State,
    mask: &mut u32,
    now: u64,
) -> Result<()> {
    let mut rd = map.cursor(TAIL)?;
    let wr = map.cursor(HEAD)?;
    if wr.wrapping_sub(rd) > page as u64 {
        return Err(EOVERFLOW);
    }
    let data = Data { map, page };
    while rd != wr {
        let remaining = wr.wrapping_sub(rd);
        if remaining < 8 {
            return Err(EPROTO);
        }
        let kind = data.u32(rd)?;
        let size = u64::from(u16::from_ne_bytes(data.word(rd.wrapping_add(6))?));
        if size < 8 || size > remaining || size & 7 != 0 {
            return Err(EPROTO);
        }
        match kind {
            SAMPLE => {
                if size < 32 {
                    return Err(EPROTO);
                }
                let n = u64::from(data.u32(rd.wrapping_add(8))?);
                if n < 20 || n + 12 > size {
                    return Err(EPROTO);
                }
                let start = rd.wrapping_add(12);
                let cpu = data.u32(start.wrapping_add(u64::from(layout.cpu)))?;
                let maximum = data.u32(start.wrapping_add(u64::from(layout.maximum)))?;
                *mask |= state.filter(cpu, maximum, now, true);
            }
            LOST | LOST_SAMPLES => {
                let offset = if kind == LOST { 16 } else { 8 };
                if size < offset + 8 {
                    return Err(EPROTO);
                }
                let count = u64::from_ne_bytes(data.word(rd.wrapping_add(offset))?);
                if count == 0 {
                    return Err(EOVERFLOW);
                }
                state.lost = state.lost.checked_add(count).ok_or(EOVERFLOW)?;
                state.error = ENOBUFS;
            }
            THROTTLE => return Err(EOVERFLOW),
            _ => return Err(EPROTO),
        }
        rd = rd.wrapping_add(size);
    }
    map.release(TAIL, rd)
}

#[cfg(test)]
mod tests {
    use super::*;

    const PAGE: usize = 4096;
    const LAYOUT: Layout = Layout { id: 246, maximum: 12, cpu: 16 };

    fn record(kind: u32, len: u16) -> Vec<u8> {
        let mut data = vec![0; len as usize];
        data[..4].copy_from_slice(&kind.to_ne_bytes());
        data[6..8].copy_from_slice(&len.to_ne_bytes());
        data
    }

    fn sample(cpu: u32, max: u32) -> Vec<u8> {
        let mut data = record(SAMPLE, 32);
        data[8..12].copy_from_slice(&20u32.to_ne_bytes());
        data[24..28].copy_from_slice(&max.to_ne_bytes());
        data[28..32].copy_from_slice(&cpu.to_ne_bytes());
        data
    }

    fn mapped(pos: u64, data: &[u8]) -> Mapping {
        let mut map = Mapping::fixture(2 * PAGE);
        map.release(DATA_OFFSET, PAGE as u64).unwrap();
        map.release(DATA_SIZE, PAGE as u64).unwrap();
        let index = pos as usize & (PAGE - 1);
        let split = data.len().min(PAGE - index);
        map.fill(PAGE + index, &data[..split]);
        map.fill(PAGE, &data[split..]);
        map.release(TAIL, pos).unwrap();
        map.release(HEAD, pos.wrapping_add(data.len() as u64)).unwrap();
        map
    }

    #[test]
    fn perf_offset_size_and_wrapping_counters() {
        let mut state = State::default();
        state.slots[15].goal = 25;
        let data = [sample(15, 40), sample(15, 100), sample(16, 40), sample(15, 25)].concat();
        let mut m = mapped(u64::MAX - 2, &data);
        assert_eq!(validate(&m, PAGE), Ok(()));
        assert_eq!(validate(&m, 2 * PAGE), Err(EPROTO));
        let mut mask = 0;
        assert_eq!(perf(&mut m, PAGE, LAYOUT, &mut state, &mut mask, 1), Ok(()));
        assert_eq!((mask, state.seen), (0x8000, 2));
        assert_eq!(m.cursor(TAIL), Ok(125));
        m.release(DATA_SIZE, 128).unwrap();
        assert_eq!(validate(&m, PAGE), Err(EPROTO));
    }

    #[test]
    fn perf_rejects_bad_header_payload_and_unexpected_records() {
        let mut bad_size = sample(1, 2);
        bad_size[6] = 40;
        let mut bad_raw = sample(1, 2);
        bad_raw[8] = 19;
        let mut huge = sample(1, 2);
        huge[8..12].copy_from_slice(&u32::MAX.to_ne_bytes());
        for data in [
            vec![0; 7], vec![0; 8], bad_size, bad_raw, huge,
            record(SAMPLE, 24), record(SAMPLE, 33), record(LOST, 16),
            record(LOST_SAMPLES, 8), record(99, 8),
        ] {
            let mut m = mapped(0, &data);
            assert_eq!(perf(&mut m, PAGE, LAYOUT, &mut State::default(), &mut 0, 1), Err(EPROTO));
            assert_eq!(m.cursor(TAIL), Ok(0));
        }
        let mut m = mapped(0, &[]);
        m.release(HEAD, PAGE as u64 + 1).unwrap();
        assert_eq!(perf(&mut m, PAGE, LAYOUT, &mut State::default(), &mut 0, 1), Err(EOVERFLOW));
    }

    #[test]
    fn perf_lost_variants_saturation_and_throttle() {
        let mut one = record(LOST, 24);
        one[16..].copy_from_slice(&7u64.to_ne_bytes());
        let mut two = record(LOST_SAMPLES, 16);
        two[8..].copy_from_slice(&5u64.to_ne_bytes());
        let mut m = mapped(4076, &[one, two].concat());
        let mut state = State::default();
        assert_eq!(perf(&mut m, PAGE, LAYOUT, &mut state, &mut 0, 1), Ok(()));
        assert_eq!((state.lost, state.error), (12, ENOBUFS));
        let mut overflow = record(LOST, 24);
        overflow[16..].copy_from_slice(&u64::MAX.to_ne_bytes());
        for data in [overflow, record(LOST_SAMPLES, 16), record(THROTTLE, 8)] {
            let mut m = mapped(0, &data);
            assert_eq!(perf(&mut m, PAGE, LAYOUT, &mut state, &mut 0, 1), Err(EOVERFLOW));
            assert_eq!(state.lost, 12);
        }
    }

    #[test]
    fn bpf_busy_record_is_retried_and_never_double_counted() {
        let mut rd = Mapping::fixture(PAGE);
        let mut wr = Mapping::fixture(3 * PAGE);
        rd.release(0, u64::MAX - 15).unwrap();
        wr.release(0, 16).unwrap();
        let pos = 2 * PAGE - 16;
        wr.fill(pos, &8u32.to_ne_bytes());
        wr.fill(pos + 8, &5u32.to_ne_bytes());
        wr.fill(pos + 12, &11u32.to_ne_bytes());
        wr.fill(PAGE, &0x8000_0008u32.to_ne_bytes());
        let mut state = State::default();
        state.slots[5].goal = 10;
        let mut mask = 0;
        assert_eq!(bpf(&mut rd, &wr, PAGE, &mut state, &mut mask, 1), Ok(()));
        assert_eq!((mask, state.seen, rd.cursor(0)), (32, 0, Ok(0)));
        wr.fill(PAGE, &8u32.to_ne_bytes());
        wr.fill(PAGE + 8, &5u32.to_ne_bytes());
        wr.fill(PAGE + 12, &11u32.to_ne_bytes());
        mask = 0;
        assert_eq!(bpf(&mut rd, &wr, PAGE, &mut state, &mut mask, 2), Ok(()));
        assert_eq!((mask, state.seen, rd.cursor(0)), (0, 0, Ok(16)));
    }

    #[test]
    fn bpf_corrupt_head_and_data_fail_closed() {
        let mut rd = Mapping::fixture(PAGE);
        let mut wr = Mapping::fixture(3 * PAGE);
        for (head, len) in [(1, 8u32), (4112, 8), (16, 7), (16, 0x4000_0008)] {
            wr.release(0, head).unwrap();
            wr.fill(PAGE, &len.to_ne_bytes());
            assert_eq!(bpf(&mut rd, &wr, PAGE, &mut State::default(), &mut 0, 1), Err(EPROTO));
            assert_eq!(rd.cursor(0), Ok(0));
        }
    }
}
