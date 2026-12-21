#!/bin/bash
set -euo pipefail
cd "$(dirname "$0")"
umask 077
arch="$(uname -m)"
out="${1:-$PWD/build}"
mkdir -p "$out"
xcrun swiftc -swift-version 5 -parse-as-library -target "$arch-apple-macosx15.0" \
  -module-cache-path "$out/module-cache" mcp/*.swift -o "$out/iphone-receipts"
echo "已编译 $out/iphone-receipts"
