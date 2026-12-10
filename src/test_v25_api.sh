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
s=$(printf 'strat=1\nstate=normal\nlmwant=3\nlmsrc=off\nlmwhy=smart\ngbo=ineffective\ngbo_src=ged\nsmart_cpu=21\nsmart_gpu=31\nsmart_temp=38\nhandoff_pending=0\nlearn_gen=2\nlearn_note=saved\nenergy_mj=10000\nenergy_seconds=5\ntelemetry_ms=1000\nrelief=0')
s=$(printf '%s\ncpu_cap0=3,1801728,1785600,1785600,base,0\ngpu_cap=396000000,389000000,389000000,1,0' "$s")
printf '%s\n' "$s" > "$SOCFREQ_DATA_DIR/run/status"
c=$(A status)
while IFS= read -r v; do chk "$c" "$v"; done <<< "$s"

mkdir -p "$T/stub" "$T/module/scripts"
cp -R "$ROOT/adapt" "$T/module/"
chk "$(A preset_get)" unavailable=1
cp "$ROOT/scripts/soc_preset.sh" "$T/module/scripts/"
cat > "$T/stub/getprop" <<'EOF'
#!/bin/sh
case "$1" in
  ro.soc.model) printf '%s\n' "${MODEL_PROP-}" ;;
  ro.board.platform) printf '%s\n' "${BOARD_PROP-}" ;;
  ro.product.brand) printf '%s\n' "${BRAND_PROP-}" ;;
  ro.chipname) printf '%s\n' "${CHIP_PROP-}" ;;
  ro.vendor.soc.model) printf '%s\n' "${VENDOR_SOC_PROP-}" ;;
esac
EOF
chmod +x "$T/stub/getprop"
P() { PATH="$T/stub:$PATH" SF_TEST_CORES="${CORES_PROP:-8}" A "$@"; }
for prop in '' 'Qualcomm Technologies, Inc' 'Qualcomm Technologies, Inc SM8550-AC' 'SM8550AC'; do
  c=$(MODEL_PROP="$prop" BOARD_PROP=kalama P preset_get)
  for v in none=0 soc=SM8550 name=sm8550 sav_big=46 sav_mid=69 bal_big=86 bal_gpu=59; do chk "$c" "$v"; done
done
chk "$(MODEL_PROP=generic CHIP_PROP=SM8550-AB P preset_get)" name=sm8550
chk "$(MODEL_PROP=SM8650 BOARD_PROP=kalama P preset_get)" name=sm8650
chk "$(MODEL_PROP=unknown BOARD_PROP=kalamaish P preset_get)" none=1
chk "$(MODEL_PROP=MT6991Z P preset_get)" name=mt6991
chk "$(BOARD_PROP=sun BRAND_PROP=OPPO CORES_PROP=7 P preset_get)" name=sm8750_7core
chk "$(BOARD_PROP=sun BRAND_PROP=OPPO CORES_PROP=8 P preset_get)" name=sm8750
for chip in sm8350 sm8450 sm8475 sm8550 sm8650 sm8750 sm8845 sm8850 sm8975 mt6983 mt6989 mt6991 mt6993 mt6995; do
  chk "$(MODEL_PROP="Qualcomm, $chip" P preset_get)" "name=$chip"
done
chk "$(BOARD_PROP=cape P preset_get)" name=sm8475
chk "$(BOARD_PROP=waipio P preset_get)" none=1
chk "$(MODEL_PROP=SM8450 BOARD_PROP=cape P preset_get)" name=sm8450
chk "$(BOARD_PROP=lahaina P preset_get)" name=sm8350
chk "$(MODEL_PROP=SM8350-AC BOARD_PROP=lahaina P preset_get)" none=1
chk "$(BOARD_PROP=canoe P preset_get)" none=1
chk "$(MODEL_PROP=cape VENDOR_SOC_PROP=SM8850AC P preset_get)" name=sm8850
chk "$(BOARD_PROP=canoe VENDOR_SOC_PROP=SM8845-P P preset_get)" name=sm8845
chk "$(BOARD_PROP=canoe VENDOR_SOC_PROP=SM8850AC P preset_get)" name=sm8850
MODEL_PROP=generic BOARD_PROP=kalama P preset_apply bal >/dev/null
c=$(A conf_get); chk "$c" CPU_PCT_BIG=86; chk "$c" GPU_PCT=59
echo 'PASS SM8550 aliases, fallback, exact token matching, specialized match and preset apply'
echo 'PASS V2.5 API persistence, rollback, sampling modes, category transaction and status payload'
