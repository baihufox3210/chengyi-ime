"""Regression tests for splitting training data and pairing benchmark results."""

import importlib.util
import io
import tempfile
import unittest
from contextlib import redirect_stdout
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


if __name__ == "__main__":
    unittest.main()
