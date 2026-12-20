# SPDX-License-Identifier: PolyForm-Noncommercial-1.0.0
"""Bridge the exact scalar from the pinned reference and wire its CLI unit.
Never mutate a recording, obligations, coverage decisions or fallbacks.
"""
import json, shutil, sys, subprocess, tomllib
from pathlib import Path as P

root=P('build/whole');out=P('out/r4');unit=root/'rust/core-load-rs'
def cli(*args):
    return subprocess.check_call(['rust-anything',*map(str,args)])

def setup():
    text=(root/'src/socfreqd.c').read_text();start=text.index('static int core_load_pct(');end=text.index('\n}',start)+2
    body=text[start:end].removeprefix('static ')
    assert body.startswith('int core_load_pct(long total, long idle, long pt, long pi)')
    (root/'observed-load.c').write_text(body+'\n')
    with (out/'load-inputs.jsonl').open('w') as f:
        for t in (0,1,2,10,99,100,101,200,250,1000,5000,1500000):
            for idle in (-1,0,1,25,50,99,100,125,1000,2000000):
                for old in ((0,0),(1,0),(100,40),(500,300)):
                    f.write(json.dumps({'fn':'core_load_pct','args':[t,idle,*old]})+'\n')
    print('added source projection and 480 named telemetry vectors',flush=True)

if sys.argv[1]=='project':setup()
if sys.argv[1]=='wire':
    # Both the runtime and the generated migration door import the same crates.
    # The scalar itself is also called by the Rust implementation of `cores`.
    cmds=['version','ai-context-version','status','ai-active-mode','icon','iconpath','label','labels','score','cores','monotonic','probe_min','cap-probe','export','probe','gpu_boost_info','ktune_info','stop','uninstall','restart','start']
    all_cmds=tomllib.loads((root/'rust/obligations-source.toml').read_text())['commands']
    assert len(cmds)==len(set(cmds))==21 and set(cmds)==set(all_cmds)
    cli('app','front-door',root,'--command',','.join(all_cmds))
    # The normal build/replay is mandatory after installing the function body;
    # `--no-check` on scaffold generation avoids running generated TODO code.
    metadata=['label','iconpath']
    cli('app','wire',root,'core-load-rs',*[v for cmd in cmds if cmd not in metadata for v in ('--command',cmd)],'--no-check')
    cli('app','wire',root,'app-metadata-rs',*[v for cmd in metadata for v in ('--command',cmd)],'--no-check')
    d=root/'rust/app';u=d/'src/units/core_load.rs';assert 'unimplemented!' in u.read_text()
    m=d/'src/units/app_metadata.rs';assert 'unimplemented!' in m.read_text()
    shutil.copyfile('r4/oracle/metadata/glue.rs',m)
    for name in ('runtime','core-crate','events','device','diagnostics','foreground','sensors','fas'):
        shutil.copytree(P('r4')/name,root/'rust'/name,ignore=shutil.ignore_patterns('target','.git'))
    cargo=d/'Cargo.toml';s=cargo.read_text();assert s.count('[dependencies]')==1
    cargo.write_text(s.replace('[dependencies]','[dependencies]\nsocfreqd-runtime = {path="../runtime"}'))
    shutil.copyfile('r4/oracle/glue.rs',u)
    subprocess.run(['rustfmt','--edition','2024',u,m],check=True)
    cli('app','wire',root,'core-load-rs')
    cli('app','wire',root,'app-metadata-rs')
    shutil.copyfile(m,out/'metadata-glue.rs')
    shutil.copyfile(d/'rust-anything.json',out/'wiring.json')
    shutil.copyfile(d/'src/units/mod.rs',out/'routes.rs')
    shutil.copyfile(d/'src/units/core_load.rs',out/'glue.rs')
