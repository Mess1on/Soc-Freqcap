# SPDX-License-Identifier: PolyForm-Noncommercial-1.0.0
"""Reconstruct the reference from pinned blobs, not the Rust under test.
Only tracked daemon sources are taken. No API token, Android data or firmware.
"""
import hashlib, json, os, shutil, subprocess
from pathlib import Path as P

assert os.environ.get('GITHUB_ACTIONS')=='true' and os.getuid()!=0
manifest=json.loads(P('r4/oracle/reference.json').read_text())
sha=manifest['commit']; assert sha=='05157a21d8be567338cff12d5e0c11529425ffcc'
root=P('build/r3-ref');root.mkdir(parents=True)

def blob(b):return hashlib.sha1(b'blob %d\0'%len(b)+b).hexdigest()
# If the matching bytes are still checked in, reuse them. git object identity
# is checked in both paths; edited or missing bytes never define the oracle.
inputs={}
for key,expected in manifest['files'].items():
    p=P(key);assert p.parts[0] in ('rust','src','tools') and '..' not in p.parts
    b=p.read_bytes() if p.is_file() else None
    if b is None or blob(b)!=expected:
        url='https://raw.githubusercontent.com/Mess1on/Soc-Freqcap/'+sha+'/'+key
        b=subprocess.check_output(['curl','--proto','=https','--proto-redir','=https','--retry','3','-fsSL','--max-time','30',url])
    assert blob(b)==expected,key
    to=root/key;to.parent.mkdir(exist_ok=True,parents=True);to.write_bytes(b)
    inputs[key]=hashlib.sha256(b).hexdigest()
# Preserve the original decision source, including the CLI's generated binding
# module, only when it really is the pinned R3 policy.
bridge=P('build/oracle/rust/decision-rs/src')
assert P('rust/decision/port.rs').read_bytes()==(root/'rust/decision/port.rs').read_bytes()
assert P('rust/ci/decisions.py').read_bytes()==(root/'rust/ci/decisions.py').read_bytes()
shutil.copytree(bridge,root/bridge)
P('out/r4/frozen.json').write_text(json.dumps(dict(commit=sha,inputs=inputs),indent=2))
print('R3 reference',sha,len(inputs),'source files verified')
