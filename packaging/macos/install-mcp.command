#!/bin/bash
# 解压后可直接运行。只安装本地工具，AI 客户端的配置和授权留给本人。
set -euo pipefail
umask 077
export PATH=/usr/bin:/bin:/usr/sbin:/sbin
cd "$(dirname "$0")"
fail() { echo "$*" >&2; exit 1; }
system=$(sw_vers -productVersion)
[[ ${system%%.*} -ge 15 ]] || fail "需要 macOS 15 或更新版本。"
[[ $HOME = /* && ! $HOME =~ [[:cntrl:]] ]] || fail "无法确定个人目录。"
source_file=bin/iphone-receipts
expected='@SHA256@'
[[ -f $source_file && ! -L $source_file ]] || fail "请完整解压安装包后再运行。"
actual=$(shasum -a 256 "$source_file")
[[ ${actual%% *} = "$expected" ]] || fail "安装包内容不完整或已更改，请从团队发布页重新下载。"
codesign --verify --strict --all-architectures "$source_file"

parent="$HOME/Library/Application Support"
dest="$parent/iPhone-Receipts"
mkdir -p "$parent"
if [[ -e $dest || -L $dest ]]; then
    echo "已存在 $dest，未改动任何文件。"
    echo "如要更新，请先退出 AI 客户端，将原目录改名备份，再运行安装程序。"
    exit 1
fi
tmp=$(mktemp -d "$parent/.iphone-receipts.XXXXXX")
trap 'rm -rf -- "$tmp"' EXIT
install -m 700 "$source_file" "$tmp/iphone-receipts"
codesign --verify --strict --all-architectures "$tmp/iphone-receipts"
# 路径里的反斜线和引号需要同时符合 JSON 和 TOML 字符串语法。
cmd="$dest/iphone-receipts"
escaped=${cmd//\\/\\\\}
escaped=${escaped//\"/\\\"}
printf '[mcp_servers.iphone-receipts]\ncommand = "%s"\nargs = []\n' "$escaped" > "$tmp/codex.toml"
printf '{"mcpServers":{"iphone-receipts":{"command":"%s","args":[]}}}\n' "$escaped" > "$tmp/mcp.json"
mkdir "$dest" || fail "安装目录已存在，未覆盖。"
mv "$tmp/iphone-receipts" "$tmp/mcp.json" "$tmp/codex.toml" "$dest/"
echo "已安装到 $dest"
echo "在 AI 客户端添加本地 stdio 服务器 iphone-receipts，命令如下，参数留空。"
echo "$cmd"
echo "Codex 可合并以下配置。已有同名条目时请勿重复添加。"
cat "$dest/codex.toml"
echo "其他客户端可参考 $dest/mcp.json。重启客户端，用 mirror_status 和 mirror_view 检查。"
