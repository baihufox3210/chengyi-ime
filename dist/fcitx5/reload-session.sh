#!/usr/bin/bash
# Run in the desktop session as the regular user, after installing the package.
set -eu

fcitx_owner() {
    busctl --user --timeout=2s call org.freedesktop.DBus /org/freedesktop/DBus \
        org.freedesktop.DBus GetNameOwner s org.fcitx.Fcitx5 2>/dev/null
}

wait_for_fcitx() {
    local owner
    for (( attempt = 0; attempt < 25; attempt++ )); do
        if owner=$(fcitx_owner) && [[ -n $owner && $owner != "$old_owner" ]] &&
            timeout 2s fcitx5-remote --check -q >/dev/null 2>&1; then
            return 0
        fi
        sleep 0.2
    done
    return 1
}

export FCITX_ADDON_DIRS=/usr/lib/chengyi-ime/fcitx5:/usr/lib/fcitx5
export CHENGYI_SYMBOL_GRID=1
systemctl --user import-environment FCITX_ADDON_DIRS CHENGYI_SYMBOL_GRID >/dev/null 2>&1 || true
dbus-update-activation-environment FCITX_ADDON_DIRS CHENGYI_SYMBOL_GRID >/dev/null 2>&1 || true

daemon_ok=true
if ! systemctl --user daemon-reload || ! systemctl --user restart chengyi-ime-daemon; then
    daemon_ok=false
fi

old_owner=$(fcitx_owner) || old_owner=
# Replace in one step so the existing instance stays available until Fcitx
# handles the handover. A standalone start also recovers a failed handover.
timeout 10s fcitx5 -r -d </dev/null >/dev/null 2>&1 || true
if ! wait_for_fcitx; then
    if ! fcitx_owner >/dev/null; then
        timeout 10s fcitx5 -d </dev/null >/dev/null 2>&1 || true
    fi
    if ! wait_for_fcitx; then
        echo "Fcitx5 未能重新載入，請從應用程式選單啟動 Fcitx 5。"
        exit 1
    fi
fi

if [[ $daemon_ok != true ]]; then
    echo "Fcitx5 已重新載入，但澄意注音背景服務未能重啟。"
    exit 1
fi
