#!/system/bin/sh
# 刷入与开机补装共用同一入口，不降级，也不卸载原 App。
module=${1:?模块目录}
apk=$module/soc_freqcap.apk
pending=$module/.apk_pending
if [ ! -r "$apk" ]; then
  apk=$module/soc_freqcap_pending.apk # 兼容旧版排队文件
fi
[ -r "$apk" ] && [ "$(head -c 4 "$apk" | od -An -tx1 | tr -d ' \n')" = 504b0304 ] || {
  echo '配套 APK 缺失或损坏，请使用完整模块 ZIP'; exit 1;
}
# The same bytes checked on the build host must survive deferred installation.
if [ -s "$module/payload.sha256" ]; then
  expected=$(awk '$2=="soc_freqcap.apk" {print $1}' "$module/payload.sha256")
  actual=$(sha256sum "$apk" 2>/dev/null | awk '{print $1}')
  [ "${#expected}" = 64 ] && [ "$actual" = "$expected" ] || { echo 'APK 校验失败，跳过安装'; exit 1; }
fi
# 先记待安装：若管理器中途退出，下一次启动仍能补装。
: > "$pending" || { echo '无法记录 APK 安装状态'; exit 1; }
if [ "$(getprop sys.boot_completed 2>/dev/null)" != 1 ] || ! command -v cmd >/dev/null 2>&1; then
  echo 'Android 包管理器尚未就绪，开机后自动安装 App'; exit 0
fi
size=$(wc -c < "$apk" | tr -d '[:space:]')
case "$size" in ''|*[!0-9]*|0) echo '无法取得 APK 大小'; exit 1 ;; esac
session=
tmp=
cleanup() {
  [ -z "$session" ] || timeout 8 cmd package install-abandon "$session" >/dev/null 2>&1
  [ -z "$tmp" ] || rm -f "$tmp"
}
trap cleanup EXIT
trap 'exit 1' HUP INT TERM
result=$(timeout 12 cmd package install-create -r -S "$size" 2>&1)
session=$(printf '%s\n' "$result" | sed -n 's/^Success: created install session \[\([0-9][0-9]*\)\]$/\1/p')
if [ -n "$session" ]; then
  # 某些 ROM 会拒绝 stdin 流式传输。复制到包管理器可读的临时目录再写入会话。
  tmp=$(mktemp /data/local/tmp/socfreq-app.XXXXXX 2>/dev/null) || tmp=
  if [ -n "$tmp" ] && cp "$apk" "$tmp" && chmod 0644 "$tmp"; then
    result=$(timeout 20 cmd package install-write -S "$size" "$session" base.apk "$tmp" 2>&1)
  else
    result=$(timeout 20 cmd package install-write -S "$size" "$session" base.apk - < "$apk" 2>&1)
  fi
  case "$result" in
    Success*) result=$(timeout 30 cmd package install-commit "$session" 2>&1) ;;
  esac
else
  result=$(timeout 30 pm install -r -S "$size" < "$apk" 2>&1)
fi
case "$result" in
  Success*)
    session=
    rm -f "$pending" "$module/soc_freqcap_pending.apk"
    echo '配套 App 已自动安装' ;;
  *UPDATE_INCOMPATIBLE*|*INCONSISTENT_CERTIFICATES*|*VERSION_DOWNGRADE*)
    rm -f "$pending" "$module/soc_freqcap_pending.apk"
    echo "保留现有 App 和数据，系统拒绝覆盖：$result"; exit 1 ;;
  *) echo "App 暂未安装，开机后自动重试：$result"; exit 1 ;;
esac
