#!/usr/bin/env python3
# SPDX-License-Identifier: PolyForm-Noncommercial-1.0.0
"""Offline API contract tests, with synthetic validators and a mock file-tx backend.
Run from the repository root: python3 -B rust/ci/test_aux_tx.py [/bin/bash].
No daemon, device, or Android system commands are used.
"""
import base64
import hashlib
import os
from pathlib import Path
import subprocess
import sys
import tempfile

import compact
from test_owner import render, put

MOCK = r'''#!/bin/sh
set -eu
D=$SOCFREQ_DATA_DIR
log() { printf '%s\n' "$*" >>"$SIM/events"; }
fail() { echo "E/$1" >&2; exit "$2"; }
case "$1" in
  file-tx)
    [ -f "$D/.api-write.lock/pid" ] && [ -d /proc/self/fd/8 ] || fail LOCK 90
    case "$3" in
      fas) t=$D/fas_excluded.txt ;;
      rules) t=$D/thread_rules.conf ;;
      profile) t=$D/thread_profile.conf ;;
      sleep) t=$D/dsleep.conf ;;
      *) fail KIND 91 ;;
    esac
    [ ! -L "$t" ] || fail WRITE 5
    expected=absent
    if [ -f "$t" ]; then expected=$(stat -c '%d:%i:%s:%y' "$t" | tr ' ' _); fi
    if [ "$2" = stamp ]; then
      [ "$FAULT" != stamp ] || fail WRITE 5
      echo "$expected"; exit 0
    fi
    [ "$4" = "$expected" ] && [ "$FAULT" != stale ] || fail STALE 8
    log "$2 $3"
    [ "$FAULT" != write ] || fail WRITE 5
    case "$2:$3" in
      remove:profile) rm -f "$t" ;;
      put:*) cat >"$SIM/next"; mv "$SIM/next" "$t" ;;
      *) fail COMMAND 92 ;;
    esac
    [ "$FAULT" != verify ] || fail VERIFY 6 ;;
  thread-rules-check|thread-profile-check)
    cat >/dev/null; [ "$FAULT" != invalid ] ;;
  control)
    [ "$2" = sleep-edit ] || fail CONTROL 93
    [ "$FAULT" != partial ] || { echo 'enable=1'; exit 1; }
    case "$3" in
      enable) sed '/^enable=/d'; echo "enable=$4" ;;
      caps) sed '/^sleep_caps=/d'; echo "sleep_caps=$4" ;;
    esac ;;
  *) fail BIN 94 ;;
esac
'''
PM = '''#!/bin/sh
printf 'package:a.game\\npackage:b.app\\npackage:c.app\\npackage:d.app\\n'
[ "$FAULT" != pm ]
'''
TIMEOUT = '''#!/bin/sh
printf '%s\\n' "$*" >>"$SIM/events"
'''


def digest(raw):
    return hashlib.sha256(raw).hexdigest()


def suite(root, script, shell):
    data = root/'data/adb/soc_freqcap'
    mod = root/'module'
    api = mod/'api.sh'
    put(api, render(script, root))
    put(mod/'socfreqd', MOCK, 0o700)
    put(root/'pm', PM, 0o700)
    put(root/'timeout', TIMEOUT, 0o700)
    put(data/'socfreq.conf', 'STRATEGY=cap\n')
    put(data/'games.txt', 'a.game\n')
    put(data/'pause', '1\n')
    put(data/'defaults/app_categories.conf', 'video=b.app\nsocial=c.app\ngame=d.app\n')
    put(mod/'scripts/builtin_white.txt', 'b.app # app\nb.app\nx.missing\n')
    default = mod/'scripts/thread_profile.conf'
    put(default, 'default\n')
    profile = data/'thread_profile.conf'
    rules = data/'thread_rules.conf'
    sleep = data/'dsleep.conf'
    fas = data/'fas_excluded.txt'
    events = root/'events'
    n = 0

    def run(*args, out='', err='', rc=0, fault='', calls=()):
        nonlocal n
        put(events, '')
        env = dict(PATH=f'{root}:/usr/bin:/bin', SIM=str(root), TMPDIR=str(root),
                   SOCFREQ_DATA_DIR=str(data), FAULT=fault, LC_ALL='C')
        r = subprocess.run([shell, api, *args], env=env, text=True, capture_output=True,
                           stdin=subprocess.DEVNULL, timeout=10)
        got = (r.returncode, r.stdout, r.stderr, events.read_text().splitlines())
        want = (rc, out, 'E/'+err+'\n' if err else '', list(calls))
        assert got == want, (args, got, want)
        assert not list(data.glob('.*')), list(data.glob('.*'))
        assert default.read_bytes() == b'default\n'
        n += 1

    run('fas_game', 'a.game', '0', out='OK a.game=0\n', calls=['put fas'])
    assert fas.read_bytes() == b'a.game\n'
    run('fas_game', 'a.game', '0', out='OK a.game=0\n')
    run('fas_game', 'a.game', '1', fault='pm', rc=8, err='NO_PM')
    run('fas_game', 'a.game', '1', fault='verify', rc=6, err='VERIFY', calls=['put fas'])
    assert fas.read_bytes() == b''
    put(fas, 'x.old\nx.old\n')
    run('fas_game', 'a.game', '0', err='BAD_EXCLUDED', rc=1)
    put(fas, 'x.old\n')
    run('fas_game', 'a.game', '0', out='OK a.game=0\n', calls=['put fas'])
    assert fas.read_bytes() == b'x.old\na.game\n'
    run('thread_rules_set', digest(b''), 'abc', out='OK 1\n', calls=['put rules'])
    assert rules.read_bytes() == b'abc\n'
    run('thread_rules_set', digest(b''), rc=8, err='STALE')
    run('thread_rules_set', digest(b'abc\n'), 'bad', fault='invalid', rc=5, err='RULES')
    run('thread_rules_set', digest(b'abc\n'), fault='stale', rc=8, err='STALE')
    run('thread_rules_set', digest(b'abc\n'), out='OK 0\n', calls=['put rules'])
    assert rules.read_bytes() == b''
    h = digest(default.read_bytes())
    raw = b'custom\n\n'
    encoded = base64.b64encode(raw).decode()
    run('thread_profile_reset', h, out='OK\n', calls=['remove profile'])
    run('thread_profile_set', h, encoded[:3], encoded[3:], out='OK\n', calls=['put profile'])
    assert profile.read_bytes() == raw
    run('thread_profile_reset', h, rc=8, err='STALE')
    run('thread_profile_reset', digest(raw), fault='write', rc=5, err='WRITE', calls=['remove profile'])
    assert profile.read_bytes() == raw
    run('thread_profile_reset', digest(raw), fault='verify', rc=6, err='VERIFY', calls=['remove profile'])
    assert not profile.exists()
    run('ds_set', 'caps', 'auto', rc=8, err='DISABLED')
    run('ds_set', 'enable', '0', fault='partial', rc=7, err='BAD_KV')
    run('ds_set', 'enable', '0', fault='write', rc=5, err='WRITE', calls=['put sleep'])
    assert not sleep.exists()
    run('ds_state', fault='verify', rc=6, err='VERIFY', calls=['put sleep'])
    assert b'sleep_caps=auto\n' in sleep.read_bytes()
    put(sleep, 'enable=1\nwhite=a.game\n')
    run('ds_set', 'enable', '1', out='OK enable=1\n', calls=['put sleep'])
    assert sleep.read_bytes() == b'white=a.game\nenable=1\n'
    run('ds_set', 'caps', 'auto', out='OK caps=auto\n', calls=['put sleep'])
    assert sleep.read_bytes() == b'white=a.game\nenable=1\nsleep_caps=auto\n'
    run('ds_set', 'enable', '0', fault='stamp', rc=5, err='WRITE')
    original = b'enable=1\r\nsleep_ca\rps=auto\r\nwhite=a.game\r\n# end'
    sleep.write_bytes(original)
    run('ds_white_add', 'a.game', out='DUP a.game\n')
    run('ds_white_del', 'b.app', out='MISS b.app\n')
    run('ds_seed_builtin', fault='pm', rc=8, err='NO_PM')
    assert sleep.read_bytes() == original
    sync = '2 dumpsys deviceidle whitelist '
    run('ds_seed_builtin', out='OK 2\n', calls=['put sleep', sync+'+b.app', sync+'+c.app'])
    assert sleep.read_bytes() == original+b'\nwhite=b.app\nwhite=c.app\n'
    run('ds_seed_builtin', out='OK 0\n')
    run('ds_white_del', 'a.game', out='OK a.game\n',
        calls=['put sleep', sync+'-a.game', '2 cmd deviceidle whitelist -a.game'])
    assert sleep.read_bytes() == original.replace(b'white=a.game\r\n', b'')+b'\nwhite=b.app\nwhite=c.app\n'
    run('ds_white_add', 'a.game', fault='verify', rc=6, err='VERIFY', calls=['put sleep'])
    assert sleep.read_bytes().endswith(b'white=a.game\n')
    sleep.unlink()
    run('ds_white_add', 'a.game', out='OK a.game\n',
        calls=['put sleep', sync+'+a.game', '2 cmd deviceidle whitelist +a.game'])
    assert sleep.read_bytes().endswith(b'white=a.game\n')
    sleep.unlink()
    sleep.symlink_to(default)
    run('ds_white_add', 'a.game', rc=5, err='WRITE')
    return n


if __name__ == '__main__':
    os.umask(0o077)
    source = Path('api.sh').read_text()
    shell = sys.argv[1] if len(sys.argv) > 1 else '/bin/bash'
    for name, script in [('source', source), ('compact', compact.api(source))]:
        with tempfile.TemporaryDirectory() as tmp:
            print(name, suite(Path(tmp), script, shell), 'passed')
