#!/system/bin/sh
# SPDX-License-Identifier: PolyForm-Noncommercial-1.0.0
# AI domain v4: read and atomically apply the complete parameter set of one
# strategy domain (limit / smart / app) with a content stamp as CAS witness.

ai_domain_valid() {
  case "$1" in limit|smart|app) return 0 ;; *) return 1 ;; esac
}

ai_domain_keys() {
  case "$1" in
    limit)
      printf '%s\n' CPU_PCT_BIG CPU_PCT_MID2 CPU_PCT_MID CPU_PCT_LITTLE GPU_PCT \
        PERF_STRENGTH SCREEN_POLICY GPU_BOOST_OFF BIG_MIN BIG_OFFLINE ;;
    smart)
      printf '%s\n' FSM_BATTERY_BIAS FSM_LEARN_PROGRESS FSM_LEARN_RATE FSM_BOUNDS FSM_LEARN \
        FSM_ALPHA FSM_TEMP_IN FSM_TEMP_OUT COOL_PERF CHARGE_SAVER DRAIN_HIGH
      for _s in DEEP LIGHT MOD HEAVY SUSTAIN GAME; do
        printf 'FSM_CPU_%s_BIG\nFSM_CPU_%s_OTHER\nFSM_GPU_%s\n' "$_s" "$_s" "$_s"
      done ;;
    app)
      for _c in video social reading news audio; do
        printf '%s_cpu_little\n%s_cpu_big\n%s_gpu\n' "$_c" "$_c" "$_c"
      done ;;
  esac
}

ai_domain_key_ok() {
  case " $(ai_domain_keys "$1" | tr '\n' ' ') " in *" $2 "*) return 0 ;; esac
  return 1
}

ai_domain_stamp() {
  case "$1" in
    app) cat_get ;;
    limit|smart) cat "$CONF" ;;
    *) return 1 ;;
  esac | sha256sum | awk '{ print $1 }'
}

# Effective integer value for one domain key. Defaults mirror the daemon and
# the app UI so missing optional keys remain visible and safe to edit.
ai_domain_conf_value() {
  _av=$(conf_read "$1")
  case "$1" in
    SCREEN_POLICY) case "$_av" in uncap) printf '0\n' ;; *) printf '1\n' ;; esac ;;
    PERF_STRENGTH) printf '%s\n' "${_av:-0}" ;;
    GPU_BOOST_OFF|BIG_MIN|BIG_OFFLINE) printf '%s\n' "${_av:-0}" ;;
    FSM_BATTERY_BIAS) printf '%s\n' "${_av:-0}" ;;
    FSM_LEARN_PROGRESS) printf '%s\n' "${_av:--1}" ;;
    FSM_LEARN_RATE) printf '%s\n' "${_av:-80}" ;;
    FSM_BOUNDS|FSM_LEARN|COOL_PERF) printf '%s\n' "${_av:-1}" ;;
    FSM_ALPHA|CHARGE_SAVER) printf '%s\n' "${_av:-0}" ;;
    FSM_TEMP_IN) printf '%s\n' "${_av:-54}" ;;
    FSM_TEMP_OUT) printf '%s\n' "${_av:-48}" ;;
    DRAIN_HIGH) printf '%s\n' "${_av:-14}" ;;
    FSM_CPU_*_BIG|FSM_CPU_*_OTHER|FSM_GPU_*) printf '%s\n' "${_av:-0}" ;;
    CPU_PCT_*|GPU_PCT) [ -n "$_av" ] && printf '%s\n' "$_av" ;;
  esac
}

ai_domain_app_dump() {
  cat_get | awk -F= '
    /^(video|social|reading|news|audio)_(cpu_little|cpu_big|cpu|cpu_mid2|cpu_mid|gpu)=/ {
      if ($2 ~ /^[0-9]+$/ && length($2) <= 3 && $2 + 0 <= 100) v[$1] = $2
    }
    END {
      n = split("video social reading news audio", c, " ")
      for (i = 1; i <= n; i++) {
        k = c[i]; bk = k "_cpu"; lk = k "_cpu_little"; bkey = k "_cpu_big"; gk = k "_gpu"
        base = (bk in v) ? v[bk] : ""
        little = (lk in v) ? v[lk] : base
        big = (bkey in v) ? v[bkey] : base
        gpu = (gk in v) ? v[gk] : "0"
        if (little != "") print "current_" k "_cpu_little=" little
        if (big != "") print "current_" k "_cpu_big=" big
        print "current_" k "_gpu=" (gpu == "" ? "0" : gpu)
      }
    }'
}

ai_domain_app_value() {
  _ac=$1; _aa=$2
  cat_get | awk -F= -v c="$_ac" -v a="$_aa" '
    /^(video|social|reading|news|audio)_(cpu_little|cpu_big|cpu|cpu_mid2|cpu_mid|gpu)=/ {
      if ($2 ~ /^[0-9]+$/ && length($2) <= 3 && $2 + 0 <= 100) v[$1] = $2
    }
    END {
      bk = c "_cpu"; lk = c "_cpu_little"; bbig = c "_cpu_big"; gk = c "_gpu"
      base = (bk in v) ? v[bk] : ""
      if (a == "cpu_little") x = (lk in v) ? v[lk] : base
      else if (a == "cpu_big") x = (bbig in v) ? v[bbig] : base
      else x = (gk in v) ? v[gk] : "0"
      if (x != "") print x
    }'
}

ai_domain_is_int() {
  case "$1" in
    -*) [ -n "${1#-}" ] && is_uint "${1#-}" && [ "${1#-}" != 0 ] ;;
    *) is_uint "$1" ;;
  esac
}

cmd_ai_domain_get() {
  [ "$#" -eq 1 ] || die BAD_ARGS
  ai_domain_valid "$1" || die BAD_ARGS
  ai_domain_stamp "$1" >/dev/null 2>&1 || die READ 4
  printf 'domain=%s\nstamp=%s\n' "$1" "$(ai_domain_stamp "$1")"
  case "$1" in
    limit|smart)
      for _k in $(ai_domain_keys "$1"); do
        _v=$(ai_domain_conf_value "$_k")
        if [ -n "$_v" ]; then printf 'current_%s=%s\n' "$_k" "$_v"; fi
      done ;;
    app) ai_domain_app_dump ;;
  esac
}

ai_domain_apply_conf() {
  _domain=$1; shift
  _kvs=; _seen=' '
  for _item in "$@"; do
    case "$_item" in *=*:*) ;; *) die BAD_ARGS ;; esac
    _key=${_item%%=*}; _rest=${_item#*=}; _old=${_rest%%:*}; _new=${_rest#*:}
    ai_domain_key_ok "$_domain" "$_key" || die BAD_KEY
    case "$_seen" in *" $_key "*) die BAD_ARGS ;; esac
    _seen="$_seen$_key "
    _cur=$(ai_domain_conf_value "$_key")
    [ -n "$_cur" ] && [ "$_cur" = "$_old" ] || die AI_STALE 8
    ai_domain_is_int "$_new" || die RANGE
    [ "$_old" != "$_new" ] || die BAD_ARGS
    case "$_key" in
      SCREEN_POLICY)
        case "$_new" in 1) _val=cap ;; 0) _val=uncap ;; *) die RANGE ;; esac ;;
      *) _val=$_new ;;
    esac
    _kvs="$_kvs $_key=$_val"
  done
  # Validation above proves every token is a known key and canonical integer.
  # shellcheck disable=SC2086
  cmd_conf_set_many $_kvs >/dev/null || {
    # A published but unconfirmed update must not look safe to replay.
    [ "$?" != 6 ] || return 6
    die WRITE 5
  }
  for _item in "$@"; do
    _key=${_item%%=*}; _rest=${_item#*=}; _new=${_rest#*:}
    [ "$(ai_domain_conf_value "$_key")" = "$_new" ] || die VERIFY 6
  done
  printf 'OK %s\n' "$#"
}

ai_domain_apply_app() {
  _plan=; _seen=' '
  for _item in "$@"; do
    case "$_item" in *=*:*) ;; *) die BAD_ARGS ;; esac
    _key=${_item%%=*}; _rest=${_item#*=}; _old=${_rest%%:*}; _new=${_rest#*:}
    ai_domain_key_ok app "$_key" || die BAD_KEY
    case "$_seen" in *" $_key "*) die BAD_ARGS ;; esac
    _seen="$_seen$_key "
    _cat=${_key%%_*}; _axis=${_key#*_}
    case "$_cat:$_axis" in video:cpu_little|video:cpu_big|video:gpu|\
      social:cpu_little|social:cpu_big|social:gpu|reading:cpu_little|reading:cpu_big|reading:gpu|\
      news:cpu_little|news:cpu_big|news:gpu|audio:cpu_little|audio:cpu_big|audio:gpu) ;;
      *) die BAD_KEY ;; esac
    _cur=$(ai_domain_app_value "$_cat" "$_axis")
    [ -n "$_cur" ] && [ "$_cur" = "$_old" ] || die AI_STALE 8
    is_uint "$_new" && [ "$_new" -le 100 ] || die RANGE
    [ "$_old" != "$_new" ] || die BAD_ARGS
    _plan="$_plan $_cat:$_axis:$_new"
  done
  for _step in $_plan; do
    _cat=${_step%%:*}; _tail=${_step#*:}; _axis=${_tail%%:*}; _new=${_tail#*:}
    cat_set "$_cat" "$_axis" "$_new" >/dev/null || die WRITE 5
  done
  for _step in $_plan; do
    _cat=${_step%%:*}; _tail=${_step#*:}; _axis=${_tail%%:*}; _new=${_tail#*:}
    [ "$(ai_domain_app_value "$_cat" "$_axis")" = "$_new" ] || die VERIFY 6
  done
  printf 'OK %s\n' "$#"
}

cmd_ai_domain_apply() {
  [ "$#" -ge 3 ] || die BAD_ARGS
  _domain=$1; _token=$2; shift 2
  ai_domain_valid "$_domain" || die BAD_ARGS
  ai_token_valid "$_token" || die BAD_ARGS
  # A hardware-only preview does not grant permission to commit.
  ai_live_strategy >/dev/null || return $?
  [ "$(ai_domain_stamp "$_domain")" = "$_token" ] || die AI_STALE 8
  case "$_domain" in
    limit|smart) ai_domain_apply_conf "$_domain" "$@" ;;
    app) ai_domain_apply_app "$@" ;;
  esac
}
