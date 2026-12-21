#!/bin/bash
set -euo pipefail
umask 077
cd "$(dirname "$0")"
case "${1:-skill}" in
  skill)
    base="$HOME/.agents/skills"
    target="$base/iphone-receipts"
    if [[ -e "$target" || -L "$target" ]]; then
      if diff -qr iphone-receipts "$target" >/dev/null; then
        echo "该版本的 Skill 已安装，无需重复安装。"
        exit 0
      fi
      echo "发现同名 Skill，已停止。请先核对和备份 $target" >&2
      exit 1
    fi
    mkdir -p "$base"
    mkdir "$target"
    cp -R iphone-receipts/. "$target/"
    echo "Skill 已安装到 $target"
    echo '请打开新的 Codex 对话，输入 $iphone-receipts。未注册 MCP，也未申请系统权限。'
    ;;
  mcp)
    if ! xcrun --find swiftc >/dev/null 2>&1; then
      echo '需要 Apple Command Line Tools。可在终端运行 xcode-select --install，安装完再重试。' >&2
      exit 1
    fi
    dest="$HOME/Library/Application Support/iPhone-Receipts"
    if [[ -e "$dest" || -L "$dest" ]]; then
      echo "发现已有目录。为避免覆盖，已停止。已有配置请查看 $dest" >&2
      exit 1
    fi
    mkdir -p "$HOME/Library/Application Support"
    tmp="$(mktemp -d "${TMPDIR:-/tmp}/iphone-receipts.XXXXXX")"
    trap 'rm -rf -- "$tmp"' EXIT
    bash build.sh "$tmp"
    mkdir "$dest"
    install -m 700 "$tmp/iphone-receipts" "$dest/iphone-receipts"
    # 客户端可能还配置了其他工具，仅提供片段以免覆盖。
    /usr/bin/python3 - "$dest" <<'PY'
import sys, json
from pathlib import Path
out=Path(sys.argv[1])
cmd=str(out/'iphone-receipts')
server={'command':cmd,'args':[]}
example=json.dumps({'mcpServers':{'iphone-receipts':server}},ensure_ascii=False,indent=2)
toml='[mcp_servers.iphone-receipts]\ncommand = '+json.dumps(cmd,ensure_ascii=False)+'\nargs = []\n'
(out/'mcp.json').write_text(example+'\n',encoding='utf-8')
(out/'codex.toml').write_text(toml,encoding='utf-8')
print('Codex 配置片段\n'+toml)
print('其他 stdio 客户端的 JSON 配置示例\n'+example)
print('只编译并生成了配置示例，请按说明合并其中一种。目录为',out)
PY
    ;;
  *)
    echo '请选择 bash setup.sh skill 或 bash setup.sh mcp' >&2
    exit 2
    ;;
esac
