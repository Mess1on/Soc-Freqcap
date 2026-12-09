#!/bin/bash
# API fixture for V2.5. No live module/install paths or system tuning commands.
set -eu
ROOT=$(cd "$(dirname "$0")/.." && pwd)
T=$(mktemp -d)
trap 'rm -rf "$T"' EXIT
export SOCFREQ_DATA_DIR="$T/data"
mkdir -p "$SOCFREQ_DATA_DIR/run" "$SOCFREQ_DATA_DIR/defaults" "$T/module"
cp "$ROOT/api.sh" "$T/module/api.sh"
cp "$ROOT/socfreq.conf" "$SOCFREQ_DATA_DIR/socfreq.conf"
A() { sh "$T/module/api.sh" "$@"; }
chk() { grep -Fxq -- "$2" <<< "$1" || { printf 'FAIL: expected %s\n' "$2" >&2; exit 1; }; }
A conf_set_many PERF_STRENGTH=76 CPU_PCT_BIG=45 GPU_PCT=42 >/dev/null
c=$(A conf_get); chk "$c" PERF_STRENGTH=76; chk "$c" CPU_PCT_BIG=45; chk "$c" GPU_PCT=42
if A conf_set_many PERF_STRENGTH=77 GPU_PCT=101 >/dev/null 2>&1; then exit 1; fi
chk "$(A conf_sync)" PERF_STRENGTH=76
chk "$(A conf_set GPU_PCT 36)" 'OK GPU_PCT=36'
chk "$(A conf_get)" PERF_STRENGTH=0
A conf_set_many STRATEGY=smart KERNEL_TUNE=3 KT_HISPEED=-1 KT_UP0=950 KT_DN2=0 KT_CPUSET=0 >/dev/null
c=$(A conf_get)
for v in STRATEGY=smart KERNEL_TUNE=3 KT_HISPEED=-1 KT_UP0=950 KT_DN2=0 KT_CPUSET=0; do chk "$c" "$v"; done
for n in 1 2 3; do A conf_set LIMITER_SAMPLE "$n" >/dev/null; chk "$(A conf_get)" "LIMITER_SAMPLE=$n"; done
A conf_set STRATEGY cap >/dev/null; chk "$(A conf_get)" STRATEGY=cap
catf="$SOCFREQ_DATA_DIR/app_categories.conf"
printf 'video = com.fixture.video\r\nvideo_cpu_big = 45\r\nvideo_cpu=55\r\nsocial_gpu=30' > "$catf"
A cat_set_many video 72 50 0 >/dev/null
c=$(A cat_get)
for v in video=com.fixture.video video_cpu=55 video_cpu_big=50 video_cpu_little=72 video_gpu=0 social_gpu=30; do chk "$c" "$v"; done
before=$(cat "$catf")
if A cat_set_many video 85 60 101 >/dev/null 2>&1; then exit 1; fi
[ "$before" = "$(cat "$catf")" ]
printf '#!/bin/sh\nprintf "ver=2.5\\nalive=1\\n"\n' > "$T/module/socfreqd"
chmod +x "$T/module/socfreqd"
s=$(printf 'strat=1\nstate=normal\nlmwant=3\nlmsrc=perf-fallback\ngbo=active\nsmart_cpu=21\nsmart_gpu=31\nsmart_temp=38\nhandoff_pending=0')
printf '%s\n' "$s" > "$SOCFREQ_DATA_DIR/run/status"
c=$(A status)
while IFS= read -r v; do chk "$c" "$v"; done <<< "$s"
echo 'PASS V2.5 API persistence, rollback, sampling modes, category transaction and status payload'
