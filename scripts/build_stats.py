#!/usr/bin/env python3
"""自建詞頻與詞對統計：只用授權寬鬆的來源，不依賴其他輸入法的資料檔。

兩個子指令（通常由 scripts/build_stats.sh 依序呼叫）：

  build_stats.py lexicon --base 詞庫.tsv --mcbopomofo 資料夾
                 [--unigram-counts 檔案 | --continuation 檔案] [--mcbopomofo-weight 2] [--corpus-weight 1] [--mu 0.7]
      以 scripts/convert_chewing.py 產生的詞庫為底（讀音與破音字比例沿用新酷音），
      把每個詞的頻率換成混合詞頻 P(詞)：
        小麥注音 phrase.occ（MIT）與自備語料的詞次（ime-cli ngram --counts）依權重加權平均；
      再補上小麥注音 BPMFMappings.txt 有、新酷音沒有的詞。
      加 --continuation bigram-counts.tsv 時，語料那一份改用 Kneser-Ney 的接續機率
        N1+(·詞) / N1+(··)（有幾個不同的前詞接過這個詞），而不是詞次：
        「香港」常接在「香」後面不代表它常單獨出現，接續機率比詞次更適合當內插的低階分布。
      輸出開頭有 `#! word-penalty ln(1/(1-μ))`，讓每個詞多付內插 bigram 需要的成本。

  build_stats.py bigram --lexicon 上一步的詞庫 [--arpa bigram_p50.arpa] [--counts bigram-counts.tsv
                 --unigram-counts unigram-counts.tsv] [--arpa-weight 3] [--corpus-weight 3]
                 [--mu 0.7] [--keep 12000000]
      把各來源的 P(詞|前詞) 依權重平均成 P_bi，換成 senti-ime 的加分格式：
        加分 = ln((μ·P_bi + (1-μ)·P(詞)) / ((1-μ)·P(詞)))
      加上詞庫的 word-penalty 後，解碼成本正好是 -ln(μ·P_bi + (1-μ)·P(詞))。
      依 P(前詞)·P_bi·加分 留下前 keep 組；`。` 代表句首。

  build_stats.py ptt --csv Gossiping-QA-Dataset-2_0.csv [--exclude 評估檔]...
      把 PTT 八卦版問答語料（zake7749/Gossiping-Chinese-Corpus）的標題與推文各當一行語料輸出：
      去掉網址、「沒有資料」、不到兩個漢字與重複的行，
      並略過和評估檔有連續 8 個漢字相同的行，避免評估分數虛高。

來源：
  - 新酷音詞庫 libchewing-data dict/chewing（LGPL-2.1-or-later）：詞與讀音。
  - 小麥注音 McBopomofo Source/Data（MIT）：phrase.occ 詞頻、BPMFMappings.txt 詞與讀音。
  - 新酷音詞庫 libchewing-data dict/chewing_v4/bigram_p50.arpa（CC BY 4.0）：詞對機率。
  - PTT 八卦版問答語料（選用）：zake7749/Gossiping-Chinese-Corpus，repo 以 Apache-2.0 授權，
    文字原為 PTT 使用者所寫；只用來統計次數，不隨專案散布。
  - 自備語料（選用）：由使用者提供，授權依語料而定。
"""
import argparse
import collections
import csv
import heapq
import math
import re
import sys

BOUNDARY = "。"
SOURCE_STARTS = ("<s>",)
SOURCE_ENDS = ("</s>",)
MIN_BONUS = 0.05
BOUNDARY_PROB = 1e-2


def is_han(c):
    return "一" <= c <= "鿿" or "㐀" <= c <= "䶿" or "豈" <= c <= "﫿"


def han_word(w):
    return bool(w) and all(is_han(c) for c in w)


def data_lines(path):
    with open(path, encoding="utf-8") as f:
        for line in f:
            line = line.rstrip("\r\n")
            if line.strip() and not line.startswith("#"):
                yield line


def read_lexicon(path):
    rows = []
    for line in data_lines(path):
        cols = line.split("\t")
        if len(cols) < 3:
            sys.exit(f"{path}：格式錯誤：{line}")
        rows.append((cols[0], " ".join(cols[1].split()), float(cols[2])))
    return rows


def normalize(counts):
    total = sum(counts.values())
    return {w: n / total for w, n in counts.items()} if total > 0 else {}


def read_occ(path):
    occ = {}
    for line in data_lines(path):
        cols = line.split()
        if len(cols) >= 2 and han_word(cols[0]):
            n = float(cols[1])
            if n > 0:
                occ[cols[0]] = occ.get(cols[0], 0.0) + n
    return occ


def read_unigram_counts(path):
    counts = {}
    for line in data_lines(path):
        w, n = line.split("\t")[:2]
        if han_word(w):
            counts[w] = float(n)
    return counts


def read_continuation(path):
    """Kneser-Ney 接續次數 N1+(·詞)：有幾個不同的前詞接過這個詞（句首 `。` 也算一個前詞）。"""
    counts = collections.defaultdict(float)
    for line in data_lines(path):
        _, word = line.split("\t")[:2]
        if han_word(word):
            counts[word] += 1.0
    return counts


def mix(dists):
    """依權重平均多個機率分布；某來源沒有的詞當 0。"""
    total_w = sum(w for _, w in dists)
    out = collections.defaultdict(float)
    for dist, w in dists:
        for k, p in dist.items():
            out[k] += p * w / total_w
    return out


def cmd_lexicon(a):
    base = read_lexicon(a.base)
    dists = [(normalize(read_occ(f"{a.mcbopomofo}/phrase.occ")), a.mcbopomofo_weight)]
    if a.continuation:
        dists.append((normalize(read_continuation(a.continuation)), a.corpus_weight))
    elif a.unigram_counts:
        dists.append((normalize(read_unigram_counts(a.unigram_counts)), a.corpus_weight))
    p_word = mix(dists)
    floor = min(p_word.values()) * 0.5

    reading_total = collections.defaultdict(float)
    for w, _, f in base:
        reading_total[w] += f
    scale = a.scale or sum(f for _, _, f in base)
    out = []
    seen = set()
    for w, r, f in base:
        p = p_word.get(w, floor) if han_word(w) else f / scale
        out.append((w, r, p * scale * f / reading_total[w]))
        seen.add(w)
    added = 0
    for line in data_lines(f"{a.mcbopomofo}/BPMFMappings.txt"):
        cols = line.split()
        if len(cols) < 2:
            continue
        w, r = cols[0], " ".join(cols[1:])
        if w in seen or w not in p_word or not han_word(w) or len(r.split()) != len(w):
            continue
        out.append((w, r, p_word[w] * scale))
        seen.add(w)
        added += 1

    penalty = math.log(1 / (1 - a.mu))
    w = sys.stdout.write
    w("# 由 scripts/build_stats.py lexicon 產生：新酷音詞庫（LGPL-2.1-or-later）的詞與讀音，\n")
    w("# 詞頻混合小麥注音 phrase.occ（MIT）")
    w("與自備語料詞次" if a.unigram_counts else "")
    w(f"；μ={a.mu}\n")
    w(f"#! word-penalty {penalty:.4f}\n")
    for word, reading, f in out:
        w(f"{word}\t{reading}\t{f:.6g}\n")
    print(f"詞庫 {len(out)} 筆，補上小麥注音 {added} 個詞", file=sys.stderr)


def word_probs(lexicon_path):
    freq = collections.defaultdict(float)
    for w, _, f in read_lexicon(lexicon_path):
        if han_word(w):
            freq[w] += f
    return normalize(freq)


def read_arpa(path, vocab):
    """讀 ARPA 的 \\2-grams：「log10 機率 前詞 後詞 [退避]」，只留兩個詞都在詞庫的詞對。"""
    rows = {}
    section = None
    with open(path, encoding="utf-8") as f:
        for line in f:
            line = line.strip()
            if line.startswith("\\"):
                section = line
                continue
            if section != "\\2-grams:" or not line:
                continue
            cols = line.split()
            if len(cols) < 3:
                continue
            prev, word = cols[1], cols[2]
            if prev in SOURCE_STARTS:
                prev = BOUNDARY
            if word in SOURCE_ENDS or word in SOURCE_STARTS:
                continue
            if (prev != BOUNDARY and prev not in vocab) or word not in vocab:
                continue
            rows[(prev, word)] = 10 ** float(cols[0])
    return rows


def read_counts(bigram_path, unigram_path, vocab):
    history = {}
    for line in data_lines(unigram_path):
        w, n = line.split("\t")[:2]
        history[w] = float(n)
    rows = {}
    for line in data_lines(bigram_path):
        prev, word, n = line.split("\t")[:3]
        if word == BOUNDARY or word not in vocab:
            continue
        if prev != BOUNDARY and prev not in vocab:
            continue
        h = history.get(prev)
        if h:
            rows[(prev, word)] = float(n) / h
    return rows


def cmd_bigram(a):
    p_word = word_probs(a.lexicon)
    vocab = set(p_word)
    sources = []
    if a.arpa:
        sources.append((read_arpa(a.arpa, vocab), a.arpa_weight))
    if a.counts:
        if not a.unigram_counts:
            sys.exit("--counts 需要搭配 --unigram-counts")
        sources.append((read_counts(a.counts, a.unigram_counts, vocab), a.corpus_weight))
    if not sources:
        sys.exit("至少要給 --arpa 或 --counts")
    for rows, _ in sources:
        print(f"來源詞對 {len(rows)} 組", file=sys.stderr)
    p_bi = mix(sources)

    mu = a.mu
    scored = []
    for (prev, word), pb in p_bi.items():
        pw = p_word[word]
        bonus = math.log((mu * pb + (1 - mu) * pw) / ((1 - mu) * pw))
        if bonus < MIN_BONUS:
            continue
        p_prev = BOUNDARY_PROB if prev == BOUNDARY else p_word.get(prev, 0.0)
        scored.append((p_prev * pb * bonus, prev, word, bonus))
    kept = heapq.nlargest(a.keep, scored)
    kept.sort(key=lambda r: (r[1], r[2]))
    w = sys.stdout.write
    w(f"# 由 scripts/build_stats.py bigram 產生（μ={mu}，{BOUNDARY} 為句首）：前詞<TAB>後詞<TAB>加分(ln)\n")
    for _, prev, word, bonus in kept:
        w(f"{prev}\t{word}\t{bonus:.4f}\n")
    print(f"詞對 {len(kept)} 組（候選 {len(scored)} 組）", file=sys.stderr)


HAN = re.compile(r"[^\u4e00-\u9fff]")
URL = re.compile(r"https?://\S+|www\.\S+")
SPACE = re.compile(r"\s+")
OVERLAP = 8


def cmd_ptt(a):
    grams = set()
    for path in a.exclude:
        with open(path, encoding="utf-8") as f:
            for line in f:
                if line.startswith("#") or not line.strip():
                    continue
                cols = line.rstrip("\n").split("\t")
                for text in cols[1:] or cols:
                    han = HAN.sub("", text)
                    grams.update(han[i : i + OVERLAP] for i in range(len(han) - OVERLAP + 1))
    seen = set()
    kept = skipped = overlap = 0
    w = sys.stdout.write
    with open(a.csv, encoding="utf-8", newline="") as f:
        rows = csv.reader(f)
        if next(rows, None) != ["question", "answer"]:
            sys.exit(f"{a.csv} 的標題列不是 question,answer")
        for row in rows:
            for text in row[:2]:
                text = SPACE.sub(" ", URL.sub(" ", text)).strip()
                han = HAN.sub("", text)
                if text == "沒有資料" or len(han) < 2 or text in seen:
                    skipped += 1
                    continue
                if any(han[i : i + OVERLAP] in grams for i in range(len(han) - OVERLAP + 1)):
                    overlap += 1
                    continue
                seen.add(text)
                w(text + "\n")
                kept += 1
    print(f"PTT 語料 {kept} 行（略過 {skipped} 行，與評估檔重疊 {overlap} 行）", file=sys.stderr)


def main():
    ap = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    sub = ap.add_subparsers(dest="cmd", required=True)
    lx = sub.add_parser("lexicon")
    lx.add_argument("--base", required=True, help="convert_chewing.py 產生的 lexicon.tsv")
    lx.add_argument("--mcbopomofo", required=True, help="含 phrase.occ 與 BPMFMappings.txt 的資料夾")
    lx.add_argument("--unigram-counts", help="ime-cli ngram --counts 的 unigram-counts.tsv")
    lx.add_argument(
        "--continuation",
        help="ime-cli ngram --counts 的 bigram-counts.tsv；語料那一份改用 Kneser-Ney 接續次數",
    )
    lx.add_argument("--mcbopomofo-weight", type=float, default=2.0)
    lx.add_argument("--corpus-weight", type=float, default=1.0)
    lx.add_argument("--mu", type=float, default=0.7)
    lx.add_argument("--scale", type=float, default=0.0, help="輸出頻率的總和（預設沿用底稿詞庫）")
    bg = sub.add_parser("bigram")
    bg.add_argument("--lexicon", required=True)
    bg.add_argument("--arpa", help="libchewing-data dict/chewing_v4/bigram_p50.arpa")
    bg.add_argument("--counts", help="ime-cli ngram --counts 的 bigram-counts.tsv")
    bg.add_argument("--unigram-counts", help="ime-cli ngram --counts 的 unigram-counts.tsv")
    bg.add_argument("--arpa-weight", type=float, default=3.0)
    bg.add_argument("--corpus-weight", type=float, default=3.0)
    bg.add_argument("--mu", type=float, default=0.7)
    bg.add_argument("--keep", type=int, default=12_000_000)
    pt = sub.add_parser("ptt")
    pt.add_argument("--csv", required=True, help="Gossiping-QA-Dataset-2_0.csv")
    pt.add_argument("--exclude", action="append", default=[], help="評估檔，與其重疊的行會略過（可重複）")
    a = ap.parse_args()
    if a.cmd != "ptt" and not 0 < a.mu < 1:
        sys.exit("--mu 必須介於 0 與 1")
    {"lexicon": cmd_lexicon, "bigram": cmd_bigram, "ptt": cmd_ptt}[a.cmd](a)


if __name__ == "__main__":
    main()
