#!/usr/bin/env python3
# SPDX-License-Identifier: PolyForm-Noncommercial-1.0.0
"""A3 integration. Only a private mirror, inert Android command mocks and library dispatch."""
import argparse
import base64
import fcntl
import hashlib
import json
import os
from pathlib import Path
import subprocess as sp
import tempfile
import time
from compact import api as compact_api

DRIVER = r'''
use socfreqd_runtime::{dispatch, Paths};
use std::{env,path::PathBuf};
fn main(){
 let args:Vec<_>=env::args_os().skip(1).collect();
 let root=PathBuf::from(env!("SFC_FIXTURE"));
 assert!(root.is_absolute() && root.parent().is_some() && root.join("fixture").is_file());
 let p=Paths::at(&root);
 assert_eq!(p.data,PathBuf::from(env::var_os("SOCFREQ_DATA_DIR").unwrap()));
 if env::var_os("SFC_FIXTURE_SHORT_WRITE").is_some(){
     // Apply Linux RLIMIT_FSIZE *after* exec to the test driver only.
     extern "C" { fn setrlimit(resource:i32, limit:*const u64)->i32; fn signal(sig:i32,handler:usize)->usize; }
     unsafe {signal(25,1);assert_eq!(setrlimit(1,[24u64,24].as_ptr()),0);}
 }
 assert!(matches!(args.first().and_then(|s|s.to_str()),Some("ai-probe"|"control"|"file-tx"|"thread-rules-check"|"thread-profile-check")));
 std::process::exit(dispatch(&p,&args).unwrap());
}
'''


def build(root):
    result = sp.run(['cargo','build','--manifest-path','r4/runtime/Cargo.toml','--features','preview',
                     '--locked','--offline','--lib','--message-format=json'],capture_output=True,text=True,check=True)
    libs = [Path(f) for line in result.stdout.splitlines() for f in json.loads(line).get('filenames',[]) if f.endswith('.rlib')]
    runtime, = [f for f in libs if f.name=='libsocfreqd_runtime.rlib']
    sp.run(['rustc','--edition=2021','--extern',f'socfreqd_runtime={runtime}',
            *sorted({f'-Ldependency={f.parent}' for f in libs}),'-o',root/'socfreqd','-'],
           input=DRIVER,check=True,text=True,env=dict(os.environ,SFC_FIXTURE=str(root)))


def list_contracts(d, call, label):
    modes, games, cats = (d / name for name in ('app_modes.conf', 'games.txt', 'app_categories.conf'))
    for path in (modes, games, cats):
        path.unlink(missing_ok=True)
    assert call('modes_del', 'demo.a', rc=4) == (b'', b'E/NO_MODES\n')
    assert call('games_del', 'demo.a', rc=4) == (b'', b'E/NO_LIST\n')
    assert call('cat_set', 'video', 'cpu', '101', rc=1) == (b'', b'E/RANGE\n')
    assert not any(path.exists() for path in (modes, games, cats))
    modes.write_bytes(b'# note\r\ndemo.aa=keep')
    games.write_bytes(b'# note\r\ndemo.a\r\ndemo.aa')
    cats.write_bytes(b'video_cpu=55\r\nvideo=demo.a\r\n video_gpu =3')
    def check(target, args, reply, want):
        others = {p: (p.read_bytes(), p.stat().st_ino) for p in (modes, games, cats) if p != target}
        assert call(*args) == ((reply+'\n').encode(), b''), args
        assert target.read_bytes() == want, (args, target.read_bytes(), want)
        assert all((p.read_bytes(), p.stat().st_ino) == old for p, old in others.items()), args
    check(modes, ['modes_set', 'demo.a', 'FULL'], 'OK demo.a=full', b'# note\r\ndemo.aa=keep\ndemo.a=full\n')
    check(modes, ['modes_set', 'demo.a', 'full'], 'DUP demo.a=full', modes.read_bytes())
    check(modes, ['modes_set', 'demo.a', '65/44:30'], 'OK demo.a=65/44:30', b'# note\ndemo.aa=keep\ndemo.a=65/44:30\n')
    check(modes, ['modes_del', 'demo.a'], 'OK demo.a', b'# note\ndemo.aa=keep\n')
    check(modes, ['modes_del', 'demo.a'], 'MISS demo.a', modes.read_bytes())
    check(games, ['games_add', 'demo.a'], 'DUP demo.a', games.read_bytes())
    check(games, ['games_del', 'demo.a'], 'OK demo.a', b'# note\ndemo.aa\n')
    check(games, ['games_add', 'example.game'], 'OK example.game', b'# note\ndemo.aa\nexample.game\n')
    check(cats, ['cat_set', 'video', 'gpu', '0'], 'OK video_gpu=0', b'video_cpu=55\nvideo=demo.a\nvideo_gpu=0\n')
    check(cats, ['cat_move', 'demo.a', 'audio'], 'OK demo.a=audio', b'video_cpu=55\nvideo_gpu=0\naudio=demo.a\n')
    check(cats, ['cat_set_many', 'video', '25', '75', '50'], 'OK',
          b'video_cpu=55\naudio=demo.a\nvideo_cpu_little=25\nvideo_cpu_big=75\nvideo_gpu=50\n')
    before = cats.read_bytes()
    assert call('cat_set', 'video', 'cpu', '75', short=True, rc=5) == (b'', b'E/WRITE\n')
    assert cats.read_bytes() == before
    print(label, 'independent list writes, no cross-file changes, short write: PASS')


def main():
    assert __debug__
    parser=argparse.ArgumentParser();parser.add_argument('--shell',default='/bin/bash');parser.add_argument('--legacy',type=Path)
    parser.add_argument('--samples',type=int,default=8);args=parser.parse_args();os.umask(0o077)
    with tempfile.TemporaryDirectory(prefix='sfc-file-') as td:
        root=Path(td).resolve();(root/'fixture').touch();build(root)
        d=root/'data/adb/soc_freqcap';d.mkdir(parents=True);cfg=d/'socfreq.conf';script=root/'api.sh'
        (d/'pause').touch();(d/'games.txt').write_text('example.game\n')
        cpu=root/'sys/devices/system/cpu';cpu.mkdir(parents=True)
        for item in ('present','online'):(cpu/item).write_text('0-7\n')
        for name,body in {'getprop':'echo TEST','pm':'echo package:example.game','timeout':'exit 0','cmd':'exit 98','dumpsys':'exit 98','setsid':'exit 98','nohup':'exit 98'}.items():
            f=root/name;f.write_text('#!/bin/sh\n'+body+'\n');f.chmod(0o700)
        env=dict(PATH=f'{root}:/usr/bin:/bin',HOME=str(root),TMPDIR=str(root),LC_ALL='C',SOCFREQ_DATA_DIR=str(d))
        def call(*words,rc=0,short=False):
            special=dict(env,SFC_FIXTURE_SHORT_WRITE='1') if short else env
            r=sp.run([args.shell,script,*words],cwd=root,env=special,stdin=sp.DEVNULL,capture_output=True,timeout=25)
            assert r.returncode==rc,(words,r.returncode,r.stdout,r.stderr)
            assert not (d/'.api-write.lock').exists() and not list(d.glob('.soc-tx.*'))
            return r.stdout,r.stderr
        # Paused, no live owner. The hardware-only domain preview may read
        # the mirror, but neither legacy AI context nor domain writes may pass.
        (root/'scripts').mkdir()
        (root/'scripts/ai_domain.sh').write_bytes(Path('scripts/ai_domain.sh').read_bytes())
        pol=cpu/'cpufreq/policy7';pol.mkdir(parents=True)
        for key,value in [('cpuinfo_min_freq',500000),('cpuinfo_max_freq',4210000),('scaling_max_freq',2600000),('related_cpus',7)]:
            (pol/key).write_text(str(value))
        for label,fmt in [('source',str),('compact',compact_api)]:
            script.write_text(fmt(Path('api.sh').read_text()))
            original=b'STRATEGY=cap\nGPU_PCT=27\nCPU_PCT_BIG=50\n'
            cfg.write_bytes(original)
            raw=call('ai_domain_context')[0]
            assert b'context_version=2\n' in raw and b'cpu_7=1,500000,4210000,2600000,' in raw,raw
            assert all(k not in raw for k in [b'token=',b'strategy=',b'active_',b'app_package='])
            assert call('ai_context',rc=8)[1]==b'E/AI_INACTIVE\n'
            assert b'current_GPU_PCT=27\n' in call('ai_domain_get','limit')[0]
            assert call('ai_domain_apply','limit',hashlib.sha256(original).hexdigest(),'CPU_PCT_BIG=50:45',rc=8)[1]==b'E/AI_INACTIVE\n'
            assert cfg.read_bytes()==original and (d/'pause').exists()
            print(label,'AI domain facts independent of live owner; paused apply refused: PASS')
        init=b'# retained\nSTRATEGY=cap\nGPU_PCT=41\n GPU_PCT=42\nTH_LOW=60\nTH_HIGH=80\n'
        for label,fmt in [('source',str),('compact',compact_api)]:
            new=fmt(Path('api.sh').read_text());script.write_text(new);cfg.write_bytes(init)
            for what in ['conf_set','conf_set_many','conf_import_many','conf_sync']:
                direct=sp.run([root/'socfreqd','file-tx','conf',what,'GPU_PCT=39'],env=env,capture_output=True)
                assert direct.returncode==8 and direct.stderr==b'E/BUSY\n'
            assert cfg.read_bytes()==init
            assert call('conf_set','GPU_PCT','39')==(b'OK GPU_PCT=39\n',b'')
            assert cfg.read_bytes()==b'# retained\nSTRATEGY=cap\nTH_LOW=60\nTH_HIGH=80\nGPU_PCT=39\n'
            assert call('conf_sync')==call('conf_get');before=cfg.read_bytes()
            assert call('conf_set_many','GPU_PCT=45','TH_HIGH=1',rc=7)[1]==b'E/RANGE TH_HIGH\n'
            assert cfg.read_bytes()==before
            assert call('conf_set_many','GPU_PCT=45','TH_HIGH=85',short=True,rc=5)[1]==b'E/WRITE\n'
            assert cfg.read_bytes()==before
            fd=os.open(d,os.O_RDONLY)
            try:
                fcntl.flock(fd,fcntl.LOCK_EX|fcntl.LOCK_NB)
                assert call('conf_set','GPU_PCT','38',rc=8)==(b'',b'E/BUSY\n')
            finally:os.close(fd)
            assert cfg.read_bytes()==before
            jobs=[sp.Popen([args.shell,script,'conf_set',k,v],env=env,cwd=root,stdin=sp.DEVNULL,stdout=sp.PIPE,stderr=sp.PIPE) for k,v in [('GPU_PCT','45'),('CPU_PCT_BIG','65')]]
            for job in jobs:
                out,err=job.communicate(timeout=15);assert job.returncode==0 and out.startswith(b'OK ') and not err,(out,err)
            assert all(row in cfg.read_bytes().splitlines() for row in [b'GPU_PCT=45',b'CPU_PCT_BIG=65'])
            assert call('conf_import_many','THREAD_ALLOC=1','FAS_ENABLED=1','DEEP_SLEEP_FREQ=1')==(b'OK 2\n',b'')
            assert all(v in cfg.read_bytes() for v in [b'R4_OPT_THREAD_ALLOC=0\n',b'FAS_OBSERVE=1\n',b'R4_OPT_FAS_OBSERVE=0\n'])
            assert b'DEEP_SLEEP_FREQ' not in cfg.read_bytes()
            cfg.chmod(0o666);assert call('conf_set','GPU_PCT','71',rc=5)[1]==b'E/WRITE\n';cfg.chmod(0o644)
            backup=d/'retained';cfg.rename(backup);cfg.symlink_to(backup);assert call('conf_set','GPU_PCT','71',rc=4)[1]==b'E/NO_CONF\n';cfg.unlink();backup.rename(cfg)
            sleep=d/'dsleep.conf';sleep.write_text('enable=1\nwhite=example.game\n')
            assert call('ds_set','enable','1')==(b'OK enable=1\n',b'');assert b'sleep_caps' not in sleep.read_bytes()
            assert call('ds_set','caps','auto')==(b'OK caps=auto\n',b'');assert b'sleep_caps=auto' in sleep.read_bytes()
            assert call('ds_white_add','example.chat')[0]==b'OK example.chat\n'
            assert call('ds_white_del','example.chat')[0]==b'OK example.chat\n'
            assert call('fas_game','example.game','0')[0]==b'OK example.game=0\n'
            assert call('fas_game','example.game','1')[0]==b'OK example.game=1\n'
            assert (d/'fas_excluded.txt').read_bytes()==b''
            rules=d/'thread_rules.conf';rules.write_bytes(b'');profile=d/'thread_profile.conf';profile.write_bytes(b'example.game=low\n')
            digest=lambda f:hashlib.sha256(f.read_bytes()).hexdigest()
            assert call('thread_rules_set',digest(rules),'example.game|all|low')[0]==b'OK 1\n'
            assert call('thread_profile_set',digest(profile),base64.b64encode(b'example.game=peak\n').decode())[0]==b'OK\n'
            for f in [rules,profile,d/'fas_excluded.txt']:assert f.stat().st_mode&0o777==0o600
            assert call('thread_profile_reset',digest(profile))[0]==b'OK\n' and not profile.exists()
            assert sleep.stat().st_mode&0o777==0o644
            list_contracts(d, call, label)
            print(label,'file-tx, inherited lock, timeout, two writers, short write, modes, no implicit sleep opt-in: PASS')
            if args.legacy:
                old=fmt(args.legacy.read_text());pairs=[]
                for i in range(args.samples):
                    runs={}
                    for name,src in ([('old',old),('new',new)] if i%2==0 else [('new',new),('old',old)]):
                        script.write_text(src);cfg.write_bytes(init);t=time.perf_counter_ns()
                        result=call('conf_set_many','GPU_PCT=45','TH_HIGH=85');elapsed=time.perf_counter_ns()-t
                        runs[name]=(result,cfg.read_bytes(),cfg.stat().st_mode,elapsed)
                    assert runs['old'][:3]==runs['new'][:3];pairs.append([runs[x][-1] for x in ['old','new']])
                print(label,'identical conf_set_many paired ns',json.dumps(pairs))

if __name__=='__main__':main()
