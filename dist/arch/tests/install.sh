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
            [[ $scenario != pinned && $scenario != current && $scenario != newer ]] || return 1
            printf '%s  %s\n' "$digest" "$asset" > SHA256SUMS ;;
        "$fixture_repo/download/v2.0.0/$asset")
            [[ $scenario != current && $scenario != newer ]] || return 1
            printf package > "$asset"
            if [[ $scenario == corrupt ]]; then echo x >> "$asset"; fi ;;
        *) return 1 ;;
    esac
}

pacman() {
    if [[ $1 == -Q ]]; then
        case "$scenario" in
            current) echo 'chengyi-ime 2.0.0-1' ;;
            newer) echo 'chengyi-ime 2.1.0-1' ;;
            concurrent)
                if [[ -f $asset ]]; then echo 'chengyi-ime 2.1.0-1'
                else echo 'chengyi-ime 1.9.0-1'; fi ;;
            upgrade) echo 'chengyi-ime 1.9.0-1' ;;
            *) return 1 ;;
        esac
        return
    fi
    if [[ $1 == -Qip ]]; then
        if [[ $scenario == wrong_arch ]]; then echo 'Architecture : aarch64'
        else echo 'Architecture : x86_64'; fi
        return
    fi
    [[ $1 == -Qp ]] || return 1
    case "$scenario" in
        wrong_name) echo 'other 2.0.0-1' ;;
        wrong_version) echo 'chengyi-ime 2.1.0-1' ;;
        *) echo 'chengyi-ime 2.0.0-1' ;;
    esac
}

# Ubuntu CI has no pacman tools. Only these fixture versions are compared.
vercmp() {
    case "$1 $2" in
        '2.0.0 2.0.0-1') echo 0 ;;
        *' 2.1.0-1') echo -1 ;;
        *' 1.9.0-1') echo 1 ;;
        *) return 2 ;;
    esac
}

# Stop at the privilege boundary with a distinct exit code.
sudo() {
    [[ $* == "pacman -U --noconfirm $PWD/$asset" ]] || exit 2
    exit 42
}
export -f curl pacman sudo vercmp
for scenario in normal upgrade current newer concurrent corrupt wrong_name wrong_arch wrong_version pinned; do
    export scenario
    case "$scenario" in
        normal|upgrade|pinned) expected=42 ;;
        current|newer|concurrent) expected=0 ;;
        *) expected=1 ;;
    esac
    if [[ $scenario == pinned ]]; then export CHENGYI_PACKAGE_SHA256=$digest; fi
    result=0
    bash install.sh || result=$?
    [[ $result == "$expected" ]] || { echo "$scenario: unexpected exit $result" >&2; exit 1; }
done
