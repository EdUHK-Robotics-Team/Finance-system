#!/bin/sh
# 只用 macOS 自带工具。发布附件固定到对应标签，仓库里的脚本默认取正式版。
set -eu
DEFAULT_TAG=''
# 启用签名时在此固定公钥（ssh-ed25519 和公钥文本，不含注释）。
SIGNER=''
repo=EdUHK-Robotics-Team/Finance-system
bundle='EdUHK Robotics Finance.app'
identifier=hk.eduhk.robotics.finance
manifest=update-darwin-universal.json

fail() { echo "安装失败：$*" >&2; exit 1; }
fetch() {
    curl -q -fsSL --proto '=https' --proto-redir '=https' --connect-timeout 15 \
        --max-time 300 --retry 2 --max-filesize "$3" -o "$2" "$1" || {
        case "$1" in
            */releases/latest) fail '无法获取正式版。若团队仍在测试，请使用 --prerelease 或指定标签。' ;;
            *) fail "无法下载 $1，请检查版本、网络和 GitHub 访问限制" ;;
        esac
    }
}

# 用系统的 JavaScript 读取 JSON。只从 API 取标签、长度和摘要，下载地址由本仓库名构造。
select_release() {
    osascript -l JavaScript - "$work/releases.json" "$channel" <<'JS'
function run(args) {
    ObjC.import('Foundation')
    const data = JSON.parse(ObjC.unwrap($.NSString.stringWithContentsOfFileEncodingError(args[0], 4, null)))
    const mode = args[1]
    const valid = /^v[0-9]+\.[0-9]+\.[0-9]+(-[a-zA-Z0-9-]+(\.[a-zA-Z0-9-]+)*)?$/
    const releases = [].concat(data).filter(r => r.draft === false && valid.test(r.tag_name) &&
        (mode === 'preview' || (mode === 'stable' ? !r.prerelease && !r.tag_name.includes('-') : r.tag_name === mode)))
    if (!releases.length) throw Error('没有符合条件的版本，请检查标签或使用 --prerelease')
    // 与客户端一致，rc.10 高于 rc.9，同版本的正式版最高。
    function parts(tag) {
        const m = tag.slice(1).match(/^([0-9.]+)(?:-(.*))?$/)
        return m[1].split('.').map(Number).concat(m[2] ? [0].concat(m[2].split('.').map(x => /^\d+$/.test(x) ? Number(x) : x)) : [1])
    }
    function compare(x, y) {
        const a = parts(x.tag_name), b = parts(y.tag_name)
        for (let i = 0; i < Math.min(a.length, b.length); i++) {
            if (typeof a[i] !== typeof b[i]) return typeof a[i] === 'number' ? -1 : 1
            if (a[i] !== b[i]) return a[i] < b[i] ? -1 : 1
        }
        return a.length - b.length
    }
    const r = releases.sort(compare).pop()
    const file = 'EdUHK-Finance_' + r.tag_name.slice(1) + '_universal.tar.gz'
    const asset = r.assets.find(a => a.name === file && a.state === 'uploaded')
    if (!asset || !Number.isInteger(asset.size) || asset.size < 1 || asset.size > 200*1024*1024 ||
        !/^sha256:[a-f0-9]{64}$/.test(asset.digest)) throw Error('此版本缺少一键安装包或有效校验值，请改用 DMG')
    return [r.tag_name, asset.size, asset.digest.slice(7)].join(' ')
}
JS
}

info() { /usr/libexec/PlistBuddy -c "Print :$2" "$1/Contents/Info.plist" 2>/dev/null; }
cleanup() {
    if [ -n "$stage" ]; then
        if [ -d "$stage/previous.app" ] && [ -d "$stage/$bundle" ]; then
            { [ ! -e "$app" ] && mv "$stage/previous.app" "$app"; } || {
                echo "请从 $stage/previous.app 恢复旧版" >&2
                stage=''
            }
        fi
        if [ -n "$stage" ]; then rm -rf "$stage"; fi
    fi
    if [ -n "$lock" ]; then rmdir "$lock" || :; fi
    rm -rf "$work"
}

main() {
    channel=${DEFAULT_TAG:-stable}
    launch=yes
    user_only=no
    while [ "$#" -gt 0 ]; do
        case "$1" in
            --stable) channel=stable ;;
            --prerelease) channel=preview ;;
            --version)
                shift
                [ -n "${1:-}" ] || fail '请提供版本号'
                channel=v${1#v}
                case "$channel" in *[!a-zA-Z0-9.-]*) fail '版本号格式错误' ;; esac ;;
            --user) user_only=yes ;;
            --no-open) launch=no ;;
            --help|-h) echo 'sh install.sh [--stable | --prerelease | --version vX.Y.Z] [--user] [--no-open]'; return ;;
            *) fail "未知选项 $1，请查看 --help" ;;
        esac
        shift
    done
    [ "$(uname -s)" = Darwin ] || fail '只支持 macOS'
    [ "$(id -u)" != 0 ] || fail '请不要使用 sudo'
    umask 077
    work=$(mktemp -d)
    stage='' lock=''
    trap cleanup EXIT
    trap 'exit 1' HUP INT TERM

    api="https://api.github.com/repos/$repo/releases"
    case "$channel" in
        stable) endpoint="$api/latest" ;;
        preview) endpoint="$api?per_page=100" ;;
        *) endpoint="$api/tags/$channel" ;;
    esac
    echo '正在查询版本…'
    fetch "$endpoint" "$work/releases.json" 16777216
    select_release > "$work/choice" || fail '无法选取安装包'
    read -r tag size hash < "$work/choice"
    file="EdUHK-Finance_${tag#v}_universal.tar.gz"
    base="https://github.com/$repo/releases/download/$tag"
    fetch "$base/$manifest" "$work/meta" 4096
    if [ -n "$SIGNER" ]; then
        fetch "$base/$manifest.sig" "$work/meta.sig" 8192
        printf 'finance %s\n' "$SIGNER" > "$work/allowed"
        ssh-keygen -Y verify -f "$work/allowed" -I finance -n eduhk-finance \
            -s "$work/meta.sig" < "$work/meta" || fail '无法验证团队的发布签名'
    fi
    # 逐字节核对固定格式，确保清单、选定的标签和 GitHub 附件完全对应。
    printf '{"version":"%s","file":"%s","size":%s,"sha256":"%s"}\n' "${tag#v}" "$file" "$size" "$hash" > "$work/expected"
    cmp -s "$work/expected" "$work/meta" || fail '安装清单与 GitHub 记录不一致'
    echo "正在下载 EdUHK Robotics Finance ${tag}…"
    archive="$work/app.tar.gz"
    fetch "$base/$file" "$archive" "$size"
    [ "$(stat -f %z "$archive")" = "$size" ] || fail '下载不完整'
    digest=$(shasum -a 256 "$archive")
    [ "${digest%% *}" = "$hash" ] || fail 'SHA-256 校验失败'
    tar -tzf "$archive" > "$work/names"
    awk -v b="$bundle/" 'index($0,b)!=1 || /(^|\/)\.\.(\/|$)/ {exit 1}' "$work/names" || fail '安装包路径错误'
    tar -tvzf "$archive" > "$work/types"
    awk '!/^[-d]/ {exit 1}' "$work/types" || fail '安装包包含链接或特殊文件'

    dir="$HOME/Applications"
    if [ "$user_only" = no ]; then
        if [ -e "/Applications/$bundle" ] || { [ ! -e "$dir/$bundle" ] && [ -w /Applications ]; }; then
            dir=/Applications
        fi
    fi
    mkdir -p "$dir"
    app="$dir/$bundle"
    mkdir "$dir/.eduhk-finance.lock" || fail '正在安装或没有写入权限，请稍后重试或指定 --user'
    lock="$dir/.eduhk-finance.lock"
    [ ! -L "$app" ] || fail '目标是符号链接'
    if [ -e "$app" ]; then
        [ "$(info "$app" CFBundleIdentifier)" = "$identifier" ] || fail '同名应用不属于本项目'
        if pgrep -x eduhk-finance >/dev/null; then fail '请先保存工作并退出 Finance，再运行安装命令'; fi
    fi
    stage=$(mktemp -d "$dir/.eduhk-finance.XXXXXXXX")
    new="$stage/$bundle"
    (umask 022; tar -xzf "$archive" -C "$stage")
    [ -x "$new/Contents/MacOS/eduhk-finance" ] && [ -x "$new/Contents/MacOS/eduhk-finance-cli" ] &&
        [ "$(info "$new" CFBundleIdentifier)" = "$identifier" ] &&
        [ "$(info "$new" FinanceVersion)" = "${tag#v}" ] || fail '应用身份或版本不匹配'
    codesign --verify --deep --strict "$new" || fail '应用签名损坏'
    # 在同一卷替换，移入失败时由退出处理恢复旧程序，不接触本机资料。
    if [ -e "$app" ]; then mv "$app" "$stage/previous.app"; fi
    mv "$new" "$app" || fail '无法替换应用'
    echo "已安装 $tag 到 $app"
    if [ "$launch" = yes ]; then
        open "$app" || echo '未能启动，请检查 macOS 的提示或联系维护者。' >&2
    fi
}
main "$@"
