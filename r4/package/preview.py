# SPDX-License-Identifier: PolyForm-Noncommercial-1.0.0
"""Create a separate, non-installable staging archive for the R4 preview.
The signed app, compact seeds and checksums are added on the signing host.
This is not rust-anything app lift and must never replace the release job.
"""
from pathlib import Path as P
import io, json, os, subprocess, sys, zipfile
sys.path.insert(0,str(P('rust/ci').resolve()))
from bundle import check, elf, archive, digest

VERSION='socfreqd 2.6 R4 Preview'
NAME='V2.6 R4 Preview'
CODE='2601220'
DESC='Rust 守护测试版：CPU/GPU 超限下压，Min、WALT 由系统管理；仅供测试。'

def update(data,before,after):
    assert data.count(before)==1, before
    return data.replace(before,after)

def preview_prop(b):
    assert digest(b)=='b65579c10049aec81a1a8f7654a3f9b75f5a17eb42902566ed0f4f521d2a9d74'
    rows=b.decode().splitlines()
    values={'version':NAME,'versionCode':CODE,'description':DESC}
    assert len(rows)==7 and {row.split('=',1)[0] for row in rows}==set(values)|{'id','name','author','updateJson'}
    return (''.join(row.split('=',1)[0]+'='+values[row.split('=',1)[0]]+'\n' if row.split('=',1)[0] in values else row+'\n' for row in rows)).encode()

def preview_installer(b):
    s=update(b.decode(),'socfreqd 2.6 R3 Down Only',VERSION)
    s=update(s,'# Validate the payload before touching configuration or installing the APK.', '''# R4: no production cutover. Verify the exact version before any data migration.
ui_print '  V2.6 R4 Preview / 2601220 · Rust 守护测试版，仅供测试。'
ui_print '  整应用迁移验收尚未完成；安装后请重启，请勿热替换。'
grep -Fqx 'versionCode=2601220' "$MODPATH/module.prop" &&
  grep -Fqx 'version=V2.6 R4 Preview' "$MODPATH/module.prop" &&
  grep -Fqx 'id=soc_freqcap' "$MODPATH/module.prop" || abort '预览版模块标识不匹配'
for _legacy in gpu_mtk.saved threads.saved ktune.saved gpu_boost.saved msm.owned.saved soc-walt.saved msm.last uclamp.saved cpuset.saved bigoffline.saved govs.saved nodes.saved; do
  for _old_dir in /data/adb/soc_freqcap/run /dev/soc_freqcap; do
    [ ! -s "$_old_dir/$_legacy" ] || abort '发现旧版待恢复记录，请先用原版完成交权后再安装'
  done
done''')
    s=update(s,'  请核对其他调度模块是否也在控制 GPU 上限，避免冲突','  请核对其他调度模块是否也在控制 CPU/GPU 上限，避免冲突')
    s=update(s,'  日志：/data/adb/soc_freqcap/socfreqd.log','  启动日志：/data/adb/soc_freqcap/service.log')
    return s.encode()

def stage():
    assert os.environ.get('GITHUB_ACTIONS')=='true' and os.geteuid()!=0 and __debug__
    out=P('out/r4/flash')
    with zipfile.ZipFile('candidate/payload.bin') as z:
        assert not z.testzip() and len(z.namelist())==len(set(z.namelist()))==63
        data={name:z.read(name) for name in z.namelist()}
    check(data)
    assert {k:digest(v) for k,v in data.items()}==json.loads(P('out/payload.json').read_text())
    b=(out/'socfreqd').read_bytes();elf(b)
    assert digest(b)==(out/'preview.sha256').read_text().split()[0] and (out/'version.txt').read_text().strip()==VERSION
    assert b!=data['socfreqd'] and b!=P('out/r4/socfreqd-preview').read_bytes()
    assert b'sched_high_perf_cluster_freq_cap' not in b and all(k in b for k in (b'min_control=system',b'cpu_downonly=1',b'cpu_frequency_limits',b'cap_events=',b'soc-walt.saved'))
    audit=json.loads((out/'link-audit.json').read_text());assert not audit['forbidden_symbols'] and not audit['forbidden_objects']
    data.update(socfreqd=b)
    data['module.prop']=preview_prop(data['module.prop'])
    data['customize.sh']=preview_installer(data['customize.sh'])
    assert b'2.6 R3 Down Only' not in data['customize.sh']
    subprocess.run(['bash','-n'],input=data['customize.sh'],check=True)
    payload=archive(data);assert payload==archive(data)
    P('candidate/r4-preview.bin').write_bytes(payload)
    (out/'payload.json').write_text(json.dumps({k:digest(v) for k,v in data.items()},indent=2)+'\n')
    print('PREVIEW ONLY',CODE,len(data),digest(payload))

if __name__=='__main__':stage()
