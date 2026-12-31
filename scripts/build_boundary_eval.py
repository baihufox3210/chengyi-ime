"""Derive split typing and cursor context probes from existing suites."""

import argparse
import re
from pathlib import Path

ROOT = Path(__file__).resolve().parents[1]
# Daqian keys, including the explicit space for the first tone.
READINGS = {
    "2k7", "y94", "yji4", "g4", "ru4", "rul ", "rul4", "2l4", "1o4",
    "294", "ru04", "vu04", "fu/6", "u4", "1i ", "z04", "g6", "gj ",
    "fu/3", "qu/6", "fu6",
}


def probes(paths, right_chars=2):
    insert, split = set(), set()
    for path in paths:
        for line in path.read_text(encoding="utf-8").splitlines():
            if not line.strip() or line.lstrip().startswith("#"):
                continue
            raw, text, *rest = line.split("\t")
            keys = re.findall(r"[^ 3467]+[ 3467]", raw)
            if "".join(keys) != raw or len(keys) != len(text) or not re.fullmatch("[一-鿿]+", text):
                continue
            for i, key in enumerate(keys[:-1]):
                if key not in READINGS:
                    continue
                left = (rest[0] if rest else "") + text[:i]
                insert.add((key, text[i], left, text[i + 1:i + 1 + right_chars]))
                if i:
                    split.add(("".join(keys[i:]), text[i:], left))
    return {"insert": insert, "split": split}


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("dest", type=Path)
    parser.add_argument("--right-chars", type=int, choices=(2, 8), default=2)
    parser.add_argument("sources", type=Path, nargs="*")
    args = parser.parse_args()
    dest = args.dest
    dest.mkdir(parents=True, exist_ok=True)
    sources = args.sources or (ROOT / "eval").glob("*.tsv")
    for name, rows in probes(sources, args.right_chars).items():
        (dest / f"{name}.tsv").write_text(
            "".join("\t".join(row) + "\n" for row in sorted(rows)), encoding="utf-8"
        )
