#!/usr/bin/env bash
# Run the embedded script with local release fixtures and no system changes.
set -euo pipefail
script=$(realpath "$1")
dir=$(mktemp -d)
fixture_dir=$dir
trap 'rm -rf "$dir"' EXIT

wait_for_marker() {
    local marker=$1 attempt
    for ((attempt = 0; attempt < 200; attempt++)); do
        [[ ! -f $dir/$marker ]] || return 0
        sleep 0.01
    done
    return 1
}

flock() {
    if [[ $scenario == concurrent_success ]]; then touch "$fixture_dir/waiting_for_lock"; fi
    command flock "$@"
}

stat() {
    if [[ $scenario == oversized && $* == "-c %s -- $asset" ]]; then
        echo 268435457
    else
        command stat "$@"
    fi
}

curl() {
    local url=${!#}
    case "$url" in
        */latest)
            [[ $scenario != offline ]] || return 1
            echo "$url" | sed "s|latest$|tag/$tag_fixture|" ;;
        */download/v2.0.0/SHA256SUMS)
            echo "$url" >> "$dir/checksums"
            printf '%s' "$payload" | sha256sum | sed "s/ -$/ $asset/" > SHA256SUMS ;;
        */download/v2.0.0/chengyi-ime-x86_64.pkg.tar.zst)
            echo "$PWD" >> "$dir/download"
            printf '%s' "$payload" > "$asset"
            if [[ $scenario == corrupt ]]; then echo x >> "$asset"; fi ;;
        *) return 1 ;;
    esac
}
pacman() {
    case "$1" in
        -Q) echo "chengyi-ime $(cat "$dir/version")" ;;
        -Qip)
            if [[ $scenario == wrong_arch ]]; then echo "Architecture : aarch64"
            else echo "Architecture : x86_64"; fi ;;
        -Qp)
            echo "$2" >> "$dir/package-queries"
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
    case "$scenario" in
        cancel) return 126 ;;
        concurrent_cancel)
            touch "$dir/authorizing"
            wait_for_marker release_auth || return 1
            return 126 ;;
        install_failed) return 1 ;;
        oversized)
            [[ ! -e "$XDG_CACHE_HOME/chengyi-ime-update/$asset" ]] || return 1 ;;
    esac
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

df() {
    if [[ $scenario == no_space ]]; then echo 0
    else command df "$@"; fi
}

payload=fixture
for scenario in offline invalid current newer corrupt mismatch wrong_arch no_space cancel install_failed success reload_failed; do
    XDG_CACHE_HOME=$dir/$scenario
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
        reload_failed) [[ $status == 4 && -f $dir/restarts && $(cat "$dir/version") == 2.0.0-1 ]] ;;
        cancel|install_failed) [[ $status == 1 && -f $dir/auth ]] ;;
        *) [[ $status != 0 && ! -f $dir/auth ]] ;;
    esac
    if [[ $scenario != success && $scenario != reload_failed ]]; then [[ ! -f $dir/restarts ]]; fi
    if [[ -f $dir/download ]]; then [[ ! -d $(cat "$dir/download") ]]; fi
done

echo 'reuse after cancelled authorization and failed installation'
XDG_CACHE_HOME=$dir/retry
cached=$XDG_CACHE_HOME/chengyi-ime-update/chengyi-ime-x86_64.pkg.tar.zst
rm -f "$dir"/{download,checksums,package-queries}
echo 1.8.0-1 > "$dir/version"
scenario=cancel
(source "$script") && exit 1
[[ $(stat -c %a -- "${cached%/*}") == 700 && $(cat "$cached") == fixture ]]
scenario=install_failed
(source "$script") && exit 1
scenario=success
(source "$script")
[[ $(wc -l < "$dir/download") == 1 && $(wc -l < "$dir/checksums") == 3 ]]
[[ $(wc -l < "$dir/package-queries") == 3 && ! -e $cached ]]

echo 'replace tampered or stale cached packages'
for change in tampered new_digest wrong_version; do
    payload=fixture
    rm -f "$dir"/{download,auth}
    echo 1.8.0-1 > "$dir/version"
    scenario=cancel
    (source "$script") && exit 1
    rm "$dir/auth"
    scenario=success
    case "$change" in
        tampered) echo modified > "$cached" ;;
        new_digest) payload=reissued ;;
        wrong_version) scenario=mismatch ;;
    esac
    if [[ $change == wrong_version ]]; then
        (source "$script") && exit 1
        [[ ! -e $dir/auth ]]
    else
        (source "$script")
        [[ -e $dir/auth ]]
    fi
    [[ $(wc -l < "$dir/download") == 2 && ! -e $cached ]]
done

echo 'reuse the same download across concurrent update attempts'
XDG_CACHE_HOME=$dir/concurrent
payload=fixture
rm -f "$dir"/{download,checksums}
echo 1.8.0-1 > "$dir/version"
(scenario=concurrent_cancel; source "$script") &
first=$!
wait_for_marker authorizing
if command flock -n "$XDG_CACHE_HOME/chengyi-ime-update" true; then exit 1; fi
(scenario=concurrent_success; source "$script") &
second=$!
wait_for_marker waiting_for_lock
touch "$dir/release_auth"
status=0
wait "$first" || status=$?
[[ $status == 1 ]]
wait "$second"
[[ $(wc -l < "$dir/download") == 1 && $(wc -l < "$dir/checksums") == 2 ]]

echo 'install packages above the cache size limit'
XDG_CACHE_HOME=$dir/oversized
rm -f "$dir"/{auth,restarts}
echo 1.8.0-1 > "$dir/version"
scenario=oversized
(source "$script")
[[ -f $dir/auth && -f $dir/restarts ]]
[[ -z $(ls -A "$XDG_CACHE_HOME/chengyi-ime-update") ]]

echo 'ignore an unsafe cache directory'
XDG_CACHE_HOME=$dir/unsafe
mkdir -p "$XDG_CACHE_HOME" "$dir/other-cache"
chmod 700 "$dir/other-cache"
ln -s "$dir/other-cache" "$XDG_CACHE_HOME/chengyi-ime-update"
echo 1.8.0-1 > "$dir/version"
scenario=cancel
(source "$script") && exit 1
[[ -z $(ls -A "$dir/other-cache") ]]

scenario=success
tag_fixture=v2.0.0
rm -f "$dir"/{download,auth}
echo 1.8.0-1 > "$dir/version"
[[ $(source "$script" --check) == v2.0.0 ]]
[[ $(source "$script" --check --report-installed) == $'installed=1.8.0-1\nv2.0.0' ]]
[[ ! -e $dir/download && ! -e $dir/auth ]]
scenario=offline
status=0
report=$(source "$script" --check --report-installed) || status=$?
[[ $status == 1 && $report == $'installed=1.8.0-1\n無法連線到 GitHub，請稍後再試。' ]]
scenario=success
echo 2.0.0-1 > "$dir/version"
[[ -z $(source "$script" --check) ]]
[[ $(source "$script" --check --report-installed) == installed=2.0.0-1 ]]
