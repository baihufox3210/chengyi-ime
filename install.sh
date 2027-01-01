#!/usr/bin/env bash
# Chengyi IME installer for Arch Linux.
#   curl -fsSL https://raw.githubusercontent.com/baihufox3210/chengyi-ime/master/install.sh | bash
# Downloads the latest release package, verifies its checksum, installs it,
# enables the daemon and restarts fcitx5 with the patched Classic UI -- no
# re-login needed. Run as your normal user; sudo is used only for pacman.
#   --repair  restore the current user session without downloading or reinstalling
#   --build   build the package from this git checkout instead of downloading
set -euo pipefail

repo=https://github.com/baihufox3210/chengyi-ime
work=$(mktemp -d)
trap 'rm -rf "$work"' EXIT

if [[ ${1:-} == --repair ]]; then
  pacman -Q chengyi-ime >/dev/null || { echo "請先安裝澄意注音。" >&2; exit 1; }
  [[ -x /usr/lib/chengyi-ime/reload-session ]] || { echo "缺少修復工具，請重新安裝套件。" >&2; exit 1; }
  systemctl --user daemon-reload
  systemctl --user enable chengyi-ime-daemon
  /usr/lib/chengyi-ime/reload-session
  echo "已修復目前使用者的輸入法服務。"
  exit 0
elif [[ ${1:-} == --build ]]; then
  cd "$(dirname "$(readlink -f "$0")")/dist/arch"
  makepkg -sfC --noconfirm
  pkg=$(makepkg --packagelist)
  [[ -f $pkg ]] || { echo "找不到建置的套件" >&2; exit 1; }
else
  cd "$work"
  asset=chengyi-ime-x86_64.pkg.tar.zst
  fetch() {
    curl -q -fsS --proto '=https' --proto-redir '=https' --connect-timeout 15 \
      --retry 3 --speed-limit 1024 --speed-time 60 "$@"
  }
  redirect=$(fetch -I --max-time 30 -o /dev/null -w '%{redirect_url}' "$repo/releases/latest")
  tag=${redirect#"$repo/releases/tag/"}
  [[ $tag =~ ^v[0-9]+\.[0-9]+\.[0-9]+$ ]] || { echo "無法辨識正式版版本號" >&2; exit 1; }
  skip_if_current() {
    local installed comparison
    installed=$(LC_ALL=C pacman -Q chengyi-ime 2>/dev/null) || return 0
    comparison=$(vercmp "$1" "${installed#chengyi-ime }")
    if [[ $comparison != 1 ]]; then
      echo "目前安裝的 ${installed#chengyi-ime } 已是最新或較新版本。"
      exit 0
    fi
  }
  skip_if_current "${tag#v}"
  base="$repo/releases/download/$tag"
  if [[ ! -v CHENGYI_PACKAGE_SHA256 ]]; then
    fetch -L --max-time 30 --max-filesize 65536 -o SHA256SUMS "$base/SHA256SUMS"
    CHENGYI_PACKAGE_SHA256=$(awk -v name="$asset" 'NF == 2 && $2 == name {print $1}' SHA256SUMS)
  fi
  [[ $CHENGYI_PACKAGE_SHA256 =~ ^[[:xdigit:]]{64}$ ]] || { echo "SHA-256 格式錯誤" >&2; exit 1; }
  [[ $(uname -m) == x86_64 ]] || { echo "僅支援 x86_64。" >&2; exit 1; }
  cache=${XDG_CACHE_HOME:-$HOME/.cache}/chengyi-ime-update/$asset
  if [[ $cache == /* && -f $cache && ! -L $cache && -O $cache ]] &&
      [[ $(stat -c %s "$cache") -le 268435456 ]] &&
      cp -T --reflink=auto "$cache" "$asset" &&
      printf '%s  %s\n' "$CHENGYI_PACKAGE_SHA256" "$asset" | sha256sum --check --status -; then
    echo "已驗證快取中的 $tag 套件。"
  else
    free=$(df -B1 --output=avail . | tail -1)
    [[ $free =~ ^[[:space:]]*[0-9]+$ ]] || { echo "無法確認暫存目錄可用空間。" >&2; exit 1; }
    limit=$((free < 268435456 ? free : 268435456))
    (( limit > 0 )) || { echo "暫存目錄空間不足。" >&2; exit 1; }
    fetch -L --max-time 1800 --max-filesize "$limit" -o "$asset" "$base/$asset"
  fi
  printf '%s  %s\n' "$CHENGYI_PACKAGE_SHA256" "$asset" | sha256sum -c -
  pkg=$PWD/$asset
  arch=$(LC_ALL=C pacman -Qip "$pkg" | awk '$1 == "Architecture" {print $NF}')
  [[ $arch == x86_64 ]] || { echo "套件架構不符。" >&2; exit 1; }
  package=$(LC_ALL=C pacman -Qp "$pkg")
  release=${package##*-}
  if [[ ! $release =~ ^[0-9]+$ || $package != "chengyi-ime ${tag#v}-$release" ]]; then
    echo "套件名稱或版本不符，已停止安裝。" >&2
    exit 1
  fi
  skip_if_current "${package#chengyi-ime }"
fi
sudo pacman -U --noconfirm "$pkg"

# Keep compatibility with release packages that predate the session helper.
if [[ -x /usr/lib/chengyi-ime/reload-session ]]; then
  systemctl --user daemon-reload
  systemctl --user enable chengyi-ime-daemon
  /usr/lib/chengyi-ime/reload-session
  echo "完成：已安裝並套用。到 fcitx5-configtool 加入「澄意注音」即可使用。"
  exit 0
fi

# Same variables as /usr/lib/environment.d/50-chengyi-ime.conf, applied now.
export FCITX_ADDON_DIRS=/usr/lib/chengyi-ime/fcitx5:/usr/lib/fcitx5
export CHENGYI_SYMBOL_GRID=1
systemctl --user import-environment FCITX_ADDON_DIRS CHENGYI_SYMBOL_GRID 2>/dev/null || true
dbus-update-activation-environment --systemd FCITX_ADDON_DIRS CHENGYI_SYMBOL_GRID 2>/dev/null || true

systemctl --user daemon-reload
systemctl --user enable chengyi-ime-daemon 2>/dev/null || true
systemctl --user restart chengyi-ime-daemon
fcitx5 -r -d >/dev/null 2>&1 || nohup fcitx5 -d >/dev/null 2>&1 &
sleep 2

pid=$(pgrep -xo fcitx5 || true)
if [[ -n $pid ]] && grep -q /usr/lib/chengyi-ime/fcitx5/libclassicui.so "/proc/$pid/maps"; then
  echo "完成：已安裝並套用。到 fcitx5-configtool 加入「澄意注音」即可使用。"
else
  echo "警告：fcitx5 尚未載入修改版介面，請登出再登入一次。" >&2
  exit 1
fi
