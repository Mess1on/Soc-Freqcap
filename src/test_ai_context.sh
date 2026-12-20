#!/bin/sh
# SPDX-License-Identifier: PolyForm-Noncommercial-1.0.0
set -eu
ROOT=$(CDPATH= cd -- "$(dirname -- "$0")/.." && pwd)
T=$(mktemp -d)
trap 'rm -rf -- "$T"' EXIT
export SOCFREQ_DATA_DIR="$T/data" SOCFREQ_CONTEXT_ROOT="$T/device"
export PATH="$T/bin:$PATH"
D=$SOCFREQ_DATA_DIR H=$SOCFREQ_CONTEXT_ROOT
C=$D/socfreq.conf S=$D/ai_app_caps.conf K=$D/ai_app_caps_cap.conf
CPU=$H/sys/devices/system/cpu/cpufreq
KG=$H/sys/class/kgsl/kgsl-3d0 MALI=$H/sys/class/devfreq/13000000.mali
mkdir -p "$T/bin" "$D" "$H/proc" "$CPU/policy0" "$CPU/policy4" "$KG/devfreq" "$MALI"
cat > "$T/bin/getprop" <<'EOF'
#!/bin/sh
case "$1" in
  ro.product.model) printf '%s\n' "${FIXTURE_MODEL:-Test Phone (2026)}" ;;
  ro.soc.model) printf '\n' ;;
  ro.board.platform) printf 'sm8750\n' ;;
  ro.build.version.sdk) printf '36\n' ;;
  *) printf 'UNEXPECTED-PROP\n' ;;
esac
EOF
cat > "$T/bin/am" <<'EOF'
#!/bin/sh
[ "$*" = get-current-user ] && printf '11\n'
EOF
cat > "$T/bin/pm" <<'EOF'
#!/bin/sh
[ "$#" -eq 4 ] && [ "$1" = path ] && [ "$2" = --user ] && [ "$3" = 11 ] || exit 9
case "$4" in
  com.test.missing) exit 1 ;;
  com.test.error) echo 'Error: no package'; exit 0 ;;
  com.test.*) echo 'package:/mnt/private-id/base.apk' ;;
  *) exit 1 ;;
esac
EOF
chmod +x "$T/bin/"*
printf 'STRATEGY=smart\nCPU_PCT_BIG=45\nCPU_PCT_LITTLE=51\nGPU_PCT=36\nFSM_ALPHA=10\n' > "$C"
printf 'MemTotal:       12058624 kB\nMemFree:          345678 kB\nprivate=sentinel\n' > "$H/proc/meminfo"
printf '0-2,3 3\n' > "$CPU/policy0/related_cpus"
printf '300000\n' > "$CPU/policy0/cpuinfo_min_freq"
printf '1800000\n' > "$CPU/policy0/cpuinfo_max_freq"
printf '1420000\n' > "$CPU/policy0/scaling_max_freq"
printf '4 5 6 7\n' > "$CPU/policy4/affected_cpus"
printf '500000\n' > "$CPU/policy4/cpuinfo_min_freq"
printf '3000000\n' > "$CPU/policy4/cpuinfo_max_freq"
printf '1800000 900000 700000 600000 500000 800000 1000000 1100000 1200000 1300000 1400000 1500000 1600000 1700000 900000\n' > "$CPU/policy0/scaling_available_frequencies"
printf 'Adreno (TM) 830\n' > "$KG/gpu_model"
printf '1100000000 250000000 600000000 800000000\n' > "$KG/gpu_available_frequencies"
printf '400000000 200000000\n' > "$KG/devfreq/available_frequencies"
printf '600000000\n' > "$KG/devfreq/max_freq"
printf '1000000000 500000000\n' > "$MALI/available_frequencies"
printf '500000000\n' > "$MALI/max_freq"
A() {
  if [ -f "$D/run/status" ]; then TZ=UTC touch -t 202601010000.00 "$D/run/status"; fi
  sh -c 'date(){ case "$1" in +%s) echo 1767225600 ;; *) command date "$@" ;; esac; }; . "$0"' "$ROOT/api.sh" "$@"
}
fail() { printf 'FAIL: %s\n' "$*" >&2; exit 1; }
line() { printf '%s\n' "$out" | rg -qxF -- "$1" || fail "missing $1"; }
notline() { if printf '%s\n' "$out" | rg -q "$1"; then fail "unexpected $1"; fi; }
reject() {
  error=$1; shift
  if out=$(A "$@" 2>&1); then fail "unexpected success: $*"; fi
  line "E/$error"
}
state() {
  out=$(A ai_context "$1")
  token=$(printf '%s\n' "$out" | rg -o '^app_state_token=[0-9a-f]{64}$' | cut -d= -f2)
  [ "${#token}" -eq 64 ] || fail 'missing valid token'
}

# Read-only without an install, and no user or runtime state for a hardware-only call.
orig=$SOCFREQ_DATA_DIR
export SOCFREQ_DATA_DIR="$T/absent"
reject NO_CONF ai_context
reject NO_CONF ai_app_apply
reject NO_CONF ai_cap_apply
[ ! -e "$SOCFREQ_DATA_DIR" ] || fail 'migration ran'
export SOCFREQ_DATA_DIR=$orig
out=$(A ai_context)
line context_version=2
line strategy=smart
line 'device_model=Test Phone (2026)'
line device_soc=sm8750
line android_sdk=36
line ram_mib=11776
line 'cpu_0=4,300000,1800000,1420000,500000:600000:700000:800000:900000:1000000:1200000:1300000:1400000:1500000:1600000:1800000'
line 'cpu_4=4,500000,3000000,0,'
line gpu_kind=kgsl
line 'gpu_model=Adreno (TM) 830'
line gpu_max_mhz=1100
line gpu_cap_mhz=600
line gpu_opps_mhz=250:600:800:1100
notline 'app_|private|UNEXPECTED|MemFree'
[ ! -e "$D/run" ] && [ ! -e "$D/.api-write.lock" ] || fail 'context wrote runtime state'
out=$(FIXTURE_MODEL=$(printf 'X\nleak=bad') A ai_context)
notline 'device_model|leak'
reject BAD_PKG ai_context 'com.test.app:remote'
reject BAD_PKG ai_context 'com..test'
reject NOT_INSTALLED ai_context com.test.missing
reject NOT_INSTALLED ai_context com.test.error

mkdir -p "$D/run"
export SOCFREQ_CONTEXT_FIXTURE_STAMP=1:2:3:4:5
printf 'FSM_BOUNDS=1\nFSM_LEARN=1\nAPP_PROFILE=1\n' >> "$C"
cp "$CPU/policy0/cpuinfo_min_freq" "$CPU/policy0/scaling_min_freq"
cp "$CPU/policy4/cpuinfo_min_freq" "$CPU/policy4/scaling_min_freq"
echo '300000 900000 1420000 1800000' > "$CPU/policy0/scaling_available_frequencies"
echo '500000 1600000 3000000' > "$CPU/policy4/scaling_available_frequencies"
echo 1600000 > "$CPU/policy4/scaling_max_freq"
seed=$T/seed
sed -n '/^frame() {/,/^}/p' "$ROOT/src/test_kin_protocol.sh" > "$seed"
. "$seed"
active_frame() (
  S=$D/run/status; frame "$1"
  sed -i 's/^kin_cpu0=.*/kin_cpu0=0,300000,1800000,1420000,1420000,0,0,0/;s/^kin_cpu1=.*/kin_cpu1=4,500000,3000000,1600000,1600000,0,0,0/;s/^gpu_cap=.*/gpu_cap=600000000,600000000,600000000,2,0/' "$S"
)
active_frame 1
printf ' com.test.game \r\ncom.test.toolong\n' > "$D/games.txt"
printf 'video=com.test.game\nvideo=com.test.app\n TOOL = com.test.tool\r\nreading=com.test.ap\n' > "$D/app_categories.conf"
printf 'com.test.app2=full\ncom.test.app = 50 / 55 : 60 # local comment\ncom.test.manual=KEEP\ncom.test.manual2=FULL\ncom.test.manual3=SOFF\n' > "$D/app_modes.conf"
printf '# leave CRLF\r\ncom.test.other=51:52:53\r\n\r\n# retain missing LF' > "$T/original"
cp "$T/original" "$S"
sha256sum "$C" "$D/games.txt" "$D/app_modes.conf" "$D/app_categories.conf" > "$T/protected"
state com.test.app
line app_category=video
line app_mode=custom
line app_caps=0:0:0
notline 'local comment|/mnt/|50/55:60'
first=$token
state com.test.tool; line app_category=tool
state com.test.game; line app_category=game
reject AI_POLICY ai_app_apply com.test.game smart "$token" 0:0:0
for p in com.test.manual com.test.manual2 com.test.manual3; do
  state "$p"
  reject AI_POLICY ai_app_apply "$p" smart "$token" 35:0:0
 done
for caps in 34:50:30 35:34:30 35:50:29 035:50:30 35:0:100:0 35::0; do
  reject RANGE ai_app_apply com.test.app smart "$first" "$caps"
 done
reject AI_STALE ai_app_apply com.test.other smart "$first" 35:0:0
reject AI_MODE ai_app_apply com.test.app cap "$first" 35:0:0
reject AI_CPU ai_app_apply com.test.app smart "$first" 35:100:30
sed -i '/^smart_tuning_protocol=/d' "$D/run/status"
reject AI_INACTIVE ai_app_apply com.test.app smart "$first" 0:0:30
cmp -s "$T/original" "$S" || fail 'rejected app edit persisted'
active_frame 1
cp "$T/original" "$T/expect"
printf '\ncom.test.app=0:0:30\n' >> "$T/expect"
out=$(A ai_app_apply com.test.app smart "$first" 0:0:30)
line 'OK com.test.app=0:0:30'
cmp -s "$T/expect" "$S" || fail 'modified unrelated bytes'
reject AI_STALE ai_app_apply com.test.app smart "$first" 0:0:40
state com.test.app; line app_caps=0:0:30
printf 'com.test.app = 55 / 55 : 60\n' >> "$D/app_modes.conf"
reject AI_STALE ai_app_apply com.test.app smart "$token" 0:0:0
state com.test.app
out=$(A ai_app_apply com.test.app smart "$token" 0:0:0)
line 'OK com.test.app=0:0:0'
if rg -q '^com\.test\.app=' "$S"; then fail 'revert did not remove the key'; fi
# Updating an existing line does not introduce newlines into the final comment.
printf '# x\r\ncom.test.app=45:45:45\r\n\r\n# final' > "$S"
state com.test.app
reject AI_CPU ai_app_apply com.test.app smart "$token" 36:45:0
reject AI_CPU ai_app_apply com.test.app smart "$token" 45:0:0
reject AI_CPU ai_app_apply com.test.app smart "$token" 0:0:0
out=$(A ai_app_apply com.test.app smart "$token" 45:45:0)
printf '# x\r\ncom.test.app=45:45:0\r\n\r\n# final' > "$T/expect"
cmp -s "$T/expect" "$S" || fail 'CRLF or trailing bytes changed'

# Compare and commit under the shared lock; one same-snapshot writer wins.
state com.test.app
(A ai_app_apply com.test.app smart "$token" 45:45:40 > "$T/race1" 2>&1) & one=$!
(A ai_app_apply com.test.app smart "$token" 45:45:60 > "$T/race2" 2>&1) & two=$!
wait "$one" || :; wait "$two" || :
[ "$(rg -l '^OK ' "$T/race1" "$T/race2" | wc -l)" -eq 1 ] || fail 'CAS winner count'
[ "$(rg -l -x 'E/AI_STALE' "$T/race1" "$T/race2" | wc -l)" -eq 1 ] || fail 'CAS stale count'
[ ! -e "$D/.api-write.lock" ] || fail 'lock leaked'
state com.test.app; smart_token=$token
cp "$S" "$T/smart"
A conf_set STRATEGY cap >/dev/null
state com.test.app; cap_token=$token
line strategy=cap
line app_caps=0:0:0
[ "$cap_token" != "$smart_token" ] || fail 'strategy not covered by token'
export SOCFREQ_CONTEXT_FIXTURE_MODE=smart
reject AI_MODE ai_context
reject AI_MODE ai_cap_apply CPU_PCT_BIG=45:60
unset SOCFREQ_CONTEXT_FIXTURE_MODE
reject AI_MODE ai_app_apply com.test.app smart "$smart_token" 58:0:0
reject AI_STALE ai_app_apply com.test.app cap "$smart_token" 58:0:0
active_frame 0
reject AI_CPU ai_app_apply com.test.app cap "$cap_token" 58:0:0
out=$(A ai_app_apply com.test.app cap "$cap_token" 0:0:58)
line 'OK com.test.app=0:0:58'
cmp -s "$S" "$T/smart" || fail 'inactive profile changed'
rg -qx 'com\.test\.app=0:0:58' "$K" || fail 'active profile not written'
reject AI_MODE ai_apply invalid FSM_BATTERY_BIAS=0:30
reject BAD_KEY ai_cap_apply FSM_ALPHA=10:30
reject AI_CPU ai_cap_apply CPU_PCT_MID=51:50
reject RANGE ai_cap_apply GPU_PCT=36:29
printf 'AI_CAP_CPU_PCT_BIG=45:60\nAI_CAP_CPU_PCT_LITTLE=51:59\n' >> "$C"
cp "$C" "$T/config"
reject AI_CPU ai_cap_apply CPU_PCT_BIG=60:62 GPU_PCT=36:50
reject AI_CPU ai_cap_apply GPU_PCT=36:50 CPU_PCT_LITTLE=59:60
reject AI_STALE ai_cap_apply GPU_PCT=35:50
sed -i 's/^kin_fresh=1/kin_fresh=0/' "$D/run/status"
reject AI_INACTIVE ai_cap_apply GPU_PCT=36:50
active_frame 0
cmp -s "$C" "$T/config" || fail 'partially committed a stale cap edit'
out=$(A ai_cap_apply GPU_PCT=36:50)
line 'OK 1'
reject AI_STALE ai_cap_apply GPU_PCT=36:49
for e in CPU_PCT_BIG=45 CPU_PCT_LITTLE=51 GPU_PCT=36 FSM_ALPHA=10 AI_CAP_CPU_PCT_BIG=45:60 AI_CAP_CPU_PCT_LITTLE=51:59 AI_CAP_GPU_PCT=36:50; do rg -qxF "$e" "$C" || fail "lost $e"; done
out=$(A ai_context); line active_CPU_PCT_BIG=60; line active_GPU_PCT=50
A conf_set STRATEGY smart >/dev/null
out=$(A ai_context); line strategy=smart; notline '^active_(CPU|GPU)'
A conf_set STRATEGY cap >/dev/null
A conf_set CPU_PCT_BIG 45 >/dev/null
out=$(A ai_context); line active_CPU_PCT_BIG=45
if rg -q '^AI_CAP_CPU_PCT_BIG=' "$C"; then fail 'manual value did not remove AI override'; fi
A conf_set CPU_PCT_BIG 43 >/dev/null
out=$(A ai_context); line active_CPU_PCT_BIG=43
reject AI_CPU ai_cap_apply CPU_PCT_BIG=60:65

# Observe, but never mix, another GPU's table. Neither a scaling cap nor a
# working-table limit-layer value is invented as a hardware maximum.
rm -rf "$KG"
rm "$MALI/available_frequencies"
out=$(A ai_context)
line gpu_kind=mali
line gpu_cap_mhz=500
notline '^gpu_(max|opps)_mhz='
state com.test.app
reject AI_GPU ai_app_apply com.test.app cap "$token" 0:0:30
rm -rf "$CPU/policy4"
state com.test.app
reject AI_CPU ai_app_apply com.test.app cap "$token" 0:35:0
mkdir -p "$H/proc/gpufreqv2"
printf '[00] freq: 1300000, volt: 90000\n[01] freq: 700000, volt: 70000\n' > "$H/proc/gpufreqv2/stack_working_opp_table"
printf '1 DEBUG 1 1 -1 1 0\n' > "$H/proc/gpufreqv2/limit_table"
out=$(A ai_context)
line gpu_kind=mtk
line gpu_max_mhz=1300
line gpu_opps_mhz=700:1300
notline '^gpu_cap_mhz='
printf 'current_ceiling: 1\n' >> "$H/proc/gpufreqv2/limit_table"
out=$(A ai_context)
line gpu_cap_mhz=700

# Reject even dangling links, and never touch the link's destination.
state com.test.app
mv "$K" "$T/real-caps"
ln -s "$T/real-caps" "$K"
cp "$T/real-caps" "$T/expected-caps"
reject AI_CAPS ai_app_apply com.test.app cap "$token" 60:0:0
cmp -s "$T/real-caps" "$T/expected-caps" || fail 'followed profile symlink'
[ -L "$K" ] || fail 'replaced profile symlink'
printf '%s\n' 'PASS: context privacy and actual OPPs, target CAS, active-mode isolation, arbitration and atomic app caps'
