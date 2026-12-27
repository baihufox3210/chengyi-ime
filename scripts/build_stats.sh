#!/usr/bin/env bash
set -euo pipefail

MCBOPOMOFO=34fad8208fade9b6f99fe9961baaeb007c1f1bc4
MCBOPOMOFO_BASE=https://raw.githubusercontent.com/openvanilla/McBopomofo/$MCBOPOMOFO/Source/Data
CHEWING_V4=e5d726d9c09afd562309b05d9adad29940de5ebb
CHEWING_V4_URL=https://codeberg.org/chewing/libchewing-data/raw/commit/$CHEWING_V4/dict/chewing_v4/bigram_p50.arpa
CHEWING_V4_SHA256=${CHEWING_V4_SHA256:-ce25ad7e282cfc710f61eea20ba666b3116ffc37de02f92e2df889fbeb811ee5}
PTT=65b7e3630a560223a2b4d702d78d120d5ff1e8dd
PTT_URL=https://raw.githubusercontent.com/zake7749/Gossiping-Chinese-Corpus/$PTT/data/Gossiping-QA-Dataset-2_0.csv
PTT_SHA256=1f3689826277cf6a34e10ff633c6fec9a2cebb5985daec5a37f8a4f87dc87a88
SUMS="a58542861974bb1284988e989c1ef3cf28a358a5461ebf57e1b21db916fd3f47  phrase.occ
0972cc95cce2fe50fb933a304305203def87e09361f0f7b9b23195cda7801a78  BPMFMappings.txt
dd56ab4cdfc2980dcb239d3a1bf20d0017cffe49276bf06b4fd33d696942fcd5  heterophony1.list
164e7ed74d9cfbcf68f024c94d62b19fae7ae9a99665584f387b03a6bb852a53  heterophony2.list
8be3f37fe419744c3792df1bdfc67a0abdb215dbbb759c92204d4f8d68a32cd9  heterophony3.list"

usage() {
    echo "用法：$0 --base 詞庫.tsv [--from 資料夾] [--ptt] [--kn] [--corpus 語料.txt]... [--chewing-v4-sha256 雜湊] 目標目錄" >&2
    echo "  以 fetch_lexicon.sh 產生的新酷音詞庫為底，混合小麥注音 phrase.occ（MIT）的詞頻，" >&2
    echo "  加上新酷音 chewing_v4 bigram_p50.arpa（CC BY 4.0）與自備語料的詞對統計，" >&2
    echo "  在目標目錄寫出 lexicon.tsv 與 bigram.tsv（搭配這兩個檔時不要再設定 unigram.tsv）" >&2
    echo "  --corpus：一行一段文字的語料，可重複；# 開頭的行會略過" >&2
    echo "  --ptt：加入 PTT 八卦版問答語料（zake7749/Gossiping-Chinese-Corpus，約 60 MB），" >&2
    echo "         略過和 eval/ 評估檔重疊的行" >&2
    echo "  --kn：有語料時，詞頻裡語料那一份改用 Kneser-Ney 接續機率（幾個不同前詞接過這個詞）" >&2
    echo "  --from 資料夾：不連網，改用該資料夾裡事先下載好的 phrase.occ、BPMFMappings.txt、" >&2
    echo "         heterophony1.list、heterophony2.list、heterophony3.list、bigram_p50.arpa" >&2
    echo "         （加 --ptt 時還要 Gossiping-QA-Dataset-2_0.csv）" >&2
    echo "  --chewing-v4-sha256 雜湊：檢查 bigram_p50.arpa 的 SHA-256（也可用環境變數 CHEWING_V4_SHA256）；" >&2
    echo "         預設為腳本裡固定的雜湊" >&2
    echo "  IME_CLI：ime-cli 執行檔（預設為 PATH 裡的 ime-cli）" >&2
    echo "  需要的檔案網址：" >&2
    echo "    $MCBOPOMOFO_BASE/phrase.occ" >&2
    echo "    $MCBOPOMOFO_BASE/BPMFMappings.txt" >&2
    echo "    $MCBOPOMOFO_BASE/heterophony1.list（2、3 同）" >&2
    echo "    $CHEWING_V4_URL" >&2
    echo "    $PTT_URL" >&2
    exit 2
}

base=
offline=
ptt=
kn=
corpora=()
while [[ $# -gt 0 ]]; do
    case $1 in
    --base)
        [[ $# -ge 2 && -f $2 ]] || usage
        base=$2
        shift 2
        ;;
    --from)
        [[ $# -ge 2 && -d $2 ]] || usage
        offline=$2
        shift 2
        ;;
    --ptt)
        ptt=1
        shift
        ;;
    --kn)
        kn=1
        shift
        ;;
    --corpus)
        [[ $# -ge 2 && -f $2 ]] || usage
        corpora+=("$2")
        shift 2
        ;;
    --chewing-v4-sha256)
        [[ $# -ge 2 ]] || usage
        CHEWING_V4_SHA256=$2
        shift 2
        ;;
    -h | --help) usage ;;
    -*) usage ;;
    *) break ;;
    esac
done
[[ -n $base && $# -eq 1 ]] || usage
if [[ -n $CHEWING_V4_SHA256 && ! $CHEWING_V4_SHA256 =~ ^[0-9a-f]{64}$ ]]; then
    echo "bigram_p50.arpa 的 SHA-256 要是 64 個小寫十六進位字元：$CHEWING_V4_SHA256" >&2
    exit 2
fi
dest=$1
ime_cli=${IME_CLI:-ime-cli}
command -v "$ime_cli" >/dev/null || { echo "找不到 $ime_cli，請設定 IME_CLI" >&2; exit 1; }

here=$(cd "$(dirname "$0")" && pwd)
tmp=$(mktemp -d)
trap 'rm -rf "$tmp"' EXIT

fetch() {
    if [[ -n $offline ]]; then
        [[ -f $offline/$1 ]] || { echo "找不到 $offline/$1" >&2; exit 1; }
        cp "$offline/$1" "$tmp/$1"
    else
        curl -fsSL --proto '=https' --tlsv1.2 -o "$tmp/$1" "$2"
    fi
}
fetch phrase.occ "$MCBOPOMOFO_BASE/phrase.occ"
fetch BPMFMappings.txt "$MCBOPOMOFO_BASE/BPMFMappings.txt"
for k in 1 2 3; do
    fetch heterophony$k.list "$MCBOPOMOFO_BASE/heterophony$k.list"
done
fetch bigram_p50.arpa "$CHEWING_V4_URL"
(cd "$tmp" && sha256sum --quiet -c <<<"$SUMS")
if [[ -n $CHEWING_V4_SHA256 ]]; then
    (cd "$tmp" && sha256sum --quiet -c <<<"$CHEWING_V4_SHA256  bigram_p50.arpa")
else
    echo "注意：bigram_p50.arpa 尚未固定雜湊，這次下載的是：" >&2
    (cd "$tmp" && sha256sum bigram_p50.arpa) >&2
    echo "確認無誤後填進腳本的 CHEWING_V4_SHA256，或下次用 --chewing-v4-sha256 傳入" >&2
fi

stats=(python3 -I "$here/build_stats.py")
if [[ -n $ptt ]]; then
    fetch Gossiping-QA-Dataset-2_0.csv "$PTT_URL"
    (cd "$tmp" && sha256sum --quiet -c <<<"$PTT_SHA256  Gossiping-QA-Dataset-2_0.csv")
    exclude=()
    for f in "$here"/../eval/*.tsv "$here"/../eval/bench/corpora/*.txt "$here"/../eval/lm/*.txt; do
        [[ -f $f ]] && exclude+=(--exclude "$f")
    done
    "${stats[@]}" ptt --csv "$tmp/Gossiping-QA-Dataset-2_0.csv" "${exclude[@]}" >"$tmp/ptt.txt"
    corpora+=("$tmp/ptt.txt")
fi
"${stats[@]}" lexicon --base "$base" --mcbopomofo "$tmp" --simplified "$here/../data/zh/simplified-only.txt" >"$tmp/lexicon.tsv"
bigram_args=(--arpa "$tmp/bigram_p50.arpa")
if [[ ${#corpora[@]} -gt 0 ]]; then
    grep -hv '^#' "${corpora[@]}" |
        IME_LEXICON="$tmp/lexicon.tsv" "$ime_cli" ngram --counts "$tmp/counts" --min-count 2
    word_counts=(--unigram-counts "$tmp/counts/unigram-counts.tsv")
    [[ -n $kn ]] && word_counts=(--continuation "$tmp/counts/bigram-counts.tsv")
    "${stats[@]}" lexicon --base "$base" --mcbopomofo "$tmp" --simplified "$here/../data/zh/simplified-only.txt" "${word_counts[@]}" >"$tmp/lexicon.tsv"
    bigram_args+=(--counts "$tmp/counts/bigram-counts.tsv" --unigram-counts "$tmp/counts/unigram-counts.tsv")
fi
"${stats[@]}" bigram --lexicon "$tmp/lexicon.tsv" "${bigram_args[@]}" >"$tmp/bigram.tsv"

install -d -m 755 "$dest"
install -m 644 "$tmp/lexicon.tsv" "$dest/lexicon.tsv"
install -m 644 "$tmp/bigram.tsv" "$dest/bigram.tsv"
echo "已寫入 $dest/lexicon.tsv 與 $dest/bigram.tsv" >&2
