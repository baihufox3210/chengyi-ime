#!/usr/bin/env python3
"""把常見名字加進詞庫，並替「姓→名」加上詞對；要追加的列寫到標準輸出。

  add_names.py lexicon data/zh/names.tsv lexicon.tsv >> 另一個檔案
  add_names.py pairs data/zh/names.tsv bigram.tsv >> 另一個檔案
"""
import argparse
from pathlib import Path
import sys

FREQUENCY_PER_PERCENT = 1800.0
PAIR_BONUS = 6.0


def read_names(path):
    surnames, names = [], []
    for line in path.read_text(encoding="utf-8").splitlines():
        if not line.strip() or line.startswith("#"):
            continue
        columns = line.split("\t")
        percent = float(columns[-1])
        if percent <= 0 or len(columns) not in (2, 3):
            raise ValueError(f"姓名表格式錯誤：{line}")
        if len(columns) == 2:
            surnames.append(columns[0])
            continue
        name, reading, _ = columns
        if len(name) != len(reading.split()):
            raise ValueError(f"姓名表的注音與字數不符：{line}")
        names.append((name, reading, percent))
    return surnames, names


def rows(path):
    with path.open(encoding="utf-8") as lines:
        for line in lines:
            if line.strip() and not line.startswith("#"):
                yield line.rstrip("\n").split("\t")


def lexicon_rows(names, path):
    """詞庫沒有的名字；已有的保留原本的頻率。"""
    wanted = {(name, reading): percent for name, reading, percent in names}
    for columns in rows(path):
        wanted.pop((columns[0], columns[1]), None)
    for (name, reading), percent in wanted.items():
        yield f"{name}\t{reading}\t{percent * FREQUENCY_PER_PERCENT:g}"


def pair_rows(surnames, names, path):
    """詞對表沒有的「姓→名」；語料統計過的保留原本的加分。"""
    given = list(dict.fromkeys(name for name, _, _ in names))
    known = {surname: set() for surname in surnames}
    for columns in rows(path):
        if columns[0] in known:
            known[columns[0]].add(columns[1])
    for surname, listed in known.items():
        for name in given:
            if name not in listed:
                yield f"{surname}\t{name}\t{PAIR_BONUS:g}"


def main():
    parser = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    parser.add_argument("kind", choices=("lexicon", "pairs"))
    parser.add_argument("names", type=Path)
    parser.add_argument("table", type=Path, help="lexicon.tsv 或 bigram.tsv")
    args = parser.parse_args()
    surnames, names = read_names(args.names)
    added = list(
        lexicon_rows(names, args.table) if args.kind == "lexicon" else pair_rows(surnames, names, args.table)
    )
    print("\n".join(added))
    print(f"加上 {len(added)} 筆{'名字' if args.kind == 'lexicon' else '姓名詞對'}", file=sys.stderr)


if __name__ == "__main__":
    main()
