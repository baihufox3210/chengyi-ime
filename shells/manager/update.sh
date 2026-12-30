#!/usr/bin/bash
# Embedded in the manager. Only pacman runs with elevated privileges.
set -euo pipefail
export LC_ALL=C
fail() { echo "$1"; exit 1; }
repo=https://github.com/baihufox3210/chengyi-ime/releases
asset=chengyi-ime-x86_64.pkg.tar.zst
installed=$(pacman -Q chengyi-ime 2>/dev/null) || fail '僅支援以 pacman 安裝的澄意注音。'
command -v curl >/dev/null || fail '請先安裝 curl 再檢查更新。'
fetch() {
    curl -q -fsSL --proto '=https' --proto-redir '=https' --connect-timeout 15 \
        --speed-limit 1024 --speed-time 60 "$@"
}

# Pin both downloads to the same stable release, even if latest changes.
redirect=$(curl -q -fsSI --proto '=https' --max-time 30 -o /dev/null -w '%{redirect_url}' "$repo/latest") ||
    fail '無法連線到 GitHub，請稍後再試。'
tag=${redirect#"$repo/tag/"}
[[ $tag =~ ^v[0-9]+\.[0-9]+\.[0-9]+$ ]] || fail '無法辨識正式版版本號。'
version=${tag#v}
newer() {
    [[ $(vercmp "$version" "${1#chengyi-ime }") == 1 ]]
}
if [[ ${1:-} == --check ]]; then
    if newer "$installed"; then printf '%s\n' "$tag"; fi
    exit 0
fi
if ! newer "$installed"; then
    echo "目前安裝的 ${installed#chengyi-ime } 已是最新或較新版本。"
    exit 0
fi
command -v pkexec >/dev/null || fail '請先安裝 polkit，或使用 install.sh 更新。'
work=$(mktemp -d /tmp/chengyi-update.XXXXXXXX) || fail '無法建立更新暫存目錄。'
trap 'rm -rf -- "$work"' EXIT
cd "$work"
echo "正在下載 $tag，請保持視窗開啟。"
base="$repo/download/$tag"
fetch --max-time 30 --max-filesize 65536 -o SHA256SUMS "$base/SHA256SUMS" || fail '無法取得套件校驗碼。'
digest=$(awk -v name="$asset" 'NF == 2 && $2 == name {print $1}' SHA256SUMS)
[[ $digest =~ ^[[:xdigit:]]{64}$ ]] || fail '套件校驗碼格式不正確。'
fetch --max-time 1800 -o "$asset" "$base/$asset" || fail '套件下載失敗，請檢查網路和可用空間。'
echo "正在驗證 $tag。"
printf '%s  %s\n' "$digest" "$asset" | sha256sum --check --status - || fail '套件校驗失敗，已停止更新。'
package=$(pacman -Qp "$work/$asset") || fail '無法讀取套件資訊。'
release=${package##*-}
[[ $release =~ ^[0-9]+$ && $package == "chengyi-ime $version-$release" ]] || fail '套件名稱或版本不符，已停止更新。'
installed=$(pacman -Q chengyi-ime) && newer "$installed" || fail '已安裝的版本有變動，請重新檢查。'
echo "即將安裝 $tag，請在系統授權視窗確認。"
pkexec --disable-internal-agent /usr/bin/pacman -U --needed --noconfirm "$work/$asset" >/dev/null ||
    fail '授權已取消或安裝失敗，請檢查系統授權與套件管理器。'
[[ $(pacman -Q chengyi-ime) == "$package" ]] || fail '無法確認安裝結果，請檢查套件版本。'
echo "正在重新載入輸入法。"
if reload_error=$(bash /usr/lib/chengyi-ime/reload-session); then
    echo "已安裝 $tag，輸入法已重新載入。請重新開啟管理工具。"
else
    fail "已安裝 $tag。${reload_error:-無法重新載入輸入法。}"
fi
