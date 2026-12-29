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


corpus = load(Path("scripts/build_corpus.py"))
compare = load(Path("eval/bench/compare.py"))


class PipelineTests(unittest.TestCase):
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
