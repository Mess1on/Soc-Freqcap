// SPDX-License-Identifier: PolyForm-Noncommercial-1.0.0
//! The C adapters still own Android I/O and globals. The Rust owner of the
//! cycle never re-enters an adapter or holds a borrow into its globals.
use std::ffi::{c_char, CStr};
use std::io::{Read, Write};

#[repr(C)]
struct Cycle {
    missing_since: i64,
    last_sample: i64,
    stamp: u64,
    refresh: i32,
    changed: i32,
    adapted: i32,
    fast_wake: i32,
    old_policy: i32,
    old_strategy: i32,
    fg_rc: i32,
    game: i32,
    held: i32,
    previous: [u8; 3],
    foreground: [u8; 256],
}

#[derive(Default)]
struct Retry(u32);
#[derive(Debug, PartialEq)]
enum RetryStep { Wait, Release, Recover }
impl Retry {
    fn failure(&mut self)->RetryStep {
        self.0=self.0.saturating_add(1);
        match self.0 {1|2=>RetryStep::Wait,3=>RetryStep::Release,_=>RetryStep::Recover}
    }
    fn reset(&mut self)->bool {std::mem::take(&mut self.0)>=3}
}

extern "C" {
    fn sf_load_overrides();
    fn sf_version_text()->*const c_char;
    fn sf_status_path()->*const c_char;
    fn sf_cli(argc:i32,argv:*mut *mut c_char)->i32;
    fn sf_boot()->i32;
    fn sf_stamp()->u64;
    fn sf_stopping()->i32;
    fn sf_begin(c:*mut Cycle)->i32;
    fn sf_failed(c:*mut Cycle,phase:i32);
    fn sf_reloaded(c:*mut Cycle,recovering:i32);
    fn sf_screen(c:*mut Cycle)->i32;
    fn sf_sample(c:*mut Cycle);
    fn sf_grace(c:*mut Cycle)->i32;
    fn sf_game(c:*mut Cycle);
    fn sf_daily(c:*mut Cycle);
    fn sf_finish();
}

fn run() -> i32 {
    // SAFETY: single-threaded daemon. The pinned build copy defines the adapters,
    // checks sizeof/offsets, and never retains a pointer to this stack frame.
    unsafe {
        let init=sf_boot();
        if init!=2 {return init;}
        let mut c=Cycle{missing_since:0,last_sample:0,stamp:sf_stamp(),refresh:1,
            changed:0,adapted:0,fast_wake:0,old_policy:0,old_strategy:0,fg_rc:0,
            game:0,held:0,previous:[0;3],foreground:[0;256]};
        let mut retry=Retry::default();
        while sf_stopping()==0 {
            c.adapted=0;
            if sf_begin(&mut c)!=0 {break;}
            if c.changed<0 {
                let phase=match retry.failure(){RetryStep::Wait=>0,RetryStep::Release=>1,RetryStep::Recover=>2};
                sf_failed(&mut c,phase);
                continue;
            }
            sf_reloaded(&mut c,i32::from(retry.reset()));
            if sf_screen(&mut c)!=0 {continue;}
            c.foreground.fill(0);
            sf_sample(&mut c);
            if c.held!=0 && c.game==0 && sf_grace(&mut c)!=0 {continue;}
            if c.game!=0 {sf_game(&mut c);} else {sf_daily(&mut c);}
        }
        sf_finish();
    }
    0
}

fn status_bytes(b:&[u8])->&[u8]{
    let mut end=b.len();
    while end>0 && matches!(b[end-1],0|b' '|b'\t'|b'\r'|b'\n'){end-=1;}
    let text=b[..end].split(|&ch|ch==0).next().unwrap_or(&[]);
    if text.is_empty(){b"state=unknown\n"}else{text}
}

/// Single-process daemon entry.
///
/// # Safety
/// Call once from the C runtime with the process argc and its valid, NUL-terminated argv.
// SAFETY: only linked as the process entry point in the final binary; not in tests.
#[cfg_attr(all(feature="daemon",not(test)), export_name="main")]
pub unsafe extern "C" fn entry(argc:i32,argv:*mut *mut c_char)->i32 {
    use std::os::unix::ffi::OsStrExt;
    // SAFETY: argc/argv are supplied by libc, paths by the static C adapter.
    unsafe {
        sf_load_overrides();
        let cmd=if argc>1 {CStr::from_ptr(*argv.add(1)).to_bytes()}else{b"start"};
        match cmd {
            b"ai-context-version"=>{let _=std::io::stdout().write_all(b"2\n");}
            b"version"=>{
                let v=CStr::from_ptr(sf_version_text()).to_bytes();
                let _=std::io::stdout().write_all(&[b"socfreqd ".as_slice(),v,b"\n"].concat());
            }
            b"status"=>{
                let path=std::ffi::OsStr::from_bytes(CStr::from_ptr(sf_status_path()).to_bytes());
                let mut buf=[0;8191];
                let n=std::fs::File::open(path).and_then(|mut f|f.read(&mut buf)).unwrap_or(0);
                let mut sink=std::io::stdout().lock();
                let _=sink.write_all(status_bytes(&buf[..n]));
                let _=sink.flush();
            }
            b"start"=>return run(),
            _=>{
                let rc=sf_cli(argc,argv);
                // Legacy CLI also treats an unrecognized token as the start path.
                return if rc==i32::MIN {run()}else{rc};
            }
        }
    }
    0
}

#[cfg(test)]
mod tests{
    use super::*;
    #[test]
    fn retries_release_once(){
        let mut r=Retry::default();
        assert_eq!(r.failure(),RetryStep::Wait);
        assert!(!r.reset());
        for step in [RetryStep::Wait,RetryStep::Wait,RetryStep::Release,RetryStep::Recover]{assert_eq!(r.failure(),step);}
        assert!(r.reset());assert!(!r.reset());
    }
    #[test]
    fn raw_status(){
        assert_eq!(status_bytes(b"\t \r\n"),b"state=unknown\n");
        assert_eq!(status_bytes(b"x=3\ny=\xff\n"),b"x=3\ny=\xff");
        assert_eq!(status_bytes(b"ok\0tail"),b"ok");
        assert_eq!(std::mem::size_of::<Cycle>(),320);
    }
}
