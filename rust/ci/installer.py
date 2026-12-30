# SPDX-License-Identifier: PolyForm-Noncommercial-1.0.0
"""Run the actual installer with isolated data, fake PM, and the Android ELF under qemu."""
from pathlib import Path
import os, tempfile, subprocess, zipfile, shutil, hashlib
from bundle import digest, elf, check_prop, VERSION_GUARD
import sys, json

# Only the preview matching the current pinned module and daemon may run.
assert sys.argv[1:] == ['--preview']
assert os.environ.get('GITHUB_ACTIONS') == 'true' and os.geteuid() != 0 and __debug__
lab = Path('out/r4/flash')
def verified(path, want):
    b = path.read_bytes()
    assert digest(b) == want, path
    elf(b)
    return b
tested=verified(lab/'socfreqd',(lab/'preview.sha256').read_text().split()[0])
assert b'sched_high_perf_cluster_freq_cap' not in tested
assert all(key in tested for key in (b'cpu_downonly=1',b'min_control=system',b'cpu_frequency_limits',b'cap_events=',b'soc-walt.saved'))
assert tested == Path('candidate/socfreqd').read_bytes()
print('Rust-only preview in disposable installer; sha256='+digest(tested))

with tempfile.TemporaryDirectory() as tmp:
    root=Path(tmp); data=root/'data/adb/soc_freqcap'; mod=root/'data/adb/modules_update/soc_freqcap'
    bin=root/'bin';bin.mkdir()
    def stub(name,body):
        p=bin/name;p.write_text('#!/bin/sh\n'+body+'\n');p.chmod(0o755)
    stub('getprop','case "$1" in ro.soc.model) echo SM8850;; ro.build.version.sdk) echo 37;; sys.boot_completed) echo "$BOOT";; esac')
    stub('pm','[ "$1" = list ] && echo package:com.example.test')
    stub('cmd','''case "$2" in
        install-create) echo 'Success: created install session [23]' ;;
        install-write) if [ "$7" = - ];then cat > "$ROOT/written";else cp "$7" "$ROOT/written";fi; echo Success ;;
        install-commit) echo "$COMMIT" ;;
        install-abandon) echo abandoned >> "$ROOT/abort" ;;
        *) exit 7;; esac''')
    testnode=root/'sys/devices/system/cpu/cpufreq/policy0/cpuinfo_max_freq'
    testnode.parent.mkdir(parents=True);testnode.write_text('3628800')
    (root/'data/local/tmp').mkdir(parents=True)
    apk=b'PK\x03\x04simulation-only'
    def prepare():
        if mod.exists():shutil.rmtree(mod)
        with zipfile.ZipFile('candidate/r4-preview.bin') as z:
            assert len(z.namelist())==62 and 'scripts/thread_profile.conf' in z.namelist() and not z.testzip()
            assert all(p in z.namelist() for p in ['socfreqd','scripts/ai_workload.sh','scripts/kin_strategy.sh'])
            z.extractall(mod)
        # Only the disposable copy is rewritten. No device or production path is run.
        assert (mod/'socfreqd').read_bytes()==tested
        check_prop((mod/'module.prop').read_bytes())
        assert VERSION_GUARD in (mod/'customize.sh').read_text()
        (mod/'socfreqd').rename(mod/'arm.elf');(mod/'arm.elf').chmod(0o755)
        assert (mod/'arm.elf').read_bytes() == tested
        (mod/'socfreqd').write_text('#!/bin/sh\n[ "$1" = version ] || exit 80\nexec qemu-aarch64 "${0%/*}/arm.elf" version\n')
        for name in ['customize.sh','scripts/install_app.sh']:
            p=mod/name;s=p.read_text().replace('/data/',tmp+'/data/').replace('/sys/devices/',tmp+'/sys/devices/');p.write_text(s)
        (mod/'soc_freqcap.apk').write_bytes(apk)
        (mod/'payload.sha256').write_text(''.join(f'{digest(p.read_bytes())}  {p.relative_to(mod)}\n' for p in sorted(mod.rglob('*')) if p.is_file()))
    def run(boot,entry='customize',commit='Success',rc=0):
        env=dict(os.environ,PATH=str(bin)+':'+os.environ['PATH'],ROOT=tmp,MODPATH=str(mod),BOOT=str(boot),COMMIT=commit)
        init='''ui_print(){ echo "$@"; }; abort(){ echo "ABORT $*";exit 9; }; set_perm_recursive(){ :; }; set_perm(){ chmod "$4" "$1"; }; . "$MODPATH/customize.sh"'''
        cmd=init if entry=='customize' else 'sh "$MODPATH/scripts/install_app.sh" "$MODPATH"'
        proc=subprocess.run(['bash','-c',cmd],cwd=root,env=env,capture_output=True,text=True,timeout=30)
        assert proc.returncode==rc,(entry,proc.returncode,proc.stdout[-600:],proc.stderr[-300:])
        assert (mod/'arm.elf').read_bytes()==tested, 'ELF identity changed in installer'
        return proc.stdout
    prepare();(mod/'module.prop').write_bytes((mod/'module.prop').read_bytes()+b'versionCode=0\n')
    assert '预览版模块标识不匹配' in run(1,rc=9) and not data.exists()
    prepare();(mod/'socfreqd').write_text('#!/bin/sh\necho wrong-version\n')
    (mod/'payload.sha256').write_text(''.join(f'{digest(p.read_bytes())}  {p.relative_to(mod)}\n' for p in sorted(mod.rglob('*')) if p.is_file() and p.name!='payload.sha256'))
    assert 'ARM64 守护无法启动' in run(1,rc=9) and not data.exists()
    prepare();(mod/'soc_freqcap.apk').write_bytes(apk+b'bad');run(1,rc=9);assert not data.exists()
    prepare();other=root/'data/adb/modules/powerd_freqcap';other.mkdir(parents=True);run(1,rc=9);assert not data.exists()
    (other/'disable').touch();run(0);assert (mod/'.apk_pending').is_file() and (data/'socfreq.conf').is_file()
    run(1,'app');assert not (mod/'.apk_pending').exists() and (root/'written').read_bytes()==apk
    cfg=data/'socfreq.conf';cfg.write_text('STRATEGY=cap\nCPU_PCT_BIG=58\nGPU_PCT=40\n');prepare();run(1)
    assert 'CPU_PCT_BIG=58\n' in cfg.read_text() and 'GPU_PCT=40\n' in cfg.read_text() and not (mod/'.apk_pending').exists()
    run(1,'app','Failure [INSTALL_FAILED_UPDATE_INCOMPATIBLE]',1);assert not (mod/'.apk_pending').exists()
    run(1,'app','Failure [INSTALL_FAILED_VERSION_DOWNGRADE]',1);assert not (mod/'.apk_pending').exists()
    run(1,'app','Failure [transient]',1);assert (mod/'.apk_pending').exists()
    print('PASS installer: tamper refusal, KTU conflict, disabled KTU, cold boot defer, retry, upgrade retention, PM signature and downgrade refusal, transient pending; simulated PM, QEMU ELF')
    # A legacy kernel-only journal is not proof of a failed handback.
    # Preserve it and the user's pause until a verified subsequent boot.
    old = data/'run/nodes.saved'
    old.write_text('fixture-only\n'); (data/'pause').touch()
    prepare(); run(1)
    assert old.read_text()=='fixture-only\n' and (data/'pause').exists()
    assert (mod/'.sfc-upgrade-boot').read_text().strip()==Path('/proc/sys/kernel/random/boot_id').read_text().strip()
    print('PASS legacy upgrade staged; journal and pause retained')
