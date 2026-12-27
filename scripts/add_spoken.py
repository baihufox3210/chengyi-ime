#!/usr/bin/env python3
"""替詞庫裡的詞加上台灣口語常用的讀音，把要追加的列寫到標準輸出。

  add_spoken.py lexicon.tsv data/zh/spoken-readings.tsv >> 另一個檔案
"""
import argparse
from collections import defaultdict
from pathlib import Path
import sys

DEFAULT_WEIGHT = 0.3
STANDARD_WEIGHT = 0.8
SINGLE_WEIGHT = 0.02
RIVAL_SHARE = 0.01
RIVAL_MARGIN = 0.9


def data_lines(path):
    for line in path.read_text(encoding="utf-8").splitlines():
        if line.strip() and not line.startswith("#"):
            yield line


def read_rules(path):
    rules = []
    for line in data_lines(path):
        text, listed, spoken, *weight = line.split("\t")
        listed, spoken = listed.split(), spoken.split()
        weight = float(weight[0]) if weight else DEFAULT_WEIGHT
        if not len(text) == len(listed) == len(spoken) or listed == spoken or not 0 < weight <= 1:
            raise ValueError(f"口語讀音表格式錯誤：{line}")
        rules.append((text, listed, spoken, weight))
    return rules


def spoken_forms(word, syllables, rules):
    """word 套用各條規則後的讀音 → 權重。"""
    forms = {tuple(syllables): 1.0}
    for text, listed, spoken, weight in rules:
        size = len(text)
        for at in range(len(word) - size + 1):
            if word[at : at + size] != text:
                continue
            for form, share in list(forms.items()):
                if list(form[at : at + size]) == listed:
                    changed = form[:at] + tuple(spoken) + form[at + size :]
                    forms[changed] = max(forms.get(changed, 0.0), share * weight)
    del forms[tuple(syllables)]
    return forms


def main():
    parser = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    parser.add_argument("lexicon", type=Path)
    parser.add_argument("rules", type=Path)
    args = parser.parse_args()
    by_char = defaultdict(list)
    for rule in read_rules(args.rules):
        by_char[rule[0][0]].append(rule)

    frequencies = defaultdict(float)
    for line in data_lines(args.lexicon):
        word, reading, *freq = line.split("\t")
        frequencies[word, reading] += float(freq[0]) if freq else 1.0
    strongest = defaultdict(float)
    for (word, reading), freq in frequencies.items():
        strongest[reading] = max(strongest[reading], freq)

    added = {}
    for (word, reading), freq in frequencies.items():
        rules = [rule for char in dict.fromkeys(word) for rule in by_char.get(char, ())]
        syllables = reading.split()
        if not rules or len(word) != len(syllables):
            continue
        for form, share in spoken_forms(word, syllables, rules).items():
            spoken = " ".join(form)
            extra = freq * (min(share, SINGLE_WEIGHT) if len(word) == 1 else share)
            rival = strongest.get(spoken, 0.0)
            if share < STANDARD_WEIGHT and rival >= freq * RIVAL_SHARE:
                extra = min(extra, rival * RIVAL_MARGIN)
            extra -= frequencies.get((word, spoken), 0.0)
            if extra > added.get((word, spoken), 0.0):
                added[word, spoken] = extra
    print("# 台灣口語常用讀音，由 data/zh/spoken-readings.tsv 產生")
    for (word, spoken), extra in sorted(added.items()):
        print(f"{word}\t{spoken}\t{extra:.6g}")
    print(f"加上 {len(added)} 組口語讀音", file=sys.stderr)


if __name__ == "__main__":
    main()
