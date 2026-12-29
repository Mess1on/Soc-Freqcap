# SPDX-License-Identifier: PolyForm-Noncommercial-1.0.0
"""Build the unsigned module payload in Linux, seal it with the verified APK on the signing host."""
from pathlib import Path
import hashlib, io, stat, struct

TOP='''module.prop service.sh post-fs-data.sh action.sh api.sh uninstall.sh customize.sh socfreq.conf app_modes.conf app_categories.conf games.txt vendors.txt LICENSE NOTICE.md META-INF/com/google/android/update-binary META-INF/com/google/android/updater-script tools/collect_crash.sh tools/safemode.sh tools/fix_metamodule.sh'''.split()
NAME='R1 Next Preview1'
CODE='2601225'
VERSION='socfreqd '+NAME
PROP_SHA256='b0c7146cd030e6903831d694b9400b898f58215821776ee068d02fa4d18d3207'
VERSION_GUARD=f'''[ "$("$MODPATH/socfreqd" version 2>/dev/null)" = '{VERSION}' ] || abort '''
APP='soc_freqcap.apk'
BIN=['socfreqd']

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

def check_prop(b):
    rows=b.decode().splitlines()
    prop=dict(row.split('=',1) for row in rows)
    assert len(rows)==len(prop)==7 and set(prop)=={'id','name','version','versionCode','author','description','updateJson'}
    assert (prop['id'],prop['version'],prop['versionCode'])==('soc_freqcap',NAME,CODE)
    assert digest(b)==PROP_SHA256, 'module.prop digest mismatch'

def check(items):
    assert set(TOP+BIN+['scripts/install_app.sh','scripts/deep_sleep.sh','scripts/hotinstall.sh','scripts/kin_profiles.sh','scripts/kin_strategy.sh','scripts/soc_preset.sh','adapt/sm8850.conf','adapt/_generic.conf'])<=items.keys()
    assert len(items)==62 and sum(b.startswith(b'\x7fELF') for b in items.values())==1
    assert set(k[8:] for k in items if k.startswith('scripts/'))=={'thread_profile.conf','ai_domain.sh','ai_workload.sh','builtin_labels.txt','builtin_modes.txt','builtin_white.txt','deep_sleep.sh','hotinstall.sh','install_app.sh','kin_profiles.sh','kin_strategy.sh','soc_preset.sh'}
    assert sum(p.startswith('adapt/') for p in items)==30
    assert all((p in TOP+BIN+[APP,'payload.sha256'] or p.startswith(('scripts/','adapt/'))) and not any(v in p for v in ('..','\\',':','//')) and not p.startswith('/') for p in items)
    assert all(b for b in items.values())
    assert all(b'\r' not in b for p,b in items.items() if p.endswith(('.sh','.prop','update-binary')))
    check_prop(items['module.prop'])
    assert all(k in items['socfreqd'] for k in (NAME.encode(), b'standby_enabled=', b'standby_active=', b'FAS_MARGIN_MHZ'))
    assert all(v in items['socfreqd'] for v in (b'cpu_downonly=1',b'cpu_control=',b'min_control=system',b'cpu_min_khz_',b'cpu_max_khz_',b'cpu_cur_khz_',b'cpu_goal_',b'cap_events=',b'cpu_frequency_limits'))
    assert b'cpu_system=1' not in items['socfreqd']
    # A short match arm can compile to immediates. Check actual response strings;
    # the preview smoke test also dispatches the command under QEMU.
    assert all(k in items['socfreqd'] for k in (b'gpu_competitor=', b'safemode=', b'state=unknown\nscreen=on\nsoff=30',
        b'cap_event_count', b'cpu_control', b'min_control', b'fas_tune_api', b'fas_effective'))
    assert items['api.sh'].count(b'"$BIN" api-status "$ROOT"') == 1
    assert items['META-INF/com/google/android/updater-script'].strip()==b'#MAGISK'
    for p in BIN:elf(items[p])
    assert b'cap_only=1' in items['socfreqd'] and b'sched_high_perf_cluster_freq_cap' not in items['socfreqd']
    assert b'kin_tune_axes=1' in items['socfreqd'] and b'kin_fresh=' in items['socfreqd']
    assert items['customize.sh'].count(VERSION_GUARD.encode())==1
    assert b'pm uninstall' not in items['uninstall.sh'] and b'\n    chmod ' not in items['uninstall.sh']
    assert b'scripts/install_app.sh' in items['customize.sh'] and b'.apk_pending' in items['service.sh']

def archive(items):
    import zipfile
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

def source_items():
    items={p:Path(p).read_bytes() for p in TOP}
    for folder in ('scripts','adapt'):
        for p in Path(folder).iterdir():
            if p.is_file() and p.suffix in ('.sh','.txt','.conf'):items[p.as_posix()]=p.read_bytes()
    return items

if __name__=='__main__':
    raise SystemExit('No generic release path. Use r4/package/preview.py and r4/package/seal.py for the preview.')
