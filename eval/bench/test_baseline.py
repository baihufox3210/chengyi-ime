import json
from pathlib import Path
import unittest

from baseline import RIGHT, changes, compare, oscillates, parse, sets


def row(got, correct=True):
    return dict(actual=got, expected="臺灣", correct=correct, screens=[got],
                edits=int(not correct))


class Baseline(unittest.TestCase):
    def test_different_accepted_spellings_are_not_identical(self):
        fast = {1: row("臺灣")}
        counts, diff = compare(dict(decoder=fast, fast=fast, slow={1: row("台灣")}))
        self.assertEqual(counts["slow"], 1)
        self.assertEqual(counts["broken"], 0)
        self.assertEqual(diff["slow"], [1])

    def test_each_case_counts_once_across_schedules(self):
        fast = {1: row("甲"), 2: row("乙", False), 3: row("丙", False)}
        slow = {**fast, 3: row("丁", False)}
        decoder = {1: row("戊", False), 2: row("乙"), 3: fast[3]}
        counts, diff = compare(dict(decoder=decoder, fast=fast, slow=slow, random=slow))
        self.assertEqual((counts["broken"], counts["fixed"]), (1, 1))
        self.assertEqual(counts["differ"], 1)
        self.assertEqual(diff, {"slow": [3], "random": [3]})

    def test_incomplete_duplicate_and_misaligned_cases_are_rejected(self):
        log = json.dumps(dict(line=2, **row("台灣")))
        self.assertEqual(parse(log, {2: "臺灣"})[2]["actual"], "台灣")
        for bad in ("", log + "\n" + log):
            with self.assertRaises(ValueError):
                parse(bad, {2: "臺灣"})
        with self.assertRaises(ValueError):
            parse(log, {2: "臺灣", 3: "其他"})
        with self.assertRaises(ValueError):
            compare(dict(decoder={1: row("甲")}, fast={2: row("乙")}))

    def test_tsv_filter_never_runs_corpus_conversion(self):
        paths = dict(sets("no-such-cli", Path("."), ["pairs.tsv", "continuation.tsv"]))
        self.assertEqual(set(paths), {"eval/lm/continuation.tsv", "eval/lm/context-pairs.tsv",
                                     "eval/lm/cursor-pairs.tsv"})
        self.assertIn("eval/lm/cursor-pairs.tsv", RIGHT)

    def test_report_requires_identical_inputs(self):
        def report(digest, score):
            entry = dict(sha256=digest, counts=dict(fast=score))
            return dict(data={}, sets={"case": entry}, total=dict(fast=score))
        self.assertEqual(changes(report("a", 1), report("a", 2)), {"fast": 1})
        with self.assertRaises(ValueError):
            changes(report("a", 1), report("b", 2))

    def test_multiple_returns_in_one_case_and_old_report(self):
        fast = {1: row("甲乙")}
        slow = {1: dict(row("甲乙"), screens=["甲乙", "丙乙", "甲丁", "甲2", "甲乙"])}
        counts, _ = compare(dict(decoder=fast, fast=fast, slow=slow))
        self.assertEqual((counts["oscillating"], counts["returns"]), (1, 2))
        old = dict(sha256="a", counts={"oscillating": 1}, results={"slow": slow})
        new = dict(sha256="a", counts={"oscillating": 1, "returns": 1})
        def report(entry):
            return dict(data={}, sets={"case": entry}, total=entry["counts"])
        self.assertEqual(changes(report(old), report(new))["returns"], -1)

    def test_oscillation_ignores_raw_keys_and_one_way_edits(self):
        self.assertTrue(oscillates(["指", "只", "指導"]))
        self.assertFalse(oscillates(["指", "指2", "指2l", "只到"]))


if __name__ == "__main__":
    unittest.main()
