#!/usr/bin/env python3
"""Use the MOE concised dictionary's headwords and readings to tune a local IME lexicon."""

import argparse
from collections import defaultdict
from io import BytesIO
from pathlib import Path
import re
import sys
from xml.etree import ElementTree as ET
from zipfile import ZipFile

NS = "{http://schemas.openxmlformats.org/spreadsheetml/2006/main}"
HAN_WORD = re.compile(r"[\u3400-\u4dbf\u4e00-\u9fff\uf900-\ufaff]{1,12}")
SYLLABLE = re.compile(r"(?:˙[ㄅ-ㄩ]{1,3}|[ㄅ-ㄩ]{1,3}[ˉˊˇˋ˙]?)")
# 「哪」舊時也寫作「那」；現在一律寫「哪」，讀 ㄋㄚˇ 的「那」不收。
OBSOLETE = {"那": "ㄋㄚˇ"}
PREFERENCES = Path(__file__).resolve().parent.parent / "data/zh/moe-preferred.tsv"


def reading(text):
    return " ".join(
        syllable.removesuffix("ˉ").removeprefix("˙") + ("˙" if syllable.startswith("˙") else "")
        for syllable in text.split()
    )


def obsolete(word, zhuyin):
    return any(OBSOLETE.get(char) == syllable for char, syllable in zip(word, zhuyin.split()))


def moe_readings(archive):
    with ZipFile(archive) as source:
        workbooks = [name for name in source.namelist() if name.endswith(".xlsx")]
        if len(workbooks) != 1:
            raise ValueError("國語辭典簡編本應含一份 XLSX 文字資料")
        with ZipFile(BytesIO(source.read(workbooks[0]))) as book:
            strings = [
                "".join(text.text or "" for text in item.iter(NS + "t"))
                for item in ET.fromstring(book.read("xl/sharedStrings.xml"))
            ]
            with book.open("xl/worksheets/sheet1.xml") as sheet:
                headword = pronunciation = None
                for _, row in ET.iterparse(sheet):
                    if row.tag != NS + "row":
                        continue
                    fields = {}
                    for cell in row:
                        column = cell.attrib["r"].rstrip("0123456789")
                        if headword and column not in (headword, pronunciation):
                            continue
                        value = cell.findtext(NS + "v")
                        if value is not None:
                            fields[column] = strings[int(value)] if cell.get("t") == "s" else value
                    row.clear()
                    if headword is None:
                        columns = {name.strip(): col for col, name in fields.items()}
                        headword = columns["字詞名"]
                        pronunciation = columns["注音一式"]
                        continue
                    word = fields.get(headword, "").strip()
                    zhuyin = fields.get(pronunciation, "").split()
                    if (
                        HAN_WORD.fullmatch(word)
                        and len(zhuyin) == len(word)
                        and all(SYLLABLE.fullmatch(syllable) for syllable in zhuyin)
                    ):
                        yield word, reading(" ".join(zhuyin))


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("lexicon", type=Path)
    parser.add_argument("archive", type=Path)
    parser.add_argument("--version", required=True)
    args = parser.parse_args()
    with args.lexicon.open(encoding="utf-8") as base:
        frequencies = defaultdict(float)
        for line in base:
            if line.strip() and not line.lstrip().startswith("#"):
                word, zhuyin, *freq = line.rstrip("\r\n").split("\t")
                if obsolete(word, reading(zhuyin)):
                    continue
                frequencies[word, reading(zhuyin)] += float(freq[0]) if freq else 1
            sys.stdout.write(line if line.endswith("\n") else line + "\n")

    official = {entry for entry in moe_readings(args.archive) if not obsolete(*entry)}
    if not official:
        raise ValueError("沒有可用的教育部詞目和注音")
    print(f"# 教育部《國語辭典簡編本》{args.version}，https://dict.concised.moe.edu.tw/")
    print("# 原始資料及公眾授權使用說明隨附於 moe/；下方頻率為澄意輸入法的排序權重。")
    for word, zhuyin in sorted(official):
        freq = frequencies[word, zhuyin]
        added = freq * 0.12 if freq else (0.5 if len(word) == 1 else 35)
        print(f"{word}\t{zhuyin}\t{added:.6g}")

    for line in PREFERENCES.read_text(encoding="utf-8").splitlines():
        if not line.strip() or line.startswith("#"):
            continue
        word, zhuyin, floor, alternatives, source = line.split("\t")
        print(f"# {word}：{source}")
        variants = alternatives.split()
        strongest_variant = max((frequencies[variant, zhuyin] for variant in variants), default=0)
        target = max(float(floor), strongest_variant)
        extra = target - frequencies[word, zhuyin]
        if extra > 0:
            print(f"{word}\t{zhuyin}\t{extra:.6g}")
        for alternate in variants:
            print(f"#! prefer-spelling {alternate} {word}")
    print(f"採用簡編本 {len(official)} 組詞目與音讀", file=sys.stderr)


if __name__ == "__main__":
    main()
