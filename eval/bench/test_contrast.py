import unittest

from calibrate import Candidate, Case, Example
from contrast import check_split, fit_ranker, rank_proposals, training_pairs


BASELINE = (0.75, 1.0, 3.0)


class ContrastTest(unittest.TestCase):
    def test_hard_negative_selection_keeps_wrong_default(self):
        gold = Candidate(True, 6.0, 0.0, 1.0)
        distractors = [Candidate(False, float(score), 0.0, 1.0) for score in range(1, 6)]
        row = Example(False, True, [gold, *distractors])

        count, pairs = training_pairs(row, BASELINE)

        self.assertEqual(count, 6)
        self.assertEqual([pair[0] for pair in pairs], [1.0, 2.0, 3.0, 6.0])
        self.assertEqual([pair[3] for pair in pairs], [0.0, 0.0, 0.0, 1.0])

    def test_accepted_alternatives_are_never_negatives(self):
        row = Example(True, True, [
            Candidate(True, 3.0, 1.0, 1.0),
            Candidate(False, 2.0, 2.0, -1.0),
        ])
        count, pairs = training_pairs(row, BASELINE)
        self.assertEqual(count, 2)
        self.assertEqual(pairs, [(-2.0, -2.0, -2.0, -1.0), (1.0, -1.0, 2.0, 0.0)])

    def test_sentence_weighting_ignores_identical_pair_multiplicity(self):
        pair = (3.0, 0.0, 2.0, 1.0)
        other = (-1.0, 0.0, -1.0, -1.0)
        single = fit_ranker([[pair], [other]])
        repeated = fit_ranker([[pair] * 7, [other]])
        for left, right in zip(single, repeated, strict=True):
            self.assertAlmostEqual(left, right)

    def test_ranker_keeps_default_on_ties_and_skips_fallback(self):
        gold = Candidate(True, 2.0, 1.0, 1.0)
        row = Example(False, True, [gold])
        fallback = Example(False, True, [Candidate(True, 2.0, None, 1.0)], True)
        self.assertEqual(training_pairs(fallback, BASELINE), (0, []))
        self.assertEqual(rank_proposals([row], (0.0,) * 4), [(0.0, None)])
        weights = fit_ranker([training_pairs(row, BASELINE)[1]])
        choice, missing = rank_proposals([row, fallback], weights)
        self.assertGreater(choice[0], 0.5)
        self.assertIs(choice[1], gold)
        self.assertEqual(missing, (0.0, None))

    def test_split_checks_keys_and_accepted_spellings(self):
        train = [Case("keys", "", {"你好", "ＡＢ！"})]
        with self.assertRaisesRegex(ValueError, "1 組按鍵、0 組"):
            check_split(train, [Case("keys", "", {"其他"})])
        with self.assertRaisesRegex(ValueError, "0 組按鍵、1 組"):
            check_split(train, [Case("other", "", {"ab"})])


if __name__ == "__main__":
    unittest.main()
