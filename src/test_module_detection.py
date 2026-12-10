#!/usr/bin/env python3
"""Run the module probe embedded in the controller against isolated directories."""
import os
from pathlib import Path
import re
import subprocess
import sys
from tempfile import TemporaryDirectory

src = Path(__file__).resolve().parents[1] / 'app/app/src/main/java/com/mess1on/socfreqcap/ModuleBackend.kt'
kt = src.read_text(encoding='utf-8')
roots = re.findall(r'"(/data/adb/[^\"]+)"', re.search(r'private val roots = listOf\((.*)\)', kt)[1])
assert len(roots) == 3
probe = re.search(r'private val probe = """(.*?)"""\.trimIndent\(\)', kt, re.S)[1]
probe = probe.replace("${'$'}", '$').replace('/$ID', '/soc_freqcap')
probe = probe.replace('${roots.joinToString(" ")}', ' '.join(f'"$FIXTURE{r}"' for r in roots))
assert '${roots' not in probe
bash = sys.argv[1] if len(sys.argv) > 1 else 'bash'

with TemporaryDirectory(dir=os.environ.get('PI_SCRATCH_DIR')) as tmp:
    base = Path(tmp)
    env = dict(os.environ, FIXTURE=tmp.replace('\\', '/'))
    def run(uid=0, rc=0):
        r = subprocess.run([bash, '-c', f'id() {{ echo {uid}; }}\n' + probe], env=env,
                           capture_output=True, text=True, check=False)
        assert r.returncode == rc, (r.returncode, r.stdout, r.stderr)
        return r.stdout.strip()
    def module(path, api=None, ident='soc_freqcap'):
        d = base / path.lstrip('/')
        d.mkdir(parents=True, exist_ok=True)
        (d / 'module.prop').write_bytes(f'id={ident}\n'.encode())
        if api:
            (d / api).parent.mkdir(parents=True, exist_ok=True)
            (d / api).write_bytes(b'echo should-not-execute\n')
        return d
    def endpoint(path, rel):
        fields = run().split('\t')
        assert fields[0] == '__SF_MODULE__' and fields[2] == rel and fields[1].endswith(path), fields
    assert run(uid=2000, rc=77) == ''
    assert run() == '__SF_MISSING__'
    module(roots[0] + '_update/soc_freqcap', 'api.sh')
    assert run() == '__SF_PENDING__'
    module(roots[0] + '/soc_freqcap', 'api.sh', 'different_module')
    assert run() == '__SF_PENDING__'
    module(roots[1] + '/incomplete')
    assert run() == '__SF_INCOMPLETE__'
    legacy = roots[2] + '/renamed with spaces'
    module(legacy, 'webroot/api.sh')
    endpoint(legacy, 'webroot/api.sh')
    native = roots[1] + '/another-name'
    module(native, 'app/api.sh')
    endpoint(native, 'app/api.sh')
    active = roots[0] + '/soc_freqcap'
    module(active, 'api.sh')
    endpoint(active, 'api.sh')
print('PASS 8 module detection cases: authorization, active/renamed roots, legacy API, incomplete/staged/missing')
