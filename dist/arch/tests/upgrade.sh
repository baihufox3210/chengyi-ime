#!/usr/bin/env bash
# Run only in a disposable CI container, never against the developer's installation.
set -euo pipefail
[[ ${GITHUB_ACTIONS:-} == true && -e /.dockerenv && $EUID == 0 ]] || exit 2
if pacman -Q chengyi-ime >/dev/null 2>&1; then exit 2; fi
candidate=$(realpath "$1")
version=$(pacman -Qp "$candidate")
work=$(mktemp -d)
cd "$work"
export HOME="$work/profile" XDG_RUNTIME_DIR="$work/run"
config="$HOME/.config/chengyi-ime/config"
plugin="$HOME/.local/share/chengyi-ime/plugins/upgrade"
mkdir -p "$(dirname "$config")" "$plugin"
mkdir -m700 "$XDG_RUNTIME_DIR"
printf 'right_context = fast\ntypo_fixing = on\n' >"$config"
printf 'name = Upgrade\ndictionary = words.tsv\n' >"$plugin/plugin.conf"
printf '升級\tㄕㄥ ㄐㄧˊ\t100\n' >"$plugin/words.tsv"
sha256sum "$config" "$plugin"/* >profile.sha256
check_daemon() (
    socket="$XDG_RUNTIME_DIR/test.sock"
    chengyi-ime-daemon --endpoint "$socket" >daemon.log 2>&1 &
    pid=$!
    trap 'kill "$pid" 2>/dev/null || true; wait "$pid" || true' EXIT
    for ((i=0;i<120;i++)); do
        if chengyi-ime-daemon --endpoint "$socket" --check 2>/dev/null; then exit 0; fi
        sleep 0.5
    done
    cat daemon.log
    exit 1
)
while read -r tag digest; do
    echo "Testing $tag -> $version"
    curl -fsSL --retry 4 "https://github.com/baihufox3210/chengyi-ime/releases/download/$tag/chengyi-ime-x86_64.pkg.tar.zst" -o old.pkg.tar.zst
    echo "$digest  old.pkg.tar.zst" | sha256sum -c -
    pacman -U --noconfirm ./old.pkg.tar.zst
    previous=$(pacman -Q chengyi-ime)
    test "$(vercmp "${version#* }" "${previous#* }")" -gt 0
    check_daemon
    for mode in upgrade reinstall; do
        echo "$mode"
        pacman -U --noconfirm "$candidate"
        test "$(pacman -Q chengyi-ime)" = "$version"
        pacman -Qk chengyi-ime
        check_daemon
        sha256sum -c profile.sha256
    done
    pacman -R --noconfirm chengyi-ime
    test ! -e /usr/bin/chengyi-ime-daemon
    sha256sum -c profile.sha256
done <<'VERSIONS'
v1.16.11 69f210a6d9413358832c66fc46bf62511faa6d1ced286afde00dadddc228fe05
v2.0.0-alpha.1 be8864bd72cc8c70fe02fa586debe59c7037f093515e9d3a6a8b15bc2d283651
v2.0.0-alpha.2 0bdf70669746610d0020df31de9aaaf794a3200cdc85248a27a89a81930b3317
v2.0.0-alpha.3 f8a87d962e2c8af43a771e8d9171dd451da3b366b6ea873d3dca9950fd54eb35
v2.0.0-rc.1 98686a1e5af13f35def26d3ec41e66a9d8ec220fde177cf21604963e9665432e
v2.0.0-rc.2 a6cf5b6f96c71c94e55978064ed1b07866522a1dabcc5ffc18bee9f46f9a9013
v2.0.0-rc.3 642c57cdeb5b463685765d0e7514558eac5a4bb14bfefdd85c18f04e2e1b232e
VERSIONS
