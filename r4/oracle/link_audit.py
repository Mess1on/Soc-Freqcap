# SPDX-License-Identifier: PolyForm-Noncommercial-1.0.0
"""CI evidence for the separate R4 binary. Does not replace the lift gate."""
import hashlib, json, re, subprocess
from pathlib import Path as P

import sys
assert sys.argv[1:] in ([], ['--preview'])
preview = sys.argv[1:] == ['--preview']
out=P('out/r4/flash' if preview else 'out/r4')
root=P('r4').resolve()
# Only the production graph; the C reference, glue and test-only models
# live outside this graph. A new local dependency needs an explicit audit.
units={'runtime','device','core-crate','foreground','sensors','fas','resources','events','diagnostics'}
workspace=json.loads(subprocess.check_output(['cargo','metadata','--format-version','1','--locked','--manifest-path','r4/runtime/Cargo.toml','--filter-platform','aarch64-linux-android']+(['--features','preview'] if preview else [])))
local={};external={}
for pkg in workspace['packages']:
    if pkg['source'] is not None:
        assert pkg['name'] in {'libc','miniz_oxide','adler2'},pkg['name']
        external[pkg['name']]=pkg['version']
        continue
    path=P(pkg['manifest_path']).resolve().parent
    assert path.parent==root and path.name in units, path
    assert all('custom-build' not in t['kind'] for t in pkg['targets']),path
    assert not any(p.suffix in {'.c','.h','.cc','.cpp','.S','.o','.a','.so'} for p in (path/'src').rglob('*')),path
    local[path.name]=pkg['name']
assert set(local)==units and workspace['resolve']['root'] is not None

link=P('build/preview.map' if preview else 'build/r4-link.map').read_text()
assert len(link)>1024 and 'socfreqd' in link and '.text' in link
symbols=P('build/preview-symbols.txt' if preview else 'build/r4-symbols.txt').read_text().splitlines()
assert symbols and any(s.endswith(' T main') for s in symbols)
forbidden=re.compile(r'^(?:sf_(?:boot|begin|cli|daily|finish|sample|game|screen|stamp|stopping|failed|grace|reloaded|load_overrides|version_text|status_path)|rs_\w+|adapt_\w+|appinfo_\w+|icon_from_apk|icon_score_stdin|thermal_type_ok|batt_cut_pct)$')
conflicts=[s for s in symbols if s.split() and forbidden.fullmatch(s.split()[-1])]
project_objects=sorted({s.strip()[:256] for s in link.splitlines() if re.search(r'(?:build/(?:cap|wired)/|libpolicy\.a\b|\b(?:socfreqd|adapt|appinfo|icon|props_fallback)\.c?\.?o\b)',s)})
report=dict(binary='socfreqd-runtime',target='aarch64-linux-android',local=local,external=external,
            inspected_symbols=len(symbols),forbidden_symbols=conflicts,forbidden_objects=project_objects,
            map_sha256=hashlib.sha256(link.encode()).hexdigest(),system_abi='Android NDK API 29 + system libraries allowed')
(out/'link-audit.json').write_text(json.dumps(report,indent=2)+'\n')
assert not conflicts and not project_objects,report
# Retain inputs of the actual link, not just the stripped symbol table.
import gzip
(out/'link-map.gz').write_bytes(gzip.compress(link.encode(),mtime=0))
print('PASS independent Rust link: nine local crates; no matched hybrid symbols or objects')
