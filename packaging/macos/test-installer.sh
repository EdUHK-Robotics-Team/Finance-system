#!/bin/sh
# 使用真实 Release 附件，替换网络和启动命令；只写临时 HOME，不碰队员已装的程序。
set -eu
cd "$(dirname "$0")/../.."
W=$(mktemp -d)
trap 'rm -rf "$W"' EXIT
export W
mkdir "$W/bin" "$W/测试 home" "$W/dist" "$W/packaging" "$W/packaging/macos"
cp packaging/macos/sign-installer.sh "$W/packaging/macos/"
cp dist/update-darwin-universal.json "$W/dist/"
cp dist/install.sh "$W/actual.sh"
tag=$(sed -n "s/^DEFAULT_TAG='\(.*\)'$/\1/p" dist/install.sh)
export tag
test -n "$tag"
file="EdUHK-Finance_${tag#v}_universal.tar.gz"
app="$W/测试 home/Applications/EdUHK Robotics Finance.app"
python3 - "$W" "$tag" <<'PY'
import json, pathlib, sys
root, tag = pathlib.Path(sys.argv[1]), sys.argv[2]
meta = json.loads((root / 'dist/update-darwin-universal.json').read_text())
def release(v, draft=False):
    return dict(tag_name=v, prerelease='-' in v, draft=draft, assets=[dict(
        name=f'EdUHK-Finance_{v[1:]}_universal.tar.gz', state='uploaded',
        size=meta['size'], digest='sha256:'+meta['sha256'])])
for name, data in [('tag', release(tag)), ('list', [release('v99.0.0', True), release(tag)]),
                   ('order', [release('v1.0.0-rc.9'), release('v1.0.0-rc.10'), release('v0.9.0')]),
                   ('stable', [release('v1.0.0'), release('v1.0.0-rc.99')])]:
    (root / name).write_text(json.dumps(data))
PY
cat > "$W/bin/curl" <<'SH'
#!/bin/sh
set -eu
while [ "$1" != -o ]; do shift; done
out=$2 url=$3
echo "$url" >> "$W/requests"
case "$url" in
    */releases/latest) cp "$W/${LIST:-tag}" "$out" ;;
    */releases/tags/"$tag") cp "$W/tag" "$out" ;;
    */releases\?per_page=100) cp "$W/${LIST:-list}" "$out" ;;
    */download/"$tag"/update-darwin-universal.json*) cp "$W/dist/${url##*/}" "$out" ;;
    */download/"$tag"/*.tar.gz)
        cp "dist/${url##*/}" "$out"
        if [ -n "${CORRUPT:-}" ]; then printf 'BAD' | dd of="$out" conv=notrunc 2>/dev/null; fi ;;
    *) exit 22 ;;
esac
SH
cat > "$W/bin/mv" <<'SH'
#!/bin/sh
case "$1" in */.eduhk-finance.*/EdUHK*.app) [ -z "${BREAK_MOVE:-}" ] || exit 1 ;; esac
exec /bin/mv "$@"
SH
cat > "$W/bin/open" <<'SH'
#!/bin/sh
echo "$1" > "$W/opened"
SH
printf '%s\n' '#!/bin/sh' 'exit 1' > "$W/bin/pgrep"
chmod +x "$W/bin/"*
run() { HOME="$W/测试 home" PATH="$W/bin:$PATH" sh "$script" --user "$@"; }
reject() {
    if run "$@" > "$W/log" 2>&1; then echo '不应安装成功' >&2; exit 1; fi
}
script="$W/actual.sh"
if [ -f dist/update-darwin-universal.json.sig ]; then cp dist/update-darwin-universal.json.sig "$W/dist/"; fi
run
test "$(cat "$W/opened")" = "$app"
test -x "$app/Contents/MacOS/eduhk-finance"
grep -q "/releases/tags/$tag$" "$W/requests"
mv "$app" "$W/saved.app"
mkdir "$app"
echo keep > "$app/same-name"
reject --version "$tag"
grep -q '同名应用' "$W/log"
test -f "$app/same-name"
mv "$app" "$W/other.app"
mv "$W/saved.app" "$app"
echo old > "$app/marker"
(CORRUPT=1 reject --version "$tag")
grep -q 'SHA-256' "$W/log"
(BREAK_MOVE=1 reject --prerelease)
grep -q '无法替换' "$W/log"
test -f "$app/marker"
(LIST=order reject --prerelease)
grep -q '/v1.0.0-rc.10/update-darwin-universal.json$' "$W/requests"
(LIST=stable reject --prerelease)
grep -q '/v1.0.0/update-darwin-universal.json$' "$W/requests"
if [ "${tag#*-}" != "$tag" ]; then
    reject --stable
    grep -q '没有符合条件' "$W/log"
else
    run --stable --no-open
fi
reject --version '../bad'
grep -q '版本号格式错误' "$W/log"
# 临时密钥仅用于测试，检查启用签名的仓库不能降级到只校验散列。
ssh-keygen -q -t ed25519 -N '' -f "$W/key"
pub=$(cut -d' ' -f1-2 "$W/key.pub")
script="$W/dist/install.sh"
sed "s|^SIGNER=.*|SIGNER='$pub'|" dist/install.sh > "$script"
rm -f "$W/dist/update-darwin-universal.json.sig"
reject --prerelease
if FINANCE_INSTALL_SIGNING_KEY='' sh "$W/packaging/macos/sign-installer.sh" 2>/dev/null; then exit 1; fi
FINANCE_INSTALL_SIGNING_KEY="$(cat "$W/key")" sh "$W/packaging/macos/sign-installer.sh"
rm -f "$W/opened"
run --no-open --prerelease
test ! -e "$W/opened"
test ! -e "$app/marker"
echo 'bad' >> "$W/dist/update-darwin-universal.json"
reject --version "${tag#v}"
grep -q '无法验证团队' "$W/log"
test -x "$app/Contents/MacOS/eduhk-finance"
test -f "dist/$file"
echo 'macOS 一键安装、版本选择、校验与还原通过'
