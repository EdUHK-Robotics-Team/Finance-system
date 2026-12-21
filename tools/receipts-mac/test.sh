#!/bin/bash
set -euo pipefail
cd "$(dirname "$0")"
dest="${1:-$PWD/build}"
bash build.sh "$dest"
xcrun swiftc -swift-version 5 -parse-as-library -target "$(uname -m)-apple-macosx15.0" \
  -module-cache-path "$dest/module-cache" -D SIMULATED mcp/*.swift tests/Fake.swift -o "$dest/simulated"
python3 tests/test.py "$dest/iphone-receipts" "$dest/simulated"
