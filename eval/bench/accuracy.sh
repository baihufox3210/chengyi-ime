#!/bin/sh
# Compare identical keystrokes in both modes, using public data only.
set -eu
cd "$(dirname "$0")/../.."
cli=${CARGO_TARGET_DIR:-target}/release/ime-cli
: "${IME_LEXICON:?Set IME_LEXICON}" "${IME_ENGLISH:?Set IME_ENGLISH}" \
  "${IME_BIGRAM:?Set IME_BIGRAM}" "${IME_UNIGRAM:?Set IME_UNIGRAM}" \
  "${IME_LLAMA_MODEL:?Set IME_LLAMA_MODEL}"
dir=$(mktemp -d)
trap 'rm -rf "$dir"' EXIT
measure() {
    "$cli" eval "$@" > "$dir/result" || [ "$?" -eq 1 ]
    # An evaluation with mismatches returns 1 and still reports its totals.
    grep "^每百字最少修正 " "$dir/result"
    tail -1 "$dir/result" | grep '^整句正確 '
}
sha256sum -- "$IME_LEXICON" "$IME_BIGRAM" "$IME_UNIGRAM" "$IME_ENGLISH" "$IME_LLAMA_MODEL"
for corpus in eval/bench/corpora/commonvoice.txt eval/lm/heldout.txt; do
    "$cli" keys < "$corpus" > "$dir/keys.tsv"
    echo "$corpus"
    sha256sum < "$dir/keys.tsv"
    "$cli" eval --candidates "$dir/keys.tsv"
    printf 'Decoder '
    measure "$dir/keys.tsv"
    mv "$dir/result" "$dir/decoder"
    printf 'Model '
    measure --llm "$dir/keys.tsv"
    python3 eval/bench/check_calibration.py "$dir/keys.tsv" "$dir/decoder" "$dir/result"
done
