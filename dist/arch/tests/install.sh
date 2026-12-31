#!/usr/bin/env bash
# Exercise the download path without installing anything or contacting GitHub.
set -euo pipefail
asset=chengyi-ime-x86_64.pkg.tar.zst
fixture_repo=https://github.com/baihufox3210/chengyi-ime/releases
digest=$(printf package | sha256sum | cut -d ' ' -f1)
export asset fixture_repo digest
unset CHENGYI_PACKAGE_SHA256

curl() {
    case "${!#}" in
        "$fixture_repo/latest") echo "$fixture_repo/tag/v2.0.0" ;;
        "$fixture_repo/download/v2.0.0/SHA256SUMS")
            [[ $scenario != pinned ]] || return 1
            printf '%s  %s\n' "$digest" "$asset" > SHA256SUMS ;;
        "$fixture_repo/download/v2.0.0/$asset")
            printf package > "$asset"
            if [[ $scenario == corrupt ]]; then echo x >> "$asset"; fi ;;
        *) return 1 ;;
    esac
}

pacman() {
    [[ $1 == -Qp ]] || return 1
    case "$scenario" in
        wrong_name) echo 'other 2.0.0-1' ;;
        wrong_version) echo 'chengyi-ime 2.1.0-1' ;;
        *) echo 'chengyi-ime 2.0.0-1' ;;
    esac
}

# Stop at the privilege boundary with a distinct exit code.
sudo() {
    [[ $* == "pacman -U --noconfirm $PWD/$asset" ]] || exit 2
    exit 42
}
export -f curl pacman sudo
for scenario in normal corrupt wrong_name wrong_version pinned; do
    export scenario
    expected=1
    if [[ $scenario == normal || $scenario == pinned ]]; then expected=42; fi
    if [[ $scenario == pinned ]]; then export CHENGYI_PACKAGE_SHA256=$digest; fi
    result=0
    bash install.sh || result=$?
    [[ $result == "$expected" ]] || { echo "$scenario: unexpected exit $result" >&2; exit 1; }
done
