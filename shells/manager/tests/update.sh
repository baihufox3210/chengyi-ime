#!/usr/bin/env bash
# Run the embedded script with local release fixtures and no system changes.
set -euo pipefail
script=$(realpath "$1")
dir=$(mktemp -d)
trap 'rm -rf "$dir"' EXIT

curl() {
    local url=${!#}
    case "$url" in
        */latest)
            [[ $scenario != offline ]] || return 1
            echo "$url" | sed "s|latest$|tag/$tag_fixture|" ;;
        */download/v2.0.0/SHA256SUMS)
            printf 'fixture' | sha256sum | sed "s/ -$/ $asset/" > SHA256SUMS ;;
        */download/v2.0.0/chengyi-ime-x86_64.pkg.tar.zst)
            echo "$PWD" > "$dir/download"
            printf 'fixture' > "$asset"
            if [[ $scenario == corrupt ]]; then echo x >> "$asset"; fi ;;
        *) return 1 ;;
    esac
}
pacman() {
    case "$1" in
        -Q) echo "chengyi-ime $(cat "$dir/version")" ;;
        -Qp)
            if [[ $scenario == mismatch ]]; then echo 'other 2.0.0-1'
            else echo 'chengyi-ime 2.0.0-1'; fi ;;
        *) return 1 ;;
    esac
}
vercmp() {
    case "$1 $2" in
        '2.0.0 1.8.0-1') echo 1 ;;
        '2.0.0 2.0.0-1') echo 0 ;;
        *) echo -1 ;;
    esac
}
pkexec() {
    [[ $* == "--disable-internal-agent /usr/bin/pacman -U --needed --noconfirm $PWD/$asset" ]] || return 1
    touch "$dir/auth"
    [[ $scenario != cancel ]] || return 126
    echo 2.0.0-1 > "$dir/version"
}
bash() {
    [[ $1 == /usr/lib/chengyi-ime/reload-session ]] || return 1
    touch "$dir/restarts"
    if [[ $scenario == reload_failed ]]; then
        echo 'Fcitx5 未能重新載入'
        return 1
    fi
}

for scenario in offline invalid current newer corrupt mismatch cancel success reload_failed; do
    rm -f "$dir"/{download,auth,restarts}
    tag_fixture=v2.0.0
    echo 1.8.0-1 > "$dir/version"
    case "$scenario" in
        invalid) tag_fixture=v2.0.0-beta ;;
        current) echo 2.0.0-1 > "$dir/version" ;;
        newer) echo 2.1.0-1 > "$dir/version" ;;
    esac
    echo "$scenario"
    status=0
    (source "$script") || status=$?
    case "$scenario" in
        current|newer) [[ $status == 0 && ! -f $dir/download ]] ;;
        success) [[ $status == 0 && -f $dir/auth ]] && [[ -f $dir/restarts ]] || exit 1 ;;
        reload_failed) [[ $status != 0 && -f $dir/restarts && $(cat "$dir/version") == 2.0.0-1 ]] ;;
        cancel) [[ $status != 0 && -f $dir/auth ]] ;;
        *) [[ $status != 0 && ! -f $dir/auth ]] ;;
    esac
    if [[ $scenario != success && $scenario != reload_failed ]]; then [[ ! -f $dir/restarts ]]; fi
    if [[ -f $dir/download ]]; then [[ ! -d $(cat "$dir/download") ]]; fi
done


scenario=success
tag_fixture=v2.0.0
rm -f "$dir"/{download,auth}
echo 1.8.0-1 > "$dir/version"
[[ $(source "$script" --check) == v2.0.0 ]]
[[ ! -e $dir/download && ! -e $dir/auth ]]
echo 2.0.0-1 > "$dir/version"
[[ -z $(source "$script" --check) ]]
