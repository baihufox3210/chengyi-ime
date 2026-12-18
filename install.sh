#!/usr/bin/env bash
# Chengyi IME installer for Arch Linux.
#   curl -fsSL https://raw.githubusercontent.com/baihufox3210/chengyi-ime/master/install.sh | bash
# Downloads the latest release package, verifies its checksum, installs it,
# enables the daemon and restarts fcitx5 with the patched Classic UI -- no
# re-login needed. Run as your normal user; sudo is used only for pacman.
#   --build   build the package from this git checkout instead of downloading
set -euo pipefail

repo=https://github.com/baihufox3210/chengyi-ime
work=$(mktemp -d)
trap 'rm -rf "$work"' EXIT

if [[ ${1:-} == --build ]]; then
  cd "$(dirname "$(readlink -f "$0")")/dist/arch"
  makepkg -sfC --noconfirm
  pkg=$PWD/$(ls -t chengyi-ime-*.pkg.tar.zst | head -n1)
else
  cd "$work"
  curl -fLO "$repo/releases/latest/download/chengyi-ime-x86_64.pkg.tar.zst"
  curl -fLO "$repo/releases/latest/download/SHA256SUMS"
  sha256sum -c SHA256SUMS
  pkg=$PWD/chengyi-ime-x86_64.pkg.tar.zst
fi
sudo pacman -U --noconfirm "$pkg"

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
