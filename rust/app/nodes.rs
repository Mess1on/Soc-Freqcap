// SPDX-License-Identifier: PolyForm-Noncommercial-1.0.0
//! Android and Linux single-shot node I/O. Keep sysfs writes distinct from
//! ordinary truncated snapshots. No chmod, no retries after a short write.
use std::ffi::{c_char,c_int,c_void,CStr};
use std::os::fd::{FromRawFd,OwnedFd,AsRawFd};

extern "C" {
    fn open(path:*const c_char,flags:c_int,...)->c_int;
    fn read(fd:c_int,buf:*mut c_void,size:usize)->isize;
    fn write(fd:c_int,buf:*const c_void,size:usize)->isize;
    fn strtol(buf:*const c_char,end:*mut *mut c_char,base:c_int)->i64;
}

unsafe fn node_read(path:*const c_char,out:*mut u8,size:usize)->bool {
    if size<2 || path.is_null() || out.is_null() {return false;}
    // SAFETY: path is a C string; the only possible fd owner is created below.
    let fd=unsafe{open(path,0)};
    if fd<0 {return false;}
    // SAFETY: ownership of the descriptor from this successful open is unique.
    let fd=unsafe{OwnedFd::from_raw_fd(fd)};
    // SAFETY: caller supplies size writable bytes. Only use the initialized prefix.
    let n=unsafe{read(fd.as_raw_fd(),out.cast(),size-1)};
    drop(fd);
    if n<=0 {return false;}
    // SAFETY: the read result is positive and never larger than size-1.
    unsafe{
        let mut end=n as usize;
        *out.add(end)=0;
        while end>0 && matches!(*out.add(end-1),0|b' '|b'\t'|b'\r'|b'\n') {
            end-=1;*out.add(end)=0;
        }
    }
    true
}
#[no_mangle]
unsafe extern "C" fn rs_read_file(path:*const c_char,out:*mut c_char,size:usize)->i32 {
    // SAFETY: the old read_file contract supplies a writable, unaliased output array.
    if unsafe{node_read(path,out.cast(),size)} {0} else {-1}
}
#[no_mangle]
unsafe extern "C" fn rs_read_number(path:*const c_char,out:*mut i64)->i64 {
    let mut data=[0_u8;64];
    let signed=!out.is_null();
    // SAFETY: caller supplies a C path, data has 64 writable bytes.
    if !unsafe{node_read(path,data.as_mut_ptr(),data.len())}{return if signed{0}else{-1};}
    let start=if signed {data.iter().take_while(|&&b|b==b' '||(9..=13).contains(&b)).count()} else {0};
    if start>=data.len() || !(data[start].is_ascii_digit() || (signed && data[start]==b'-')) {return if signed{0}else{-1};}
    let ptr=data[start..].as_ptr().cast::<c_char>();
    let mut end=std::ptr::null_mut();
    // SAFETY: terminated stack buffer with the same libc prefix, overflow and errno semantics as the oracle.
    let v=unsafe{strtol(ptr,&mut end,10)};
    if !signed{return v;}
    if std::ptr::eq(end,ptr){return 0;}
    // SAFETY: a non-null second argument is the C caller's writable long.
    unsafe{out.write(v);}
    1
}

#[no_mangle]
unsafe extern "C" fn rs_write_line(path:*const c_char,text:*const c_char,flags:c_int,err:*mut i32)->i32 {
    // SAFETY: C provides valid path and text strings; only the snapshot adapter
    // passes O_CREAT and all callers use the original platform flag constants.
    let fd=unsafe{open(path,flags,0o644_u32)};
    if fd<0{return -1;}
    // SAFETY: owned fd and immutable text remain valid until the single write.
    let (fd,bytes)=unsafe{(OwnedFd::from_raw_fd(fd),CStr::from_ptr(text).to_bytes())};
    // SAFETY: node writes optionally capture errno. When supplied, err is this
    // thread's errno slot, not held as a Rust reference across the syscall.
    unsafe {
        if !err.is_null(){err.write(0);}
        let n=write(fd.as_raw_fd(),bytes.as_ptr().cast(),bytes.len());
        let e=if err.is_null() {0} else {err.read()};
        drop(fd);
        if n==bytes.len() as isize {return 0;}
        if !err.is_null(){err.write(if e==0 {5} else {e});}
    }
    -1
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::os::unix::ffi::OsStrExt;
    #[test]
    fn single_read_and_numeric_prefix() {
        let p=std::env::temp_dir().join(format!("soc-node-{}",std::process::id()));
        let name=std::ffi::CString::new(p.as_os_str().as_bytes()).expect("test path");
        std::fs::write(&p,b" -123x \r\n").expect("fixture");
        let(mut n,mut buf)=(0_i64,[0_u8;16]);
        // SAFETY: fixture name, output storage and capacities provided locally.
        unsafe {
            assert_eq!(rs_read_number(name.as_ptr(),std::ptr::null_mut()),-1);
            assert_eq!(rs_read_number(name.as_ptr(),&mut n),1);assert_eq!(n,-123);
            assert!(node_read(name.as_ptr(),buf.as_mut_ptr(),buf.len()));
            assert_eq!(&buf[..7],b" -123x\0");
            assert!(node_read(name.as_ptr(),buf.as_mut_ptr(),4));assert_eq!(&buf[..4],b" -1\0");
        }
        std::fs::remove_file(&p).expect("cleanup");
    }
}
