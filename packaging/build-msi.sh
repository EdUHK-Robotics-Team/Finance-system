#!/bin/sh
# 用法：packaging/build-msi.sh [放着两个 Windows exe 的文件夹]
# 在 Linux 上生成 Windows 安装包，需要 wixl、msitools 和 ImageMagick（Debian 13：apt install wixl msitools imagemagick）。
set -eu
umask 022
cd "$(dirname "$0")/.."
BIN=${1:-target/release}
# MSI 的版本号只能是数字，预发布后缀要去掉。
FULL=$(sed -n 's/^version = "\(.*\)"/\1/p' Cargo.toml | head -1)
VER=${FULL%%-*}
T=$(mktemp -d); trap 'rm -rf "$T"' EXIT
A=crates/client/assets
convert -size 1233x247 xc:white \( $A/team-logo-medium.png -background white -alpha remove -trim +repage -resize x170 \) -gravity center -composite -colors 256 -type palette -compress none "BMP3:$T/banner.bmp"
python3 packaging/windows/build.py "$T/out.msi" "$VER" "$BIN" "$T/banner.bmp"
mkdir -p dist
OUT="dist/EdUHK-Finance_${FULL}_windows_x64.msi"
mv "$T/out.msi" "$OUT"
echo "$OUT"
