#!/usr/bin/env bash
set -euo pipefail

CHEWING=v2026.3.22
CHEWING_BASE=https://raw.githubusercontent.com/chewing/libchewing-data/$CHEWING/dict/chewing
FREQWORDS=525f9b560de45753a5ea01069454e72e9aa541c6
FREQWORDS_URL=https://raw.githubusercontent.com/hermitdave/FrequencyWords/$FREQWORDS/content/2018/en/en_50k.txt
MOE_VERSION=2014_20260929
MOE_ZIP=dict_concised_$MOE_VERSION.zip
MOE_LICENSE=conciseddict_10312.pdf
MOE_BASE=https://language.moe.gov.tw/001/Upload/Files/site_content/M0001/respub
MOE_SUMS="5bab99dac44ad7a6ccdcf481e770e8aca05ede7445c4cc25b8199e0e5df64cf2  $MOE_ZIP
0bb35da2444915b3b747e57b0b5833698b54dc439edb0e3b2873bef74bb259b6  $MOE_LICENSE"
SUMS="c889a1ac3ae1901b3f8f62748bc41b958f010bf995f7f88dbaf9e3494f341428  tsi.csv
da55b8e599c1389bc486453554f3410cf9c621d0ffff0ce38855698d26b3892a  word.csv
5351ff405b1126ef555791dd4d9798a48e3e9a501a9fc481a9da957752cfb458  en_50k.txt"

usage() {
    echo "用法：$0 [--plain] [--from 資料夾] [目標目錄]" >&2
    echo "  下載 libchewing-data $CHEWING（LGPL-2.1-or-later）與 FrequencyWords（CC-BY-SA-4.0）" >&2
    echo "  轉換成 lexicon.tsv 與 english.txt 後安裝" >&2
    echo "  --from 資料夾：不連網，改用該資料夾裡事先下載好的 tsi.csv、word.csv、en_50k.txt" >&2
    echo "  可一併放入教育部《國語辭典簡編本》原檔及使用說明，以套用詞形與讀音優先順序" >&2
    echo "  --plain：只安裝新酷音基礎詞庫與英文字表，供語料統計使用" >&2
    echo "  未指定目錄時安裝到 \${XDG_DATA_HOME:-~/.local/share}/chengyi-ime" >&2
    echo "  打包時可指定 \"\$pkgdir/usr/share/chengyi-ime\"" >&2
    echo "  需要的檔案網址：" >&2
    echo "    $CHEWING_BASE/tsi.csv" >&2
    echo "    $CHEWING_BASE/word.csv" >&2
    echo "    $FREQWORDS_URL" >&2
    echo "    $MOE_BASE/download/$MOE_ZIP" >&2
    echo "    $MOE_BASE/$MOE_LICENSE" >&2
    exit 2
}

offline=
plain=
while [[ $# -gt 0 ]]; do
    case $1 in
        --plain) plain=1; shift ;;
        --from)
            [[ $# -ge 2 && -d $2 ]] || usage
            offline=$2
            shift 2
            ;;
        -*) usage ;;
        *) break ;;
    esac
done
[[ $# -le 1 ]] || usage
[[ ${1-} != -h && ${1-} != --help ]] || usage

here=$(cd "$(dirname "$0")" && pwd)
if [[ $# -eq 1 ]]; then
    dest=$1
    install -d -m 755 "$dest"
else
    dest=${XDG_DATA_HOME:-$HOME/.local/share}/chengyi-ime
    [[ -d $dest ]] || install -d -m 700 "$dest"
fi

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
fetch tsi.csv "$CHEWING_BASE/tsi.csv"
fetch word.csv "$CHEWING_BASE/word.csv"
fetch en_50k.txt "$FREQWORDS_URL"
(cd "$tmp" && sha256sum --quiet -c <<<"$SUMS")

python3 -I "$here/convert_chewing.py" "$tmp/tsi.csv" "$tmp/word.csv" >"$tmp/lexicon-base.tsv"
python3 -I "$here/convert_english.py" "$tmp/en_50k.txt" >"$tmp/english.txt"
if [[ -z $plain ]]; then
    python3 -I "$here/build_stats.py" adjust --lexicon "$tmp/lexicon-base.tsv" \
        --simplified "$here/../data/zh/simplified-only.txt" >"$tmp/lexicon-adjusted.tsv"
    mv "$tmp/lexicon-adjusted.tsv" "$tmp/lexicon-base.tsv"
fi
if [[ -z $plain && ( -z $offline || -f $offline/$MOE_ZIP || -f $offline/$MOE_LICENSE ) ]]; then
    fetch "$MOE_ZIP" "$MOE_BASE/download/$MOE_ZIP"
    fetch "$MOE_LICENSE" "$MOE_BASE/$MOE_LICENSE"
    (cd "$tmp" && sha256sum --quiet -c <<<"$MOE_SUMS")
    python3 -I "$here/apply_moe.py" "$tmp/lexicon-base.tsv" "$tmp/$MOE_ZIP" \
        --version "$MOE_VERSION" >"$tmp/lexicon.tsv"
    install -Dm644 "$tmp/$MOE_ZIP" "$dest/moe/$MOE_ZIP"
    install -Dm644 "$tmp/$MOE_LICENSE" "$dest/moe/$MOE_LICENSE"
else
    mv "$tmp/lexicon-base.tsv" "$tmp/lexicon.tsv"
fi
if [[ -z $plain ]]; then
    python3 -I "$here/add_spoken.py" "$tmp/lexicon.tsv" "$here/../data/zh/spoken-readings.tsv" >"$tmp/spoken.tsv"
    cat "$tmp/spoken.tsv" >>"$tmp/lexicon.tsv"
    python3 -I "$here/add_names.py" lexicon "$here/../data/zh/names.tsv" "$tmp/lexicon.tsv" >"$tmp/names.tsv"
    cat "$tmp/names.tsv" >>"$tmp/lexicon.tsv"
fi
install -m 644 "$tmp/lexicon.tsv" "$dest/lexicon.tsv"
install -m 644 "$tmp/english.txt" "$dest/english.txt"
echo "已安裝 $dest/lexicon.tsv 與 $dest/english.txt" >&2
