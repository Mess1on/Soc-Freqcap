#!/system/bin/sh
# SPDX-License-Identifier: PolyForm-Noncommercial-1.0.0
# Sourced only by kin_strategy.sh. Profiles are sparse per-axis overrides in
# socfreq.conf so one atomic rename also triggers the existing reload path.
kin_profile_row() {
  KIN_PROFILE_FIELDS="$kctx" awk -v id="$ktarget" '
    function fail(){bad=1;exit 1}
    function ord(v){return v~/^[1-9][0-9]*$/ && length(v)<=7}
    function row(axis,key,gpu,   n,i,op,lo,hi,m,pre,cur,point,ok){
      pre=gpu?"gpu_":"cpu_c" key "_"
      n=split(ctx[pre (gpu?"opps_mhz":"opps")],op,":")
      lo=ctx[pre (gpu?"floor_mhz":"floor")]+0
      if(lo<op[1]+0)lo=op[1]+0
      hi=ctx[pre (gpu?"max_mhz":"max")]+0
      m="KIN_PROFILE_" id "_" axis
      cur=(m in v)?v[m]:op[n]
      ok=n>=3 && ctx[pre "readback_fresh"]==1 && (!gpu || ctx["gpu_tunable"]==1)
      if(ok){
        point=0; for(i=1;i<=n;i++) if(op[i]==cur)point=i
        if(!point || (cur+0)<=lo || (cur+0)>hi || !ord(cur))ok=0
      }
      print "current_" axis "=" (ok?cur:"")
      print "min_" axis "=" (ok?lo:"")
      print "inherited_" axis "=" ((m in v)?0:1)
      if(ok) axes++
    }
    BEGIN {
      n=split(ENVIRON["KIN_PROFILE_FIELDS"],a,"\n");for(i=1;i<=n;i++){split(a[i],b,"=");ctx[b[1]]=b[2]}
      active="off"
    }
    /^[ \t]*KIN_PROFILE_/ {
      if(NF!=1 || $0!~/^KIN_PROFILE_[a-z_]+=[a-z0-9]+$/)fail()
      split($0,a,"="); if(seen[a[1]]++)fail()
      if(a[1]=="KIN_PROFILE_active"){
        if(a[2]!~/^(off|balance|performance|powersave|fast|video|social|reading|music)$/)fail()
        active=a[2]
      }else{
        if(a[1]!~/^KIN_PROFILE_(balance|performance|powersave|fast|video|social|reading|music)_(little|big|gpu)$/ || !ord(a[2]))fail()
        v[a[1]]=a[2]
      }
    }
    END{
      if(bad)exit 1
      print "active_profile=" active
      row("little",0,0);row("big",1,0);row("gpu",2,1)
      if(!axes)exit 1
    }' "$1"
}
kin_profile_preview() {
  kin_capture
  [ "$(kin_get write_capable)" = 1 ] && [ "$(kin_get safe)" = 1 ] || die KIN_UNSAFE 8
  krow=$(kin_profile_row "$CONF") || die KIN_CONFIG 8
  case "$ktarget" in balance|performance|powersave|fast) ;; *)
    [ "$(kin_get app_profile)" = 1 ] || [ "$(kin_profile_field active_profile)" = "$ktarget" ] || die KIN_CATEGORY 8 ;;
  esac
  [ "$kfiles" = "$(kin_files)" ] || die KIN_STALE 8
  kgen=$(kin_get generation); [ -n "$kgen" ] || die KIN_UNSAFE 8
  kraise=1
}
kin_profile_field(){ printf '%s\n' "$krow" | sed -n "s/^$1=//p"; }
kin_profile_plan() {
  case "$ktarget" in balance|performance|powersave|fast) ;; *)
    [ "$(kin_get app_profile)" = 1 ] || [ "$*" = activate=0 ] || die KIN_CATEGORY 8 ;;
  esac
  kpairs=; kseen=' '; kcount=0
  for item in "$@"; do
    case "$item" in
      activate=1|activate=0)
        [ "$#" = 1 ] || die BAD_ARGS
        was=$(kin_profile_field active_profile)
        if [ "$item" = activate=1 ]; then
          [ "$was" != "$ktarget" ] || die KIN_UNCHANGED 8
          next=$ktarget
        else
          [ "$was" = "$ktarget" ] || die KIN_STALE 8
          next=off
        fi
        kpairs="KIN_PROFILE_active=$next"; kcount=1;return 0 ;;
      little=*:*|big=*:*|gpu=*:*) ;;
      *) die BAD_KEY ;;
    esac
    axis=${item%%=*}; val=${item#*=}; old=${val%%:*}; new=${val#*:}
    for n in "$old" "$new"; do
      case "$n" in ''|*[!0-9]*|0*) die RANGE ;; esac
      [ "${#n}" -le 7 ] || die RANGE
    done
    case "$kseen" in *" $axis "*) die BAD_ARGS ;; esac
    kseen="$kseen$axis "
    case "$axis" in little) table=cpu_c0_opps ;; big) table=cpu_c1_opps ;; gpu) table=gpu_opps_mhz ;; esac
    kcur=$(kin_profile_field current_$axis); kmin=$(kin_profile_field min_$axis)
    [ -n "$kcur" ] && [ -n "$kmin" ] || die KIN_UNSAFE 8
    [ "$kcur" = "$old" ] || die KIN_STALE 8
    [ "$new" -gt "$kmin" ] || die RANGE
    case ":$(kin_get "$table"):" in *":$new:"*) ;; *) die RANGE ;; esac
    [ "$old" != "$new" ] || continue
    kpairs="${kpairs:+$kpairs }KIN_PROFILE_${ktarget}_$axis=$new"; kcount=$((kcount+1))
  done
  [ "$kcount" -gt 0 ] || die KIN_UNCHANGED 8
}
kin_profile_commit() (
  umask 077
  tmp=$(mktemp "$DATA/.kinprofile.XXXXXX") || die WRITE 5
  trap 'rm -f -- "$tmp"' EXIT
  trap 'exit 1' HUP INT TERM
  awk -v pairs="$kpairs" '
    BEGIN{n=split(pairs,a," ");for(i=1;i<=n;i++){split(a[i],p,"=");edited[p[1]]=1}}
    {k=substr($0,1,index($0,"=")-1);if(!(k in edited))print}
    END{for(i=1;i<=n;i++)print a[i]}' "$CONF" > "$tmp" || die WRITE 5
  [ "$(wc -c < "$tmp")" -le 262144 ] || die WRITE 5
  staged=$(kin_profile_row "$tmp") || die VERIFY 6
  for kv in $kpairs; do
    key=${kv%%=*}; key=${key##*_}; [ "$key" = active ] && key=active_profile || key=current_$key
    printf '%s\n' "$staged" | grep -Fxq "$key=${kv#*=}" || die VERIFY 6
  done
  expected=$(kin_sha "$tmp") || die WRITE 5
  prior=$krow
  kin_profile_preview
  [ "$kstamp" = "$token" ] && [ "$kgen" = "$generation" ] && [ "$krow" = "$prior" ] || die KIN_STALE 8
  ai_plain_path "$CONF" && [ -f "$CONF" ] && mv -fT -- "$tmp" "$CONF" || die WRITE 5
  ai_plain_path "$CONF" && [ "$(kin_sha "$CONF")" = "$expected" ] || die VERIFY 6
  saved=$(kin_profile_row "$CONF") || die VERIFY 6
  [ "$saved" = "$staged" ] || die VERIFY 6
  printf 'protocol=3\nverified=1\nchanged=%s\nkind=profile\ntarget=%s\n' "$kcount" "$ktarget"
  printf '%s\n' "$saved" | sed -n 's/^current_/saved_/p; /^active_profile=/p'
)
