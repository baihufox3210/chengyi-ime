"""Make paired editor insertion cases from aligned Daqian Zhuyin sentences."""

import argparse
import re
from pathlib import Path


def middle(line):
    fields = line.rstrip("\r\n").split("\t")
    if len(fields) != 2 or line.lstrip().startswith("#"):
        return None
    keys, text = fields
    syllables = re.findall(r"[^ 3467]+[ 3467]", keys)
    if len(text) < 6 or len(syllables) != len(text) or "".join(syllables) != keys:
        return None
    start = len(text) // 2 - 1
    end = start + 2
    return "".join(syllables[start:end]), text[start:end], text[:start], text[end:]


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("source", type=Path)
    args = parser.parse_args()
    with args.source.open(encoding="utf-8") as lines:
        for line in lines:
            if case := middle(line):
                print(*case, sep="\t")


if __name__ == "__main__":
    main()
