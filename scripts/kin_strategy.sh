#!/system/bin/sh
# SPDX-License-Identifier: PolyForm-Noncommercial-1.0.0
# Shared by kin_* and AI mutations. No eval or wire-controlled file paths.
LC_ALL=C; export LC_ALL
KIN_DEF=$DATA/defaults/app_categories.conf
. "$ROOT/scripts/kin_profiles.sh" || die KIN_UNAVAILABLE 4

# Reuse the v2 GPU backend discovery in this command's process, but never its
# 12-point sampler. Reject malformed/oversized tables instead of trusting a subset.
ai_opps() {
  awk -v div="$1" -v lo="$2" -v hi="$3" '
    { for (i=1; i<=NF; i++) {
      if ($i !~ /^[0-9]+$/ || length($i)>10) {bad=1; exit}
      v=int($i/div)
      if (v<lo || v>hi) {bad=1; exit}
      if (seen[v]++) continue
      if (n>=256) {bad=1; exit}
      for (j=n; j>0 && a[j]>v; j--) a[j+1]=a[j]
      a[j+1]=v; n++
    }}
    END { if (!bad && n) for (i=1; i<=n; i++) printf "%s%s",a[i],(i==n?"\n":":") }'
}
kin_cpu() {
  for ki in $(ai_policy_paths); do
    kd=$AI_ROOT/sys/devices/system/cpu/cpufreq/policy$ki
    kl=$(ai_read_node "$kd/cpuinfo_min_freq" | ai_num 8000000)
    kh=$(ai_read_node "$kd/cpuinfo_max_freq" | ai_num 8000000)
    ke=$(ai_read_node "$kd/scaling_max_freq" | ai_num 8000000)
    kf=$(ai_read_node "$kd/scaling_min_freq" | ai_num 8000000)
    ko=$(ai_read_node "$kd/scaling_available_frequencies" | ai_opps 1 100000 8000000)
    printf '%s,%s,%s,%s,%s,%s\n' "$ki" "${kl:-0}" "${kh:-0}" "${ke:-0}" "${kf:-0}" "$ko"
  done
}
kin_sha() {
  ksum=$(sha256sum "$@" 2>/dev/null) || return 1
  ai_token_valid "${ksum%% *}" || return 1
  printf '%s\n' "${ksum%% *}"
}
kin_files() (
  [ ! -L "$DATA/defaults" ] || exit 1
  case "$kmode" in cap) kcaps=$DATA/ai_app_caps_cap.conf ;; smart) kcaps=$AI_CAPS_FILE ;; *) exit 1 ;; esac
  for kfile in "$CONF" "$CAT" "$KIN_DEF" "$DATA/defaults/app_categories_bal.conf" "$LIST" "$MODES" "$kcaps"; do
    ai_plain_path "$kfile" || exit 1
    if [ -f "$kfile" ]; then kin_sha "$kfile" || exit 1; else echo -; fi
  done
)
kin_probe() (
  [ ! -e "$PAUSE" ] && [ ! -e "$SAFEMODE" ] && ! module_disabled || exit 1
  if [ -n "$AI_ROOT" ]; then
    ai_fixture_ok || exit 1
    printf '%s %s %s\n' "${SOCFREQ_CONTEXT_FIXTURE_MODE:-$kmode}" "${SOCFREQ_CONTEXT_FIXTURE_PID:-12}" "${SOCFREQ_CONTEXT_FIXTURE_STAMP:-}"
  else
    [ -x "$BIN" ] && [ "$DATA" = /data/adb/soc_freqcap ] || exit 1
    "$BIN" ai-active-mode kin-stamp 2>/dev/null
  fi
)
kin_get() { printf '%s\n' "$kctx" | sed -n "s/^$1=//p"; }

# Read a single bounded daemon frame, check its inode/mtime and the authoritative
# live pid/loaded-stamps. The local token also covers the full hardware tables.
kin_capture() {
  kmode=$(ai_strategy) || die KIN_MODE 8
  kfiles=$(kin_files) || die READ 4
  kcpu=$(kin_cpu)
  ai_gpu_probe
  # A hardware table and readable node are not proof of write permission.
  kfloor=0; klock=0
  if [ "$ai_gpu_kind" = kgsl ]; then
    writable=0
    for node in "$ai_dev/max_freq" "$ai_kgsl/max_gpuclk" "$ai_kgsl/max_clock_mhz" "$ai_kgsl/max_pwrlevel"; do
      [ -f "$node" ] || continue
      bits=$(stat -Lc %a "$node" 2>/dev/null) || continue
      case "$bits" in *[2367]??|*[2367]?|*[2367]) writable=1 ;; esac
    done
    [ "$writable" = 1 ] || { ai_gpu_control=0; klock=1; }
    for node in "$ai_dev/min_freq" "$ai_kgsl/min_gpuclk"; do
      n=$(ai_read_node "$node" | ai_gpu_hz_to_mhz)
      [ "${n:-0}" -le "$kfloor" ] || kfloor=$n
    done
    n=$(ai_read_node "$ai_kgsl/min_clock_mhz" | ai_num 4000)
    [ "${n:-0}" -le "$kfloor" ] || kfloor=$n
  fi
  # A tick may replace status while the native verifier reads it. Retry only
  # whole snapshots, never combine a grant from one tick with another frame.
  kprobe= kframe= kstat=
  # Owner::acquire publishes a compatibility link in DATA/run. Pin the
  # canonical target directly; fixtures can only read their private files.
  local STATUS="$RUN/status"
  if [ -z "$AI_ROOT" ]; then
    [ "$DATA" = /data/adb/soc_freqcap ] && [ ! -L "$RUN" ] &&
      [ "$(readlink "$STATUS" 2>/dev/null)" = /dev/soc_freqcap/status ] &&
      [ ! -L /dev/soc_freqcap ] || die KIN_INACTIVE 8
    STATUS=/dev/soc_freqcap/status
  fi
  for attempt in 1 2 3; do
    [ ! -L "$RUN" ] && [ ! -L "$STATUS" ] && [ -f "$STATUS" ] || break
    kstat=$(stat -Lc '%i:%s:%Y' "$STATUS" 2>/dev/null) || continue
    bytes=${kstat#*:}; bytes=${bytes%%:*}
    [ "$bytes" -gt 0 ] && [ "$bytes" -le 8192 ] || continue
    raw=$(head -c 8193 "$STATUS" 2>/dev/null && printf .) || continue
    [ "${#raw}" -eq "$((bytes+1))" ] || continue
    kframe=${raw%.}
    probe=$(kin_probe) || continue
    [ "$kstat" = "$(stat -Lc '%i:%s:%Y' "$STATUS" 2>/dev/null)" ] || continue
    [ "$raw" = "$(head -c 8193 "$STATUS" 2>/dev/null && printf .)" ] || continue
    kprobe=$probe; break
  done
  [ "$kfiles" = "$(kin_files)" ] || die KIN_STALE 8
  kctx=$(printf '%s' "$kframe" | KIN_CPU_ROWS="$kcpu" KIN_PROBE="$kprobe" awk -F= -v mode="$kmode" \
    -v now="$(date +%s)" -v meta="$kstat" -v conf="$CONF" -v gkind="$ai_gpu_kind" \
    -v gfloor="$kfloor" -v locked="$klock" -v gctrl="$ai_gpu_control" -v gmax="${ai_gpu_max:-0}" -v gcap="${ai_gpu_cap:-0}" -v gtable="$ai_gpu_opps" '
    function num(x){return x ~ /^(0|[1-9][0-9]*)$/ && length(x)<=10}
    function flag(x){return x ~ /^[01]$/}
    function bit(x){return x=="1" ? 1 : 0}
    function text(x){return x ~ /^[a-zA-Z0-9_-]+$/ && length(x)<=32 ? x : ""}
    function emit(k,v){print k "=" v}
    function cluster(i,  a,b,d,k,matchhw,ok,live,t,n,eff,cap){
      split(rows[i+1],a,","); split(s["kin_cpu" i],b,",")
      k="cpu_c" i "_"; n=split(a[6],t,":")
      matchhw=(dual && a[1]==b[1] && a[2]==b[2] && a[3]==b[3] && num(b[1]) && num(b[2]) && num(b[3]))
      eff=(a[4]+0>=a[2]+0 && a[4]+0<=a[3]+0) ? a[4] : 0
      cap=matchhw && num(b[4]) && b[4]+0>=a[2]+0 && b[4]+0<=a[3]+0 ? b[4] : 0
      ok=dual && a[2]>=100000 && a[3]+0>a[2]+0 && n>=3 && t[1]==a[2] && t[n]+0<=a[3]+0
      live=fresh && matchhw && num(b[5]) && eff>0 && eff==b[5] && b[6]=="0" && b[7]=="0" && flag(b[8]) && cap>0
      if (matchhw && (bit(b[8]) || (eff>0 && cap>0 && eff+0<cap+0))) vendor=1
      if (matchhw && (bit(b[7]) || (a[5]>0 && a[5]+0>=cap+0))) ext=1
      emit("policy_c" i, dual?a[1]:""); emit(k "floor",dual?a[5]:0); emit(k "min",dual?a[2]:0); emit(k "max",dual?a[3]:0)
      emit(k "opps",dual?a[6]:""); emit(k "cap",cap); emit(k "effective",dual?eff:0); emit(k "readback_fresh",live?1:0)
      return ok && live && a[5]+0>=a[2]+0 && a[5]+0<eff+0
    }
    { if ($1 ~ /^(kin_[a-z0-9_]+|smart_tuning_protocol|battery_bias|learn_progress|learn_rate|learning_weight|pid|strat|screen|state|reason|cat|src|gsrc|fgtype|fg|handoff_pending|fsm|fsmw|fsm_bounds|fsm_learn|learn_gen|alpha|gpu_cap|gpu_result|telemetry_ms|temp|batt|chg|bcut|th|hrs|hrh)$/) {
        if (NF!=2 || seen[$1]++) bad=1
        s[$1]=$2
    }}
    END {
      while ((rc=getline l < conf)>0) {
        sub(/^[ \t]*/,"",l); j=index(l,"="); if (!j) continue
        k=substr(l,1,j-1); if (k !~ /^(STRATEGY|FSM_BOUNDS|FSM_LEARN|FSM_BATTERY_BIAS|FSM_LEARN_PROGRESS|FSM_LEARN_RATE|APP_PROFILE)$/) continue
        if (key[k]++) bad=1
        cfg[k]=substr(l,j+1);sub(/[ 	]*#.*/,"",cfg[k]);gsub(/^[ 	]+|[ 	\r]+$/,"",cfg[k])
      }
      close(conf); if (rc<0 || cfg["STRATEGY"]!=mode) bad=1
      np=split(ENVIRON["KIN_PROBE"],p," "); split(meta,m,":")
      fresh=!bad && s["kin_protocol"]~/^3$/ && s["kin_fresh"]~/^1$/ && s["pid"]~/^[1-9][0-9]*$/ &&
        s["kin_overlay"]~/^[0-9a-f]+$/ && length(s["kin_overlay"])<=16 &&
        np==3 && p[1]==mode && ("x" p[2])==("x" s["pid"]) && s["strat"]==(mode=="smart"?"1":"0") &&
        p[3]~/^[0-9a-f]+:[0-9a-f]+:[0-9a-f]+:[0-9a-f]+:[0-9a-f]+$/ && ("x" p[3])==("x" s["kin_loaded"]) &&
        m[2]>0 && m[2]<=8192 && num(m[3]) && now>=m[3] && now-m[3]<=15 &&
        num(s["telemetry_ms"]) && s["telemetry_ms"]+(now-m[3])*1000<=15000
      emit("protocol",3); emit("mode",mode); emit("fresh",fresh?1:0)
      dual=(split(ENVIRON["KIN_CPU_ROWS"],rows,"\n")==2)
      split(rows[1],x,","); split(rows[2],y,",")
      dual=dual && x[1]+0<y[1]+0 && y[1]+0<=254 && x[3]+0<y[3]+0
      ext=bit(s["kin_external"]) || bit(s["handoff_pending"]) || s["reason"]!="-" ||
        s["src"]!~/^(fsm|category|global)$/ || s["gsrc"]!~/^(fsm|category|global)$/
      vendor=0
      c0=cluster(0); c1=cluster(1)
      ng=split(gtable,points,":"); split(s["gpu_cap"],g,",")
      gt=gctrl==1 && ng>=3 && gmax<=4000 && gcap+0>=points[1]+0 && gcap+0<=gmax+0
      gr=gt && fresh && num(g[2]) && num(g[3]) && g[2]>0 && g[3]>0 && g[4]~/^[123]$/ && g[5]=="0" && int(g[3]/1000000)==gcap
      if (s["gpu_result"] != "matched" || g[3]+0!=g[2]+0) gr=0
      if (s["gpu_result"]=="locked") {locked=1;gt=gr=0}
      emit("gpu_locked",locked); emit("gpu_floor_mhz",gfloor);emit("gpu_result",text(s["gpu_result"]))
      emit("app_profile",cfg["APP_PROFILE"]=="1" && s["kin_app_profile"]=="1"?1:0)
      emit("loaded_profile",text(s["kin_profile"]))
      if (g[5]=="1" && gt) gr=0
      if (gt && num(g[2]) && (int(g[2]/1000000)>gcap || (num(g[3]) && g[3]>0 && g[3]+0<g[2]+0))) vendor=1
      emit("gpu_kind",gkind); emit("gpu_tunable",gt?1:0); emit("gpu_max_mhz",gmax); emit("gpu_cap_mhz",gcap)
      emit("gpu_opps_mhz",gtable); emit("gpu_readback_fresh",gr?1:0)
      split("DEEP_IDLE LIGHT_IDLE MODERATE HEAVY SUSTAINED GAMING",names," ")
      fsm=mode=="smart" && s["fsm"]~/^[0-5]$/ ? names[1+s["fsm"]] : ""
      game=s["state"]=="game" || s["fgtype"]=="0" || s["reason"]=="game" || fsm=="GAMING"
      gen=num(s["learn_gen"]) ? s["learn_gen"] : ""
      alpha=num(s["alpha"]) && s["alpha"]<=1000 ? s["alpha"] : ""
      emit("state",text(s["state"])); emit("fsm",fsm); emit("reason",text(s["reason"])); emit("category",text(s["cat"]))
      emit("alpha",alpha); emit("generation",gen); emit("fsm_bounds",bit(s["fsm_bounds"])); emit("fsm_learn",bit(s["fsm_learn"]))
      t=num(s["temp"]) && s["temp"]<=125 ? s["temp"] : 0
      b=num(s["batt"]) && s["batt"]<=100 ? s["batt"] : ""
      hot=bit(s["kin_hot"]) || t>=54 || s["th"]+0>0
      low=bit(s["kin_lowbat"]) || (length(b) && b<=20) || s["bcut"]+0>0
      known=t>0 && length(b) && flag(s["chg"]) && flag(s["kin_lowbat"]) && flag(s["kin_hot"]) &&
        flag(s["hrs"]) && flag(s["hrh"]) && num(s["bcut"]) && num(s["th"])
      protect=!known || low || hot || bit(s["hrs"]) || bit(s["hrh"]) || vendor || fsm=="SUSTAINED"
      stable=fresh && c0 && c1 && s["screen"]=="on" && s["state"]=="normal" && s["handoff_pending"]=="0" &&
        flag(s["kin_external"]) && s["fgtype"]~/^(-1|[0-9]+)$/ && s["fg"]!="" && s["fg"]!="-" &&
        s["cat"]~/^(video|social|reading|tool|news|audio|-)$/ && (mode=="cap" || (fsm!="" && s["fsmw"]=="0"))
      granted=s["kin_tune_axes"]~/^1$/ && (mode=="cap" || s["smart_tuning_protocol"]~/^2$/)
      safe=granted && stable && !protect && !ext && !game
      strategy=safe && mode=="smart" && length(gen) && length(alpha) && cfg["FSM_BOUNDS"]=="1" &&
        cfg["FSM_LEARN"]=="1" && s["fsm_bounds"]=="1" && s["fsm_learn"]=="1"
      category=strategy && cfg["APP_PROFILE"]=="1" && s["kin_app_profile"]=="1"
      fixed=safe && mode=="cap"
      emit("stable",stable?1:0); emit("safe",safe?1:0); emit("strategy_ready",strategy?1:0)
      emit("category_ready",category?1:0); emit("fixed_cap_ready",fixed?1:0); emit("write_capable",(fixed||strategy)?1:0)
      emit("kin_fresh",fresh?1:0); emit("kin_tune_axes",(fixed||strategy)?1:0)
      emit("protected",protect?1:0); emit("game",game?1:0); emit("external",ext?1:0)
      emit("temp",t); emit("batt",b); emit("charging",bit(s["chg"])); emit("lowbat",low?1:0)
      emit("thermal_state",!known?"unknown":hot?"hot":"normal")
      emit("battery_state",!known?"unknown":low?"low":bit(s["chg"])?"charging":"normal")
      emit("hard_clamp",bit(s["hrh"])); emit("soft_clamp",bit(s["hrs"])); emit("vendor_clamp",vendor?1:0)
    }') || die READ 4
  # Bind a preview to one target and to stable safety inputs, not tick counters
  # or continuously changing raw temperature within the same safe band.
  kscope=$(printf '%s\n' "$kframe" | awk -F= '$1~/^(kin_curve[0-4]|kin_loaded|kin_overlay|battery_bias|learn_progress|learn_rate|pid|src|gsrc|fg|prime)$/ {print}')
  kstamp=$({ printf '%s\n' "$kfiles" "$kcpu" "$kprobe" "$kscope" "${kkind:-}:${ktarget:-}";
    printf '%s\n' "$kctx" | sed '/^temp=/d; /^batt=/d'; } | kin_sha) || die READ 4
  kctx="$kctx
config_stamp=$kstamp"
}
cmd_kin_context() {
  [ "$#" -eq 0 ] || die BAD_ARGS
  kin_capture
  printf '%s\n' "$kctx"
}

kin_target() {
  case "$1" in kind=profile|kind=state|kind=category) ;; *) die BAD_KEY ;; esac
  case "$2" in target=*) ;; *) die BAD_KEY ;; esac
  kkind=${1#kind=}; ktarget=${2#target=}; kbase=0
  case "$kkind:$ktarget" in
    state:deep_idle) kid=0; ks=DEEP ;;
    state:light_idle) kid=1; ks=LIGHT ;;
    state:moderate) kid=2; ks=MOD ;;
    state:heavy) kid=3; ks=HEAVY ;;
    state:sustained) kid=4; ks=SUSTAIN ;;
    category:video) kbase=44 ;;
    category:social) kbase=55 ;;
    category:reading) kbase=50 ;;
    category:news|category:audio) kbase=100 ;;
    profile:balance|profile:performance|profile:powersave|profile:fast|profile:video|profile:social|profile:reading|profile:music) kdest=$CONF;return 0 ;;
    *) die BAD_KEY ;;
  esac
  if [ "$kkind" = state ]; then
    kdest=$CONF; kL=FSM_CPU_${ks}_OTHER; kB=FSM_CPU_${ks}_BIG; kG=FSM_GPU_$ks
  else
    kdest=$CAT; kL=${ktarget}_cpu_little; kB=${ktarget}_cpu_big; kG=${ktarget}_gpu
  fi
}

# Decode only the selected row; reject malformed or ambiguous assignments.
# Category precedence matches cat_load_paths: defaults first, generic CPU resets
# both, then any later axis-specific assignments. Never initialize a missing file.
kin_row() {
  kd=/dev/null; kc=
  if [ "$kkind" = state ]; then
    kc=$(printf '%s\n' "$kframe" | sed -n "s/^kin_curve$kid=//p")
  elif [ -f "$KIN_DEF" ]; then kd=$KIN_DEF; fi
  awk -v cat="$ktarget" -v state="$kkind" -v lkey="$kL" -v bkey="$kB" -v gkey="$kG" \
      -v defaults="$kd" -v base="$kbase" -v curve="$kc" '
    function valid(v,lo){return v ~ /^(0|[1-9][0-9]?[0-9]?)$/ && (v+0)>=lo && (v+0)<=100}
    function put(i,v,d){if(d) b[i]=v; else {a[i]=v; set[i]=1}}
    BEGIN {
      if (state=="state") {
        if (split(curve,b,",")!=3 || !valid(b[1],10) || !valid(b[2],10) || !valid(b[3],1)) bad=1
      } else { b[1]=base; b[2]=base; b[3]=0 }
    }
    { line=$0; sub(/\r$/,"",line); sub(/^[ \t]+/,"",line)
      if (state=="category" && length($0)>=511) bad=1
      if (line~/^(#|$)/) next
      n=index(line,"="); if(!n) next
      k=substr(line,1,n-1); v=substr(line,n+1); orig=k; sub(/[ \t]+$/,"",k)
      if (state=="category") {
        j=index(k,"_"); if(!j || tolower(substr(k,1,j-1))!=cat) next
        k=cat substr(k,j)
      }
      i=k==lkey?1:k==bkey?2:k==gkey?3:(state=="category" && k==cat "_cpu"?4:0)
      if(!i) next
      sub(/#.*/,"",v); gsub(/^[ \t]+|[ \t]+$/,"",v)
      if (state=="state" && (orig!=k || length($0)>=512)) bad=1
      if (state=="state" && v=="") v=0
      if (seen[FILENAME,k]++ || !valid(v,0) || (i!=3 && (v+0)!=0 && (v+0)<10)) bad=1
      d=FILENAME==defaults
      if (i==4) { put(1,v,d); put(2,v,d) } else put(i,v,d)
    }
    END {
      if (bad) exit 1
      for(i=1;i<=3;i++) {
        inherited=!set[i] || (state=="state" && a[i]==0)
        current=inherited?b[i]:a[i]
        if(!valid(current,i==3?0:10)) exit 1
        saved=(state=="state" && inherited)?0:current
        print current,b[i],inherited?1:0,saved
      }
    }' "$kd" "$1"
}
kin_preview() {
  if [ "$kkind" = profile ]; then kin_profile_preview;return;fi
  kin_capture
  [ "$kmode" = smart ] || die KIN_MODE 8
  [ "$(kin_get strategy_ready)" = 1 ] || die KIN_UNSAFE 8
  if [ "$kkind" = category ]; then
    [ "$(kin_get category_ready)" = 1 ] && [ -s "$CAT" ] || die KIN_UNSAFE 8
  fi
  krow=$(kin_row "$kdest") || die KIN_CONFIG 8
  [ "$kfiles" = "$(kin_files)" ] || die KIN_STALE 8
  kraise=1; [ "$ktarget" != sustained ] || kraise=0
  kgpu=$(kin_get gpu_readback_fresh)
  kgen=$(kin_get generation)
}
cmd_kin_prepare() {
  [ "$#" -eq 2 ] || die BAD_ARGS
  kin_target "$@"; kin_preview
  printf '%s\nkind=%s\ntarget=%s\nallow_raise=%s\n' "$kctx" "$kkind" "$ktarget" "$kraise"
  if [ "$kkind" = profile ];then printf 'profile_ready=1\n%s\n' "$krow";return;fi
  printf '%s\n' "$krow" | awk -v gpu="$kgpu" '
    BEGIN { split("little big gpu",a," ") }
    { ok=NR!=3 || gpu==1; print "current_" a[NR] "=" (ok?$1:"")
      print "baseline_" a[NR] "=" (ok?$2:""); print "inherited_" a[NR] "=" (ok?$3:0) }'
}

# Compute a sparse change set from a single preview. No user-controlled key name
# is ever forwarded to config setters or used as a path/awk expression.
kin_plan() {
  kpairs=; kseen=' '; kcount=0
  for item in "$@"; do
    case "$item" in *=*:*) ;; *) die BAD_ARGS ;; esac
    axis=${item%%=*}; val=${item#*=}; old=${val%%:*}; new=${val#*:}; lo=10
    case "$axis" in
      little) idx=1; key=$kL ;;
      big) idx=2; key=$kB ;;
      gpu) idx=3; key=$kG; lo=0; [ "$kgpu" = 1 ] || die KIN_GPU 8 ;;
      *) die BAD_KEY ;;
    esac
    case "$kseen" in *" $axis "*) die BAD_ARGS ;; esac
    kseen="$kseen$axis "
    ai_pct "$old" "$lo" || die RANGE
    if [ "$new" != 0 ] || [ "$kkind" != state ];then ai_pct "$new" "$lo" || die RANGE;fi
    actual=$(printf '%s\n' "$krow" | awk -v i="$idx" 'NR==i {print $1}')
    [ "$actual" = "$old" ] || die KIN_STALE 8
    [ "$old" != "$new" ] || continue
    if [ "$kraise" = 0 ]; then
      [ "$new" -gt 0 ] && [ "$new" -lt "$old" ] || die KIN_UNSAFE 8
    fi
    if [ "$new" = 0 ] && [ "$kkind" = state ] &&
       [ "$(printf '%s\n' "$krow" | awk -v i="$idx" 'NR==i {print $4}')" = 0 ]; then continue; fi
    kpairs="${kpairs:+$kpairs }$key=$new"; kcount=$((kcount+1))
  done
  [ "$kcount" -gt 0 ] || die KIN_UNCHANGED 8
}

# Sparse equivalent of cat_set_many: append changed fields after the generic
# *_cpu setting, without freezing inherited axes, touching memberships, or
# normalizing unrelated lines. One same-directory rename under api_write_lock.
kin_commit() (
  umask 077
  tmp=$(mktemp "$DATA/.kin.XXXXXX") || die WRITE 5
  trap 'rm -f -- "$tmp"' EXIT
  trap 'exit 1' HUP INT TERM
  awk -v pairs="$kpairs" -v cat="$ktarget" -v kind="$kkind" '
    BEGIN {
      n=split(pairs,a," ")
      for(i=1;i<=n;i++){split(a[i],p,"="); remove[p[1]]=1}
    }
    { k=substr($0,1,index($0,"=")-1); gsub(/^[ \t]+|[ \t]+$/,"",k)
      if(kind=="category" && index(k,"_")) {
        j=index(k,"_"); k=tolower(substr(k,1,j-1)) substr(k,j)
      }
      if(!(k in remove)) print
    }
    END {for(i=1;i<=n;i++)print a[i]}' "$kdest" > "$tmp" || die WRITE 5
  [ "$kkind" != state ] || [ "$(wc -c < "$tmp")" -le 262144 ] || die WRITE 5
  staged=$(kin_row "$tmp") || die VERIFY 6
  printf '%s\n' "$staged" | awk -v l="$kL" -v b="$kB" -v g="$kG" -v pairs="$kpairs" '
    BEGIN { n=split(pairs,a," "); for(i=1;i<=n;i++){split(a[i],p,"="); want[p[1]]=p[2]} }
    { k=(NR==1?l:NR==2?b:g); if ((k in want) && $4!=want[k]) exit 1 }' || die VERIFY 6
  expected=$(kin_sha "$tmp") || die WRITE 5
  # Re-read the complete live policy and both files immediately before rename.
  prior=$krow
  kin_preview
  [ "$kstamp" = "$token" ] && [ "$kgen" = "$generation" ] && [ "$krow" = "$prior" ] || die KIN_STALE 8
  ai_plain_path "$kdest" && [ -f "$kdest" ] && mv -fT -- "$tmp" "$kdest" || die WRITE 5
  # A successful rename is not proof of a successful read-back. On divergence
  # never blindly roll back over another writer; surface an explicit VERIFY error.
  ai_plain_path "$kdest" && [ "$(kin_sha "$kdest")" = "$expected" ] || die VERIFY 6
  saved=$(kin_row "$kdest") || die VERIFY 6
  [ "$saved" = "$staged" ] || die VERIFY 6
  printf 'protocol=3\nverified=1\nchanged=%s\nkind=%s\ntarget=%s\n' "$kcount" "$kkind" "$ktarget"
  printf '%s\n' "$saved" | awk -v gpu="$kgpu" 'BEGIN {split("little big gpu",a," ")}
    {print "saved_" a[NR] "=" ((NR!=3 || gpu==1)?$4:"")}'
)
cmd_kin_apply() {
  [ "$_API_LOCK_HELD" = 1 ] || die BUSY 8
  [ "$#" -ge 5 ] && [ "$#" -le 7 ] || die BAD_ARGS
  kin_target "$1" "$2"
  case "$3" in generation=*) generation=${3#generation=} ;; *) die BAD_ARGS ;; esac
  case "$4" in config_stamp=*) token=${4#config_stamp=} ;; *) die BAD_ARGS ;; esac
  case "$generation" in ''|*[!0-9]*|0[0-9]*) die BAD_ARGS ;; esac
  ai_token_valid "$token" || die BAD_ARGS
  shift 4
  kin_preview
  [ "$generation" = "$kgen" ] && [ "$token" = "$kstamp" ] || die KIN_STALE 8
  if [ "$kkind" = profile ];then kin_profile_plan "$@"; kin_profile_commit;return;fi
  kin_plan "$@"
  kin_commit
}
