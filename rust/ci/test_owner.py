#!/usr/bin/env python3
# SPDX-License-Identifier: PolyForm-Noncommercial-1.0.0
"""Offline watchdog/API fixtures. No device binary, real PID, service loop or signal.
Run from the repository root: python3 -B rust/ci/test_owner.py [--shell /bin/bash].
"""
import argparse
import hashlib
import json
import os
from pathlib import Path
import re
import subprocess
import tempfile
import time

import compact

R1 = 'R1.0.2 Next'
OLD_NEXT = 'R1 Next'
PREV = 'R1 Next Preview1'
R3 = '2.6 R4 Preview 3'
R4 = '2.6 R4 Preview 4'
OLD_SHA = '494e316ea52eab43d751492576f664f1970cf3b56bd5657600a4d3f57e7b337f'
MODULE = 'data/adb/modules/soc_freqcap'
DATA = 'data/adb/soc_freqcap'
FRAME = 'dev/soc_freqcap/status'
PIDOF = '''#!/bin/sh
case "$1" in
  socfreqd) cat "$SIM/workers" ;;
  powerd) [ -f "$SIM/power" ] || exit 1; echo 900 ;;
  *) exit 2 ;;
esac
'''
# Only the mock can simulate a worker transition. Record every query and handoff.
BIN = '''#!/bin/sh
set -eu
cd "$SIM"
D=data/adb/soc_freqcap
M=data/adb/modules/soc_freqcap
S=dev/soc_freqcap/status
printf '%s\\n' "$1" >>calls
case "$1" in
  version) [ "$FAULT" != version_fail ] || exit 1; cat version ;;
  monotonic) [ "$FAULT" != stalled_resumed ] || echo 999 >"$D/run/heartbeat"; echo 1000 ;;
  export) echo "alive=$(cat live)"; [ "$FAULT" != contradictory ] || echo alive=0 ;;
  owner-status)
    case "$FAULT" in
      owner_fail) exit 1 ;;
      contradictory) printf 'alive=0\\nalive=1\\n'; exit 0 ;;
      reused) cp other.stat proc/42/stat ;;
      changed_pid) echo 43 >"$D/socfreqd.lock" ;;
      changed_lock) cp "$D/socfreqd.lock" swap; mv swap "$D/socfreqd.lock" ;;
      changed_frame) echo pid=44 >>"$S" ;;
      changed_disk) cp "$M/socfreqd" swap; mv swap "$M/socfreqd" ;;
      changed_exe) cp version swap; mv swap "$M/socfreqd (deleted)" ;;
      changed_pause) touch "$D/pause" ;;
      changed_disable) touch "$M/disable" ;;
      changed_power) touch power ;;
      changed_workers) echo '42 43' >workers ;;
      lost_flock) : >proc/42/fdinfo/3 ;;
    esac
    echo "alive=$(cat live)" ;;
  restart)
    [ -f "$D/.api-write.lock/pid" ] || exit 71
    [ ! -e /proc/self/fd/8 ] && [ ! -e /proc/self/fd/9 ] || exit 72
    [ "$FAULT" != fail_restart ] || { touch "$D/pause"; exit 1; }
    [ "$FAULT" != no_transition ] || exit 0
    echo 84 >"$D/socfreqd.lock"; echo 84 >workers; echo 1 >live; cp next "$S"
    case "$FAULT" in
      post_pause) touch "$D/pause" ;;
      post_competitor) echo '84 85' >workers ;;
      post_power) touch power ;;
      post_version) echo ver=unknown >>"$S" ;;
      post_pid) echo pid=42 >>"$S" ;;
      post_lock) cp "$D/socfreqd.lock" swap; mv swap "$D/socfreqd.lock" ;;
      post_exe) ln -sf "$SIM/version" proc/84/exe ;;
      post_no_flock) : >proc/84/fdinfo/3 ;;
    esac ;;
  *) echo unexpected >>calls; exit 97 ;;
esac
'''


def put(path, text, mode=0o600):
    path.parent.mkdir(parents=True, exist_ok=True)
    path.write_text(text)
    path.chmod(mode)


def frame(pid, version, when=999000):
    return f'snapshot_seq=12\nsnapshot_ms={when}\nver={version}\nstate=normal\npid={pid}\ntick=12\n'


def stat(pid, start):
    return f'{pid} (socfreqd) S ' + '0 ' * 18 + str(start) + ' 0\n'


def render(source, root):
    # No test hooks or configurable proc root in the shipping script.
    return re.sub(r'(?<!\})(?:/proc|/data|/sys|/sdcard|/system|/storage|/dev/soc_freqcap)(?=/|\b)',
                  lambda m: str(root) + m.group(), source)


def scenario(root, api, svc, case, shell):
    module = root / MODULE
    data = root / DATA
    lock = data / 'socfreqd.lock'
    status = root / FRAME
    current = case.startswith('stalled') or case in ('same', 'same_wrong_ver', 'svc_current')
    version = {'from101':'R1.0.1 Next','prev_next': OLD_NEXT, 'old_next_down': OLD_NEXT, 'preview_upgrade': PREV, 'preview_same': PREV, 'preview_downgrade': PREV, 'p3': R3, 'p4': R4, 'p3_to_p4': R3, 'p4_to_p3': R4, 'unknown_old': '2.6 R4 Preview 400',
               'unknown_r1': R1+'0', 'same_wrong_ver': R4, 'legacy_pair': R4}.get(case, R1)
    target = {'to101':'R1.0.1 Next','to_old_next': OLD_NEXT, 'old_next_down': PREV, 'preview_same': PREV, 'preview_downgrade': R4, 'next_downgrade': PREV, 'legacy_pair': R4, 'p3_to_p4': R4, 'p4_to_p3': R3, 'downgrade': R4, 'unknown_disk': R1+'0', 'probe_p4': R4,
              'probe_legacy': '2.6 R3 Down Only'}.get(case, R1)
    put(root/'version', 'socfreqd '+target+'\n')
    put(root/'live', '1\n' if current or case.startswith('probe') or case == 'wrong_alive' else '0\n')
    put(root/'workers', '42 44\n' if case == 'second' else '42\n')
    put(root/'next', frame(84, target))
    put(root/'other.stat', stat(42, 1002))
    put(data/'socfreq.conf', 'STRATEGY=cap\n')
    put(data/'run/heartbeat', '100\n' if case in ('stalled_old','stalled_reuse','stalled_resumed') else '999\n')
    put(data/'games.txt', 'example.game\n')
    put(data/'app_modes.conf', 'example.chat=65:35\n')
    put(root/'dev/soc_freqcap/caps.saved', 'fixture-only\n')
    put(lock, '44\n' if case == 'wrong_lock' else '42\n')
    put(module/'socfreqd', BIN, 0o700)
    put(module/'socfreqd (deleted)', 'unlinked identity placeholder\n')
    for pid in [42,84]:
        proc = root/f'proc/{pid}'
        put(proc/'comm', 'socfreqdX\n' if case=='comm' else 'socfreqd\n')
        put(proc/'stat', stat(pid, 1001 if pid==42 else 2000))
        exe = 'socfreqd' if current or pid==84 else 'socfreqd (deleted)'
        (proc/'exe').symlink_to(root/'version' if case=='wrong_path' else module/exe)
        (proc/'fd').mkdir(); (proc/'fd/3').symlink_to(lock)
        inode = 1 if case=='wrong_flock_inode' else lock.stat().st_ino
        holder = 43 if case=='wrong_flock_pid' else pid
        put(proc/'fdinfo/3', '' if case=='no_flock' else f'lock:\t1: FLOCK ADVISORY WRITE {holder} fe:24:{inode} 0 EOF\n')
    raw = frame(42,version,{'stale':900000,'future':1002000}.get(case,999000))
    raw += {'duplicate_pid':'pid=42\n','duplicate_ver':'ver='+version+'\n', 'malformed':' pid=43\n',
            'oversize':'x'*8192+'\n','duplicate_seq':'snapshot_seq=12\n'}.get(case,'')
    put(status, raw[:-1] if case=='truncated' else raw)
    if case=='pause_link': (data/'pause').symlink_to(data/'absent')
    if case=='lock_link':
        put(data/'other', '42\n');lock.unlink();lock.symlink_to(data/'other')
    if case=='status_link':
        put(root/'other',raw);status.unlink();status.symlink_to(root/'other')
    for k,p in {'pause':data/'pause','disable':module/'disable','remove':module/'remove',
                'safe':data/'safemode','power':root/'power'}.items():
        if case==k: put(p,'')
    tools = root/'tools'; tools.mkdir()
    for t in 'cat awk grep stat chmod mkdir rmdir rm flock cp mv touch ln readlink printf'.split():
        (tools/t).symlink_to('/usr/bin/'+t)
    put(tools/'pidof', PIDOF, 0o700); put(tools/'sleep','#!/bin/sh\nexit 0\n',0o700)
    put(tools/'sh', '#!/bin/sh\nexec '+shell+' "$@"\n',0o700)
    fault = {'probe_conflict':'contradictory','stalled_reuse':'reused'}.get(case,case)
    env = dict(PATH=str(tools), HOME=str(root), TMPDIR=str(root), LC_ALL='C', SIM=str(root), FAULT=fault)
    script = module/'api.sh'; text=render(api,root)
    args=['reconcile_owner','42']
    if case=='extra_arg':args.append('other')
    if case=='bad_pid':args[1]='042'
    if case=='wrong_root':env['SOCFREQ_CONTEXT_ROOT']=str(root)
    if case.startswith('probe'):
        text=text[:text.index('# Kin and all AI mutations')]+'\ndaemon_is 1\nexit $?\n';args=['status']
    if case.startswith('stalled'):args[0]='recover_stalled'
    put(script,text)
    if case.startswith('svc_'):
        # Only the two functions under review, never boot, monitor, or a real start.
        excerpt=svc[svc.index('allowed() {'):svc.index('DS_PID=')]+svc[svc.index('reconcile_stale_owner() {'):svc.index('# 心跳过期')]
        put(root/'caller', 'MODDIR="$SIM/'+MODULE+'"; DAEMON="$MODDIR/socfreqd"; PID=42\nDATA="$SIM/'+DATA+'"; PAUSE="$DATA/pause"; SAFEMODE="$DATA/safemode"\n'+render(excerpt,root)+'\nreconcile_stale_owner 9<&-\nexit $?\n')
        script=root/'caller';args=[]
    guards=[data/'socfreq.conf',data/'games.txt',data/'app_modes.conf',root/'dev/soc_freqcap/caps.saved']
    before=[f.read_bytes() for f in guards];t=time.perf_counter_ns()
    run=subprocess.run([shell,str(script),*args],env=env,cwd=root,stdin=subprocess.DEVNULL,capture_output=True,text=True,timeout=10)
    elapsed=time.perf_counter_ns()-t
    calls=(root/'calls').read_text().splitlines() if (root/'calls').exists() else []
    assert 'unexpected' not in calls and calls.count('restart')<=1 and not (data/'.api-write.lock').exists(), (case, calls, run)
    assert before==[f.read_bytes() for f in guards]
    return dict(rc=run.returncode,stdout=run.stdout,stderr=run.stderr,calls=calls,paused=(data/'pause').exists(),elapsed_ns=elapsed)


CASES = '''same same_wrong_ver from101 to101 p3 p4 r1 prev_next to_old_next old_next_down preview_upgrade preview_same preview_downgrade next_downgrade legacy_pair p3_to_p4 p4_to_p3 downgrade unknown_old unknown_r1 unknown_disk
stale future duplicate_pid duplicate_ver duplicate_seq malformed truncated oversize
no_flock wrong_flock_inode wrong_flock_pid wrong_lock lock_link status_link wrong_path wrong_root comm second power pause pause_link
disable remove safe bad_pid extra_arg version_fail owner_fail contradictory wrong_alive
reused changed_pid changed_lock changed_frame changed_disk changed_exe changed_pause changed_disable
changed_power changed_workers lost_flock fail_restart no_transition post_pause post_competitor post_power
post_version post_pid post_lock post_exe post_no_flock stalled_fresh stalled_old stalled_reuse stalled_resumed
probe_r1 probe_p4 probe_legacy probe_conflict svc_current svc_deleted'''.split()


def verify(case, result):
    calls=result['calls']; count=calls.count('restart');rc=result['rc']
    if case in ('from101','prev_next','r1','p3','p4','legacy_pair','p3_to_p4','preview_upgrade','preview_same'):
        assert (count,rc,result['stdout'])==(1,0,'OK owner 42 -> 84\n') and 'export' not in calls
    elif case=='same': assert (count,rc,result['stdout'])==(0,0,'OK current\n')
    elif case in ('stalled_fresh','stalled_old','stalled_resumed'):assert (count,rc)==(int(case=='stalled_old'),0)
    elif case in ('probe_r1','probe_p4','probe_legacy'):
        assert rc==0 and calls==['version','export' if case=='probe_legacy' else 'owner-status']
    elif case=='svc_current':assert (calls,rc)==([],0)
    elif case=='svc_deleted':assert (count,rc)==(1,2)
    elif case.startswith('post_') or case in ('fail_restart','no_transition'):
        assert count==1 and rc in (7,8) and not result['stdout']
        if case=='fail_restart':assert result['paused']
    else:
        assert count==0 and rc in (1,3,8) and not result['stdout']
        if case in ('pause','changed_pause'):assert result['paused']
    if case not in ('probe_legacy',):assert 'export' not in calls


def main():
    parser=argparse.ArgumentParser();parser.add_argument('--shell',default='/bin/bash');parser.add_argument('--baseline',action='store_true');parser.add_argument('--samples',type=int,default=1);parser.add_argument('--output',type=Path)
    opts=parser.parse_args();os.umask(0o077)
    assert __debug__ and re.fullmatch(r'/[A-Za-z0-9_./-]+',opts.shell) and Path(opts.shell).is_file()
    source=Path('api.sh').read_text();svc=Path('service.sh').read_text()
    if opts.baseline:assert hashlib.sha256(source.encode()).hexdigest()==OLD_SHA
    assert 'mkdir' in source and '/data/adb/modules/soc_freqcap' in source
    results={}
    for kind,api in [('source',source),('compact',compact.api(source))]:
        results[kind]={}
        for case in CASES:
            samples=[]
            for _ in range(opts.samples if case in ('r1','same','probe_r1') else 1):
                with tempfile.TemporaryDirectory(prefix='owner-fixture-') as td:
                    root=Path(td).resolve(); assert root.stat().st_mode & 0o077 == 0
                    r=scenario(root,api,svc,case,opts.shell)
                if not opts.baseline:
                    try:verify(case,r)
                    except AssertionError:print(kind,case,r);raise
                samples.append(r.pop('elapsed_ns'))
            results[kind][case]=dict(**r,ns=samples)
        print(kind,len(CASES),'baseline recorded' if opts.baseline else 'PASS')
    for name in CASES:
        def stable(k):return {key:v for key,v in results[k][name].items() if key!='ns'}
        assert stable('source')==stable('compact'),name
    if opts.output:opts.output.write_text(json.dumps(results,indent=2)+'\n')


if __name__=='__main__':main()
