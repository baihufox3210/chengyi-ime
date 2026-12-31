#!/usr/bin/env python3
"""Fit the first-pass reranking weights on labelled IME keystrokes."""

import argparse
from dataclasses import dataclass
from itertools import product
import json
import math
from pathlib import Path
import random
from struct import pack, unpack
import subprocess


@dataclass
class Case:
    keys: str
    context: str
    expected: set[str]


@dataclass
class Candidate:
    correct: bool
    delta_lm: float
    delta_cost: float | None
    lm_gap: float

    def features(self):
        return self.delta_lm, self.delta_cost, self.lm_gap


@dataclass
class Example:
    default_correct: bool
    can_correct: bool
    candidates: list[Candidate]
    fallback: bool = False
    base_score: float = 0.0


@dataclass
class Metrics:
    correct: int = 0
    fixed: int = 0
    harmed: int = 0
    wrong_to_wrong: int = 0

    def record(self, row, selected):
        correct = row.default_correct if selected is None else selected.correct
        self.correct += correct
        self.fixed += correct and not row.default_correct
        self.harmed += row.default_correct and not correct
        self.wrong_to_wrong += selected is not None and not row.default_correct and not correct

    def utility(self, harm_cost):
        return self.fixed - harm_cost * self.harmed, -self.harmed, -self.wrong_to_wrong


def load_cases(path):
    cases = []
    with path.open(encoding="utf-8") as stream:
        for number, line in enumerate(stream, 1):
            if not line.strip() or line.lstrip().startswith("#"):
                continue
            keys, *fields = line.rstrip("\n").split("\t")
            if not fields:
                raise ValueError(f"{path}:{number} 缺少期望文字欄位")
            gold, *tail = fields
            context, *alternatives = tail or [""]
            cases.append(Case(keys, context, {gold, *(x for x in alternatives if x)}))
    if not cases:
        raise ValueError(f"{path} 沒有案例")
    return cases


def example(case, job):
    default = job["default"]
    default_correct = default in case.expected
    candidates = job["candidates"]
    if len(candidates) < 2:
        return Example(default_correct, False, [])

    committed = job["committed_bytes"]
    encoded = default.encode()
    before = encoded[:committed].decode()
    preedit = encoded[committed:].decode()
    if not preedit.startswith(candidates[0]):
        return Example(default_correct, False, [])
    pending = preedit[len(candidates[0]):]
    correct = [before + candidate + pending in case.expected for candidate in candidates]
    scores = job["scores"]
    if not scores or scores[0] is None:
        return Example(default_correct, any(correct), [])

    scores = [f32(score) if score is not None else None for score in scores]
    costs = [f32(cost) if cost is not None else None for cost in job["costs"]]
    base_cost = costs[0]
    top_scores = sorted(
        ((score, i) for i, score in enumerate(scores) if score is not None), reverse=True
    )[:2]
    best_score, best_index = top_scores[0]
    features = [
        Candidate(
            ok,
            score - scores[0],
            cost - base_cost if cost is not None and base_cost is not None else None,
            score - (top_scores[1][0] if i == best_index else best_score),
        )
        for i, (ok, score, cost) in enumerate(zip(correct, scores, costs, strict=True))
        if i > 0 and score is not None
    ]
    fallback = any(cost is None for cost in costs)
    return Example(default_correct, any(correct), features, fallback, scores[0])


def f32(value):
    return unpack("f", pack("f", value))[0]


def collect(cli, cases, cache=None):
    if cache is not None:
        raw = cache.read_text(encoding="utf-8")
    else:
        result = subprocess.run(
            [cli, "jobs", "--llm"],
            input="".join(f"{case.keys}\t{case.context}\n" for case in cases),
            stdout=subprocess.PIPE,
            encoding="utf-8",
            check=True,
        )
        raw = result.stdout
    header, *lines = raw.removesuffix("\n").split("\n")
    settings = json.loads(header)
    return settings, [example(case, json.loads(line)) for case, line in zip(cases, lines, strict=True)]


def fused_proposal(row, weight, bias, margin):
    best = None
    best_score = row.base_score
    weight, bias, margin = map(f32, (weight, bias, margin))
    for item in row.candidates:
        score = row.base_score + item.delta_lm
        if item.delta_cost is None:
            fused = f32(score - margin)
        else:
            weighted_cost = f32(weight * f32(item.delta_cost))
            fused = f32(f32(score - weighted_cost) - bias)
        if fused >= best_score:
            best = item
            best_score = fused
    return best


def evaluate(examples, weight, bias, margin):
    metrics = Metrics()
    for row in examples:
        metrics.record(row, fused_proposal(row, weight, bias, margin))
    return metrics


def fit(examples, weight, bias, margin, harm_cost):
    weights = sorted({weight, 0.0, 0.25, 0.5, 0.75, 1.0, 1.25, 1.5, 2.0})
    biases = sorted({bias, 0.0, 0.5, 1.0, 1.5, 2.0, 3.0, 4.0, 6.0, 8.0})

    def utility(pair):
        w, b = pair
        stats = evaluate(examples, w, b, margin)
        return (*stats.utility(harm_cost), -abs(w - weight) - abs(b - bias))

    return max(product(weights, biases), key=utility)


def sigmoid(value):
    odds = math.exp(-abs(value))
    return 1.0 / (1.0 + odds) if value >= 0 else odds / (1.0 + odds)


def fit_probability(examples):
    candidates = [candidate for row in examples if not row.fallback for candidate in row.candidates]
    if not candidates:
        raise ValueError("分組訓練集沒有成本與模型分數皆可用的替代候選")
    n = len(candidates)
    rows = [candidate.features() for candidate in candidates]
    columns = list(zip(*rows, strict=True))
    means = [sum(column) / n for column in columns]
    scales = [
        math.sqrt(sum((value - mean) ** 2 for value in column) / n) or 1.0
        for column, mean in zip(columns, means, strict=True)
    ]
    training = [
        (
            [(value - mean) / scale for value, mean, scale in zip(row, means, scales, strict=True)],
            candidate.correct,
        )
        for row, candidate in zip(rows, candidates, strict=True)
    ]
    positives = sum(candidate.correct for candidate in candidates)
    intercept = math.log((positives + 0.5) / (n - positives + 0.5))
    weights = [0.0] * len(means)
    # Full-batch gradient descent on standardized features with L2 regularization.
    for _ in range(160):
        intercept_gradient = 0.0
        gradient = [0.0] * len(weights)
        for row, correct in training:
            error = sigmoid(intercept + sum(w * x for w, x in zip(weights, row))) - correct
            intercept_gradient += error
            for i, value in enumerate(row):
                gradient[i] += error * value
        intercept -= 0.5 * intercept_gradient / n
        weights = [w - 0.5 * (g / n + 0.01 * w) for w, g in zip(weights, gradient)]
    weights = [weight / scale for weight, scale in zip(weights, scales)]
    intercept -= sum(w * mean for w, mean in zip(weights, means))
    return intercept, weights, positives / n


def probabilities(examples, intercept, weights):
    return [
        [
            sigmoid(intercept + sum(w * x for w, x in zip(weights, item.features())))
            for item in row.candidates
        ] if not row.fallback else []
        for row in examples
    ]


def proposals(examples, scores):
    choices = []
    for row, values in zip(examples, scores, strict=True):
        if values:
            prob, index = max((prob, i) for i, prob in enumerate(values))
            choices.append((prob, row.candidates[index]))
        else:
            choices.append((0.0, None))
    return choices


def grouped_folds(cases):
    groups = sorted({case.keys for case in cases})
    random.Random(0).shuffle(groups)
    count = min(5, len(groups))
    assignment = {key: i % count for i, key in enumerate(groups)}
    folds = [[] for _ in range(count)]
    for index, case in enumerate(cases):
        folds[assignment[case.keys]].append(index)
    return folds


def cross_fitted_costs(cases, examples, baseline, margin, harm_cost):
    """Choose weights without seeing any case with the validation keystrokes."""
    metrics = Metrics()
    for fold in grouped_folds(cases):
        validation = set(fold)
        training = [row for i, row in enumerate(examples) if i not in validation]
        weights = fit(training, *baseline, margin, harm_cost) if training else baseline
        for i in fold:
            row = examples[i]
            metrics.record(row, fused_proposal(row, *weights, margin))
    return metrics


def cross_fitted_proposals(cases, examples):
    choices = [(0.0, None)] * len(examples)
    folds = grouped_folds(cases)
    for fold in folds:
        validation = set(fold)
        training = [row for index, row in enumerate(examples) if index not in validation]
        intercept, weights, _ = fit_probability(training)
        rows = [examples[index] for index in fold]
        for index, choice in zip(fold, proposals(rows, probabilities(rows, intercept, weights)), strict=True):
            choices[index] = choice
    return choices


def evaluate_probability(examples, best, threshold, baseline):
    stats = Metrics()
    for row, (prob, candidate) in zip(examples, best, strict=True):
        if row.fallback:
            selected = fused_proposal(row, *baseline)
        else:
            selected = candidate if threshold < 1.0 and prob >= threshold else None
        stats.record(row, selected)
    return stats


def fit_threshold(examples, best, harm_cost, baseline):
    # Keep the grid independent of the data and prefer the highest threshold on ties.
    return max(
        (step / 40 for step in range(40, -1, -1)),
        key=lambda threshold: evaluate_probability(
            examples, best, threshold, baseline
        ).utility(harm_cost),
    )


def brier(examples, scores, prior):
    labels_and_scores = [
        (item.correct, prob)
        for row, values in zip(examples, scores, strict=True)
        if not row.fallback
        for item, prob in zip(row.candidates, values, strict=True)
    ]
    n = len(labels_and_scores)
    if n:
        fitted = sum((p - correct) ** 2 for correct, p in labels_and_scores) / n
        baseline = sum((prior - correct) ** 2 for correct, _ in labels_and_scores) / n
        print(f"  候選正確機率 Brier {fitted:.4f}（訓練集先驗 {baseline:.4f}），共 {n} 個候選")


def report(title, examples, baseline, fitted, margin, threshold, scores, prior):
    keep = sum(row.default_correct for row in examples)
    misses = len(examples) - keep
    recoverable = sum(not row.default_correct and row.can_correct for row in examples)
    scored = sum(bool(row.candidates) for row in examples)
    fallback = sum(row.fallback for row in examples)
    print(f"{title}　共 {len(examples)} 句，有可比模型分數 {scored} 句（融合回退 {fallback} 句）")
    print(f"  原解碼 {keep}/{len(examples)}；錯句中有正解候選 {recoverable}/{misses}")
    for label, m in [
        ("基準", evaluate(examples, *baseline, margin)),
        ("成本融合校準", evaluate(examples, *fitted, margin)),
        ("機率校準", evaluate_probability(examples, proposals(examples, scores), threshold, (*baseline, margin))),
    ]:
        print(
            f"  {label} 正確 {m.correct}/{len(examples)}，誤改 {m.harmed}/{keep}，"
            f"修正 {m.fixed}/{misses}，改成另一個錯誤 {m.wrong_to_wrong}/{misses}"
        )
    brier(examples, scores, prior)


def main():
    parser = argparse.ArgumentParser(description="以獨立訓練集校準首輪語言模型重排")
    parser.add_argument("--cli", default="target/release/ime-cli")
    parser.add_argument("--train", type=Path, required=True)
    parser.add_argument("--heldout", type=Path)
    parser.add_argument("--train-jobs", type=Path, help="已擷取的訓練集 jobs --llm JSONL")
    parser.add_argument("--heldout-jobs", type=Path, help="已擷取的保留集 jobs --llm JSONL")
    parser.add_argument("--harm-cost", type=float, default=2.0, help="一次誤改的代價（預設 2）")
    args = parser.parse_args()
    if not math.isfinite(args.harm_cost) or args.harm_cost < 0:
        parser.error("--harm-cost 必須是有限非負數")
    try:
        train_cases = load_cases(args.train)
        if args.heldout_jobs and not args.heldout:
            parser.error("--heldout-jobs 需要 --heldout")
        heldout_cases = load_cases(args.heldout) if args.heldout else []
        shared = {row.keys for row in train_cases} & {row.keys for row in heldout_cases}
        if shared:
            parser.error(f"訓練集和保留集有 {len(shared)} 組相同的按鍵")
        action = "讀取" if args.train_jobs else "擷取"
        print(f"正在{action}訓練集的首輪模型分數…", flush=True)
        settings, train = collect(args.cli, train_cases, args.train_jobs)
        baseline = settings["cost_weight"], settings["switch_bias"]
        margin = settings["switch_margin"]
        fitted = fit(train, *baseline, margin, args.harm_cost)
        cost_cv = cross_fitted_costs(train_cases, train, baseline, margin, args.harm_cost)
        intercept, weights, prior = fit_probability(train)
        train_scores = probabilities(train, intercept, weights)
        cross_fitted = cross_fitted_proposals(train_cases, train)
        baseline_policy = (*baseline, margin)
        threshold = fit_threshold(train, cross_fitted, args.harm_cost, baseline_policy)
        cv = evaluate_probability(train, cross_fitted, threshold, baseline_policy)
        if heldout_cases:
            action = "讀取" if args.heldout_jobs else "擷取"
            print(f"正在{action}保留集的首輪模型分數…", flush=True)
            heldout_settings, heldout = collect(args.cli, heldout_cases, args.heldout_jobs)
            if heldout_settings != settings:
                parser.error("保留集的基準設定與訓練集不同")
    except (OSError, KeyError, ValueError, subprocess.CalledProcessError) as err:
        parser.exit(1, f"校準失敗：{err}\n")

    print(f"基準 IME_COST_WEIGHT={baseline[0]:g} IME_SWITCH_BIAS={baseline[1]:g}")
    print(f"校準 IME_COST_WEIGHT={fitted[0]:g} IME_SWITCH_BIAS={fitted[1]:g}")
    print(f"成本融合交叉驗證　正確 {cost_cv.correct}/{len(train)}，誤改 {cost_cv.harmed}，修正 {cost_cv.fixed}")
    print(f"候選正確機率門檻 {threshold!r}，截距 {intercept!r}")
    names = ["ΔLM", "Δcost", "模型分差"]
    print("  " + "，".join(f"{name} {w!r}" for name, w in zip(names, weights, strict=True)))
    profile = ",".join(str(value) for value in (threshold, intercept, *weights))
    print(f"IME_CALIBRATION={profile}")
    print(f"訓練集交叉驗證選門檻　正確 {cv.correct}/{len(train)}，誤改 {cv.harmed}，修正 {cv.fixed}")
    report("訓練集", train, baseline, fitted, margin, threshold, train_scores, prior)
    if heldout_cases:
        heldout_scores = probabilities(heldout, intercept, weights)
        report("保留集", heldout, baseline, fitted, margin, threshold, heldout_scores, prior)


if __name__ == "__main__":
    main()
