#!/bin/sh
# 用法：packaging/build-msi.sh [放着两个 Windows exe 的文件夹]
# 在 Linux 上生成 Windows 安装包，Debian 13 需要 wixl、msitools、imagemagick 和 gcc-mingw-w64-x86-64-posix。
set -eu
umask 022
cd "$(dirname "$0")/.."
BIN=${1:-target/release}
# MSI 的版本号只能是数字，预发布后缀要去掉。
FULL=$(sed -n 's/^version = "\(.*\)"/\1/p' Cargo.toml | head -1)
VER=${FULL%%-*}
T=$(mktemp -d); trap 'rm -rf "$T"' EXIT
A=crates/client/assets
# 安装专用组件嵌进 MSI，不额外安装文件，也不需要用户启用脚本引擎。
x86_64-w64-mingw32-gcc -std=c11 -Os -Wall -Wextra -Werror -shared -s -static-libgcc -o "$T/desktop.dll" packaging/windows/desktop.c -lshell32 -luser32
convert -size 1233x247 xc:white \( $A/team-logo-medium.png -background white -alpha remove -trim +repage -resize x170 \) -gravity center -composite -colors 256 -type palette -compress none "BMP3:$T/banner.bmp"
python3 packaging/windows/build.py "$T/out.msi" "$VER" "$BIN" "$T/banner.bmp"
mkdir -p dist
OUT="dist/EdUHK-Finance_${FULL}_windows_x64.msi"
mv "$T/out.msi" "$OUT"
echo "$OUT"
