#!/system/bin/sh
# Shared by installer and controller: detect by known tokens, not by missing properties.
soc_upper() { printf '%s' "$1" | tr 'a-z' 'A-Z' | tr -d '\r'; }

soc_key() {
  case "$1" in
    LAHAINA|SM8350) echo SM8350 ;;
    SM8450|SM8450AC|SM8450AB) echo SM8450 ;;
    MT6983) echo MT6983 ;;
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
        SM*|MT*) printf '%s\n' "$key"; return ;;
        *) [ -n "$fallback" ] || fallback=$key ;;
      esac
    done <<EOF
$tokens
EOF
  done
  printf '%s' "$fallback"
}

# Prints the most specific match. The rules are ANDed; keep first on a tie.
soc_preset_file() {
  local dir="$1" soc="$2" cores="$3" brand model f score best= best_score=0
  [ -d "$dir" ] || return 0
  brand=$(soc_upper "$(getprop ro.product.brand 2>/dev/null)")
  model=$(soc_upper "$(getprop ro.product.model 2>/dev/null)")
  for f in "$dir"/*.conf; do
    [ -f "$f" ] || continue
    score=$(awk -v soc="$soc" -v cores="$cores" -v brand="$brand" -v model="$model" '
      /^#match / {
        sub(/\r$/, ""); v=toupper(substr($0,index($0,"=")+1)); n++;
        if (/^#match soc=/) { if (soc == "" || v != soc) bad=1 }
        else if (/^#match cores=/) { if (v != cores) bad=1 }
        else if (/^#match brand=/) { if (v != brand) bad=1 }
        else if (/^#match model=/) { if (v != model) bad=1 }
        else bad=1;
      }
      END {print (n && !bad) ? n : 0}
    ' "$f") || continue
    if [ "$score" -gt "$best_score" ]; then best="$f"; best_score=$score; fi
  done
  [ -z "$best" ] || printf '%s\n' "$best"
}
