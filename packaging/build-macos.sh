#!/bin/sh
# 在 macOS 上生成同时支持 Apple Silicon 与 Intel 的 .app 和 .dmg
set -eu
umask 022
cd "$(dirname "$0")/.."
export MACOSX_DEPLOYMENT_TARGET=11.0
# 通用程序含两份代码。字体改放 Resources，只装一份。
export FINANCE_BUNDLED_FONTS=1
VER=$(sed -n 's/^version = "\(.*\)"/\1/p' Cargo.toml | head -1)
# 系统要求这里只有数字，预发布后缀要去掉。
NUM=${VER%%-*}
rustup target add aarch64-apple-darwin x86_64-apple-darwin
for T in aarch64-apple-darwin x86_64-apple-darwin; do cargo build --release --locked -p finance-client -p finance-cli --target $T; done
A="dist/EdUHK Robotics Finance.app"
rm -rf "$A"; mkdir -p "$A/Contents/MacOS" "$A/Contents/Resources"
for B in eduhk-finance eduhk-finance-cli; do lipo -create -output "$A/Contents/MacOS/$B" target/aarch64-apple-darwin/release/$B target/x86_64-apple-darwin/release/$B; done
I=$(mktemp -d)/icon.iconset; mkdir -p "$I"
for S in 16 32 128 256 512; do sips -z $S $S packaging/macos/icon.png --out "$I/icon_${S}x${S}.png" >/dev/null; done
for S in 16 32 128 256; do D=$((S*2)); sips -z $D $D packaging/macos/icon.png --out "$I/icon_${S}x${S}@2x.png" >/dev/null; done
iconutil -c icns "$I" -o "$A/Contents/Resources/icon.icns"
cp crates/client/assets/NotoSansSC-Regular.otf crates/client/assets/NotoSansSC-Bold.otf crates/client/assets/NotoSansSC-LICENSE.txt "$A/Contents/Resources/"
cp LICENSE "$A/Contents/Resources/LICENSE.txt"
cat > "$A/Contents/Info.plist" <<X
<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0"><dict>
<key>CFBundleIdentifier</key><string>hk.eduhk.robotics.finance</string>
<key>CFBundleName</key><string>EdUHK Robotics Finance</string>
<key>CFBundleExecutable</key><string>eduhk-finance</string>
<key>CFBundleIconFile</key><string>icon</string>
<key>CFBundlePackageType</key><string>APPL</string>
<key>FinanceVersion</key><string>$VER</string>
<key>CFBundleShortVersionString</key><string>$NUM</string>
<key>CFBundleVersion</key><string>$NUM</string>
<key>LSMinimumSystemVersion</key><string>11.0</string>
<key>NSHighResolutionCapable</key><true/>
</dict></plist>
X
# 没有 Apple 开发者证书时使用 ad-hoc 签名，Apple Silicon 才能运行。
codesign --force --deep --sign "${CODESIGN_ID:--}" "$A"
# 带队徽背景和拖拽指引的安装窗口。布局由 dmgbuild 直接写入，不需要操控 Finder，CI 上也能用。
V=$(mktemp -d)
python3 -m venv "$V"
"$V/bin/pip" install -q --disable-pip-version-check dmgbuild==1.6.5 ds-store==1.3.1 mac-alias==2.2.2
D="dist/EdUHK-Finance_${VER}_universal.dmg"
rm -f "$D"
"$V/bin/dmgbuild" -s packaging/macos/dmg.py -D app="$A" -D here=packaging/macos "EdUHK Robotics Finance" "$D"
hdiutil verify -quiet "$D"
# 字体若又被内嵌，安装包会多出十几 MB，却没有别的迹象。
SIZE=$(stat -f %z "$D")
[ "$SIZE" -lt 36000000 ] || { echo "DMG 有 $SIZE 字节，超过 36 MB，请检查字体是否重复" >&2; exit 1; }
rm -rf "$V"
echo "$D"
