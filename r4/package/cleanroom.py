# SPDX-License-Identifier: PolyForm-Noncommercial-1.0.0
"""Assemble and test a preview from source alone; never consume R3 artifacts."""
from pathlib import Path as P
import hashlib, json, os, shutil, subprocess, sys, tempfile
sys.path.insert(0,str(P('rust/ci').resolve()))
from bundle import source_items, digest

UNITS='runtime device core-crate foreground sensors fas resources events diagnostics'.split()
TOOLS='rust/ci/bundle.py rust/ci/installer.py rust/ci/test_sleep.sh rust/ci/sleep_reference.sh r4/package/preview.sh r4/package/preview.py r4/oracle/link_audit.py tools/check_loadable.ps1 tools/fix_tls_align.js r4/runtime/Cargo.lock'.split()

def sources():
    src=source_items()
    for n in TOOLS: src[n]=P(n).read_bytes()
    for unit in UNITS:
        d=P('r4')/unit
        assert not (d/'build.rs').exists()
        names=[d/'Cargo.toml']
        for root in [d/'src']:
            for f in sorted(root.rglob('*')):
                if f.is_file():
                    assert f.suffix=='.rs',f
                    names.append(f)
        for name in names:src[str(name)]=name.read_bytes()
    for n,b in src.items():
        assert not P(n).is_absolute() and '..' not in P(n).parts and not P(n).is_symlink()
        assert not b.startswith((b'\x7fELF',b'!<arch>',b'PK\x03\x04')) and b'\0' not in b,n
        assert P(n).suffix.lower() not in {'.o','.a','.so','.h','.c','.cpp','.s','.cc','.cxx','.rlib'},n
        if n.endswith(('.sh','.prop','.rs','.toml')):
            assert not any(mark in b.lower() for mark in (b'ktufps', b'fps_probe', b'libpolicy.a', b'build/cap/', b'build/wired/')),n
    return src

def main():
    assert __debug__
    src=sources()
    evidence={n:digest(b) for n,b in sorted(src.items())}
    print('Preview inputs:',len(src),'files,',len(UNITS),'crates, no native objects or project C',flush=True)
    if sys.argv[1:]==['--check']:return
    assert len(sys.argv)==1 and os.getuid()!=0 and os.environ['GITHUB_ACTIONS']=='true'
    assert not P('candidate').exists()
    with tempfile.TemporaryDirectory(dir=os.environ['RUNNER_TEMP'],prefix='r4-only-') as td:
        root=P(td).resolve();assert not root.is_relative_to(P.cwd().resolve())
        for n,b in src.items():
            f=root/n;f.parent.mkdir(exist_ok=True,parents=True);f.write_bytes(b)
        assert {str(p.relative_to(root)):digest(p.read_bytes()) for p in root.rglob('*') if p.is_file()}==evidence
        env={k:os.environ[k] for k in ('ANDROID_HOME','RUNNER_OS','GITHUB_ACTIONS','HOME','PATH','LANG','CARGO_HOME','RUSTUP_HOME') if k in os.environ}
        env['PYTHONDONTWRITEBYTECODE']='1'
        try:subprocess.run(['bash','r4/package/preview.sh'],cwd=root,env=env,check=True)
        finally:
            if (root/'out').exists():shutil.copytree(root/'out','out',dirs_exist_ok=True)
            P('out/preview-inputs.json').write_text(json.dumps(evidence,indent=2)+'\n')
        assert all(digest((root/n).read_bytes())==h for n,h in evidence.items())
        assert {f.name for f in (root/'candidate').iterdir()}=={'socfreqd','r4-preview.bin'}
        shutil.copytree(root/'candidate','candidate')

if __name__=='__main__':main()
