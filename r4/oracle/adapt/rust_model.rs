//! Independent, sensor-fixture-only Rust model of the frozen C adaptive API.
//! It deliberately does not include or bind project production code.
use std::fs;
use std::io::{self, BufRead};
use std::path::PathBuf;

const NCFG: usize = 20;
const NST: usize = 21;
const TAU: i64 = 600;

#[derive(Clone, Copy, Default)]
struct Cfg { v: [i32; NCFG] }
impl Cfg {
    fn parse(s: &str) -> Self { Self { v: parse_csv::<NCFG>(s) } }
    fn psi(&self)->i32{self.v[0]} fn gain(&self)->i32{self.v[1]} fn psi_step(&self)->i32{self.v[2]}
    fn hold(&self)->i32{self.v[3]} fn back(&self)->i32{self.v[4]}
    fn th(&self)->i32{self.v[5]} fn high(&self)->i32{self.v[6]} fn low(&self)->i32{self.v[7]}
    fn th_step(&self)->i32{self.v[8]} fn th_max(&self)->i32{self.v[9]} fn th_back(&self)->i32{self.v[10]}
    fn chg(&self)->i32{self.v[11]} fn chg_pct(&self)->i32{self.v[12]}
    fn up_max(&self)->i32{self.v[13]} fn down_max(&self)->i32{self.v[14]}
    fn batt(&self)->i32{self.v[15]} fn batt_low(&self)->i32{self.v[16]} fn low_cut(&self)->i32{self.v[17]}
    fn batt_crit(&self)->i32{self.v[18]} fn crit_cut(&self)->i32{self.v[19]}
}

#[derive(Clone, Copy, Default)]
struct St { v: [i32; NST] }
impl St {
    fn get(&self, i: usize)->i32 { self.v[i] }
    fn set(&mut self, i: usize, x: i32) { self.v[i] = x; }
    fn now(&self)->i32{self.get(0)} fn stall(&self)->i32{self.get(1)}
    fn base(&self)->i32{self.get(2)} fn warm(&self)->i32{self.get(3)} fn base_min(&self)->i32{self.get(4)}
    fn frozen(&self)->i32{self.get(5)} fn temp(&self)->i32{self.get(9)}
    fn psi_steps(&self)->i32{self.get(11)} fn th_steps(&self)->i32{self.get(12)}
    fn lend(&self)->i32{self.get(18)} fn back_until(&self)->i32{self.get(19)} fn cool_until(&self)->i32{self.get(20)}
}

fn parse_csv<const N: usize>(s: &str) -> [i32; N] {
    let mut out = [0; N];
    for (i, p) in s.split(',').enumerate().take(N) { out[i] = p.parse::<i32>().unwrap_or(0); }
    out
}
fn num(s: &str)->i32 { s.parse::<i32>().unwrap_or(0) }
fn batt_cut(cap: i32, charging: i32, c: &Cfg)->i32 {
    if c.batt()==0 || charging!=0 || cap<0 { return 0; }
    let mut cut=0;
    if cap<c.batt_low() { cut += c.low_cut(); }
    if cap<c.batt_crit() { cut += c.crit_cut(); }
    cut
}

fn thermal(a: &mut St, c: &Cfg, temp: i32) {
    if c.th()==0 || c.th_max()<=0 || c.th_step()<=0 { a.set(12,0); return; }
    let max_steps=c.th_max()/c.th_step(); if max_steps<1 { a.set(12,0); return; }
    let hi=c.high()*1000; let lo=c.low()*1000;
    if temp>0 && temp>=hi {
        if a.th_steps()<max_steps { a.set(12,a.th_steps()+1); }
        a.set(20,0); return;
    }
    if temp>0 && temp>lo { a.set(20,0); return; }
    let next=a.now()+c.th_back();
    if a.cool_until()==0 { a.set(20,next); }
    if a.now()>=a.cool_until() {
        if a.th_steps()>0 { a.set(12,a.th_steps()-1); a.set(20,next); }
        else { a.set(20,0); }
    }
}

fn psi(a: &mut St, c: &Cfg, stall: i32, dt: i32, allow: i32) {
    if c.psi()==0 || c.gain()<=0 || c.psi_step()<=0 { a.set(11,0); return; }
    if stall<0 { return; }
    if a.psi_steps()==0 {
        a.set(5,0);
        if allow!=0 {
            if a.base()<=0 {
                if stall<=0 { return; }
                if a.warm()==0 || stall<a.base_min() { a.set(4,stall); }
                a.set(3,a.warm()+1);
                if a.warm()<2 { return; }
                a.set(2,a.base_min());
            } else {
                let b=(i64::from(a.base())*(TAU-i64::from(dt))
                    +i64::from(stall)*i64::from(dt)+TAU/2)/TAU;
                a.set(2,b.max(0) as i32);
            }
        }
    } else if allow!=0 { a.set(5,a.frozen()+dt); }
    if a.base()<=0 { return; }
    if a.th_steps()>0 && a.temp()>0 { a.set(11,0); a.set(18,a.now()+c.hold()); return; }
    let mut budget=c.gain();
    if c.down_max()>0 { budget=budget.min((c.down_max()-a.th_steps()*c.th_step()-a.get(17)).max(0)); }
    let max_steps=budget/c.psi_step();
    if max_steps<1 { a.set(11,0); return; }
    if stall>a.base()*2+30 {
        if a.psi_steps()<max_steps { a.set(11,a.psi_steps()+1); }
        a.set(18,a.now()+c.hold());
    } else if a.now()>=a.lend() && a.psi_steps()>0 && a.now()-a.back_until()>=c.back() {
        a.set(19,a.now()); a.set(11,a.psi_steps()-1);
    }
}

fn apply(a: &mut St, c: &Cfg, stall: i32, temp: i32, charging: i32, cap: i32,
         now: i32, dt: i32, allow: i32) {
    a.set(0,now); a.set(1,stall.max(0)); a.set(9,temp); a.set(10,charging); a.set(16,cap);
    a.set(17,batt_cut(cap,charging,c));
    thermal(a,c,temp); psi(a,c,stall,dt,allow);
    let chg = c.chg()!=0 && charging!=0;
    a.set(13, if chg {1}else{0}); a.set(14, if chg {c.chg_pct()}else{0});
    let mut d=a.psi_steps()*c.psi_step()-a.th_steps()*c.th_step()-a.get(17);
    if d>c.up_max(){d=c.up_max();} if d < -c.down_max(){d=-c.down_max();} a.set(15,d);
}

struct Sensors { root: PathBuf, prev_total: i64, prev_mono: i64, th_at: i64, scanned: bool }
impl Sensors {
    fn new(root: PathBuf)->Self{Self{root,prev_total:0,prev_mono:0,th_at:-1,scanned:false}}
    fn read(&self, name: &str)->Option<String>{ fs::read_to_string(self.root.join(name)).ok() }
    fn psi(&mut self, c: &Cfg, now: i32, a: &mut St)->i32 {
        if c.psi()==0 { a.set(8,0); self.prev_total=0; self.prev_mono=i64::from(now); a.set(6,0); return -1; }
        let line=self.read("proc-pressure-cpu");
        let mut avg=0i32; let mut total=0i64; let mut parsed=false;
        if let Some(s)=line { if let Some((av,to))=parse_psi(&s) {avg=av; total=to; parsed=true;} }
        if !parsed { a.set(7,0); a.set(11,0); a.set(18,0); }
        else {
            a.set(6,avg); a.set(7,1);
            let wall=i64::from(now)-self.prev_mono; let mut valid=false; let mut stall=0i32;
            if self.prev_total!=0 && wall>0 && wall<=120 {
                let d=(total-self.prev_total).max(0); stall=(d/1000/wall) as i32; valid=true;
            }
            self.prev_total=total;
            a.set(8,if valid{1}else{0}); self.prev_mono=i64::from(now);
            return if valid{stall}else{-1};
        }
        a.set(8,0); self.prev_mono=i64::from(now); -1
    }
    fn hottest(&mut self)->i32 {
        // The generated fixture has four zones; mirror the C cache/type filter.
        self.scanned=true; let mut best=0; let mut failed=false;
        for id in 0..4 {
            let typ=self.read(&format!("thermal/thermal_zone{id}/type"));
            let Some(typ)=typ else {continue};
            if !thermal_type_ok(typ.trim_end()) {continue;}
            let Some(raw)=self.read(&format!("thermal/thermal_zone{id}/temp")) else {failed=true;continue};
            let t=num(raw.trim()); if t<=0 || t>200000 {continue;} if t>best{best=t;}
        }
        let _ = failed; best
    }
    fn sensor_tick(&mut self,c:&Cfg,now:i32,interval:i32)->(i32,i32) {
        if self.th_at<0 || i64::from(now)<self.th_at || i64::from(now)-self.th_at>=i64::from(interval) { self.th_at=i64::from(now); (self.hottest(),1) } else {(0,0)}
    }
}
fn parse_psi(s:&str)->Option<(i32,i64)> {
    let line=s.lines().next()?; let q=line.find("avg10=")?; let rest=&line[q+6..];
    let end=rest.find(char::is_whitespace).unwrap_or(rest.len()); let val=&rest[..end];
    let mut whole=0i64; let mut dec=0i64; let mut mul=1i64; let mut dot=false;
    for b in val.bytes(){if b==b'.'{dot=true;continue} if !b.is_ascii_digit(){break} if dot{if mul<100000{dec=dec*10+i64::from(b-b'0');mul*=10}}else{whole=whole*10+i64::from(b-b'0');}}
    while mul<100{dec*=10;mul*=10;} if mul>100{dec/=mul/100;}
    let tpos=line.find("total=")?; let tr=&line[tpos+6..]; let tend=tr.find(char::is_whitespace).unwrap_or(tr.len());
    let total=tr[..tend].parse::<i64>().ok()?; Some(((whole*100+dec) as i32,total))
}
fn thermal_type_ok(t:&str)->i32 {
    let low=t.bytes().take(63).map(|b|b.to_ascii_lowercase()).collect::<Vec<_>>();
    if low.windows(4).any(|x|x==b"trip") {return 0;}
    if low.windows(3).any(|x|x==b"cpu") || low.windows(3).any(|x|x==b"gpu") || low.windows(3).any(|x|x==b"soc") {1}else{0}
}

fn fixture_status(s:&str)->bool { s.trim_end().eq_ignore_ascii_case("charging") || s.trim_end().eq_ignore_ascii_case("full") }
fn output_state(id:&str,api:&str,ret:i32,a:&St) { print!("{id}|{api}|{ret}|"); for (i,v) in a.v.iter().enumerate(){if i>0{print!(",");}print!("{v}");} println!(); }
fn output_num(id:&str,api:&str,ret:i32,v:i32){println!("{id}|{api}|{ret}|{v}");}

fn main() {
    let stdin=io::stdin(); let mut lines=stdin.lock().lines();
    let mut g=St::default(); let mut sensors=Sensors::new(PathBuf::from("."));
    while let Some(Ok(line))=lines.next() {
        if line.is_empty(){continue;} let f:Vec<&str>=line.split('|').collect(); if f.len()<3{continue;}
        let kind=f[0]; let id=f[1]; let api=f[2];
        match kind {
            "INIT"=>{g=St::default(); sensors.prev_total=0;sensors.prev_mono=0;sensors.th_at=-1;sensors.scanned=false;output_state(id,api,0,&g);}
            "RESET"=>{g=St::default();sensors.prev_total=0;sensors.prev_mono=0;output_state(id,api,0,&g);}
            "CANCEL"=>{g.set(11,0);g.set(5,0);g.set(12,0);g.set(18,0);g.set(19,0);g.set(20,0);g.set(15,0);g.set(13,0);g.set(14,0);g.set(17,0);output_state(id,api,0,&g);}
            "SNAPSHOT"=>output_state(id,api,0,&g),
            "GET"=>println!("{id}|{api}|0|{},{},{}",g.get(17),g.get(15),if g.get(15)!=0||g.get(13)!=0{1}else{0}),
            "TYPE"=>output_num(id,api,0,thermal_type_ok(f.get(3).copied().unwrap_or(""))),
            "BATT"=>{let cap=num(f[3]);let ch=num(f[4]);let c=Cfg::parse(f[5]);output_num(id,api,0,batt_cut(cap,ch,&c));}
            "APPLY"=>{
                let c=Cfg::parse(f[3]);let mut a=St{v:parse_csv::<NST>(f[4])};let stall=num(f[5]);let temp=num(f[6]);let ch=num(f[7]);
                if api=="adapt_apply"{apply(&mut a,&c,stall,temp,ch,-1,num(f[8]),num(f[9]),1);}
                else if api=="adapt_apply_gated"{apply(&mut a,&c,stall,temp,ch,-1,num(f[8]),num(f[9]),num(f[10]));}
                else {apply(&mut a,&c,stall,temp,ch,num(f[8]),num(f[9]),num(f[10]),num(f[11]));}
                output_state(id,api,0,&a);
            }
            "TICK"=>{
                let c=Cfg::parse(f[3]); let now=num(f[4]); let dt=num(f[5]); let allow=num(f[6]);
                let (advance,interval,base) = if api=="adapt_tick"{(1,0,7)} else if api=="adapt_tick_ex"{(num(f[7]),0,8)} else {(num(f[7]),num(f[8]),9)};
                let total=num(f[base]);let avg=num(f[base+1]);let t0=num(f[base+2]);let t1=num(f[base+3]);let status=f[base+4];let cap=num(f[base+5]);let missing=num(f[base+6]);let mode=num(f[base+7]);
                // The fixture is described by the row; the model reads the same paths.
                let root=std::env::var("ADAPT_FIXTURE_ROOT").expect("explicit test directory required");
                write_fixture(&root,total,avg,t0,t1,status,cap,missing,mode); sensors.root=PathBuf::from(root);
                let stall=sensors.psi(&c,now,&mut g); let (temp,read)=sensors.sensor_tick(&c,now,interval); if read!=0{g.set(9,temp);}
                g.set(0,now); let charging=if fixture_status(status){1}else{0}; g.set(10,charging); g.set(16,cap);
                let old_delta=g.get(15); let old_chg=g.get(13); let old_pct=g.get(14);
                if advance==0 {g.set(1,stall.max(0));g.set(11,0);g.set(12,0);g.set(18,0);g.set(19,0);g.set(20,0);g.set(15,0);g.set(13,0);g.set(14,0);g.set(17,0);}
                else {let sensed=g.temp(); apply(&mut g,&c,stall,sensed,charging,cap,now,dt,allow);}
                let changed = old_delta!=g.get(15)||old_chg!=g.get(13)||old_pct!=g.get(14);
                output_state(id,api,i32::from(advance!=0 && changed),&g);
            }
            "SCREEN"=>{
                let c=Cfg::parse(f[3]);let now=num(f[4]);let t0=num(f[6]);let t1=num(f[7]);let missing=num(f[8]);
                let root=std::env::var("ADAPT_FIXTURE_ROOT").expect("explicit test directory required");write_fixture(&root,0,0,t0,t1,"Not charging",50,missing,0);sensors.root=PathBuf::from(root);
                let prev=g;g.set(0,now);let sensed=sensors.hottest();g.set(9,sensed);g.set(1,0);g.set(8,0);g.set(10,0);g.set(16,-1);g.set(11,0);g.set(17,0);g.set(13,0);g.set(14,0);thermal(&mut g,&c,sensed);let mut d=-g.th_steps()*c.th_step();if d < -c.down_max(){d=-c.down_max();}g.set(15,d);let ret=if prev.get(15)!=d{1}else{0};output_state(id,api,ret,&g);
            }
            _=>{}
        }
    }
}

// The Rust runner's fixture writer is test-only and mirrors the C runner's
// generated files. It is not a production adapter and never touches /sys.
fn write_fixture(root:&str,total:i32,avg:i32,t0:i32,t1:i32,status:&str,cap:i32,missing:i32,mode:i32){
    let r=PathBuf::from(root);let _=fs::create_dir_all(r.join("thermal"));
    for id in 0..4{let _=fs::create_dir_all(r.join(format!("thermal/thermal_zone{id}")));}
    if mode==1 { let _=fs::remove_file(r.join("proc-pressure-cpu")); }
    else if mode==2 { let _=fs::write(r.join("proc-pressure-cpu"),"malformed pressure\n"); }
    else { let _=fs::write(r.join("proc-pressure-cpu"),format!("some avg10={}.{:02} avg60=0 total={}\n",avg/100,(avg.abs()%100),total)); }
    let _=fs::write(r.join("status"),format!("{status}\n"));let _=fs::write(r.join("capacity"),format!("{cap}\n"));
    let _=fs::write(r.join("thermal/thermal_zone0/type"),"cpu-thermal\n");let _=fs::write(r.join("thermal/thermal_zone1/type"),"gpu-thermal\n");let _=fs::write(r.join("thermal/thermal_zone2/type"),"cpu-hw-trip-0\n");let _=fs::write(r.join("thermal/thermal_zone3/type"),"vbat\n");
    if missing!=0{let _=fs::remove_file(r.join("thermal/thermal_zone0/temp"));}else{let _=fs::write(r.join("thermal/thermal_zone0/temp"),format!("{t0}\n"));}
    let _=fs::write(r.join("thermal/thermal_zone1/temp"),format!("{t1}\n"));let _=fs::write(r.join("thermal/thermal_zone2/temp"),"95000\n");let _=fs::write(r.join("thermal/thermal_zone3/temp"),"4091\n");
}
