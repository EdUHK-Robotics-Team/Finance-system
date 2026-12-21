#!/bin/sh
# 安装器和 DMG 共用签名后的通用版程序，保证字体、CLI 和服务器地址一致。
set -eu
cd "$(dirname "$0")/../.."
version=$(sed -n 's/^version = "\(.*\)"/\1/p' Cargo.toml | head -1)
file="EdUHK-Finance_${version}_universal.tar.gz"
codesign --verify --deep --strict "dist/EdUHK Robotics Finance.app"
tar -czf "dist/$file" -C dist 'EdUHK Robotics Finance.app'
size=$(stat -f %z "dist/$file")
hash=$(shasum -a 256 "dist/$file" | cut -d' ' -f1)
cat > dist/update-darwin-universal.json <<JSON
{"version":"$version","file":"$file","size":$size,"sha256":"$hash"}
JSON
# 单独下载的安装脚本默认安装同一 Release，避免发布新版本时混用附件。
sed "s/^DEFAULT_TAG=''$/DEFAULT_TAG='v$version'/" packaging/macos/install.sh > dist/install.sh
