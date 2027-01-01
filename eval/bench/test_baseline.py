import unittest

from baseline import compare, failures


def log(cases, *failed):
    lines = []
    for number, got in failed:
        lines += [f'✗ a.tsv:{number} "keys"', "    期望 [甲]", f"    得到 [{got}]"]
    return "\n".join([*lines, f"整句正確 {cases - len(failed)}/{cases}（0.0%）"])


class Baseline(unittest.TestCase):
    def test_counts_broken_fixed_and_speed_differences(self):
        decoder = failures(log(4, (1, "乙")))
        fast = failures(log(4, (2, "丙"), (3, "丁")))
        slow = failures(log(4, (2, "丙"), (3, "戊")))
        counts, differ = compare(decoder, fast, slow)
        self.assertEqual((counts["broken"], counts["fixed"]), (2, 1))
        self.assertEqual(differ, [3])

    def test_an_unfinished_log_is_rejected(self):
        with self.assertRaises(ValueError):
            failures("✗ a.tsv:1")


if __name__ == "__main__":
    unittest.main()
