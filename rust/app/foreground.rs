// SPDX-License-Identifier: PolyForm-Noncommercial-1.0.0
//! Preserve the byte-oriented dumpsys grammar, including u0aNNN and :process.
use std::ffi::{c_char,CStr};

fn pkg_byte(c:u8)->bool { c.is_ascii_alphanumeric() || matches!(c,b'.'|b'_') }
fn base(pkg:&[u8])->&[u8] {pkg.split(|&c|c==b':').next().unwrap_or(&[])}
fn relaxed(line:&[u8])->Option<&[u8]> {
    for (i,&c) in line.iter().enumerate() {
        if c!=b'/' {continue;}
        let mut start=i;
        while start>0 && (line[start-1]==b':' || pkg_byte(line[start-1])) {start-=1;}
        let name=base(&line[start..i]);
        if (4..256).contains(&name.len()) && name.contains(&b'.') {return Some(name);}
    }
    None
}
fn after_id(s:&[u8])->Option<&[u8]>{
    let n=s.iter().take_while(|b|b.is_ascii_digit()).count();
    (n!=0).then_some(&s[n..])
}
fn strict(line:&[u8])->Option<&[u8]> {
    let pos=line.windows(2).position(|s|s==b" u")?;
    let mut rest=after_id(&line[pos+2..])?;
    if let Some(app)=rest.strip_prefix(b"a") {rest=after_id(app)?;}
    rest=rest.strip_prefix(b" ")?;
    let n=rest.iter().position(|&c|c==b'/' || c==b':')?;
    (n<256 && rest[..n].iter().copied().all(pkg_byte)).then_some(&rest[..n])
}
#[no_mangle]
unsafe extern "C" fn rs_grab_pkg(line:*const c_char,out:*mut c_char,exact:i32)->i32 {
    // SAFETY: caller passes a NUL-terminated dumpsys line and a separate PKG_LEN output.
    let line=unsafe{CStr::from_ptr(line)}.to_bytes();
    let name=if exact==0 {relaxed(line)} else {strict(line).or_else(||relaxed(line))};
    let Some(bytes)=name else {return -1};
    // SAFETY: both parsers bound the result below 256 and never borrow the output.
    unsafe {std::ptr::copy_nonoverlapping(bytes.as_ptr(),out.cast(),bytes.len());*out.add(bytes.len())=0;}
    0
}
fn contains(s:&[u8],needle:&[u8])->bool {s.windows(needle.len()).any(|w|w==needle)}
fn launcher(s:&[u8])->bool {s==b"com.miui.home" || contains(s,b"launcher")}
fn overlay(s:&[u8])->bool {
    [b"gamespace".as_slice(),b"gameassist",b"gameopt",b"gamecenter",b"oplus.games",b"coloros.games"].iter().any(|key|contains(s,key))
}
fn aux(s:&[u8])->bool {
    matches!(s,b""|b"com.android.systemui"|b"com.oplus.systemui"|b"com.coloros.systemui"|b"com.android.incallui"|b"com.tencent.wetype"|b"com.tencent.qqpinyin"|b"com.oplus.keyboard"|b"com.android.phone"|b"com.android.intentresolver"|b"com.omarea.vtools"|b"bin.mt.plus"|b"bin.mt.plus.canary") || [b"launcher".as_slice(),b"inputmethod",b".ime",b"sogou",b"baidu.input",b"iflytek"].iter().any(|key|contains(s,key))
}
#[no_mangle]
unsafe extern "C" fn rs_pkg_check(ptr:*const c_char,kind:i32)->i32 {
    if ptr.is_null(){return i32::from(kind==1);}
    // SAFETY: non-null strings come from bounded C package arrays or literals.
    let p=unsafe {CStr::from_ptr(ptr)}.to_bytes();
    i32::from(match kind {
        1=>aux(p), 2=>launcher(p), 3=>overlay(p),
        _=>p.len()<256 && p.contains(&b'.') && p.iter().copied().all(pkg_byte),
    })
}
#[no_mangle]
unsafe extern "C" fn rs_pkg_equal(a:*const c_char,b:*const c_char)->i32 {
    // SAFETY: the same two valid C strings required by strcspn in the original.
    unsafe {i32::from(base(CStr::from_ptr(a).to_bytes())==base(CStr::from_ptr(b).to_bytes()))}
}
#[no_mangle]
extern "C" fn rs_grace(since:&mut i64,now:i64,seconds:i32,confirmed:i32)->i64 {
    if confirmed==0 { *since=0;return -1; }
    if *since==0 {*since=now;}
    i64::from(seconds).wrapping_sub(now.wrapping_sub(*since)).max(0)
}

#[repr(C)]
#[derive(Default)]
struct Scan { app:i32, hint:i64, until:i64, due:i64, denied:i64 }
#[no_mangle]
extern "C" fn rs_scan(s:&mut Scan,app:i32,now:i64,event:i32,at:i64,active:i32,assisted:i32)->i32 {
    if s.app!=app || app==0 || now<=0 {
        *s=Scan{hint:s.hint,..Scan::default()};
        if app==0 || now<=0 {return 0;}
    }
    s.app=app;
    if event!=0 {s.hint=at;}
    if event==2 || active==1 {
        s.until=now.wrapping_add(3000);
        s.due=now.wrapping_add(if event==2 {1100} else {1500});
        s.denied=0;
    } else if active != -2 {
        s.denied=if active<0 {now.wrapping_add(15000)} else {0};
        s.due=now.wrapping_add(if event==1 {350} else if now<s.until {900} else if assisted!=0 {8000} else {1500});
    }
    i32::from(now<s.until)
}

#[no_mangle]
extern "C" fn rs_idle(ema:&mut i64,hold:&mut i32,ma:i64,valid:i32,limit:i32,cycles:i32,delta:i32)->i32 {
    if valid==0 {*hold=0;return 0;}
    if *ema<=0 {*ema=ma;*hold=0;return 0;}
    let wake=ma>ema.wrapping_add(i64::from(delta));
    *ema=ema.wrapping_mul(7).wrapping_add(ma)/8;
    if wake || ma>=i64::from(limit) {*hold=0;return if wake {2} else {0};}
    *hold=hold.wrapping_add(1);
    i32::from(*hold>=cycles)
}
#[no_mangle]
extern "C" fn rs_current(raw:i64,ma:i32,auto:i32,detect:i32)->i64 {
    let x=raw.wrapping_abs();
    if (detect!=0 && x>=10000) || (auto==0 && ma==0) {x/1000} else {x}
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn android_user_and_process_suffix(){
        assert_eq!(strict(b"Focus u10a21 com.demo.app:aux/.Main"),Some(b"com.demo.app".as_slice()));
        assert_eq!(relaxed(b"?/ .. /x Foo.x:abc/.Main"),Some(b"Foo.x".as_slice()));
        assert_eq!(relaxed(b"a.b/Short"),None);
        assert!(overlay(b"com.oplus.games"));assert!(!aux(b"com.miui.home"));
    }
    #[test]
    fn game_exit_needs_evidence(){
        let mut since=0;
        assert_eq!(rs_grace(&mut since,41,3,1),3);
        assert_eq!(rs_grace(&mut since,43,3,0),-1);
        assert_eq!(rs_grace(&mut since,50,3,1),3);
        assert_eq!(rs_grace(&mut since,51,0,1),0);
    }
    #[test]
    fn scanner_and_sleep(){
        let mut s=Scan::default();
        assert_eq!(rs_scan(&mut s,1,10,2,9,-2,0),1);
        assert_eq!(rs_scan(&mut s,2,11,0,0,-2,0),0);
        assert_eq!(s.hint,9);
        let(mut ema,mut hold)=(100,3);
        assert_eq!(rs_idle(&mut ema,&mut hold,400,1,130,4,200),2);
        assert_eq!((ema,hold),(137,0));
        assert_eq!(rs_current(-10200,1,1,1),10);
    }
}
