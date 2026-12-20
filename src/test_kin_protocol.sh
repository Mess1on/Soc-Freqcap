#!/bin/sh
# SPDX-License-Identifier: PolyForm-Noncommercial-1.0.0
# Hermetic: no installed daemon, real sysfs, Android package manager or live config.
set -eu
ROOT=$(CDPATH= cd -- "$(dirname -- "$0")/.." && pwd)
T=$(mktemp -d "${TMPDIR:-.}/kin-test.XXXXXX")
trap 'rm -rf -- "$T"' EXIT
D=$T/data H=$T/hw
export SOCFREQ_DATA_DIR=$D SOCFREQ_CONTEXT_ROOT=$H SOCFREQ_CONTEXT_FIXTURE_STAMP=1:2:3:4:5
C=$D/socfreq.conf U=$D/app_categories.conf S=$D/run/status
P=$H/sys/devices/system/cpu/cpufreq K=$H/sys/class/kgsl/kgsl-3d0
mkdir -p "$D/run" "$D/defaults" "$P/policy0" "$P/policy6" "$K/devfreq"
# Fixture the same KGSL aliases the production probe checks. A readable table
# alone must never grant write capability or a matched readback.
echo 1200000000 > "$K/max_gpuclk";echo 1200 > "$K/max_clock_mhz"
echo 160000000 > "$K/min_gpuclk";echo 160 > "$K/min_clock_mhz"
echo 0 > "$K/max_pwrlevel"; echo 17 > "$K/min_pwrlevel"
A() {
  # A long TCG replay takes more than a real poll interval. Hold only the
  # synthetic wall clock constant through both reads of this transaction.
  # Preserve deliberately old timestamps; production code is not patched.
  if [ -f "$S" ] && [ "${KEEP_STALE:-0}" = 0 ];then TZ=UTC touch -t 202601010000.00 "$S";fi
  sh -c 'date(){ case "$1" in +%s) echo 1767225600 ;; *) command date "$@" ;; esac; }; . "$0"' "$ROOT/api.sh" "$@"
}
fail() { printf 'FAIL: %s\n' "$*" >&2; exit 1; }
line() { printf '%s\n' "$out" | grep -Fxq "$1" || fail "missing $1 in $out (actual: $(printf '%s' "$out" | tr '\n' '|'))"; }
get() { printf '%s\n' "$out" | sed -n "s/^$1=//p"; }
reject() {
  want=$1; shift
  before=$(sha256sum "$C" "$U")
  if out=$(A "$@" 2>&1); then fail "unexpected success: $*"; fi
  printf '%s\n' "$out"|grep -Fxq "E/$want" || fail "want $want for $1 $2 $3 ${change:-initial} got $out"
  [ "$(sha256sum "$C" "$U")" = "$before" ] && [ ! -e "$D/.api-write.lock" ] || fail 'side effect on rejection'
}
policy() {
  p=$P/policy$1
  echo "$2" > "$p/cpuinfo_min_freq"; echo "$3" > "$p/cpuinfo_max_freq"
  echo "$2" > "$p/scaling_min_freq"; echo "$4" > "$p/scaling_max_freq"
  echo "$5" > "$p/scaling_available_frequencies"
}
policy 0 384000 3628800 1996800 '3628800 384000 537600 691200 787200 883200 998400 1113600 1228800 1324800 1440000 1555200 1670400 1785600 1900800 1996800 1996800'
# Last listed point is below cpuinfo_max: never synthesize the missing peak.
policy 6 768000 4608000 2112000 '768000 883200 1017600 1132800 1267200 1382400 1497600 1632000 1747200 1862400 1977600 2112000 2227200 2438400 4396800'
echo '1200000000 1100000000 1050000000 1000000000 902000000 826000000 726000000 646000000 578000000 500000000 461000000 422000000 382000000 342000000 282000000 222000000 191000000 160000000' > "$K/gpu_available_frequencies"
echo 382000000 > "$K/devfreq/max_freq"
printf 'video_cpu_big=52\nvideo_gpu=50\n' > "$D/defaults/app_categories.conf"
printf '# untouched\r\nvideo=com.example.video\r\nvideo_cpu_little = 48\r\nreading_cpu=43\n' > "$U"
config() {
  printf 'STRATEGY=%s\nFSM_BOUNDS=1\nFSM_LEARN=1\nAPP_PROFILE=1\nCPU_PCT_LITTLE=55\nCPU_PCT_BIG=46\nGPU_PCT=35\n# keep\r\n' "$1" > "$C"
}
frame() {
  cat > "$S" <<EOF
kin_protocol=3
kin_fresh=1
kin_tune_axes=1
kin_loaded=1:2:3:4:5
kin_overlay=0
kin_cpu0=0,384000,3628800,1996800,1996800,0,0,0
kin_cpu1=6,768000,4608000,2112000,2112000,0,0,0
kin_curve2=49,52,50
kin_external=0
kin_hot=0
kin_lowbat=0
kin_app_profile=1
pid=12
strat=$1
screen=on
state=normal
reason=-
fgtype=-1
fg=com.example.private
cat=tool
src=category
gsrc=fsm
handoff_pending=0
fsm=2
fsmw=0
fsm_bounds=1
fsm_learn=1
learn_gen=7
alpha=500
gpu_cap=420000000,382000000,382000000,2,0
gpu_result=matched
telemetry_ms=300
temp=49
batt=65
chg=0
bcut=0
th=0
hrs=0
hrh=0
EOF
  if [ "$1" = 1 ]; then echo smart_tuning_protocol=2 >> "$S"; fi
}
config cap; frame 0
out=$(A kin_context)
for v in protocol=3 mode=cap stable=1 safe=1 fixed_cap_ready=1 strategy_ready=0 policy_c0=0 policy_c1=6 cpu_c0_cap=1996800 cpu_c0_effective=1996800 cpu_c1_max=4608000 cpu_c1_readback_fresh=1 gpu_kind=kgsl gpu_tunable=1 gpu_max_mhz=1200 gpu_cap_mhz=382 gpu_readback_fresh=1; do line "$v"; done
line cpu_c0_opps=384000:537600:691200:787200:883200:998400:1113600:1228800:1324800:1440000:1555200:1670400:1785600:1900800:1996800:3628800
line gpu_opps_mhz=160:191:222:282:342:382:422:461:500:578:646:726:826:902:1000:1050:1100:1200
printf '%s\n' "$out" | awk -F= 'NF!=2 || seen[$1]++ || /private/ { exit 1 }' || fail 'non-strict or private field'

line kin_fresh=1; line kin_tune_axes=1
cap_stamp=$(get config_stamp)
echo '# inactive' > "$D/ai_app_caps.conf"
out=$(A kin_context); line "config_stamp=$cap_stamp"
echo '# active' > "$D/ai_app_caps_cap.conf"
out=$(A kin_context); [ "$(get config_stamp)" != "$cap_stamp" ] || fail 'cap overlay not bound'
for field in kin_tune_axes kin_fresh; do
  frame 0; sed -i "/^$field=/d" "$S"
  out=$(A kin_context); line write_capable=0; line kin_tune_axes=0
  reject KIN_UNSAFE kin_prepare kind=profile target=balance
done
# Replace a revoked frame during the first read. A successful retry must
# consume the entire new frame (including the new generation).
frame 0; sed -i 's/^learn_gen=.*/learn_gen=9/' "$S"; TZ=UTC touch -t 202601010000.00 "$S"
mv "$S" "$S.next"; frame 0; sed -i '/^kin_tune_axes=/d' "$S"; TZ=UTC touch -t 202601010000.00 "$S"
out=$(sh -c '
  date(){ echo 1767225600; }
  head(){
    command head "$@" || return 1
    if [ "${3:-}" = "$STATUS" ] && [ -f "$STATUS.next" ]; then mv "$STATUS.next" "$STATUS"; fi
  }
  . "$0"' "$ROOT/api.sh" kin_context)
line generation=9; line write_capable=1
frame 0
reject KIN_MODE kin_prepare kind=state target=moderate
reject BAD_KEY kin_prepare kind=state target=gaming
reject BAD_KEY kin_prepare kind=category target=game
reject BAD_KEY kin_prepare kind=state 'target=moderate;echo BAD'
[ ! -e "$D/.api-write.lock" ] || fail 'context acquired write lock'

config smart; frame 1
prepare() {
  out=$(A kin_prepare "kind=$1" "target=$2") || fail "prepare $1 $2"
  line protocol=3; line mode=smart; line strategy_ready=1; line generation=7
  token=$(get config_stamp); [ "${#token}" = 64 ] || fail 'bad local token'
}
prepare state moderate
echo "PASS: live state prepare"
line current_little=49; line inherited_little=1; line baseline_big=52; line current_gpu=50
set -- kin_apply kind=state target=moderate generation=7 "config_stamp=$token"
reject BAD_KEY "$@" mid=45:50
reject BAD_KEY "$@" CPU_PCT_MID2=45:50
reject BAD_KEY "$@" FSM_MIN_MOD_OTHER=0:25
reject BAD_ARGS "$@" little=49:44 little=49:45
reject RANGE "$@" little=49:09
reject RANGE "$@" little=49:9
reject RANGE "$@" gpu=50:101
reject KIN_UNCHANGED "$@" little=49:49 gpu=50:0
reject KIN_STALE "$@" little=49:44 big=51:47
reject KIN_STALE kin_apply kind=state target=moderate generation=8 "config_stamp=$token" little=49:44
reject KIN_STALE kin_apply kind=category target=video generation=7 "config_stamp=$token" big=52:47
echo "PASS: reject unknown axes, stale category and wrong generation"
for change in 'kin_protocol=2' 'kin_fresh=0' 'kin_tune_axes=0' 'smart_tuning_protocol=1' 'pid=13' 'kin_overlay=x' 'state=game' 'fsm=5' 'fgtype=0' 'reason=fengchi_takeover' 'handoff_pending=1' 'kin_external=1' 'screen=off' 'fsmw=1' 'fsm_bounds=0' 'fsm_learn=0' 'temp=54' 'temp=-1' 'batt=20' 'kin_lowbat=1' 'hrs=1' 'hrh=1' 'kin_hot=1' 'telemetry_ms=15001' 'kin_loaded=9:2:3:4:5' 'kin_cpu0=0,384000,3628800,2112000,1996800,0,0,1'; do
  frame 1
  sed -i "s/^${change%%=*}=.*/$change/" "$S"
  reject KIN_UNSAFE "$@" little=49:44
done
for field in kin_protocol kin_fresh kin_tune_axes kin_overlay smart_tuning_protocol; do
  frame 1; sed -i "/^$field=/d" "$S"
  reject KIN_UNSAFE "$@" little=49:44
  frame 1; repeated=$(grep "^$field=" "$S"); echo "$repeated" >> "$S"
  reject KIN_UNSAFE "$@" little=49:44
done
frame 1; sed -i 's/^kin_overlay=.*/kin_overlay=ab/' "$S"
reject KIN_STALE "$@" little=49:44
frame 1; echo 'learn_gen=7' >> "$S"
reject KIN_UNSAFE "$@" little=49:44
frame 1; sed -i 's/^learn_gen=.*/learn_gen=8/' "$S"
reject KIN_STALE "$@" little=49:44
frame 1; touch -t 200101010000 "$S"
KEEP_STALE=1 reject KIN_UNSAFE "$@" little=49:44
frame 1; mkdir "$P/policy4"
reject KIN_UNSAFE "$@" little=49:44
rmdir "$P/policy4"
cp "$P/policy6/scaling_available_frequencies" "$T/orig"
echo bad >> "$P/policy6/scaling_available_frequencies"
reject KIN_UNSAFE "$@" little=49:44
cp "$T/orig" "$P/policy6/scaling_available_frequencies"
echo 4262400 >> "$P/policy6/scaling_available_frequencies"
reject KIN_STALE "$@" little=49:44
cp "$T/orig" "$P/policy6/scaling_available_frequencies"
cp "$U" "$T/categories"; echo '# concurrent edit' >> "$U"
reject KIN_STALE "$@" little=49:44
cp "$T/categories" "$U"

echo "PASS: safety and freshness"
frame 1; cp "$C" "$T/before"
out=$(A "$@" little=49:44 big=52:52 gpu=50:45)
line verified=1; line changed=2; line saved_big=0; line saved_gpu=45
printf 'FSM_CPU_MOD_OTHER=44\nFSM_GPU_MOD=45\n' >> "$T/before"
cmp -s "$C" "$T/before" && cmp -s "$U" "$T/categories" || fail 'unexpected state changes'
reject KIN_STALE "$@" little=49:44
prepare state moderate; line current_little=44; line inherited_little=0; line current_gpu=45
out=$(A kin_apply kind=state target=moderate generation=7 "config_stamp=$token" gpu=45:0)
line saved_gpu=0; grep -Fxq FSM_GPU_MOD=0 "$C" || fail 'state GPU reset'
prepare state moderate; line current_gpu=50; line inherited_gpu=1

prepare category video
line current_little=48; line current_big=52; line inherited_big=1; line current_gpu=50
cp "$C" "$T/before"
out=$(A kin_apply kind=category target=video generation=7 "config_stamp=$token" little=48:43 big=52:52 gpu=50:0)
line verified=1; line changed=2; line saved_gpu=0
printf '# untouched\r\nvideo=com.example.video\r\nreading_cpu=43\nvideo_cpu_little=43\nvideo_gpu=0\n' > "$T/expected"
cmp -s "$U" "$T/expected" && cmp -s "$C" "$T/before" || fail 'unexpected category changes'
prepare category video; line current_gpu=0; line inherited_gpu=0; line inherited_big=1

# Only one writer holding the same preview can win. Shrink time-dependent scope
# by issuing a fresh frame before the competing requests.
frame 1; prepare state moderate
set -- kin_apply kind=state target=moderate generation=7 "config_stamp=$token"
(A "$@" little=44:43 > "$T/race1" 2>&1) & one=$!
(A "$@" little=44:42 > "$T/race2" 2>&1) & two=$!
wait "$one" || :; wait "$two" || :
[ "$(grep -lFx verified=1 "$T/race1" "$T/race2" | wc -l)" -eq 1 ] || fail 'CAS winner count'
# The loser may fail before acquiring the shared lock; after serialization
# it must always fail the compare, never overwrite the winner.
cat "$T/race1" "$T/race2"
[ "$(grep -lEx 'E/(KIN_STALE|BUSY|KIN_UNSAFE)' "$T/race1" "$T/race2" | wc -l)" -eq 1 ] || fail 'CAS rejection count'
[ "$(grep -c '^FSM_CPU_MOD_OTHER=' "$C")" = 1 ] || fail 'duplicate CAS writes'
if grep -Fxq verified=1 "$T/race1";then grep -Fxq FSM_CPU_MOD_OTHER=43 "$C" || fail 'lost winner 1';else grep -Fxq FSM_CPU_MOD_OTHER=42 "$C" || fail 'lost winner 2';fi
frame 1; reject KIN_STALE "$@" little=44:41
[ ! -e "$D/.api-write.lock" ] || fail 'leaked write lock'

# Fake mv reporting success without changing the destination must not get OK.
frame 1; prepare category video
mkdir -p "$T/bin"; printf '#!/bin/sh\nexit 0\n' > "$T/bin/mv"; chmod +x "$T/bin/mv"
PATH="$T/bin:$PATH" reject VERIFY kin_apply kind=category target=video generation=7 "config_stamp=$token" little=43:42
set -- "$D"/.kin.*; [ ! -e "$1" ] || fail 'staging file leaked'
export SOCFREQ_DATA_DIR="$T/no-install"
if out=$(A kin_context 2>&1); then fail 'unconfigured context'; fi
line E/NO_CONF; [ ! -e "$SOCFREQ_DATA_DIR" ] || fail 'migration occurred'
printf '%s\n' 'PASS Kin V3: real OPPs, gates, inherited values, sparse file CAS, rejection, race and verification'
