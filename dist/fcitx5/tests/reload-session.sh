#!/usr/bin/bash
set -eu

script=$(dirname "$0")/../reload-session.sh
dir=$(mktemp -d)
trap 'rm -rf "$dir"' EXIT
export dir

systemctl() {
    case $2 in
        import-environment|daemon-reload) return 0 ;;
        restart) [[ $scenario != restart_failed ]] ;;
        is-active) [[ $scenario != daemon_inactive ]] ;;
        *) return 1 ;;
    esac
}

dbus-update-activation-environment() { return 0; }
sleep() { SECONDS=$(( SECONDS + 1 )); }

timeout() {
    shift
    case $1 in
        fcitx5)
            if [[ $2 == -r ]]; then
                touch "$dir/replaced"
            else
                touch "$dir/started"
            fi
            ;;
        /usr/bin/chengyi-ime-daemon)
            [[ $2 == --check && $scenario != daemon_unreachable ]]
            ;;
        *) return 1 ;;
    esac
}

busctl() {
    shift 3
    case $4 in
        ListNames) [[ $scenario != no_bus ]] ;;
        GetNameOwner)
            if [[ ! -f $dir/replaced || $scenario == same_owner ]]; then
                echo 's ":1.1"'
            elif [[ $scenario == fallback && ! -f $dir/started ]]; then
                return 1
            else
                echo 's ":1.2"'
            fi
            ;;
        State)
            [[ $1 == :1.2 ]]
            ;;
        AddonForIM)
            [[ $1 == :1.2 && $5 == s && $6 == chengyi-ime && $scenario != missing_addon ]] ||
                return 1
            echo 's "chengyi-ime"'
            ;;
        GetConfig)
            [[ $1 == :1.2 && $5 == s && $6 == fcitx://config/addon/chengyi-ime &&
                $scenario != unloadable_addon ]]
            ;;
        GetConnectionUnixProcessID)
            [[ $5 == s && $6 == :1.2 ]] || return 1
            echo 'u 2345'
            ;;
        *) return 1 ;;
    esac
}

grep() { [[ $scenario == stale_ui || $scenario == patched_ui ]]; }
stat() {
    if [[ $3 == /usr/lib/chengyi-ime/fcitx5/libclassicui.so ]]; then
        [[ $scenario == patched_ui ]] || return 1
    else
    [[ $1 == -Lc && $3 == /usr/lib/fcitx5/chengyi-ime.so ]] || return 1
    fi
    echo '259 8 123'
}

awk() {
    [[ $2 == device=103:08 && $4 == inode=123 && $6 == /proc/2345/maps &&
        $scenario != stale_addon ]]
}

export -f systemctl dbus-update-activation-environment sleep timeout busctl stat awk grep

test_reload() {
    export scenario=$1
    local expected_status=$2 expected_message=$3 status=0 message
    rm -f "$dir/replaced" "$dir/started"
    message=$(bash "$script") || status=$?
    if [[ $status != "$expected_status" || $message != *"$expected_message"* ]]; then
        printf '%s: exit %s, output %s\n' "$scenario" "$status" "$message" >&2
        return 1
    fi
}

test_reload no_bus 1 'D-Bus'
test_reload stale_ui 1 'Classic UI'
test_reload patched_ui 0 ''
bash "$script" --check
test_reload ready 0 ''
test_reload fallback 0 ''
test_reload same_owner 1 'Fcitx5 未能重新載入'
test_reload restart_failed 1 '背景服務未能重啟或連線'
test_reload daemon_inactive 1 '背景服務未能重啟或連線'
test_reload daemon_unreachable 1 '背景服務未能重啟或連線'
test_reload missing_addon 1 '無法確認新版澄意注音已載入'
test_reload unloadable_addon 1 '無法確認新版澄意注音已載入'
test_reload stale_addon 1 '無法確認新版澄意注音已載入'
