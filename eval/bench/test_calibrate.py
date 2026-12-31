import unittest

from calibrate import (
    Candidate,
    cross_fitted_costs,
    cross_fitted_proposals,
    Case,
    Example,
    evaluate_probability,
    example,
    fit_probability,
    fit_threshold,
    grouped_folds,
    probabilities,
    proposals,
)


BASELINE = (0.75, 1.0, 3.0)


class CalibrationTest(unittest.TestCase):
    def test_cost_fit_never_trains_on_the_same_keys(self):
        cases = [Case("x", "前", {"甲"}), Case("x", "後", {"乙"})]
        examples = [Example(True, False, [Candidate(False, 4.0, 2.0, 4.0)])] * 2
        result = cross_fitted_costs(cases, examples, (0.75, 1.0), 3.0, 2)
        self.assertEqual(result.harmed, 2)

    def test_candidates_keep_committed_and_pending_text(self):
        row = example(
            Case("keys", "", {"已送出改正ㄉ"}),
            {
                "default": "已送出錯誤ㄉ",
                "committed_bytes": len("已送出".encode()),
                "candidates": ["錯誤", "改正", "其他"],
                "costs": [0.25, 1.75, None],
                "scores": [-4.0, -2.0, -3.0],
            },
        )
        self.assertTrue(row.can_correct)
        self.assertTrue(row.fallback)
        self.assertEqual(
            row.candidates,
            [Candidate(True, 2.0, 1.5, 1.0), Candidate(False, 1.0, None, -1.0)],
        )

    def test_probability_learns_score_evidence(self):
        negative = Candidate(False, -2.0, 0.5, -2.0)
        positive = Candidate(True, 2.0, 0.5, 2.0)
        rows = [Example(True, False, [negative]), Example(False, True, [positive])]
        intercept, weights, prior = fit_probability(rows)
        scores = probabilities(rows, intercept, weights)
        self.assertLess(scores[0][0], prior)
        self.assertGreater(scores[1][0], prior)
        best = proposals(rows, scores)
        threshold = fit_threshold(rows, best, 2.0, BASELINE)
        selected = evaluate_probability(rows, best, threshold, BASELINE)
        self.assertEqual((selected.fixed, selected.harmed), (1, 0))

    def test_cv_keeps_repeated_keys_together(self):
        cases = [Case(key, "", set()) for key in ("a", "b", "c", "a")]
        folds = grouped_folds(cases)
        self.assertEqual(sorted(index for fold in folds for index in fold), [0, 1, 2, 3])
        self.assertEqual(next(fold for fold in folds if 0 in fold), [0, 3])
        rows = [
            Example(False, True, [Candidate(True, 2.0, 1.0, 1.0)]),
            Example(True, False, [Candidate(False, -2.0, 1.0, -1.0)]),
            Example(True, False, [Candidate(False, -2.0, 1.0, -1.0)]),
            Example(False, True, [Candidate(True, 2.0, 1.0, 1.0)]),
        ]
        fitted = cross_fitted_proposals(cases, rows)
        self.assertLess(fitted[0][0], 0.05)
        self.assertEqual(fitted[0][0], fitted[3][0])

    def test_missing_cost_skips_calibration_for_the_entire_round(self):
        row = example(
            Case("keys", "", {"改正"}),
            {
                "default": "錯誤",
                "committed_bytes": 0,
                "candidates": ["錯誤", "改正", "ascii"],
                "costs": [0.0, 1.0, None],
                "scores": [-4.0, -2.0, None],
            },
        )
        self.assertEqual(probabilities([row], 0.0, [0.0] * 3), [[]])
        selected = evaluate_probability([row], [(0.0, None)], 1.0, BASELINE)
        self.assertEqual(selected.fixed, 1)

    def test_threshold_uses_fixed_grid_and_preserves_ties(self):
        positive = Candidate(True, 1.0, 1.0, 1.0)
        negative = Candidate(False, 1.0, 1.0, 1.0)
        rows = [Example(False, True, [positive]), Example(True, False, [negative])]
        best = [(0.03, positive), (0.02, negative)]
        self.assertEqual(fit_threshold(rows, best, 2.0, BASELINE), 0.025)
        tied = [(0.03, positive), (0.03, negative)]
        self.assertEqual(fit_threshold(rows, tied, 2.0, BASELINE), 1.0)


if __name__ == "__main__":
    unittest.main()
