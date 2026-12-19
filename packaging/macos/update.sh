# 由客户端在退出前启动：$1 客户端进程号，$2 已核对过的 DMG，$3 正在使用的 .app。
# 先把新版完整复制到旧版旁边并检查签名，再改名替换；任何一步失败，旧版都原样可用。
set -u
case "$3" in /*.app) ;; *) exit 2 ;; esac
i=0; while kill -0 "$1" 2>/dev/null && [ $i -lt 300 ]; do sleep 0.2; i=$((i+1)); done
kill -0 "$1" 2>/dev/null && exit 3
NEW="$3.new"; OLD="$3.old"; MNT=$(mktemp -d) || exit 4
replace() {
    hdiutil attach -quiet -nobrowse -readonly -mountpoint "$MNT" "$2" || return 1
    rm -rf "$NEW" "$OLD"
    ditto "$MNT/EdUHK Robotics Finance.app" "$NEW" && codesign --verify --deep --strict "$NEW" || return 1
    mv "$3" "$OLD" || return 1
    mv "$NEW" "$3" || { mv "$OLD" "$3"; return 1; }
}
if replace "$@"; then DONE=1; else DONE=0; fi
hdiutil detach -quiet "$MNT" 2>/dev/null
rmdir "$MNT" 2>/dev/null
rm -rf "$NEW"
[ $DONE = 1 ] && rm -rf "$OLD"
open "$3"
# 没有权限写入“应用程序”等情况：打开安装窗口，由用户自己拖动替换。
[ $DONE = 1 ] || open "$2"
