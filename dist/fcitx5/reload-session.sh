#!/usr/bin/bash
# Run in the desktop session as the regular user, after installing the package.
set -eu

fcitx_owner() {
    local reply
    reply=$(dbus_call GetNameOwner s org.fcitx.Fcitx5) || return 1
    [[ $reply =~ ^s\ \"(:[0-9]+\.[0-9]+)\"$ ]] || return 1
    printf '%s\n' "${BASH_REMATCH[1]}"
}

dbus_call() {
    busctl --user --timeout=2s call org.freedesktop.DBus /org/freedesktop/DBus \
        org.freedesktop.DBus "$@" 2>/dev/null
}

fcitx_call() {
    local owner=$1
    shift
    busctl --user --timeout=2s call "$owner" /controller \
        org.fcitx.Fcitx.Controller1 "$@" 2>/dev/null
}

wait_for_fcitx() {
    local owner deadline=$(( SECONDS + 6 ))
    while (( SECONDS < deadline )); do
        if owner=$(fcitx_owner) && [[ -n $owner && $owner != "$old_owner" ]] &&
            fcitx_call "$owner" State >/dev/null; then
            printf '%s\n' "$owner"
            return 0
        fi
        sleep 0.2
    done
    return 1
}

wait_for_daemon() {
    local deadline=$(( SECONDS + 15 ))
    while (( SECONDS < deadline )); do
        # The default endpoint is also used by the desktop addon. Ask for a
        # protocol reply so an active unit or stale socket alone cannot pass.
        if systemctl --user is-active --quiet chengyi-ime-daemon &&
            timeout 3s /usr/bin/chengyi-ime-daemon --check >/dev/null 2>&1; then
            return 0
        fi
        sleep 0.2
    done
    return 1
}

check_addon() {
    local owner=$1 pid reply
    [[ $(fcitx_call "$owner" AddonForIM s chengyi-ime) == 's "chengyi-ime"' ]] || return 1
    # GetConfig loads an on-demand addon without changing the selected input method.
    fcitx_call "$owner" GetConfig s fcitx://config/addon/chengyi-ime >/dev/null || return 1

    reply=$(dbus_call GetConnectionUnixProcessID s "$owner") || return 1
    [[ $reply =~ ^u\ ([0-9]+)$ ]] || return 1
    pid=${BASH_REMATCH[1]}
    mapped "$pid" /usr/lib/fcitx5/chengyi-ime.so || return 1
    # Other frontends (e.g. Kimpanel) need not load Classic UI.
    if grep -q '/libclassicui.so' "/proc/$pid/maps"; then
        mapped "$pid" /usr/lib/chengyi-ime/fcitx5/libclassicui.so || return 2
    fi
}

mapped() {
    local pid=$1 module major minor inode device
    module=$(stat -Lc '%Hd %Ld %i' "$2") || return 1
    read -r major minor inode <<< "$module"
    printf -v device '%02x:%02x' "$major" "$minor"
    # Package replacement can leave an old library mapped at the same path.
    awk -v device="$device" -v inode="$inode" '
        $4 == device && ":" $5 == ":" inode { found = 1; exit }
        END { exit !found }
    ' "/proc/$pid/maps" 2>/dev/null
}

verify_session() {
    local owner=$1 result=0
    check_addon "$owner" || result=$?
    if [[ $result == 2 ]]; then
        echo "Fcitx5 仍使用舊版 Classic UI，請重新登入。"
        return 1
    fi
    if [[ $result != 0 || $(fcitx_owner) != "$owner" ]]; then
        echo "Fcitx5 無法確認新版澄意注音已載入。"
        return 1
    fi
}

if [[ ${1:-} == --check || ${0##*/} == session-check ]]; then
    systemctl --user is-active --quiet chengyi-ime-daemon || exit 1
    timeout 3s /usr/bin/chengyi-ime-daemon --check >/dev/null 2>&1 || exit 1
    owner=$(fcitx_owner) || exit 1
    verify_session "$owner"
    exit 0
fi

export FCITX_ADDON_DIRS=/usr/lib/chengyi-ime/fcitx5:/usr/lib/fcitx5
export CHENGYI_SYMBOL_GRID=1
systemctl --user import-environment FCITX_ADDON_DIRS CHENGYI_SYMBOL_GRID >/dev/null 2>&1 || true
dbus-update-activation-environment FCITX_ADDON_DIRS CHENGYI_SYMBOL_GRID >/dev/null 2>&1 || true

daemon_ok=true
if ! systemctl --user daemon-reload; then
    echo "systemd 使用者服務設定重載失敗。"
    daemon_ok=false
elif ! systemctl --user restart chengyi-ime-daemon; then
    daemon_ok=false
fi

if ! dbus_call ListNames >/dev/null; then
    echo "無法連線至使用者 D-Bus，請在桌面工作階段重試。"
    exit 1
fi
old_owner=$(fcitx_owner) || old_owner=
# Replace in one step so the existing instance stays available until Fcitx
# handles the handover. A standalone start also recovers a failed handover.
timeout 10s fcitx5 -r -d </dev/null >/dev/null 2>&1 || true
if ! new_owner=$(wait_for_fcitx); then
    if ! fcitx_owner >/dev/null; then
        timeout 10s fcitx5 -d </dev/null >/dev/null 2>&1 || true
    fi
    if ! new_owner=$(wait_for_fcitx); then
        echo "Fcitx5 未能重新載入，請從應用程式選單啟動 Fcitx 5。"
        exit 1
    fi
fi

if [[ $daemon_ok != true ]] || ! wait_for_daemon; then
    echo "Fcitx5 已重新載入，但澄意注音背景服務未能重啟或連線。"
    exit 1
fi

verify_session "$new_owner"
