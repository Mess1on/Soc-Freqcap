#!/system/bin/sh
# SPDX-License-Identifier: GPL-3.0-only
# One foreground observation; no state file, root writes or continuous monitoring.
set -u
pkg=${1:-}
case "$pkg" in ''|*[!A-Za-z0-9._]*|.*|*.|*..*) exit 2 ;; *.*) ;; *) exit 2 ;; esac
[ "$#" -eq 1 ] && [ "${#pkg}" -le 160 ] || exit 2
data=/data/adb/soc_freqcap

focus() {
  # Window focus, not the process list/cpuset: this excludes a background target.
  view=$(/system/bin/dumpsys -t 2 window 2>/dev/null) || return 1
  printf '%s\n' "$view" | awk -v p="$pkg" '
    $1 ~ /^mCurrentFocus=/ {
      for (i=1;i<=NF;i++) if (index($i,p "/")==1) ok=1
      count++
    }
    END {exit !(count==1 && ok)}'
}

target() {
  pid=$(/system/bin/pidof -s "$pkg" 2>/dev/null) || return 1
  case "$pid" in ''|0*|*[!0-9]*) return 1 ;; esac
  # Confirm the main process, rejecting a stale pid or a package subprocess.
  [ "$(tr '\000' '\n' <"/proc/$pid/cmdline" 2>/dev/null | head -n 1)" = "$pkg" ] || return 1
  printf '%s\n' "$pid"
}

cut_cpu() {
  awk '$1=="cpu" && NF>=9 {
    sum=0
    for(i=2;i<=9;i++){if($i !~ /^[0-9]+$/)exit;sum+=$i}
    printf "%.0f %.0f\n",sum,$5+$6; exit
  }' /proc/stat 2>/dev/null
}

cut_proc() {
  awk '{
    if (!sub(/^.*\) /,"")) exit
    if(NF>=20 && $1!="Z" && $12~/^[0-9]+$/ && $13~/^[0-9]+$/ && $20~/^[0-9]+$/)
      printf "%.0f %s\n",$12+$13,$20
  }' "/proc/$1/stat" 2>/dev/null
}

gpu_load() {
  for file in /sys/class/kgsl/kgsl-3d0/gpu_busy_percentage /sys/kernel/ged/hal/gpu_utilization; do
    [ -r "$file" ] || continue
    awk '/^[[:space:]]*[0-9][0-9]?[0-9]?([[:space:]]*%)?[[:space:]]*$/ && ($1+0)<=100 { print int($1); exit }' "$file" 2>/dev/null
    return
  done
}

# Give the user a bounded hand-over to the selected activity. Never launch it from root.
/system/bin/sleep 4
is_ready=0
for _ in 1 2 3; do
  if focus && pid0=$(target); then is_ready=1; break; fi
  /system/bin/sleep 1
 done
[ "$is_ready" -eq 1 ] || exit 79
# Independent checks on each side and at the middle of the workload window.
first=$(cut_cpu); task1=$(cut_proc "$pid0"); g1=$(gpu_load)
[ -n "$first" ] && [ -n "$task1" ] || exit 80
/system/bin/sleep 1
focus || exit 79
/system/bin/sleep 1
last=$(cut_cpu); task2=$(cut_proc "$pid0"); g2=$(gpu_load)
focus && pid1=$(target) && [ "$pid1" = "$pid0" ] || exit 79
[ -n "$last" ] && [ -n "$task2" ] || exit 80

# Field 2 of cut_proc is starttime; a reused PID must not produce data.
result=$(printf '%s\n%s\n%s\n%s\n' "$first" "$last" "$task1" "$task2" | awk '
 NF!=2 || $1!~/^[0-9]+$/ || $2!~/^[0-9]+$/ {bad=1}
 NR==1 { a=$1; b=$2 }
 NR==2 { dt=$1-a; di=$2-b }
 NR==3 { tick=$1; start=$2 }
 NR==4 { ds=$1-tick; same=($2==start && start>0) }
 END {
   if (bad || NR!=4 || !same || dt<=0 || di<0 || di>dt || ds<0 || ds>dt) exit 1
   printf "cpuLoadPct=%.0f\nappCpuPct=%.1f\n",100*(dt-di)/dt,100*ds/dt
 }') || exit 80
printf 'sample_version=2\napp_package=%s\n%s\n' "$pkg" "$result"
if [ -n "$g1" ] && [ -n "$g2" ]; then printf 'gpuLoadPct=%s\n' "$(( (g1 + g2 + 1) / 2 ))"; fi
battery=$(cat /sys/class/power_supply/battery/capacity 2>/dev/null)
case "$battery" in ''|*[!0-9]*) ;; *) [ "${#battery}" -le 3 ] && [ "$battery" -le 100 ] && printf 'batteryPct=%s\n' "$battery" ;; esac
# A missing, old, or differently attributed daemon temperature is not a measurement for this window.
clock=$(/system/bin/date +%s 2>/dev/null)
mtime=$(/system/bin/stat -c %Y "$data/run/status" 2>/dev/null)
case "$clock:$mtime" in *[!0-9:]*|:*|*:) ;; *)
 if [ "$clock" -ge "$mtime" ] && [ "$((clock-mtime))" -le 10 ]; then
   awk -F= -v p="$pkg" '
       $1=="fg" {fg=$2}
       $1=="temp" && $2~/^[0-9]+$/ && $2<=125 {v=int($2)}
       END {if(fg==p && v!="") printf "temperatureC=%d\n",v}' "$data/run/status" 2>/dev/null
 fi ;;
esac
exit 0
