"""Regression tests for splitting training data and pairing benchmark results."""

import importlib.util
import io
import math
import tempfile
import unittest
from contextlib import redirect_stderr, redirect_stdout
from pathlib import Path
from types import SimpleNamespace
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
typing_bench = load(Path("scripts/bench_typing.py"))


class TypingBenchTests(unittest.TestCase):
    def test_update_latency_excludes_unchanged_and_accepts_alternatives(self):
        result = typing_bench.summarize(
            SimpleNamespace(interval=40, branches=7), "2", ["a\t甲", "bc\t乙\t前文\t丙"],
            "key\t0\t50\nupdate\t0\t-\t-\t甲\nkey\t1\t110\nkey\t1\t40\n"
            "update\t1\t11500\t22000\t丙\n",
            "[ime-llm] rerank 1.234 ms\n[ime-llm] cancelled during inference\n", .5)
        self.assertEqual(result["key_ms"]["p95"], .11)
        self.assertEqual(result["update_ms"]["n"], 1)
        self.assertEqual(result["update_ms"]["median"], 11.5)
        self.assertEqual(result["correct"], 2)
        self.assertEqual(result["multiple_updates"], 1)
        self.assertEqual(result["cancelled"], 1)
        self.assertEqual(result["stages_ms"]["rerank"]["mean"], 1.234)

    def test_missing_response_is_an_error(self):
        with self.assertRaises(ValueError):
            typing_bench.summarize(None, "2", ["a\t甲"], "key\t0\t42\n", "", 0)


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
        rows = [(w, "ㄅ ㄔㄤˊ", 1000.0) for w in common] + [(w, "ㄅ ㄕㄠˇ", 200.0) for w in rare]
        # Every word below has too few predecessors for its frequency.
        few = ["片段", "開頭", "詞目", "專名", "台字", "琳瑯", "兩讀"]
        rows += [(w, f"ㄆ {w}", 1000.0) for w in few if w != "兩讀"]
        rows += [("兩讀", "ㄌ ㄉㄨˊ", 900.0), ("兩讀", "ㄌ ㄉㄡˋ", 110.0)]
        rows += [
            ("長片段", "ㄔ ㄆ ㄉ", 900.0),
            ("開頭長", "ㄎ ㄊ ㄔ", 900.0),
            ("長詞目", "ㄔ ㄘ ㄇ", 900.0),
            ("長台字", "ㄔ ㄊ ㄗ", 900.0),
            ("滿琳瑯", "ㄇ ㄌ ㄌ", 900.0),
            ("滿琳琅", "ㄇ ㄌ ㄌ", 900.0),
            ("長兩讀", "ㄔ ㄌ ㄉ", 900.0),
            ("臺字", "ㄊ ㄗ", 1000.0),
            ("琳琅", "ㄌ ㄌ", 1000.0),
        ]
        varied = common + ["臺字", "琳琅"]
        pairs = [(p, w, 1.0) for w in varied for p in common + rare]
        pairs += [(p, w, 1.0) for w in rare for p in common]
        pairs += [("一常", w, 2.0) for w in few]
        with tempfile.TemporaryDirectory() as tmp:
            tmp = Path(tmp)
            (tmp / "lexicon").write_text("".join(f"{w}\t{r}\t{f}\n" for w, r, f in rows))
            (tmp / "bigram").write_text(
                "# note\n一常\t\t0.5000\n" + "".join(f"{p}\t{w}\t{b:.4f}\n" for p, w, b in pairs)
            )
            (tmp / "variants").write_text("臺灣\tㄅ\t0\t台灣\tsource\n")
            args = ["fragments", "--headwords", "unused"]
            for name in ("lexicon", "bigram", "variants"):
                args += [f"--{name}", f"{tmp}/{name}"]
            args += ["--lexicon-out", f"{tmp}/l", "--bigram-out", f"{tmp}/b"]
            with (
                patch.object(stats, "headwords", return_value={"詞目"}),
                patch("sys.argv", ["build_stats.py", *args]),
                redirect_stderr(io.StringIO()),
            ):
                stats.main()
            header, *lines = (tmp / "l").read_text().splitlines()
            after = {(w, r): float(f) for w, r, f in (line.split("\t") for line in lines)}
            before = {(w, r): f for w, r, f in rows}
            changed = {k: f for k, f in after.items() if f != before[k]}
            self.assertEqual({w for w, _ in changed}, {"片段", "兩讀"})
            self.assertLess(after["片段", "ㄆ 片段"], 300)
            # Readings keep enough to beat words that only the dictionary knows.
            self.assertGreaterEqual(min(changed.values()), stats.FRAGMENT_MIN_FREQ)
            # The penalty restores the cost of every other word.
            total = sum(f for _, _, f in rows)
            penalty = float(header.removeprefix("#! word-penalty "))
            self.assertAlmostEqual(sum(after.values()) * math.exp(penalty), total, delta=0.1)
            old = (tmp / "bigram").read_text().splitlines()
            new = (tmp / "b").read_text().splitlines()
            moved = [n.split("\t") for o, n in zip(old, new, strict=True) if o != n]
            self.assertEqual([m[:2] for m in moved], [["一常", "片段"], ["一常", "兩讀"]])
            # The listed part of the conditional probability stays the same.
            kept = math.expm1(float(moved[0][2])) * after["片段", "ㄆ 片段"]
            self.assertAlmostEqual(kept / (math.expm1(2.0) * 1000.0), 1, places=3)


if __name__ == "__main__":
    unittest.main()
