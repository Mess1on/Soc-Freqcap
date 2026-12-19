// SPDX-License-Identifier: PolyForm-Noncommercial-1.0.0
#![forbid(unsafe_code)]
use std::{path::Path,fs};
#[derive(Clone,Debug,Default,PartialEq)]
pub struct Report {pub status:String,pub fps_milli:i32,pub jank:i32,pub history:Option<String>}
#[derive(Default)] pub struct Observer {last:Option<i64>,frames:i64,jank:i64}
impl Observer {
 pub fn step(&mut self,root:&Path,game:Option<&str>,now_ms:i64)->Report {
  let _=game;let latency=root.join("dev/soc_freqcap/surface_latency");
  let text=fs::read_to_string(latency).unwrap_or_default();let mut frames=0;let mut jank=0;
  for l in text.lines(){let mut p=l.split_whitespace();if let(Some(a),Some(b))=(p.next(),p.next()){if let(Ok(x),Ok(y))=(a.parse::<i64>(),b.parse::<i64>()){frames+=x;jank+=y;}}}
  let dt=self.last.map_or(0,|v|now_ms.saturating_sub(v));let fps=if dt>0{frames.saturating_mul(1_000_000/dt.max(1))as i32}else{0};self.last=Some(now_ms);self.frames+=frames;self.jank+=jank;
  Report{status:if text.is_empty(){"observe_unavailable".into()}else{"observe".into()},fps_milli:fps,jank:jank as i32,history:Some(format!("{} {} {}\n",now_ms,self.frames,self.jank))}
 }
}
#[cfg(test)]mod tests{use super::*;#[test]fn missing_is_safe(){let mut o=Observer::default();let r=o.step(Path::new("/nonexistent"),None,1);assert_eq!(r.status,"observe_unavailable");}}
