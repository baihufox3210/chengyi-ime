#!/usr/bin/env python3
"""把維基百科、維基新聞、網路文字（C4 zh-TW）與技術文件整理成「一行一段」的語料。

每個子指令讀一種來源，寫出兩個檔：<out>/<名稱>.txt（訓練用）與 <out>/<名稱>.heldout.txt
（每約 HELDOUT_EVERY 篇或段落留一筆，不參與統計，只拿來評估）。簡體一律用 OpenCC s2twp 轉成臺灣用字與詞彙。

  build_corpus.py wiki  --out 資料夾 --name 名稱 dump.xml.bz2...
  build_corpus.py c4    --out 資料夾 --name 名稱 train-00000.parquet...
  build_corpus.py po    --out 資料夾 --name 名稱 --prefix 前綴 資料夾...   （gettext .po 的 msgstr）
  build_corpus.py md    --out 資料夾 --name 名稱 資料夾...                 （Markdown）

需要 opencc（wiki、md、po）與 pyarrow（c4）。授權依來源而定，只用來統計次數，不隨專案散布。
"""

from __future__ import annotations

import argparse
import bz2
import hashlib
import multiprocessing
import os
import re
import sys
import xml.etree.ElementTree as ET
from collections.abc import Iterator
from typing import TYPE_CHECKING, cast

if TYPE_CHECKING:
    import opencc

HELDOUT_EVERY = 50
MIN_PARAGRAPH = 12
MAX_PARAGRAPH = 600
MIN_HAN_RATIO = 0.6

Split = tuple[list[str], list[str]]
_converter: opencc.OpenCC | None = None


def convert(text: str) -> str:
    global _converter
    if _converter is None:
        import opencc

        _converter = opencc.OpenCC("s2twp")
    return _converter.convert(text)


def is_han(c: str) -> bool:
    return "一" <= c <= "鿿"


def keep(paragraph: str) -> bool:
    n = len(paragraph)
    if not MIN_PARAGRAPH <= n <= MAX_PARAGRAPH:
        return False
    han = sum(1 for c in paragraph if is_han(c))
    return han / n >= MIN_HAN_RATIO


def heldout(key: str) -> bool:
    h = hashlib.blake2b(key.encode("utf-8"), digest_size=4).digest()
    return int.from_bytes(h, "big") % HELDOUT_EVERY == 0


TEMPLATE = re.compile(r"\{\{[^{}]*\}\}")
TABLE = re.compile(r"\{\|.*?\|\}", re.DOTALL)
COMMENT = re.compile(r"<!--.*?-->", re.DOTALL)
REF = re.compile(r"<ref[^>]*?/>|<ref[^>]*>.*?</ref>", re.DOTALL)
GALLERY = re.compile(
    r"<(gallery|math|code|source|syntaxhighlight|pre|score|timeline)[^>]*>.*?</\1>",
    re.DOTALL | re.IGNORECASE,
)
CONVERTER = re.compile(r"-\{(.*?)\}-", re.DOTALL)
MEDIA = re.compile(
    r"\[\[(?:File|Image|Category|檔案|文件|分類|图像|影像|分类)[^\[\]]*(?:\[\[[^\[\]]*\]\][^\[\]]*)*\]\]",
    re.IGNORECASE,
)
PIPED = re.compile(r"\[\[([^\[\]|]*)\|([^\[\]]*)\]\]")
LINK = re.compile(r"\[\[([^\[\]]*)\]\]")
EXTERNAL = re.compile(r"\[(?:https?:)?//\S+\s*([^\]]*)\]")
TAG = re.compile(r"<[^>]+>")
VARIANTS = ("zh-tw", "zh-hant", "zh-hk", "zh-mo", "zh-cn", "zh-hans", "zh-sg", "zh-my")


def converter_markup(m: re.Match[str]) -> str:
    body = m.group(1)
    if ":" not in body or ";" not in body and not body.startswith(VARIANTS):
        return body.split("=>")[-1] if "=>" in body else body
    table: dict[str, str] = {}
    for part in body.split(";"):
        key, sep, value = part.partition(":")
        if sep:
            table[key.strip().lower()] = value.strip()
    for key in VARIANTS:
        if key in table:
            return table[key]
    return ""


def wikitext_paragraphs(text: str) -> Iterator[str]:
    text = COMMENT.sub("", text)
    text = REF.sub("", text)
    text = GALLERY.sub("", text)
    text = CONVERTER.sub(converter_markup, text)
    for _ in range(6):
        new = TEMPLATE.sub("", text)
        if new == text:
            break
        text = new
    text = TABLE.sub("", text)
    text = MEDIA.sub("", text)
    text = PIPED.sub(r"\2", text)
    text = LINK.sub(r"\1", text)
    text = EXTERNAL.sub(r"\1", text)
    text = TAG.sub("", text)
    text = text.replace("'''", "").replace("''", "")
    for line in text.split("\n"):
        line = line.strip()
        if not line or line[0] in "=*#:;|!{}[]<":
            continue
        yield line


def wiki_pages(path: str) -> Iterator[tuple[str, str]]:
    with bz2.open(path, "rb") as f:
        title: str | None = None
        ns: str | None = None
        redirect = False
        for event in ET.iterparse(f, events=("end",)):
            el = cast(ET.Element, event[1])
            tag = el.tag.rsplit("}", 1)[-1]
            if tag == "title":
                title = el.text or ""
            elif tag == "ns":
                ns = el.text
            elif tag == "redirect":
                redirect = True
            elif tag == "text":
                if ns == "0" and not redirect and el.text:
                    yield title or "", el.text
            elif tag == "page":
                title = ns = None
                redirect = False
                el.clear()
            if tag in ("text", "revision"):
                el.clear()


def work_wiki(path: str) -> Split:
    train: list[str] = []
    held: list[str] = []
    for title, text in wiki_pages(path):
        paragraphs = [p for p in wikitext_paragraphs(text)]
        if not paragraphs:
            continue
        converted = convert("\n".join(paragraphs)).split("\n")
        converted = [p for p in converted if keep(p)]
        (held if heldout(title) else train).extend(converted)
    return train, held


def work_c4(path: str) -> Split:
    train: list[str] = []
    held: list[str] = []
    import pyarrow.parquet as pq

    pf = pq.ParquetFile(path)
    names = pf.schema_arrow.names
    key = "url" if "url" in names else "title"
    for batch in pf.iter_batches(columns=["text", key], batch_size=2000):
        for text, url in zip(
            batch.column("text").to_pylist(), batch.column(key).to_pylist()
        ):
            paragraphs = [p.strip() for p in text.split("\n") if keep(p.strip())]
            if paragraphs:
                (held if heldout(url or text[:64]) else train).extend(paragraphs)
    return train, held


PO_MARKUP: list[tuple[re.Pattern[str], str]] = [
    (re.compile(r":[a-z:]+:`~?([^`<]*?)(?:\s*<[^>]*>)?`"), r"\1"),
    (re.compile(r"``([^`]*)``"), r"\1"),
    (re.compile(r"`([^`<]*?)(?:\s*<[^>]*>)?`_{0,2}"), r"\1"),
    (re.compile(r"\*\*([^*]*)\*\*"), r"\1"),
    (re.compile(r"\*([^*]*)\*"), r"\1"),
    (re.compile(r"\\ ?"), ""),
    (re.compile(r"\s*::\s*$"), ""),
]


def po_strings(path: str) -> list[str]:
    cur: list[str] | None = None
    out: list[str] = []
    with open(path, encoding="utf-8") as f:
        for line in f:
            line = line.rstrip("\n")
            if line.startswith("msgstr"):
                cur = (
                    [line[6:].strip().strip('"')]
                    if line[6:].strip() not in ("", '""')
                    else [""]
                )
            elif cur is not None and line.startswith('"'):
                cur.append(line.strip()[1:-1])
            elif cur is not None:
                s = "".join(cur).replace("\\n", " ").replace('\\"', '"')
                if s:
                    out.append(s)
                cur = None
        if cur:
            s = "".join(cur).replace("\\n", " ").replace('\\"', '"')
            if s:
                out.append(s)
    return out


def work_po(path: str) -> Split:
    train: list[str] = []
    held: list[str] = []
    for s in po_strings(path):
        for pat, rep in PO_MARKUP:
            s = pat.sub(rep, s)
        s = convert(s)
        if keep(s):
            (held if heldout(s) else train).append(s)
    return train, held


MD_FENCE = re.compile(r"```.*?```", re.DOTALL)
MD_FRONT = re.compile(r"\A---\n.*?\n---\n", re.DOTALL)
MD_LINK = re.compile(r"!?\[([^\]]*)\]\([^)]*\)")
MD_INLINE = re.compile(r"`([^`]*)`")
MD_MACRO = re.compile(r"\{\{[^{}]*\}\}")


def work_md(path: str) -> Split:
    with open(path, encoding="utf-8", errors="replace") as f:
        text = f.read()
    text = MD_FRONT.sub("", text)
    text = MD_FENCE.sub("", text)
    text = MD_MACRO.sub("", text)
    text = MD_LINK.sub(r"\1", text)
    text = MD_INLINE.sub(r"\1", text).replace("**", "")
    text = TAG.sub("", text)
    train: list[str] = []
    held: list[str] = []
    for line in text.split("\n"):
        line = line.strip().lstrip(">-* ").strip()
        line = convert(line)
        if keep(line):
            (held if heldout(line) else train).append(line)
    return train, held


def walk(roots: list[str], suffix: str, prefix: str = "") -> list[str]:
    out: list[str] = []
    for root in roots:
        for dirpath, _, names in os.walk(root):
            for n in names:
                if n.endswith(suffix) and n.startswith(prefix):
                    out.append(os.path.join(dirpath, n))
    return sorted(out)


class Args(argparse.Namespace):
    def __init__(self) -> None:
        super().__init__()
        self.kind: str = ""
        self.out: str = ""
        self.name: str = ""
        self.prefix: str = ""
        self.jobs: int = 1
        self.inputs: list[str] = []


def main() -> None:
    ap = argparse.ArgumentParser()
    _ = ap.add_argument("kind", choices=["wiki", "c4", "po", "md"])
    _ = ap.add_argument("--out", required=True)
    _ = ap.add_argument("--name", required=True)
    _ = ap.add_argument("--prefix", default="")
    _ = ap.add_argument("--jobs", type=int, default=max(1, (os.cpu_count() or 2) - 2))
    _ = ap.add_argument("inputs", nargs="+")
    a = ap.parse_args(namespace=Args())
    if a.kind in ("wiki", "c4"):
        files = a.inputs
    elif a.kind == "po":
        files = walk(a.inputs, ".po", a.prefix)
    else:
        files = walk(a.inputs, ".md", a.prefix)
    work = {"wiki": work_wiki, "c4": work_c4, "po": work_po, "md": work_md}[a.kind]
    os.makedirs(a.out, exist_ok=True)
    with multiprocessing.Pool(a.jobs) as pool:
        train, held = merge_splits(pool.imap_unordered(work, files, chunksize=1))
    for suffix, paragraphs in ((".txt", train), (".heldout.txt", held)):
        path = os.path.join(a.out, a.name + suffix)
        with open(path, "w", encoding="utf-8") as out:
            for paragraph in paragraphs:
                _ = out.write(paragraph + "\n")


def merge_splits(batches: Iterator[Split]) -> tuple[dict[str, None], dict[str, None]]:
    # Keep the same paragraph keys used for deduplication until every worker has
    # returned. A held-out paragraph always wins, even when it arrives last.
    train: dict[str, None] = {}
    held: dict[str, None] = {}
    for training, reserved in batches:
        for p in reserved:
            train.pop(p, None)
            held[p] = None
        for p in training:
            if p not in held:
                train[p] = None
        print(f"{len(train)} 段訓練、{len(held)} 段留存", file=sys.stderr)
    return train, held


if __name__ == "__main__":
    main()
