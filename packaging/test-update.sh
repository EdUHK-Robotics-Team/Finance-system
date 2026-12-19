#!/bin/sh
# 检查 macOS 和 Linux 的更新脚本。没有 hdiutil 的系统用替身命令，只验证替换和失败时的还原。
# 在 macOS 上可传入真正的 DMG：packaging/test-update.sh dist/xxx.dmg
set -eu
cd "$(dirname "$0")/.."
W=$(mktemp -d); trap 'rm -rf "$W"' EXIT
NAME="EdUHK Robotics Finance.app"; APP="$W/我的 应用/$NAME"; DMG=${1:-$W/new.dmg}
mkdir -p "$W/bin" "$W/new/$NAME"; echo new > "$W/new/$NAME/v"; touch "$W/new.dmg"
stub() { printf '#!/bin/sh\n%s\n' "$2" > "$W/bin/$1"; chmod +x "$W/bin/$1"; }
stub open "echo \"\$1\" >> '$W/opened'"
if [ $# = 0 ]; then
    stub hdiutil "case \$1 in attach) cp -R '$W/new/.' \"\$6\" ;; detach) rm -rf \"\$3\"/* ;; esac"
    stub ditto 'cp -R "$1" "$2"'
    stub codesign 'exit ${BAD_SIGNATURE:-0}'
fi
old() { rm -rf "$W/我的 应用"; mkdir -p "$APP"; echo old > "$APP/v"; : > "$W/opened"; }
run() { PATH="$W/bin:$PATH" sh packaging/macos/update.sh 999999 "$DMG" "$APP"; }
fail() { echo "更新脚本：$1" >&2; exit 1; }
old; run
if [ $# = 0 ]; then [ "$(cat "$APP/v")" = new ] || fail "没有换成新版"; else [ -x "$APP/Contents/MacOS/eduhk-finance" ] && [ ! -e "$APP/v" ] || fail "没有换成新版"; fi
[ "$(ls "$W/我的 应用")" = "$NAME" ] || fail "留下了多余的文件"
[ "$(cat "$W/opened")" = "$APP" ] || fail "没有重新打开"
if [ $# = 0 ]; then
    old; BAD_SIGNATURE=1 run
    [ "$(cat "$APP/v")" = old ] && [ "$(ls "$W/我的 应用")" = "$NAME" ] || fail "失败时旧版没有保留"
    [ "$(wc -l < "$W/opened")" -eq 2 ] || fail "失败时没有打开安装窗口"
    stub pkexec "echo \"\$*\" > '$W/asked'; exit 126"; stub client "echo started > '$W/started'"
    PATH="$W/bin:$PATH" sh packaging/linux/update.sh 999999 "$W/a b.deb" "$W/bin/client"
    [ "$(cat "$W/asked")" = "/usr/bin/apt-get install -y $W/a b.deb" ] && [ -e "$W/started" ] || fail "Linux 取消后没有重新打开"
fi
echo "更新脚本正常"
