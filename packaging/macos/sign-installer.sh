#!/bin/sh
# 仅在独立签名步骤中读取专用 Ed25519 私钥。仓库固定公钥后，不允许无签名发布。
set -eu
cd "$(dirname "$0")/../.."
key=$(sed -n "s/^SIGNER='\(.*\)'$/\1/p" dist/install.sh)
manifest=dist/update-darwin-universal.json
# 重复本地打包时不能带上上次构建的签名。
rm -f "$manifest.sig"
if [ -z "$key" ] && [ -z "${FINANCE_INSTALL_SIGNING_KEY:-}" ]; then
    echo '未配置独立签名，安装器将核对 GitHub 的 SHA-256。'
    exit 0
fi
: "${FINANCE_INSTALL_SIGNING_KEY:?安装器已固定公钥，请配置同名 Actions Secret}"
umask 077
work=$(mktemp -d)
trap 'rm -rf "$work"' EXIT
printf '%s\n' "$FINANCE_INSTALL_SIGNING_KEY" > "$work/key"
unset FINANCE_INSTALL_SIGNING_KEY
pub=$(ssh-keygen -y -P '' -f "$work/key" | cut -d' ' -f1-2)
if [ "$pub" != "$key" ] || [ "${pub%% *}" != ssh-ed25519 ]; then
    echo '签名私钥与 install.sh 内的 Ed25519 公钥不匹配' >&2
    exit 1
fi
ssh-keygen -Y sign -f "$work/key" -n eduhk-finance "$manifest"
