# SPDX-License-Identifier: PolyForm-Noncommercial-1.0.0
"""Seal only the checked R4 preview. The private signing key is not needed."""
from pathlib import Path as P
import json, sys, zlib
sys.path[:0]=[str(P('rust/ci').resolve()),str(P('rust/signing').resolve())]
from bundle import APP, check, archive, digest, source_items, mode
from compact import compact, PIN, manifest
from verify import verify
from preview import preview_prop, preview_installer, VERSION

def build(items, apk, expected):
    assert __debug__ and {n:digest(b) for n,b in items.items()}==expected
    check(items)
    src=source_items()
    src['module.prop']=preview_prop(src['module.prop'])
    src['customize.sh']=preview_installer(src['customize.sh'])
    assert set(items)==set(src)|{'socfreqd'} and all(items[k]==b for k,b in src.items())
    data={**items,APP:apk}
    data['payload.sha256']=manifest(data)
    pins={k:digest(data[k]) for k in PIN}
    packaged=compact(data,pins)
    assert all(packaged[k]==data[k] for k in PIN)
    assert len(packaged)==26 and manifest(packaged)==packaged['payload.sha256']
    assert len(packaged['payload.sha256'].splitlines())==21
    assert packaged['scripts/defaults.ini'].count(b'#@sf ')==36
    assert sum(b.startswith(b'\x7fELF') for b in packaged.values())==1
    assert not any(k.lower().endswith(('.c','.o','.a','.h','.so')) for k in packaged)
    assert all(not any(v in b.lower() for v in (b'ktufps',b'fps_probe',b'framesubmithz')) for b in packaged.values())
    return packaged

def seal(payload,flash,apk,sdk,dest):
    import zipfile
    assert __debug__ and not dest.exists() and 'Preview' in dest.name
    verify(apk,sdk,'26017','R1 Next Preview1')
    with zipfile.ZipFile(apk) as z:
        assert not z.testzip()
        native={k for k in z.namelist() if k.endswith('.so')}
        assert {k.rsplit('/',1)[-1] for k in native} <= {'libandroidx.graphics.path.so'}
        assert all(k in ('lib/arm64-v8a/libandroidx.graphics.path.so','lib/armeabi-v7a/libandroidx.graphics.path.so','lib/x86/libandroidx.graphics.path.so','lib/x86_64/libandroidx.graphics.path.so') for k in native)
        dex=b''.join(z.read(k) for k in z.namelist() if k.endswith('.dex'))
        assert all(k in dex for k in (b'kin_tune_axes',b'kin_fresh',b'kin_apply',b'/ai/kin-tune',b'sleep_axis_',b'sleep_api'))
        assert all(k not in dex.lower() for k in (b'ktufps',b'fps_probe',b'framesubmithz'))
    audit=json.loads((flash/'link-audit.json').read_text())
    assert not audit['forbidden_symbols'] and not audit['forbidden_objects'] and len(audit['local'])==9
    assert digest(zlib.decompress((flash/'link-map.gz').read_bytes(),31))==audit['map_sha256']
    assert (flash/'version.txt').read_text().strip()==VERSION
    expected=json.loads((flash/'payload.json').read_text())
    assert expected['socfreqd']==(flash/'preview.sha256').read_text().split()[0]==digest((flash/'socfreqd').read_bytes())
    with zipfile.ZipFile(payload) as z:
        assert not z.testzip() and len(z.namelist())==len(set(z.namelist()))==62
        items={k:z.read(k) for k in z.namelist()}
    packed=build(items,apk.read_bytes(),expected)
    body=archive(packed);assert body==archive(build(items,apk.read_bytes(),expected))
    with dest.open('xb') as out:out.write(body)
    print('Preview only:',dest,len(body),digest(body))

if __name__=='__main__':
    if len(sys.argv)!=6:raise SystemExit('seal.py r4-preview.bin preview-evidence/r4/flash signed.apk build-tools-dir output-Preview.zip')
    seal(*map(P,sys.argv[1:]))
