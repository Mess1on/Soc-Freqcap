#!/system/bin/sh
# Shared by installer and controller: detect by known tokens, not by missing properties.
soc_upper() { printf '%s' "$1" | tr 'a-z' 'A-Z' | tr -d '\r'; }

soc_key() {
  case "$1" in
    LAHAINA|SM8350) echo SM8350 ;;
    SM8450|SM8450AC|SM8450AB) echo SM8450 ;;
    KONA|SM8250|SM8250AB|SM8250AC) echo SM8250 ;;
    SM7475|SM7475AB|SM7675|SM7675AB|SM7675P|SM7750|SM7750AB|SM8635|SM8635AB|SM8735|SM8735AB)
      printf '%.6s\n' "$1" ;;
    TUNA) echo SM8735 ;;
    GS301|ZUMA|S5P9865) echo GS301 ;;
    O1_ASIC|XRINGO1) echo O1_ASIC ;;
    MT6893|MT6893[A-Z]|MT6895|MT6895[A-Z]|MT6897|MT6897[A-Z]|MT6899|MT6899[A-Z]|MT6983|MT6983[A-Z]|MT6985|MT6985[A-Z])
      printf '%.6s\n' "$1" ;;
    KALAMA|SM8550|SM8550P|SM8550S|SM8550AC|SM8550AB) echo SM8550 ;;
    PINEAPPLE|PINEAPPLEP|SM8650|SM8650P|SM8650S|SM8650AC|SM8650AB) echo SM8650 ;;
    SUN|SM8750|SM8750P|SM8750S|SM8750AC|SM8750AB) echo SM8750 ;;
    SM8850|SM8850P|SM8850S|SM8850AC|SM8850AB) echo SM8850 ;;
    CAPE|SM8475|SM8475P|SM8475S|SM8475AC|SM8475AB) echo SM8475 ;;
    MT6989|MT6989[A-Z]|MT6991|MT6991[A-Z]|MT6993|MT6993[A-Z]|MT6995|MT6995[A-Z])
      printf '%.6s\n' "$1" ;;
    SM8845|SM8845P|SM8845AC|SM8845AB) echo SM8845 ;;
    SM8975|SM8975P|SM8975AC|SM8975AB) echo SM8975 ;;
  esac
}

soc_detect() {
  local prop raw tokens token key fallback=
  # Explicit model tokens outrank aliases even when a board property is earlier.
  for prop in ro.soc.model ro.vendor.soc.model ro.chipname ro.hardware.chipname ro.board.platform ro.vendor.qti.soc_model ro.hardware; do
    raw=$(getprop "$prop" 2>/dev/null) || continue
    # Do not collapse an explicit 888+ bin into the 888 base preset.
    case "$(soc_upper "$raw")" in
      *SM8350-AC*|*SM8350_AC*|*SM8350AC*) printf 'SM8350AC\n'; return ;;
    esac
    case "$(soc_upper "$raw")" in
      O1_ASIC|XRING\ O1|XRINGO1) printf 'O1_ASIC\n'; return ;;
    esac
    tokens=$(soc_upper "$raw" | tr -cs 'A-Z0-9' '\n')
    while IFS= read -r token; do
      key=$(soc_key "$token")
      if [ -z "$key" ]; then
        case "$token" in
          SM[0-9][0-9][0-9][0-9]|SM[0-9][0-9][0-9][0-9][A-Z]|SM[0-9][0-9][0-9][0-9][A-Z][A-Z]|MT[0-9][0-9][0-9][0-9]|MT[0-9][0-9][0-9][0-9][A-Z])
            printf '%s\n' "$token"; return ;;
        esac
      fi
      [ -n "$key" ] || continue
      case "$token" in
        SM*|MT*|GS301) printf '%s\n' "$key"; return ;;
        *) [ -n "$fallback" ] || fallback=$key ;;
      esac
    done <<EOF
$tokens
EOF
  done
  printf '%s' "$fallback"
}

# The installer leaves all current-boot ownership evidence intact. Only the
# new module's boot entry can retire obsolete, boot-local hardware records.
# Never interpret paths/values from these files or write to sysfs here.
sfc_legacy_names='gpu_mtk.saved threads.saved ktune.saved gpu_boost.saved msm.owned.saved soc-walt.saved msm.last uclamp.saved cpuset.saved bigoffline.saved govs.saved nodes.saved'
sfc_boot_uuid() {
  local id
  id=$(cat /proc/sys/kernel/random/boot_id 2>/dev/null) || return 1
  [ "${#id}" -eq 36 ] && [ "$id" != 00000000-0000-0000-0000-000000000000 ] &&
    printf '%s\n' "$id" | grep -Eq '^[0-9a-f]{8}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{12}$' || return 1
  printf '%s\n' "$id"
}
sfc_finish_upgrade() (
  umask 077
  ticket="$MODDIR/.sfc-upgrade-boot"
  [ -f "$ticket" ] && [ ! -L "$ticket" ] && [ "$(stat -c %s "$ticket")" = 37 ] || exit 1
  old=$(cat "$ticket") || exit 1
  printf '%s\n' "$old" | grep -Eq '^[0-9a-f]{8}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{12}$' || exit 1
  [ "$old" != 00000000-0000-0000-0000-000000000000 ] || exit 1
  current=$(sfc_boot_uuid) && [ "$current" != "$old" ] || exit 1
  for d in "$DATA" "$DATA/run"; do
    [ -d "$d" ] && [ ! -L "$d" ] && [ "$(stat -c %u "$d")" = "$(id -u)" ] || exit 1
  done
  exec 8<"$DATA" || exit 1
  flock -n 8 8>&8 || exit 1
  exec 9<"$DATA/run" || exit 1
  flock -n 9 9>&9 || exit 1
  if [ -e "$LOCK" ] || [ -L "$LOCK" ]; then
    [ -f "$LOCK" ] && [ ! -L "$LOCK" ] || exit 1
    exec 7<"$LOCK" || exit 1
    flock -n 7 7>&7 || exit 1
  fi
  if "$PIDOF" socfreqd >/dev/null 2>&1; then exit 1; else [ "$?" = 1 ] || exit 1; fi
  for f in "$DATA/.scene.pending" "$DATA/.reset.pending"; do
    [ ! -e "$f" ] && [ ! -L "$f" ] || exit 1
  done
  # /dev belongs to this boot. A file there is never a previous-boot leftover.
  for k in $sfc_legacy_names; do
    f="/dev/soc_freqcap/$k"
    [ ! -e "$f" ] && [ ! -L "$f" ] || exit 1
    f="$DATA/run/$k"
    if [ -e "$f" ] || [ -L "$f" ]; then
      [ -f "$f" ] && [ ! -L "$f" ] && [ "$(stat -c %h "$f")" = 1 ] &&
        [ "$(stat -c %u "$f")" = "$(id -u)" ] || exit 1
    fi
  done
  dest=
  for k in $sfc_legacy_names; do
    f="$DATA/run/$k"
    [ -e "$f" ] || continue
    if [ -z "$dest" ]; then
      dest=$(mktemp -d "$DATA/.legacy-archive.XXXXXX") || exit 1
      chmod 0700 "$dest" || exit 1
    fi
    [ ! -L "$f" ] && [ -f "$f" ] && [ "$(stat -c %h "$f")" = 1 ] || exit 1
    mv "$f" "$dest/$k" || exit 1
  done
  for k in $sfc_legacy_names; do
    for f in "$DATA/run/$k" "/dev/soc_freqcap/$k";do
      [ ! -e "$f" ] && [ ! -L "$f" ] || exit 1
    done
  done
  [ "$(cat "$ticket")" = "$old" ] && rm "$ticket" || exit 1
  printf 'Previous boot: legacy hardware records archived; user settings retained.\n' >>"$DATA/service.log" 2>/dev/null || :
)

# Prints the most specific match. The rules are ANDed; keep first on a tie.
soc_preset_file() {
  local dir="$1" soc="$2" cores="$3" brand model f score best= best_score=0
  [ -d "$dir" ] || return 0
  brand=$(soc_upper "$(getprop ro.product.brand 2>/dev/null)")
  model=$(soc_upper "$(getprop ro.product.model 2>/dev/null)")
  # 一次扫描全部规则，避免每次读取预设都为每颗芯片启动一个 awk。
  set -- "$dir"/*.conf
  [ -f "$1" ] || return 0
  best=$(awk -v soc="$soc" -v cores="$cores" -v brand="$brand" -v model="$model" '
    function finish() { if (!bad && n > score) { score=n; best=file } }
    FNR==1 { finish(); file=FILENAME; n=bad=0 }
    /^#match / {
      sub(/\r$/, ""); v=toupper(substr($0,index($0,"=")+1)); n++
      if (/^#match soc=/) { if (soc == "" || v != soc) bad=1 }
      else if (/^#match cores=/) { if (v != cores) bad=1 }
      else if (/^#match brand=/) { if (v != brand) bad=1 }
      else if (/^#match model=/) { if (v != model) bad=1 }
      else bad=1
    }
    END { finish(); print best }
  ' "$@") || return 1
  [ -z "$best" ] || printf '%s\n' "$best"
}
