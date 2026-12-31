"""Regression tests for splitting training data and pairing benchmark results."""

import importlib.util
import io
import math
import tempfile
import unittest
from contextlib import redirect_stderr, redirect_stdout
from pathlib import Path
from unittest.mock import patch

ROOT = Path(__file__).resolve().parents[1]


def load(path):
    spec = importlib.util.spec_from_file_location(path.stem, ROOT / path)
    module = importlib.util.module_from_spec(spec)
    spec.loader.exec_module(module)
    return module


boundary = load(Path("scripts/build_boundary_eval.py"))
corpus = load(Path("scripts/build_corpus.py"))
compare = load(Path("eval/bench/compare.py"))
stats = load(Path("scripts/build_stats.py"))


class PipelineTests(unittest.TestCase):
    def test_boundary_cases_preserve_context_and_tone_spaces(self):
        with tempfile.TemporaryDirectory() as tmp:
            source = Path(tmp) / "cases.tsv"
            row = "ji3rul gj 1l \t我交書包\t昨天\n"
            source.write_text(row * 2 + "abc\t英文\n", encoding="utf-8")
            cases = boundary.probes([source])
        self.assertEqual(cases["insert"], {
            ("rul ", "交", "昨天我", "書包"),
            ("gj ", "書", "昨天我交", "包"),
        })
        self.assertEqual(cases["split"], {
            ("rul gj 1l ", "交書包", "昨天我"),
            ("gj 1l ", "書包", "昨天我交"),
        })

    def test_boundary_cases(self):
        seen = {}
        for path in sorted((ROOT / "eval/boundary").glob("*.tsv")):
            for number, line in enumerate(path.read_text(encoding="utf-8").splitlines(), 1):
                if not line.strip() or line.lstrip().startswith("#"):
                    continue
                location = f"{path.name}:{number}"
                keys, expected, left, right = line.split("\t")
                self.assertTrue(keys.strip() and expected and 1 <= len(right) <= 8, location)
                first = seen.setdefault((keys, left, right), location)
                self.assertEqual(first, location, f"Duplicate input: {first}, {location}")

    def test_eval_cases_are_unique(self):
        seen = {}
        for path in sorted((ROOT / "eval").glob("*.tsv")):
            for number, line in enumerate(path.read_text(encoding="utf-8").splitlines(), 1):
                if not line.strip() or line.lstrip().startswith("#"):
                    continue
                # Preserve spaces in the keys. Plain and packaged lexicons may
                # intentionally have different sets of accepted spellings.
                keys, expected, *rest = line.split("\t")
                context = rest[0] if rest else ""
                answers = frozenset([expected, *filter(None, rest[1:])])
                case = (keys, context, answers)
                location = f"{path.name}:{number}"
                first = seen.setdefault(case, location)
                self.assertEqual(first, location, f"Duplicate eval case: {first}, {location}")

    def test_reserved_paragraph_always_wins(self):
        a = (["兩邊都有", "訓練", "訓練"], [])
        b = (["同批"], ["兩邊都有", "同批", "同批"])
        for batches in ([a, b], [b, a]):
            train, held = corpus.merge_splits(iter(batches))
            self.assertEqual(list(train), ["訓練"])
            self.assertEqual(set(held), {"兩邊都有", "同批"})

    def test_pairing_uses_original_ids(self):
        with tempfile.TemporaryDirectory() as tmp, patch.object(compare, "ROOT", Path(tmp)):
            for name, rows in {
                "base": "a:1\t1\na:2\t0\na:4\t1\n",
                "new": "a:2\t0\na:4\t1\na:5\t0\n",
                "rewritten": "b:1\t1\n",
                "legacy": "1\n0\n",
            }.items():
                folder = Path(tmp) / name
                folder.mkdir()
                (folder / "replay.tsv").write_text(rows)
                (folder / "ghost.tsv").write_text("a:4\t3\t10\n")
            with patch("sys.argv", ["compare", "base", "new", "rewritten", "legacy"]):
                report = io.StringIO()
                with redirect_stdout(report):
                    compare.main()
            self.assertIn("new 對 base：+0.0 個百分點（n=2", report.getvalue())
            self.assertIn("rewritten 對 base：略過", report.getvalue())
            self.assertIn("legacy 對 base：略過", report.getvalue())
            self.assertEqual(compare.ghost("new"), {"a:4": (3, 10)})

    def test_fragments_lose_only_their_standalone_frequency(self):
        # 40 ordinary words per band set the usual number of predecessors.
        common = [chr(0x4E00 + i) + "常" for i in range(40)]
        rare = [chr(0x4E00 + i) + "少" for i in range(40)]
        freq = {w: 1000.0 for w in common} | {w: 100.0 for w in rare}
        # 片段 is part of a longer word; 專名 is just as rare in pairs but stands alone;
        # 台字 only lacks pairs because they are filed under 臺字.
        freq |= {"片段": 1000.0, "長片段": 900.0, "專名": 1000.0}
        freq |= {"台字": 1000.0, "臺字": 1000.0, "台字長": 900.0}
        pairs = [(p, w, 1.0) for w in common + ["臺字", "長片段"] for p in common + rare]
        pairs += [(p, w, 1.0) for w in rare for p in common]
        pairs += [("一常", w, 2.0) for w in ("片段", "專名", "台字")]
        with tempfile.TemporaryDirectory() as tmp:
            tmp = Path(tmp)
            (tmp / "lexicon").write_text("".join(f"{w}\tㄅ\t{f}\n" for w, f in freq.items()))
            (tmp / "bigram").write_text(
                "# note\n一常\t\t0.5000\n" + "".join(f"{p}\t{w}\t{b:.4f}\n" for p, w, b in pairs)
            )
            (tmp / "variants").write_text("臺灣\tㄅ\t0\t台灣\tsource\n")
            args = ["fragments", "--lexicon", f"{tmp}/lexicon", "--bigram", f"{tmp}/bigram"]
            args += ["--variants", f"{tmp}/variants"]
            args += ["--lexicon-out", f"{tmp}/l", "--bigram-out", f"{tmp}/b"]
            with patch("sys.argv", ["build_stats.py", *args]), redirect_stderr(io.StringIO()):
                stats.main()
            after = {r[0]: float(r[2]) for r in map(str.split, (tmp / "l").read_text().splitlines())}
            self.assertEqual({w for w in freq if after[w] != freq[w]}, {"片段"})
            self.assertLess(after["片段"], 200)
            old = (tmp / "bigram").read_text().splitlines()
            new = (tmp / "b").read_text().splitlines()
            changed = [n for o, n in zip(old, new, strict=True) if o != n]
            self.assertEqual([n.rsplit("\t", 1)[0] for n in changed], ["一常\t片段"])
            # The listed part of the conditional probability stays the same.
            bonus = float(changed[0].rsplit("\t", 1)[1])
            self.assertAlmostEqual(
                math.expm1(bonus) * after["片段"] / (math.expm1(2.0) * freq["片段"]), 1, places=3
            )


if __name__ == "__main__":
    unittest.main()
