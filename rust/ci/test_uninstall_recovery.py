# SPDX-License-Identifier: PolyForm-Noncommercial-1.0.0
"""Run only redirected uninstall/legacy recovery functions, with all RPCs mocked."""
import os
from pathlib import Path
import subprocess
import tempfile
from test_owner import render, put

BOOT='11111111-2222-3333-4444-555555555555'
MOCK=r'''
# No live probes or signals. Even an unexpected command is recorded.
forbidden(){ echo unsafe >>"$SIM/actions"; return 98; }
kill(){ forbidden; }; settings(){ forbidden; }; pm(){ forbidden; }; dumpsys(){ forbidden; }
log_ds(){ :; }; sleep(){ :; }; ds_boot_id(){ echo 11111111-2222-3333-4444-555555555555; }
ds_freeze_probe(){ ds_freeze_group=''; }; ds_freeze_thaw_all(){ echo legacy-thaw >>"$SIM/actions"; }
ds_force_state(){ cat "$SIM/force"; }
timeout(){
    case "$*" in
        '2 cmd deviceidle unforce'|'2 dumpsys deviceidle unforce')
            echo unforce >>"$SIM/actions"
            if [ "$FAULT" != stuck ];then echo false >"$SIM/force";fi ;;
        '2 cmd deviceidle whitelist -example.temp'|'2 dumpsys deviceidle whitelist -example.temp')
            echo del-temp >>"$SIM/actions" ;;
        *) forbidden ;;
    esac
}
cmd(){
    case "$*" in
        'appops set example.temp WAKE_LOCK allow'|'appops set example.temp RUN_IN_BACKGROUND default')
            echo restore-op >>"$SIM/actions" ;;
        'appops get example.temp WAKE_LOCK') echo 'WAKE_LOCK: allow' ;;
        'appops get example.temp RUN_IN_BACKGROUND') echo 'RUN_IN_BACKGROUND: default' ;;
        *) forbidden ;;
    esac
}
'''
DAEMON='''#!/bin/bash
if [ "$1" = sleep-stop ]; then
  . "$SIM/reference" || exit 98
  ds_conf_load
  ds_snap_restore_if_any
  exit $?
fi
[ "$1" = uninstall ] || exit 98
echo uninstall >>"$SIM/actions"
[ "$FAULT" != daemon_error ]
'''


def main():
    assert __debug__
    os.umask(0o077)
    worker=Path('scripts/deep_sleep.sh').read_text().split('\ncase "${0##*/}" in')[0]
    uninstall=Path('uninstall.sh').read_text()
    assert '"$MODDIR/socfreqd" sleep-stop' in uninstall and '"$MODDIR/socfreqd" uninstall' in uninstall
    reference=Path('rust/ci/sleep_reference.sh').read_text().split('\ncase "${0##*/}" in')[0]
    for fault in ['normal','foreign','oldboot','stuck','pending','daemon_error','missing_boot','duplicate_boot','duplicate_flag']:
        with tempfile.TemporaryDirectory(prefix='sfc-uninstall-') as t:
            root=Path(t).resolve();module=root/'data/adb/modules/soc_freqcap';data=root/'data/adb/soc_freqcap'
            put(module/'scripts/deep_sleep.sh',render(worker,root)+'\n'+MOCK)
            # The mock uses the frozen reference for expected legacy RPCs;
            # Rust retry and readback paths run separately in sleep::replay.
            put(root/'reference',render(reference,root)+'\n'+MOCK)
            put(module/'socfreqd',DAEMON,0o700)
            # Never load a production process list or send a signal, including stale PID cases.
            script=module/'uninstall.sh';put(script,'kill(){ exit 99; }\n'+render(uninstall,root))
            put(data/'run/dsleep.pid','4242\n');put(root/'proc/4242/cmdline','sh\0other_worker.sh\0')
            put(root/'force','true\n');put(root/'actions','')
            put(data/'dsleep.conf','enable=1\nwhite=example.keep\n');put(data/'socfreq.conf','STRATEGY=cap\n');put(data/'games.txt','example.game\n')
            put(data/'run/ds_idle','synthetic\n');put(data/'run/ops.saved','example.temp|allow\n');put(data/'run/ds_appops.saved','example.temp|RUN_IN_BACKGROUND|default\n')
            snap='added=example.keep\nadded=example.temp\n'+('dozed=0\n' if fault=='foreign' else 'dozed=1\nboot='+('other-boot' if fault=='oldboot' else BOOT)+'\n')
            ambiguous=fault in ('missing_boot','duplicate_boot','duplicate_flag')
            if fault=='missing_boot':snap=snap.split('boot=')[0]
            if fault=='duplicate_boot':snap+='boot='+BOOT+'\n'
            if fault=='duplicate_flag':snap+='dozed=0\n'
            put(data/'ds_snap.conf',snap);ledger=root/'dev/soc_freqcap/caps.saved'
            if fault=='pending':put(ledger,'held\n')
            before=[p.read_bytes() for p in [data/'dsleep.conf',data/'socfreq.conf',data/'games.txt']]
            env=dict(PATH='/bin:/usr/bin',SIM=t,HOME=t,TMPDIR=t,LC_ALL='C',SOCFREQ_DATA_DIR=str(data),FAULT=fault)
            a=subprocess.run(['/bin/bash',script],env=env,cwd=t,capture_output=True,timeout=12)
            actions=(root/'actions').read_text().splitlines();assert a.returncode==int(ambiguous or fault in ['pending','daemon_error','stuck']),(fault,a)
            assert 'unsafe' not in actions and actions.count('uninstall')==1 and actions.count('restore-op')==2,(fault,actions)
            assert actions.count('del-temp')==(0 if ambiguous else 2) and actions.count('unforce')== (0 if ambiguous or fault in ('foreign','oldboot') else 2 if fault=='stuck' else 1),(fault,actions)
            assert not any((data/'run'/f).exists() for f in ['ds_idle','ops.saved','ds_appops.saved'])
            assert (data/'ds_snap.conf').exists()==(ambiguous or fault=='stuck')
            if ambiguous:assert (data/'ds_snap.conf').read_text()==snap
            if fault=='stuck':assert (data/'ds_snap.conf').read_text()==f'dozed=1\nboot={BOOT}\n'
            if fault=='pending':assert ledger.read_text()=='held\n'
            assert before==[p.read_bytes() for p in [data/'dsleep.conf',data/'socfreq.conf',data/'games.txt']]
            print(fault,'rc',a.returncode,'snapshot retained',ambiguous or fault=='stuck','unforce calls',actions.count('unforce'))

if __name__=='__main__':main()
