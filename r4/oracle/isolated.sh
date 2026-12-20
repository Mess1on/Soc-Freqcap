#!/usr/bin/env bash
# Compare programs on the same clock samples, never on two successive reads
# of the runner's live CPU. Only the private mount namespace sees the view;
# the two programs, Cargo, and rust-anything all run as the normal runner.
set -euo pipefail
[[ ${GITHUB_ACTIONS:-} = true && ${RUNNER_OS:-} = Linux && $EUID != 0 ]]
mkdir -p out/r4
base=/sys/devices/system/cpu/cpufreq
if ! compgen -G "$base/policy[0-9]*/scaling_cur_freq" >/dev/null;then
  echo 'cpufreq unavailable on runner; compare hardware-absent path' | tee out/r4/snapshot.txt
  exec bash rust/ci/r4-review.sh
fi
view=$(mktemp -d "$PWD/build/clock.XXXXXXXX")
python3 - "$base" "$view" <<'PY' | tee out/r4/snapshot.txt
from pathlib import Path
import hashlib,re,sys
src,dst=map(Path,sys.argv[1:]);rows=[]
fields=('scaling_cur_freq','cpuinfo_cur_freq','cpuinfo_max_freq','cpuinfo_min_freq','scaling_max_freq','scaling_min_freq','scaling_governor','related_cpus','affected_cpus','scaling_available_frequencies','scaling_boost_frequencies','boost')
for p in sorted(src.glob('policy[0-9]*')):
    if not re.fullmatch(r'policy[0-9]+',p.name):continue
    d=dst/p.name;d.mkdir(mode=0o755)
    for key in fields:
        try:b=(p/key).read_bytes()
        except (FileNotFoundError,PermissionError):continue
        assert b and len(b)<=16384 and b'\0' not in b
        (d/key).write_bytes(b);(d/key).chmod(0o444)
        rows.append((p.name,key,hashlib.sha256(b).hexdigest()))
    assert (d/'scaling_cur_freq').exists() and (d/'cpuinfo_max_freq').exists()
assert rows
print('Captured fields for exact host and ARM readback',len(rows))
for row in rows: print(*row)
PY
# Only fixed system executables while privileged. Never execute a checked-out
# script before dropping uid/gid. No command/argument from a device dump.
sudo -n /usr/bin/unshare --mount --propagation private /bin/bash -eu -c '
  /usr/bin/mount --bind "$1" /sys/devices/system/cpu/cpufreq
  /usr/bin/mount -o remount,bind,ro,nosuid,noexec,nodev /sys/devices/system/cpu/cpufreq
  exec /usr/bin/setpriv --reuid="$2" --regid="$3" --clear-groups --no-new-privs \
    /usr/bin/env -i HOME="$4" PATH="$5" ANDROID_HOME="$6" GITHUB_ACTIONS=true RUNNER_OS=Linux \
    LANG=C.UTF-8 /bin/bash rust/ci/r4-review.sh
' isolated "$view" "$(id -u)" "$(id -g)" "$HOME" "$PATH" "$ANDROID_HOME"
