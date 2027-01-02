#!/usr/bin/env python3
"""Generate paired clean and single-neighbour Dachen probes from a lexicon TSV."""

import argparse
from pathlib import Path

KEYS = dict(zip("ㄅㄆㄇㄈㄉㄊㄋㄌㄍㄎㄏㄐㄑㄒㄓㄔㄕㄖㄗㄘㄙㄧㄨㄩㄚㄛㄜㄝㄞㄟㄠㄡㄢㄣㄤㄥㄦˊˇˋ˙",
                "1qaz2wsxedcrfv5tgbyhnujm8ik,9ol.0p;/-6347", strict=True))
ROWS = ["1234567890-", "qwertyuiop", "asdfghjkl;", "zxcvbnm,./"]


def encode(syllable):
    return "".join(KEYS[c] for c in syllable) + ("" if syllable[-1] in "ˊˇˋ˙" else " ")


def mutations(keys, legal):
    for pos, key in enumerate(keys[:-1]):
        row = next(i for i, line in enumerate(ROWS) if key in line)
        col = ROWS[row].index(key)
        for dr, dc in [(0, -1), (0, 1), (-1, 0), (-1, 1), (1, -1), (1, 0)]:
            r, c = row + dr, col + dc
            if 0 <= r < len(ROWS) and 0 <= c < len(ROWS[r]):
                changed = keys[:pos] + ROWS[r][c] + keys[pos + 1:]
                if changed in legal:
                    yield changed


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("lexicon", type=Path)
    parser.add_argument("output", type=Path)
    parser.add_argument("--limit", type=int, default=500)
    args = parser.parse_args()
    legal, words = set(), {}
    for line in args.lexicon.read_text(encoding="utf-8").splitlines():
        if not line or line.startswith("#"):
            continue
        text, reading, freq = line.split("\t")[:3]
        parts = reading.split()
        if len(text) != len(parts) or any(c not in KEYS for s in parts for c in s):
            continue
        if len(parts) == 1:
            legal.add(encode(parts[0]))
        if len(parts) in (3, 4):
            key = text, tuple(map(encode, parts))
            words[key] = max(float(freq), words.get(key, 0))
    args.output.mkdir(exist_ok=True, parents=True)
    with (args.output / "clean.tsv").open("w", encoding="utf-8") as clean, (args.output / "typo.tsv").open("w", encoding="utf-8") as typo:
        seen = set()
        ranked = sorted(words, key=lambda key: (words[key], key), reverse=True)
        for text, keys in ranked[:args.limit]:
            print("".join(keys), text, sep="\t", file=clean)
            for i, key in enumerate(keys):
                for alt in mutations(key, legal):
                    changed = "".join(keys[:i] + (alt,) + keys[i + 1:])
                    if (changed, text) not in seen:
                        seen.add((changed, text))
                        print(changed, text, sep="\t", file=typo)


if __name__ == "__main__":
    main()
