#!/bin/sh
# 提交前检查，与 GitHub 的 ci 工作流相同。
set -eu
cd "$(dirname "$0")/.."

# 真实数据一旦提交就会留在历史里，必须最先检查。
BAD=$(git -c core.quotepath=false ls-files | grep -E '^(data|backups|dist|target)/|(^|/)evidence/|(^|/)\.env$|\.(db|db-wal|db-shm|partial|log)$|finance-export-.*\.zip$' || true)
if [ -n "$BAD" ]; then
    echo "以下文件可能含有真实数据，不能提交：" >&2
    echo "$BAD" >&2
    exit 1
fi

export FINANCE_NO_KEYCHAIN=1
cargo clippy --locked --all-targets -- -D warnings
cargo test --locked
packaging/test-update.sh
# 装了 cargo-audit 就顺便检查依赖漏洞（cargo install cargo-audit --locked）
if command -v cargo-audit >/dev/null 2>&1; then cargo audit; fi
echo "全部通过"
