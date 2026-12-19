# SPDX-License-Identifier: PolyForm-Noncommercial-1.0.0
"""Build the unsigned module payload in Linux, seal it with the verified APK on the signing host."""
from pathlib import Path
import hashlib, os, sys, io, zipfile, stat, struct, json, subprocess, tempfile

TOP='''module.prop service.sh post-fs-data.sh action.sh api.sh uninstall.sh customize.sh socfreq.conf app_modes.conf app_categories.conf games.txt vendors.txt LICENSE NOTICE.md META-INF/com/google/android/update-binary META-INF/com/google/android/updater-script tools/collect_crash.sh tools/safemode.sh tools/fix_metamodule.sh'''.split()
VERSION='socfreqd 2.6 R3 Down Only'
APP='soc_freqcap.apk'
BIN=['socfreqd','ktufps']

def digest(data):return hashlib.sha256(data).hexdigest()
def mode(p):return 0o755 if p.endswith(('.sh','/update-binary')) or p in BIN else 0o644

def elf(b):
    assert b[:7]==b'\x7fELF\x02\x01\x01' and struct.unpack_from('<HH',b,16)==(2,183)
    offset=struct.unpack_from('<Q',b,32)[0]; size,n=struct.unpack_from('<HH',b,54)
    assert size==56 and 0<n<=64
    ph=[struct.unpack_from('<IIQQQQQQ',b,offset+i*size) for i in range(n)]
    assert not any(p[0] in (2,3) for p in ph)
    assert any(p[0]==1 and p[1]&1 for p in ph)
    for p in ph:
        if p[0] in (1,7):assert p[-1]>=(16384 if p[0]==1 else 64) and (p[2]-p[3])%p[-1]==0

def check(items):
    assert set(TOP+BIN+['scripts/install_app.sh','scripts/deep_sleep.sh','scripts/hotinstall.sh','scripts/kin_profiles.sh','scripts/kin_strategy.sh','scripts/soc_preset.sh','adapt/sm8850.conf','adapt/_generic.conf','licenses/ktufps/COPYING'])<=items.keys()
    assert sum(p.startswith('adapt/') for p in items)==30
    assert all((p in TOP+BIN+[APP,'payload.sha256'] or p.startswith(('scripts/','adapt/','licenses/ktufps/'))) and not any(v in p for v in ('..','\\',':','//')) and not p.startswith('/') for p in items)
    assert all(b for b in items.values())
    assert all(b'\r' not in b for p,b in items.items() if p.endswith(('.sh','.prop','update-binary')))
    prop=dict(s.split('=',1) for s in items['module.prop'].decode().splitlines() if s)
    assert prop['id']=='soc_freqcap' and (prop['versionCode'],prop['version'])==('2601219','V2.6 R3')
    assert all(v in items['socfreqd'] for v in (b'cpu_downonly=1',b'cpu_control=',b'min_control=system',b'cpu_min_khz_',b'cpu_max_khz_',b'cpu_cur_khz_',b'cpu_goal_',b'cap_events=',b'cpu_frequency_limits'))
    assert b'cpu_system=1' not in items['socfreqd'] and b'cap_event_count' in items['api.sh']
    assert b'cpu_control' in items['api.sh'] and b'min_control' in items['api.sh']
    assert items['META-INF/com/google/android/updater-script'].strip()==b'#MAGISK'
    for p in BIN:elf(items[p])
    assert b'cap_only=1' in items['socfreqd'] and b'sched_high_perf_cluster_freq_cap' in items['socfreqd']
    assert b'pm uninstall' not in items['uninstall.sh'] and b'\n    chmod ' not in items['uninstall.sh']
    assert b'scripts/install_app.sh' in items['customize.sh'] and b'.apk_pending' in items['service.sh']

def archive(items):
    buf=io.BytesIO()
    with zipfile.ZipFile(buf,'w') as z:
        for name,data in sorted(items.items()):
            info=zipfile.ZipInfo(name,(2026,12,19,0,0,0));info.create_system=3
            info.external_attr=(stat.S_IFREG|mode(name))<<16
            z.writestr(info,data,compress_type=zipfile.ZIP_DEFLATED,compresslevel=9)
    with zipfile.ZipFile(buf) as z:
        assert not z.testzip() and sorted(items)==z.namelist()
        for i in z.infolist():
            assert z.read(i)==items[i.filename] and (i.external_attr>>16)==stat.S_IFREG|mode(i.filename)
    return buf.getvalue()

def stage():
    items={p:Path(p).read_bytes() for p in TOP}
    for folder in ('scripts','adapt'):
        for p in Path(folder).iterdir():
            if p.is_file() and p.suffix in ('.sh','.txt','.conf'):items[p.as_posix()]=p.read_bytes()
    for p in BIN:items[p]=Path('candidate',p).read_bytes()
    items['licenses/ktufps/COPYING']=Path('native/ktufps/COPYING').read_bytes()
    check(items)
    for p in items:
        if p.endswith(('.sh','update-binary')):subprocess.run(['bash','-n',p],check=True)
    # Do not distribute an installable module without its APK. The installer rejects this stage.
    body=archive(items);Path('candidate/payload.bin').write_bytes(body)
    Path('out/payload.json').write_text(json.dumps({k:digest(v) for k,v in items.items()},indent=2))
    print('STAGE',len(items),len(body),digest(body))

def seal(payload,apk,sdk,dest,*,compact_mode=False):
    sys.path.insert(0,str(Path(__file__).resolve().parent.parent/'signing'))
    from verify import verify
    verify(apk,sdk,'26016','2.6.11')
    with zipfile.ZipFile(payload) as z:
        assert not z.testzip() and len(set(z.namelist()))==len(z.namelist())
        items={p:z.read(p) for p in z.namelist()}
    check(items);assert APP not in items
    items[APP]=apk.read_bytes()
    # Managers may strip META-INF or normalize module.prop/customize.sh during dispatch.
    rows=[digest(b)+'  '+n+'\n' for n,b in sorted(items.items()) if not n.startswith('META-INF/') and n not in ('module.prop','customize.sh')]
    items['payload.sha256']=''.join(rows).encode('ascii')
    zip_bytes=archive(items);assert archive(items)==zip_bytes
    with zipfile.ZipFile(io.BytesIO(zip_bytes)) as z:
        assert z.read(APP)==apk.read_bytes() and not z.testzip()
        for line in z.read('payload.sha256').decode('ascii').splitlines():
            sha,path=line.split('  ');assert digest(z.read(path))==sha
    if compact_mode:
        # Only compact the verified APK/payload from this invocation. The
        # standalone historical 26016 converter retains its own hard pins.
        from compact import compact, PIN, manifest
        pins={p:digest(items[p]) for p in PIN}
        slim=compact(items,pins)
        assert all(slim[p]==items[p] for p in pins) and manifest(slim)==slim['payload.sha256']
        zip_bytes=archive(slim)
        assert archive(compact(items,pins))==zip_bytes
        items=slim
    dest.write_bytes(zip_bytes)
    print('BUNDLE',len(items),len(zip_bytes),digest(zip_bytes))

if __name__=='__main__':
    if sys.argv[1:] == ['stage']:stage()
    else:
        mode_flag=sys.argv[1:2]==['--compact']
        seal(*(Path(a) for a in sys.argv[2 if mode_flag else 1:]),compact_mode=mode_flag)
