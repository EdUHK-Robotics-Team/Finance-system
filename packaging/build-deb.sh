#!/bin/sh
# 用法：packaging/build-deb.sh [已编译的 eduhk-finance 路径]
set -eu
umask 022
cd "$(dirname "$0")/.."
BIN=${1:-target/release/eduhk-finance}
VER=$(sed -n 's/^version = "\(.*\)"/\1/p' Cargo.toml | head -1)
# Debian 认为 0.3.0-rc.1 比 0.3.0 新，正式版会变成降级；写成 ~ 才排在正式版之前。文件名保持原样。
DEBVER=$(echo "$VER" | sed 's/-/~/')
ARCH=$(dpkg --print-architecture)
D=$(mktemp -d); trap 'rm -rf "$D"' EXIT; chmod 755 "$D"
install -Dm755 "$BIN" "$D/usr/bin/eduhk-finance"
install -Dm755 "$(dirname "$BIN")/eduhk-finance-cli" "$D/usr/bin/eduhk-finance-cli"
install -Dm644 crates/client/assets/app-icon.png "$D/usr/share/icons/hicolor/512x512/apps/eduhk-finance.png"
install -Dm644 crates/client/assets/app-icon.svg "$D/usr/share/icons/hicolor/scalable/apps/eduhk-finance.svg"
install -Dm644 crates/client/assets/NotoSansSC-LICENSE.txt "$D/usr/share/doc/eduhk-finance/NotoSansSC-LICENSE.txt"
install -Dm644 LICENSE "$D/usr/share/doc/eduhk-finance/LICENSE"
mkdir -p "$D/usr/share/applications" "$D/DEBIAN"
cat > "$D/usr/share/applications/eduhk-finance.desktop" <<X
[Desktop Entry]
Type=Application
Name=EdUHK Robotics Finance
Name[zh_CN]=EdUHK Robotics 财务系统
Exec=eduhk-finance
Icon=eduhk-finance
Categories=Office;Finance;
StartupWMClass=eduhk-finance
X
cat > "$D/DEBIAN/control" <<X
Package: eduhk-finance
Version: $DEBVER
Architecture: $ARCH
Maintainer: EdUHK Robotics Team <robotics@eduhk.hk>
Depends: libc6, libgl1, libegl1, libxkbcommon0, libxkbcommon-x11-0, libx11-6, libxcursor1, libxi6, libxrandr2, xdg-utils, xdg-desktop-portal-gtk | xdg-desktop-portal-backend | zenity
Section: office
Priority: optional
Description: EdUHK Robotics Team reimbursement and purchasing client
X
mkdir -p dist
dpkg-deb --root-owner-group -Zxz --build "$D" "dist/eduhk-finance_${VER}_${ARCH}.deb"
