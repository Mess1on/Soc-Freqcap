# SPDX-License-Identifier: PolyForm-Noncommercial-1.0.0
"""Create a separate, non-installable staging archive for the R4 preview.
The signed app, compact seeds and checksums are added on the signing host.
This is not rust-anything app lift and must never replace the release job.
"""
from pathlib import Path as P
import json, os, subprocess, sys
sys.path.insert(0,str(P('rust/ci').resolve()))
from bundle import check, check_prop, elf, archive, digest, source_items, VERSION, VERSION_GUARD, NAME, CODE, PROP_SHA256

def update(data,before,after):
    assert data.count(before)==1, before
    return data.replace(before,after)

def preview_prop(b):
    check_prop(b)
    return b

def preview_installer(b):
    s=b.decode()
    assert s.count(VERSION_GUARD)==1
    s=update(s,'# Validate the payload before touching configuration or installing the APK.', f'''# R4: verify the exact version before any data migration.
ui_print '  {NAME} / {CODE} · Rust 守护测试版，仅供测试。'
ui_print '  管理器刷入按提示重启；同系列受控热更新须先备份、停止旧守护并确认交权。'
(cd "$MODPATH" && printf '%s  module.prop\\n' '{PROP_SHA256}' | sha256sum -c - >/dev/null 2>&1) || abort '预览版模块标识不匹配'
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
    data=source_items()
    assert len(data)==61 and data['scripts/thread_profile.conf'] and not any(b.startswith(b'\x7fELF') for b in data.values())
    b=(out/'socfreqd').read_bytes();elf(b)
    assert digest(b)==(out/'preview.sha256').read_text().split()[0] and (out/'version.txt').read_text().strip()==VERSION
    assert b==P('candidate/socfreqd').read_bytes()
    assert b'sched_high_perf_cluster_freq_cap' not in b and all(k in b for k in (b'min_control=system',b'cpu_downonly=1',b'cpu_frequency_limits',b'cap_events=',b'soc-walt.saved'))
    audit=json.loads((out/'link-audit.json').read_text());assert not audit['forbidden_symbols'] and not audit['forbidden_objects']
    data.update(socfreqd=b)
    data['module.prop']=preview_prop(data['module.prop'])
    data['customize.sh']=preview_installer(data['customize.sh'])
    assert b'2.6 R3 Down Only' not in data['customize.sh']
    check(data)
    for name,body in data.items():
        if name.endswith(('.sh','/update-binary')):subprocess.run(['bash','-n'],input=body,check=True)
    payload=archive(data);assert payload==archive(data)
    P('candidate/r4-preview.bin').write_bytes(payload)
    (out/'payload.json').write_text(json.dumps({k:digest(v) for k,v in data.items()},indent=2)+'\n')
    print('PREVIEW ONLY',CODE,len(data),digest(payload))

if __name__=='__main__':stage()
