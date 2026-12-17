#!/bin/sh
# 只用临时模块、临时数据、模拟主用户包管理器、时钟与导出桩。
set -eu
ROOT=$(CDPATH= cd -- "$(dirname -- "$0")/.." && pwd)
T=$(mktemp -d) || exit 1
trap 'rm -rf -- "$T"' EXIT
D=$T/data C=$T/data/socfreq.conf G=$T/data/games.txt F=$T/data/fas_excluded.txt
S=$T/data/run/status U=$T/hw/proc/uptime P=$T/enabled L=$D/.api-write.lock
export SOCFREQ_DATA_DIR="$D" SOCFREQ_CONTEXT_ROOT="$T/hw" FIX="$T"
mkdir -p "$D/run" "$T/module" "$T/hw/proc" "$T/bin"
export REAL_MV="$(command -v mv)"
for cmd in pm cmd mv getprop; do printf '#!%s\n' "$(command -v sh)" > "$T/bin/$cmd"; done
# conf_get 会查品牌，只用桩，不访问设备属性。
printf 'echo Test\n' >> "$T/bin/getprop"
cat >> "$T/bin/pm" <<'EOF'
[ "$#" = 5 ] && [ "$*" = 'list packages -e --user 0' ] || { touch "$FIX/unsafe"; exit 1; }
if [ -f "$FIX/private" ] && IFS= read -r line; then echo 'Failed transaction' >&2; exit 1; fi
[ ! -f "$FIX/require_lock" ] || [ -s "$SOCFREQ_DATA_DIR/.api-write.lock/pid" ] || exit 1
cat "$FIX/enabled" || exit 1
[ ! -f "$FIX/pm_fail" ]
EOF
printf 'touch "$FIX/unsafe"; exit 1\n' >> "$T/bin/cmd"
cat >> "$T/bin/mv" <<'EOF'
if [ -f "$FIX/fake_mv" ]; then exit 0; fi
if [ -f "$FIX/conf_tx" ]; then
  [ -s "$SOCFREQ_DATA_DIR/.api-write.lock/pid" ] || exit 1
  if [ "$3" = "$SOCFREQ_DATA_DIR/socfreq.conf" ]; then
    echo commit >> "$FIX/commits"
    [ ! -f "$FIX/fail_commit" ] || exit 1
  fi
fi
exec "$REAL_MV" "$@"
EOF
chmod 700 "$T/bin/"*
export PATH="$T/bin:$PATH"
for cmd in pm cmd mv getprop; do [ "$(command -v "$cmd")" = "$T/bin/$cmd" ] || exit 1; done
cp "$ROOT/api.sh" "$T/module/api.sh"
printf '#!%s\n' "$(command -v sh)" > "$T/module/socfreqd"
cat >> "$T/module/socfreqd" <<'EOF'
[ "$#" -eq 1 ] && [ "$1" = export ] || exit 1
cat "$SOCFREQ_DATA_DIR/hw"
EOF
chmod 700 "$T/module/socfreqd"
pass=0
A() { sh "$T/module/api.sh" "$@"; }
fail() { echo "FAIL: $*" >&2; exit 1; }
check() { "$@" || fail "$@"; pass=$((pass+1)); }
reject() {
  if A "$@" > "$T/out" 2> "$T/err"; then fail "接受了 $*"; fi
  [ ! -s "$T/out" ] && grep -q '^E/' "$T/err" || fail "错误输出 $*"
  pass=$((pass+1))
}
expect() { want=$1; shift; got=$(A "$@") || fail "$*"; check test "$got" = "$want"; }
has() { check grep -Fxq "$1" "$T/out"; }
absent() { if grep -Eq "$1" "$T/out"; then fail "多余输出 $1"; fi; pass=$((pass+1)); }

# 旧观测和旧调频都不能替代新授权。导入只跳过合法的旧键。
A conf_keys > "$T/out"; has FAS_ENABLED; absent '^FAS_MODE$'
for n in '' 0 1 2; do
  printf 'INTERVAL=6\nSTRATEGY=cap\n' > "$C"
  [ -z "$n" ] || printf 'FAS_MODE=%s\n' "$n" >> "$C"
  A conf_export > "$T/out"; has FAS_ENABLED=0; absent '^FAS_MODE='
done
for n in 2 01 '1 ' '"1"' '1#x'; do
  printf 'FAS_ENABLED=%s\n' "$n" > "$C"; A conf_export > "$T/out"; has FAS_ENABLED=0
done
printf '# FAS_ENABLED=1\n' > "$C"
expect 'OK FAS_ENABLED=1' conf_set FAS_ENABLED 1
printf '  FAS_ENABLED=1\nFAS_ENABLED=0\n' > "$C"; A conf_export > "$T/out"; has FAS_ENABLED=0
printf 'FAS_ENABLED=1\000bad\n' > "$C"; A conf_get > "$T/out"; has FAS_ENABLED=0
printf 'FAS_ENABLED=1\nFAS_OBSERVE=1\nFAS_OBSERVE=0\n' > "$C"; A conf_get > "$T/out"; has FAS_ENABLED=0; has FAS_OBSERVE=1
printf 'STRATEGY=cap\nFAS_ENABLED=1\nFAS_OBSERVE =1\n' > "$C"; A conf_get > "$T/out"; has FAS_ENABLED=0; has FAS_OBSERVE=1
printf 'STRATEGY=smart\nSTRATEGY=cap\nTHREAD_ALLOC_GAME=1\nFAS_ENABLED=1\n' > "$C"; A conf_get > "$T/out"; has FAS_ENABLED=0; has THREAD_ALLOC_GAME=0
cp "$C" "$T/duplicate"
reject conf_set_many FAS_OBSERVE=1 FAS_OBSERVE=0
reject conf_import_many FAS_ENABLED=0 FAS_ENABLED=1
check cmp -s "$T/duplicate" "$C"
printf '  FAS_ENABLED=1\nFAS_ENABLED=0\n' > "$C"
expect 'OK FAS_ENABLED=0' conf_set FAS_ENABLED 0; check test "$(cat "$C")" = FAS_ENABLED=0
printf 'INTERVAL=6\nSTRATEGY=cap\nFAS_MODE=1\n' > "$C"
expect 'OK 1' conf_import_many INTERVAL=10 FAS_MODE=2
A conf_export > "$T/out"; has FAS_ENABLED=0; has INTERVAL=10
expect 'OK FAS_ENABLED=1' conf_set FAS_ENABLED 1
cp "$C" "$T/orig"
for n in 0 1 2; do
  reject conf_set FAS_MODE "$n"; reject conf_set_many INTERVAL=4 FAS_MODE="$n"
  expect 'OK 0' conf_import_many FAS_MODE="$n"; check cmp -s "$C" "$T/orig"
done
A conf_export > "$T/out"; has FAS_ENABLED=1; absent '^FAS_MODE='
for n in '' 00 01 02 2 3 -1 +1 1.0 '1 ' '1;'; do reject conf_set FAS_ENABLED "$n"; done
reject conf_set FAS_ENABLED 0 extra
reject conf_set_many INTERVAL=5 FAS_ENABLED=2
reject conf_import_many FAS_ENABLED=0 FAS_MODE=03
reject conf_import_many FAS_MODE=0 INTERVAL=80
check cmp -s "$C" "$T/orig"
expect 'OK 2' conf_import_many FAS_MODE=2 FAS_ENABLED=1 INTERVAL=7
expect 'OK 2' conf_set_many FAS_ENABLED=0 INTERVAL=8
cp "$C" "$T/orig"

# 高级项只对外补默认，不回填旧文件；首个非空坏值也不能借后面的重复项生效。
tune_defaults='FAS_MARGIN_60_X10=10 FAS_TARGET_PM=0 FAS_CORRECT=1 FAS_LOW_FPS=0 FAS_OBSERVE=0'
tune_min='FAS_MARGIN_60_X10=0 FAS_TARGET_PM=-50 FAS_CORRECT=0 FAS_LOW_FPS=5 FAS_OBSERVE=0'
tune_max='FAS_MARGIN_60_X10=30 FAS_TARGET_PM=10 FAS_CORRECT=1 FAS_LOW_FPS=240 FAS_OBSERVE=1'
tune_read() {
  for op in conf_get conf_export; do
    A "$op" > "$T/out"
    for field in "$@"; do
      has "$field"
      check test "$(grep -c "^${field%%=*}=" "$T/out")" = 1
    done
  done
}
A conf_keys > "$T/out"
for field in $tune_defaults; do has "${field%%=*}"; done
tune_read $tune_defaults FAS_ENABLED=0 INTERVAL=8
check cmp -s "$C" "$T/orig"
# 新版目标与微调、低帧线分离；旧文件不落盘，六项可一次提交。
tune_read FAS_TARGET_FPS=0
for fps in 24 120 144 165 180 185 200 239 240 0; do
  expect 'OK 6' conf_set_many $tune_defaults FAS_TARGET_FPS=$fps
  tune_read FAS_TARGET_FPS=$fps FAS_ENABLED=0
done
for fps in -1 1 23 241 0185 165.0 +185; do reject conf_set_many FAS_ENABLED=1 FAS_TARGET_FPS=$fps; done
reject conf_set_many FAS_TARGET_FPS=165 FAS_TARGET_FPS=185
printf 'STRATEGY=cap\nFAS_ENABLED=1\nFAS_TARGET_FPS=165\nFAS_TARGET_FPS=185\n' > "$C"
A conf_get > "$T/out"; has FAS_ENABLED=0
cp "$T/orig" "$C"
expect 'OK 0' conf_import_many FAS_MARGIN_X10=-7 FAS_TRIM_PM=12 FAS_LOW_PCT=81 FAS_COOLDOWN_S=15
check cmp -s "$C" "$T/orig"
reject conf_set_many FAS_TRIM_PM=1
reject conf_set FAS_MARGIN_X10 0
# 读取中断时不能以缺项默认值伪造刚才写入成功的证据。
printf '#!%s\nprintf "FAS_TRIM_PM=3\\n"\nexit 1\n' "$(command -v sh)" > "$T/bin/tr"
chmod 700 "$T/bin/tr"
reject conf_get; reject conf_export
rm "$T/bin/tr"
printf '# FAS_MARGIN_60_X10=1\nXFAS_MARGIN_60_X10=2\nFAS_MARGIN_60_X10 =3\nFAS_MARGIN_60_X10=\n\t FAS_MARGIN_60_X10=0\nFAS_MARGIN_60_X10=10\n' > "$C"
printf '\vFAS_TARGET_PM=-50\n  FAS_CORRECT=0\n\fFAS_LOW_FPS=5\n FAS_OBSERVE=0' >> "$C"
tune_read $tune_min
printf 'FAS_MARGIN_60_X10= 4\nFAS_TARGET_PM=-3#x\nFAS_CORRECT="0"\nFAS_LOW_FPS=77\r\n' > "$C"
printf 'FAS_MARGIN_60_X10=0\nFAS_TARGET_PM=-50\nFAS_CORRECT=0\nFAS_LOW_FPS=5\n' >> "$C"
tune_read $tune_defaults
long_num=$(awk 'BEGIN {for(i=0;i<600;i++)printf "9"}')
printf 'FAS_MARGIN_60_X10=5\000junk\nFAS_TARGET_PM=-%s\nFAS_CORRECT=00\nFAS_LOW_FPS=075\n' "$long_num" > "$C"
tune_read $tune_defaults
printf 'FAS_MARGIN_60_X10=-1\nFAS_TARGET_PM=11\nFAS_CORRECT=2\nFAS_LOW_FPS=4\n' > "$C"
tune_read $tune_defaults
cp "$T/orig" "$C"

# 单键、批量和导入走同一校验。后项错误时，总开关和前面所有字段都不得落盘。
touch "$T/conf_tx"
for field in FAS_MARGIN_60_X10=-1 FAS_MARGIN_60_X10=31 FAS_TARGET_PM=-51 FAS_TARGET_PM=11 FAS_CORRECT=-1 FAS_CORRECT=2 FAS_LOW_FPS=1 FAS_LOW_FPS=4 FAS_LOW_FPS=241 FAS_OBSERVE=-1 FAS_OBSERVE=2 FAS_LOW_FPS=080 FAS_CORRECT=01 FAS_TARGET_PM=-0 FAS_OBSERVE=+1; do
  reject conf_set "${field%%=*}" "${field#*=}"
  reject conf_set_many FAS_ENABLED=1 "$field"
  reject conf_import_many FAS_MODE=1 INTERVAL=6 "$field"
done
for n in '' -0 +1 01 -01 0.0 1e0 '"1"' "'1'" '1 ' ' 1' '1#x' '1=0' '\061' '１' "$long_num" '1
' '1
FAS_ENABLED=1'; do
  reject conf_set FAS_MARGIN_60_X10 "$n"
  reject conf_set_many FAS_CORRECT=0 "FAS_MARGIN_60_X10=$n"
  reject conf_import_many FAS_MARGIN_60_X10=4 "FAS_MARGIN_60_X10=$n"
done
for field in $tune_defaults; do
  reject conf_set "${field%%=*}"
  reject conf_set "${field%%=*}" "${field#*=}" extra
done
reject conf_set_many FAS_CORRECT
reject conf_import_many FAS_LOW_PCT_EXTRA=75
check test ! -e "$T/commits"
check cmp -s "$C" "$T/orig"
check test ! -e "$L"
touch "$T/fail_commit"; reject conf_set_many $tune_min; rm "$T/fail_commit"
check cmp -s "$C" "$T/orig"; check test ! -e "$L"
check test -z "$(find "$D" -name 'socfreq.conf.*')"
rm "$T/commits"
printf '# FAS_TARGET_PM=3\nAI_CAP_CPU_PCT_BIG=53:45\nPERF_STRENGTH=65\n' >> "$C"
cp "$C" "$T/untouched"
printf '\tFAS_MARGIN_60_X10=4\nFAS_MARGIN_60_X10=-6\n\vFAS_LOW_FPS=bad\nFAS_LOW_FPS=88\nFAS_TARGET_PM=' >> "$C"
printf 'game.ignored\n' > "$F"
expect 'OK 5' conf_set_many $tune_min
check test "$(cat "$T/commits")" = commit
tune_read $tune_min
for field in $tune_max; do
  expect "OK $field" conf_set "${field%%=*}" "${field#*=}"
done
tune_read $tune_max
expect 'OK 1' conf_import_many FAS_MODE=2 INTERVAL=8
tune_read $tune_max FAS_ENABLED=0
expect 'OK 5' conf_import_many $tune_min
tune_read $tune_min
# 页面重置只提交五键，其他配置、注释和排除名单保持原样。
expect 'OK 5' conf_set_many $tune_defaults
tune_read $tune_defaults
for field in $tune_defaults; do check grep -Fxq "$field" "$C"; done
grep -Ev '^FAS_(MARGIN_60_X10|TARGET_PM|CORRECT|LOW_FPS|OBSERVE)=' "$C" > "$T/reset"
check test "$(wc -l < "$C")" -eq "$(( $(wc -l < "$T/reset") + 5 ))"
check cmp -s "$T/untouched" "$T/reset"; check test "$(cat "$F")" = game.ignored
check test ! -e "$L"; rm "$F" "$T/conf_tx"; cp "$T/orig" "$C"

# 主用户交集按游戏名单顺序去重。旧档案留在原处，内容即使损坏也不读。
printf '旧数据' > "$D/fas_profiles.conf"; cp "$D/fas_profiles.conf" "$T/old"
printf '# 忽略\n\norg.Foo_2\r\ncom.a\ncom.ab\ncom.a\ncom.disabled\ncom.other\n' > "$G"
cp "$G" "$T/games"
printf 'package:android\npackage:com.ab\npackage:com.a\npackage:com.a\npackage:org.Foo_2\r\npackage:com.b\n' > "$P"
expect 'org.Foo_2=1
com.a=1
com.ab=1' fas_games
expect 'OK com.a=1' fas_game com.a 1
# 即使上层正从私有文件读取命令，查询与写入鉴权也不能传递这个文件描述符。
printf '私有输入\n' > "$T/private"
expect 'org.Foo_2=1
com.a=1
com.ab=1' fas_games < "$T/private"
expect 'OK com.a=1' fas_game com.a 1 < "$T/private"
rm "$T/private"
check test ! -e "$F"
reject fas_profiles; reject fas_set com.a 60 45; reject fas_del com.a
reject fas_games extra; reject fas_game; reject fas_game com.a; reject fas_game com.a 0 extra
for p in '' abc .a.b a..b a.b. _a.b a._b a.1b 1a.b 'a.中' 'a.b;' 'a.*' 'a.b/c' 'a.b:c' 'a.b=x' 'a.\x62' 'a.b
com.a'; do reject fas_game "$p" 0; done
for p in com.b com.A com.abc org.Foo orgXFoo_2 com.disabled com.other; do reject fas_game "$p" 0; done
for n in '' 2 00 01 +1 '1;' ' 1' 1.0; do reject fas_game com.a "$n"; done
check test ! -e "$F"
touch "$T/require_lock"; expect 'OK com.a=0' fas_game com.a 0; rm "$T/require_lock"
check test "$(stat -c %a "$F")" = 600
expect 'OK org.Foo_2=0' fas_game org.Foo_2 0
expect 'OK com.a=0' fas_game com.a 0
printf 'com.a\norg.Foo_2\n' > "$T/before"; check cmp -s "$F" "$T/before"
expect 'org.Foo_2=0
com.a=0
com.ab=1' fas_games
touch "$T/pm_fail"; reject fas_games; reject fas_game com.a 1; rm "$T/pm_fail"
touch "$T/fake_mv"; reject fas_game com.a 1; check grep -q '^E/VERIFY' "$T/err"; rm "$T/fake_mv"
check cmp -s "$T/before" "$F"; check cmp -s "$T/games" "$G"; check cmp -s "$C" "$T/orig"
printf 'Error: denied\n' > "$P"; reject fas_games; reject fas_game com.a 1
printf 'package:com.b\n' > "$P"; expect '' fas_games; reject fas_game com.a 1
printf 'package:com.a\npackage:com.ab\npackage:org.Foo_2\n' > "$P"
: > "$G"; expect '' fas_games; reject fas_game com.a 1
printf 'com.ab\norg.Foo_2\n' > "$G"; reject fas_game com.a 1
expect 'OK org.Foo_2=1' fas_game org.Foo_2 1
check test "$(cat "$F")" = com.a
printf 'com.a\n' >> "$G"; expect 'OK com.a=1' fas_game com.a 1; check test ! -s "$F"

# 即使错误出现在非目标行，事务也必须整份拒绝，不能先输出合法前缀。
for v in 'x.z' 'x.z\r\n' 'x.z\000junk\n' '#x\n' '\n' 'a.1\n' 'x._z\n' 'a..b\n' ' x.z\n' 'x.z \n' 'x.z=1\n' 'com.a\n'; do
  printf 'com.a\n%b' "$v" > "$F"; cp "$F" "$T/before"
  reject fas_games; reject fas_game com.ab 0; reject fas_game com.a 1
  check cmp -s "$T/before" "$F"
done
rm "$F"; ln -s "$C" "$F"; reject fas_games; reject fas_game com.ab 0
check cmp -s "$T/orig" "$C"; rm "$F"; ln -s "$T/missing" "$F"; reject fas_game com.ab 0; rm "$F"
ln -s "$C" "$L"; reject fas_game com.a 0; rm "$L"
mv "$G" "$T/list"; ln -s "$T/list" "$G"; reject fas_games; reject fas_game com.a 0; rm "$G"
long=$(awk 'BEGIN {printf "a.";for(i=0;i<158;i++)printf "Z"}')
printf '%s\n%sx\n' "$long" "$long" > "$G"; sed 's/^/package:/' "$G" > "$P"
expect "$long=1" fas_games
expect "OK $long=0" fas_game "$long" 0; reject fas_game "${long}x" 0
printf '%sx\n' "$long" > "$F"; reject fas_games
# 未安装项和含点的不合规项也占守护名额，重复项不占。
awk 'BEGIN {print "# 游戏\ngame.p1\na.1"; for (i=1;i<=512;i++) print "game.p" i}' > "$G"
printf 'package:game.p512\npackage:game.p511\npackage:game.p1\n' > "$P"
awk 'BEGIN {for(i=1;i<=512;i++) print "old.p" i}' > "$F"
expect 'game.p1=1
game.p511=1' fas_games
reject fas_game game.p512 0
cp "$F" "$T/full"; reject fas_game game.p511 0; check cmp -s "$F" "$T/full"
printf 'game.p511\n' >> "$F"; reject fas_games; reject fas_game game.p511 1
sed '1d' "$T/full" > "$F"; expect 'OK game.p511=0' fas_game game.p511 0
expect 'OK game.p511=1' fas_game game.p511 1
# 片段不能授权；排除文件恰好达到 512 × 161 字节时仍应可读写。
awk 'BEGIN {for (i=0;i<255;i++) printf "x"; print "game.p512"; print "game.p1"}' > "$G"
awk -v p="$long" 'BEGIN {for (i=1;i<=512;i++) printf "%s%03d\n",substr(p,1,157),i}' > "$F"
expect 'game.p1=1' fas_games; reject fas_game game.p512 0; reject fas_game game.p1 0
printf '%s001\n' "${long%???}" >> "$G"; printf 'package:%s001\n' "${long%???}" >> "$P"
expect "OK ${long%???}001=1" fas_game "${long%???}001" 1
# 两个独立调用写不同包，均应保留；没有总开关配置也不允许顺带初始化。
rm "$F"; mv "$C" "$T/conf"; cp "$T/conf" "$T/module/socfreq.conf"
printf 'game.p1\ngame.p511\n' > "$G"; cp "$G" "$T/games"
A fas_game game.p1 0 > "$T/first" & first=$!
A fas_game game.p511 0 > "$T/second" & second=$!
wait "$first"; wait "$second"
expect 'game.p1=0
game.p511=0' fas_games
check test ! -e "$C"; check cmp -s "$T/games" "$G"; check cmp -s "$T/conf" "$T/module/socfreq.conf"
mv "$T/conf" "$C"
check test ! -e "$L"; check test ! -e "$T/unsafe"
check cmp -s "$T/old" "$D/fas_profiles.conf"; check cmp -s "$C" "$T/orig"

# 固定时钟，覆盖开机超过 2^31 毫秒及恰好 2 秒的边界。
printf 'alive=1\npaused=0\ncpucur_7=2100000\n' > "$D/hw"
printf '3000002.03 0.00\n' > "$U"
cat > "$T/base" <<'EOF'
state=game
reason=game
screen=on
strat=0
handoff_pending=0
fas_api=2
fas_mode=1
fas_fps=60
fas_last_fps=120
fas_state=trial
fas_reason=ok
fas_frames=315
fas_avg=59.76
fas_low=47.21
fas_policy=policy7
fas_base=2300000
fas_target=2100000
fas_actual=2100000
fas_effective=1
fas_pending=0
fas_exclusive=1
fas_last_pkg=com.old
fas_last_avg=60.00
fas_last_low=56.42
fas_last_frames=390
fas_last_reason=exit
fas_last_applied=1
fas_at=3000000030
cpu_cap0=3,0,0,1400000,handback,0,1400000
cpu_cap2=0,2100000,2100000,2100000,fas,0,2300000
EOF
snapshot() { sed "$1" "$T/base" > "$S"; A status > "$T/out"; }
cp "$T/base" "$S"; printf 'fas_secret=x\nfas_last_extra=1\n' >> "$S"; A status > "$T/out"
while IFS= read -r line; do has "$line"; done < "$T/base"
absent '^(fas_secret|fas_last_extra)='
# 同一个 fas_api=2 的新旧守护必须可区分，不能跨快照沿用、根据配置补值或从硬件导出推断。
absent '^fas_tune_api='
cp "$T/base" "$S"; printf 'fas_tune_api=3\n' >> "$S"; A status > "$T/out"
has fas_tune_api=3; has fas_effective=1
cp "$T/base" "$S"; printf 'fas_tune_api=2\n' >> "$S"; A status > "$T/out"
has fas_api=2; has fas_tune_api=2; has fas_effective=1
sed 's/^fas_state=.*/fas_state=observe/;s/^fas_reason=.*/fas_reason=observe/;s/^fas_exclusive=.*/fas_exclusive=0/;s/^fas_effective=.*/fas_effective=0/;s/^fas_policy=.*/fas_policy=-/;s/^fas_base=.*/fas_base=0/;s/^fas_target=.*/fas_target=0/;s/^fas_actual=.*/fas_actual=0/;/,fas,/d' "$T/base" > "$S"
printf 'fas_tune_api=2\n' >> "$S"; A status > "$T/out"; has fas_state=observe; has fas_effective=0
cp "$S" "$T/observe"
for rule in 's/fas_exclusive=0/fas_exclusive=1/' 's/fas_effective=0/fas_effective=1/' 's/fas_actual=0/fas_actual=2100000/' 's/handoff_pending=0/handoff_pending=1/' '/^fas_pending=/d' '/^fas_tune_api=/d'; do
  sed "$rule" "$T/observe" > "$S"; A status > "$T/out"; has fas_state=blocked; has fas_effective=0; has fas_avg=-
done
cp "$T/observe" "$S"
sed 's/^fas_at=.*/fas_at=1/' "$S" > "$T/stale"; cp "$T/stale" "$S"; A status > "$T/out"; has fas_state=blocked; has fas_reason=timeout; has fas_avg=-
snapshot ''; absent '^fas_tune_api='; has fas_api=2; has fas_effective=1
for n in '' 0 1 02 +2 2.0 ' 2' '2 ' '2\r' '2\000' '"2"' '2#x' '2=2' '2\nfas_tune_api=2' '0\nfas_tune_api=2'; do
  cp "$T/base" "$S"; printf 'fas_tune_api=%b\n' "$n" >> "$S"; A status > "$T/out"
  absent '^fas_tune_api='; has fas_api=2; has fas_effective=1
done
for rule in '/^fas_api=/d' 's/fas_api=2/fas_api=1/' '/^fas_api=/p'; do
  sed "$rule" "$T/base" > "$S"; printf 'fas_tune_api=2\n' >> "$S"; A status > "$T/out"
  absent '^fas_tune_api='
done
cp "$D/hw" "$T/old_hw"; printf 'fas_tune_api=2\n' >> "$D/hw"
snapshot ''; absent '^fas_tune_api='; has fas_effective=1
cp "$T/old_hw" "$D/hw"
for state in trial hold; do
  for n in 24 60 240; do
    snapshot "s/fas_state=trial/fas_state=$state/;s/fas_fps=60/fas_fps=$n/"; has fas_effective=1; has "fas_fps=$n"
  done
  for n in 0 23 241 060 +60 '60 ' 60.0 bad; do
    snapshot "s/fas_state=trial/fas_state=$state/;s/fas_fps=60/fas_fps=$n/"
    has fas_effective=0; has fas_state=blocked; has fas_fps=0; has fas_last_fps=120
  done
done
snapshot '/^fas_fps=/d'; has fas_effective=0; has fas_fps=0; has fas_last_fps=120
snapshot '/^fas_last_fps=/d'; has fas_effective=1; has fas_last_fps=0
snapshot 's/fas_last_fps=120/fas_last_fps=999/'; has fas_effective=1; has fas_last_fps=0
snapshot 's/fas_api=2/fas_api=1/'; absent '^fas_'
snapshot 's/fas_state=trial/fas_state=observe/'; has fas_state=blocked; has fas_effective=0
for state in off smart waiting warmup blocked baseline pending cooldown; do
  snapshot "s/fas_state=trial/fas_state=$state/"; has "fas_state=$state"; has fas_effective=0
done
for rule in '/^state=/d' '/^strat=/d' '/^reason=/d' '/^screen=/d' '/^cpu_cap2=/d' '/^cpu_cap2=/p' 's/,fas,/,handback,/' 's/,fas,0,/,fas,1,/' 's/2100000,fas/2000000,fas/' 's/2100000,2100000/2110000,2100000/' 's/,2300000$//' 's/fas_actual=2100000/fas_actual=2300000/' 's/fas_base=2300000/fas_base=2100000/' 's/fas_pending=0/fas_pending=1/' 's/fas_mode=1/fas_mode=0/' 's/fas_mode=1/fas_mode=2/' '/^fas_fps=/p' 's/fas_exclusive=1/fas_exclusive=0/' 's/fas_state=trial/fas_state=waiting/' 's/handoff_pending=0/handoff_pending=1/' '/^handoff_pending=/d' 's/fas_effective=1/fas_effective=0/'; do
  snapshot "$rule"; has fas_effective=0; absent '^fas_effective=1$'
done
for state in warmup baseline trial hold; do
  snapshot "s/fas_state=trial/fas_state=$state/;s/fas_at=3000000030/fas_at=3000000029/"
  has fas_fps=0; has fas_last_fps=120
  has fas_state=blocked; has fas_reason=timeout; has fas_effective=0; has fas_frames=0
  has fas_avg=-; has fas_low=-; has fas_actual=0; has fas_last_avg=60.00
  absent '^cpu_cap2='; has cpu_cap0=3,0,0,1400000,handback,0,1400000
done
for rule in '/^fas_at=/d' 's/^fas_at=.*/fas_at=3000002031/' 's/^fas_at=.*/fas_at=garbage/'; do
  snapshot "$rule"; has fas_state=blocked; has fas_reason=timeout; has fas_effective=0
done
snapshot '/^fas_api=/d'; absent '^fas_'; has state=game
snapshot '/^fas_/d'; absent '^fas_'; has handoff_pending=0
for flag in "$T/module/disable" "$T/module/remove" "$D/safemode"; do
  touch "$flag"; snapshot ''; has fas_effective=0; rm "$flag"
done
for row in '' 'cpucur_7=2300000' 'cpucur_0=2100000' 'cpucur_7=2100000.0' 'cpucur_7=2100000=x' 'cpucur_7=2100000\ncpucur_7=2100000'; do
  printf 'alive=1\npaused=0\n%b\n' "$row" > "$D/hw"; snapshot ''; has fas_effective=0
done
printf 'alive=1\npaused=1\ncpucur_7=2100000\n' > "$D/hw"; snapshot ''; has fas_effective=0
printf 'alive=1\ncpucur_7=2100000\n' > "$D/hw"; snapshot ''; has fas_effective=0
printf 'alive=0\n' > "$D/hw"; snapshot ''; absent '^fas_'; has state=unknown
printf 'FAS API: pass=%d\n' "$pass"
