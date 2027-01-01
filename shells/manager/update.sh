#!/usr/bin/bash
# Embedded in the manager. Only pacman runs with elevated privileges.
set -euo pipefail
export LC_ALL=C
fail() { echo "$1"; exit 1; }
repo=https://github.com/baihufox3210/chengyi-ime/releases
asset=chengyi-ime-x86_64.pkg.tar.zst
max_cache_size=$((256 * 1024 * 1024))
installed=$(pacman -Q chengyi-ime 2>/dev/null) || fail '僅支援以 pacman 安裝的澄意注音。'
if [[ ${1:-} == --check && ${2:-} == --report-installed ]]; then
    if [[ ${3:-} == --probe && -x /usr/lib/chengyi-ime/reload-session ]] &&
        [[ -e /usr/lib/chengyi-ime/session-check ]] &&
        bash /usr/lib/chengyi-ime/session-check --check >/dev/null 2>&1; then
        echo session-ready
    fi
    printf 'installed=%s\n' "${installed#chengyi-ime }"
fi
command -v curl >/dev/null || fail '請先安裝 curl 再檢查更新。'
fetch() {
    curl -q -fsSL --proto '=https' --proto-redir '=https' --connect-timeout 15 \
        --retry 3 --speed-limit 1024 --speed-time 60 "$@"
}

# Pin both downloads to the same stable release, even if latest changes.
redirect=$(curl -q --retry 3 -fsSI --proto '=https' --max-time 30 -o /dev/null -w '%{redirect_url}' "$repo/latest") ||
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
base="$repo/download/$tag"
fetch --max-time 30 --max-filesize 65536 -o SHA256SUMS "$base/SHA256SUMS" || fail '無法取得套件校驗碼。'
digest=$(awk -v name="$asset" 'NF == 2 && $2 == name {print $1}' SHA256SUMS)
[[ $digest =~ ^[[:xdigit:]]{64}$ ]] || fail '套件校驗碼格式不正確。'

open_cache() {
    local root=${XDG_CACHE_HOME:-}
    if [[ $root != /* ]]; then
        [[ ${HOME:-} == /* ]] || return 1
        root=$HOME/.cache
    fi
    local owner mode dir=$root/chengyi-ime-update
    (umask 077; mkdir -p -- "$root") || return 1
    read -r owner mode < <(stat -Lc '%u %a' -- "$root") || return 1
    [[ $owner == "$EUID" && $mode =~ ^[0-7]{3,4}$ ]] &&
        (( (8#$mode & 022) == 0 )) || return 1
    (umask 077; mkdir -p -- "$dir") && [[ -d $dir && ! -L $dir ]] &&
        exec {cache_lock}<"$dir" || return 1
    # Pin the directory and hold its lock through installation and cache cleanup.
    local fd=/proc/self/fd/$cache_lock
    [[ -d $fd && $(stat -Lc '%u:%a' -- "$fd") == "$EUID:700" ]] &&
        flock -x "$cache_lock" || return 1
    cache=$fd
}

cache_size_ok() {
    local size
    size=$(stat -c %s -- "$1") && [[ $size -le $max_cache_size ]]
}

verify_package() {
    local release
    if ! printf '%s  %s\n' "$digest" "$asset" | sha256sum --check --status -; then
        echo '套件校驗失敗，已停止更新。'
        return 1
    fi
    if [[ $(pacman -Qip "$work/$asset" | awk '$1 == "Architecture" {print $NF}') != x86_64 ]]; then
        echo '套件架構不符。'
        return 1
    fi
    if ! package=$(pacman -Qp "$work/$asset"); then
        echo '無法讀取套件資訊。'
        return 1
    fi
    release=${package##*-}
    if [[ ! $release =~ ^[0-9]+$ || $package != "chengyi-ime $version-$release" ]]; then
        echo '套件名稱或版本不符，已停止更新。'
        return 1
    fi
}

cache=
if open_cache 2>/dev/null; then
    rm -f -- "$cache/$asset.part" 2>/dev/null || :
fi
installed=$(pacman -Q chengyi-ime) || fail '已安裝的版本有變動，請重新檢查。'
if ! newer "$installed"; then
    echo "目前安裝的 ${installed#chengyi-ime } 已是最新或較新版本。"
    exit 0
fi
[[ $(uname -m) == x86_64 ]] || fail '僅支援 x86_64。'
cache_verified=false
if [[ -n $cache && -f $cache/$asset && -r $cache/$asset && ! -L $cache/$asset ]] &&
    cache_size_ok "$cache/$asset"; then
    cp -T --reflink=auto -- "$cache/$asset" "$asset" ||
        fail '無法準備快取套件，請檢查可用空間。'
    if verify_package >/dev/null 2>&1; then cache_verified=true; fi
fi
if "$cache_verified"; then
    echo "已驗證快取中的 $tag 套件。"
else
    if [[ -n $cache ]]; then rm -f -- "$cache/$asset" 2>/dev/null || :; fi
    echo "正在下載 $tag，請保持視窗開啟。"
    free=$(df -B1 --output=avail . | tail -1)
    [[ $free =~ ^[[:space:]]*[0-9]+$ ]] || fail '無法確認暫存目錄可用空間。'
    limit=$((free < max_cache_size ? free : max_cache_size))
    (( limit > 0 )) || fail '暫存目錄空間不足。'
    fetch --max-time 1800 --max-filesize "$limit" -o "$asset" "$base/$asset" ||
        fail '套件下載失敗，請檢查網路和可用空間。'
    echo "正在驗證 $tag（$(du -h --apparent-size "$asset" | cut -f1)）。"
    verify_package || exit 1
    if [[ -n $cache ]] && cache_size_ok "$asset"; then
        (
            umask 077
            cp -T --reflink=auto -- "$asset" "$cache/$asset.part" &&
                mv -fT -- "$cache/$asset.part" "$cache/$asset"
        ) 2>/dev/null || { rm -f -- "$cache/$asset.part" 2>/dev/null || :; }
    fi
fi
installed=$(pacman -Q chengyi-ime) && newer "$installed" || fail '已安裝的版本有變動，請重新檢查。'
echo "即將安裝 $tag，請在系統授權視窗確認。"
(
    if [[ -n ${cache_lock:-} ]]; then exec {cache_lock}<&-; fi
    pkexec --disable-internal-agent /usr/bin/pacman -U --needed --noconfirm "$work/$asset"
) >/dev/null || fail '授權已取消或安裝失敗，請檢查系統授權與套件管理器。'
[[ $(pacman -Q chengyi-ime) == "$package" ]] || fail '無法確認安裝結果，請檢查套件版本。'
if [[ -n $cache ]]; then
    rm -f -- "$cache/$asset" 2>/dev/null || :
    exec {cache_lock}<&-
fi
echo "正在重新載入輸入法。"
if reload_error=$(bash /usr/lib/chengyi-ime/reload-session); then
    echo "已安裝 $tag，輸入法已重新載入。請重新開啟管理工具。"
else
    echo "已安裝 $tag。${reload_error:-無法重新載入輸入法。}"
    exit 4
fi
