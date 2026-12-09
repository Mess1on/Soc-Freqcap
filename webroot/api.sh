#!/system/bin/sh
# Compatibility entry for local tooling. The installed module uses the root API.
case "$0" in */*) dir=${0%/*} ;; *) dir=. ;; esac
exec sh "$dir/../api.sh" "$@"
