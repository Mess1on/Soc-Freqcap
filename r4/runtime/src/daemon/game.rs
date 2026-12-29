// SPDX-License-Identifier: PolyForm-Noncommercial-1.0.0
//! Coordinate the game lease with the single frequency writer and the affinity journal.
use super::{execute::{submit,Axis}, Daemon, Input, Paths, Status};
use crate::frame_control::Request;
use std::{fmt::Write, io};

impl Daemon {
    fn commit_frame(&mut self, p: &Paths, request: Request) -> io::Result<bool> {
        let (id, base, target) = request;
        let Some((policy,node)) = self.trial.selected() else {return Ok(false)};
        if policy.id != id || policy.hw_max != base || self.retry_handoff || self.game_pending {
            return Ok(false);
        }
        let (owner,cfg,stamp,observer) = (&self.owner,&self.cfg,self.stamp,&self.fas);
        let permitted = || Self::authorized(owner,cfg,stamp,p) &&
            sf_sensors::charging_now(&p.root)==Some(false) && observer.valid_owner();
        if self.game_cap != Some(request) {
            let previous = self.game_cap.map_or(base, |v| v.2);
            let Some(result) = submit(&mut self.e, &mut self.events.stats, &mut self.submitted,
                Axis::Cpu(id as usize), |e| e.frame_step(policy,node,previous,target,permitted))?
                else {return Ok(false)};
            if result.status!=Status::Applied || result.actual!=Some(target) {return Ok(false);}
        }
        if !self.e.owns_cpu_request(id) || self.e.cpu(id)?.max_khz!=Some(target) || !permitted() {return Ok(false);}
        self.game_cap=Some(request);
        self.fas.confirm_applied();
        Ok(true)
    }

    pub(super) fn game_step(&mut self,p:&Paths,input:&Input,game:Option<&str>,loaded:bool,frame:&mut sf_fas::Report)->io::Result<()> {
        let control=game.filter(|_| frame.observing && self.cfg.enabled("FAS_ENABLED")
            && self.cfg.opted("FAS_OBSERVE") && self.cfg.fields.get("FAS_OBSERVE")==Some("0")
            && self.permitted(p) && !self.controls.has_effects() && !self.game_pending);
        let reserved=control.filter(|pkg|self.trial.ready(pkg,input.now));
        // Retain the previous package reservation until the frequency ledger
        // is clear, even if focus has changed or the game has been excluded.
        let mut clear=!self.game_pending && self.threads.reserve_game(p,
            reserved.or(self.game_cap.and(self.session.as_deref())))?;
        let plan=if reserved.is_some() && clear {
            self.trial.decide(p,&self.cfg,input,&self.e,&self.fas,self.game_cap)
        } else {
            if control.is_none() || !clear {self.trial=Default::default();}
            None
        };
        if let Some(request)=plan {
            if !self.commit_frame(p,request)? {
                self.trial.pause(input.now,"readback");
                self.game_pending=self.e.has_records();
                self.release()?;
            }
        } else if self.game_cap.is_some() {self.release()?;}
        let exclusive=control.is_some_and(|pkg|self.trial.ready(pkg,input.now));
        if !exclusive && !self.game_pending {self.threads.reserve_game(p,None)?;}
        self.sync_affinity(p, input, loaded)?;
        if clear && exclusive && !self.game_pending && self.threads.has_pending() {
            clear = reserved.is_some_and(|name| self.threads.confirm_game_clear(p, name));
            if !clear {
                if self.game_cap.is_some() { self.release()?; }
                self.trial = Default::default();
            }
        }
        if control.is_none() && !self.game_pending {return Ok(());}
        let reason=if self.game_pending {"restore"} else if !clear {"affinity"} else {self.trial.reason};
        let state=if self.game_pending {"pending"} else if !clear {"blocked"} else if !exclusive {"cooldown"}
            else if self.game_cap.is_none() {"baseline"} else if reason=="stable" {"hold"} else {"trial"};
        // Keep a single occurrence of every v2 field, including negative receipts.
        let mut out=String::with_capacity(frame.status.len()+96);
        for line in frame.status.lines() {
            let Some((key,_))=line.split_once('=') else {continue};
            if matches!(key,"fas_exclusive"|"fas_state"|"fas_reason"|"fas_pending") {continue;}
            if self.game_cap.is_some() && matches!(key,"fas_effective"|"fas_policy"|"fas_actual"|"fas_target"|"fas_base") {continue;}
            let _=writeln!(out,"{line}");
        }
        let _=writeln!(out,"fas_state={state}\nfas_reason={reason}\nfas_exclusive={}\nfas_pending={}",
            u8::from(exclusive || self.game_pending),u8::from(self.game_pending));
        if let Some((id,base,target))=self.game_cap {
            let tier=self.trial.selected().ok_or(io::ErrorKind::InvalidData)?.0.tier;
            let _=writeln!(out,"fas_effective=1\nfas_policy=policy{id}\nfas_actual={target}\nfas_base={base}\nfas_target={target}\ncpu_cap0={tier},{target},{target},{target},fas,0,{base}");
        }
        frame.status=out;
        Ok(())
    }
}
