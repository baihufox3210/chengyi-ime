#!/usr/bin/env bash
set -euo pipefail

WIKI_DATE=20261201
PYDOCS=5a2163dc8714770718baedbabbfae71984988bed
MDN=909a1adfd28292cf96776523d9149c44bf606756
C4_SHARDS="00000 00001 00002"
NEWS_SHARDS="00000"

usage() {
    echo "用法：$0 [--news] 目標目錄" >&2
    echo "  下載維基百科（zhwiki $WIKI_DATE，CC BY-SA）、C4 zh-TW（erhwenkuo/c4-chinese-zhtw 前 3 個分片）、" >&2
    echo "  Python 文件繁中翻譯與 MDN 繁中翻譯，用 build_corpus.py 整理成一行一段的語料" >&2
    echo "  --news：另加 liswei/news-collection-zhtw 的第 1 個分片（資料集沒有標示授權，只在本機統計用）" >&2
    echo "  輸出 <名稱>.txt（訓練）與 <名稱>.heldout.txt（留存，評估用），給 build_stats.sh 的 --corpus" >&2
    echo "  需要 python3 -m venv、curl、aria2c、git；opencc 與 pyarrow 會裝在目標目錄的 venv 裡" >&2
    exit 2
}

news=
if [[ ${1-} == --news ]]; then
    news=1
    shift
fi
[[ $# -eq 1 && ${1-} != -h && ${1-} != --help ]] || usage

dest=$1
install -d "$dest"/{raw/zhwiki,raw/c4,raw/news,out}
here=$(cd "$(dirname "$0")" && pwd)

if [[ ! -x $dest/venv/bin/python ]]; then
    python3 -m venv "$dest/venv"
    "$dest/venv/bin/pip" install -q opencc pyarrow
fi
py=("$dest/venv/bin/python" -I "$here/build_corpus.py")

wiki=https://dumps.wikimedia.org/zhwiki/$WIKI_DATE
curl -fsS "$wiki/dumpstatus.json" | "$dest/venv/bin/python" -I -c "
import sys, json
for k, v in json.load(sys.stdin)['jobs']['articlesdump']['files'].items():
    print(v['sha1'], k)" >"$dest/raw/zhwiki/SHA1SUMS"
while read -r _ name; do
    aria2c -q -x4 -s4 -c -d "$dest/raw/zhwiki" -o "$name" "$wiki/$name"
done <"$dest/raw/zhwiki/SHA1SUMS"
(cd "$dest/raw/zhwiki" && sha1sum --quiet -c SHA1SUMS)

hf() {
    local repo=$1 shard=$2 out=$3 path
    path=$(curl -fsS "https://huggingface.co/api/datasets/$repo/tree/main/data" |
        "$dest/venv/bin/python" -I -c "
import sys, json
print([x['path'] for x in json.load(sys.stdin) if 'train-$shard-' in x['path']][0])")
    aria2c -q -x4 -c -o "$out" -d "$dest/raw/${out%%-*}" "https://huggingface.co/datasets/$repo/resolve/main/$path"
}
for s in $C4_SHARDS; do hf erhwenkuo/c4-chinese-zhtw "$s" "c4-$s.parquet"; done
if [[ -n $news ]]; then
    for s in $NEWS_SHARDS; do
        path=data/train-$s-of-00005.parquet
        aria2c -q -x4 -c -o "news-$s.parquet" -d "$dest/raw/news" \
            "https://huggingface.co/datasets/liswei/news-collection-zhtw/resolve/main/$path"
    done
fi

if [[ -d $dest/raw/python-docs/.git ]]; then
    git -C "$dest/raw/python-docs" fetch -q origin
else
    git clone -q https://github.com/python/python-docs-zh-tw.git "$dest/raw/python-docs"
fi
git -C "$dest/raw/python-docs" checkout -q "$PYDOCS"
if [[ -d $dest/raw/mdn/.git ]]; then
    git -C "$dest/raw/mdn" fetch -q origin
else
    git clone -q --filter=blob:none --sparse https://github.com/mdn/translated-content.git "$dest/raw/mdn"
fi
git -C "$dest/raw/mdn" sparse-checkout set files/zh-tw
git -C "$dest/raw/mdn" checkout -q "$MDN"

"${py[@]}" wiki --out "$dest/out" --name zhwiki "$dest"/raw/zhwiki/*.bz2
"${py[@]}" c4 --out "$dest/out" --name c4 "$dest"/raw/c4/*.parquet
[[ -z $news ]] || "${py[@]}" c4 --out "$dest/out" --name news "$dest"/raw/news/*.parquet
"${py[@]}" po --out "$dest/out" --name python-docs "$dest/raw/python-docs"
"${py[@]}" md --out "$dest/out" --name mdn "$dest/raw/mdn/files/zh-tw"
echo "語料寫在 $dest/out" >&2
