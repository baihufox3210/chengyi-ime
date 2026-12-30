#!/usr/bin/env python3
"""Compare sentence-weighted pairwise ranking against first-pass calibration."""

import argparse
import math
from pathlib import Path
import unicodedata

from calibrate import (
    collect,
    cross_fitted_proposals,
    evaluate,
    evaluate_probability,
    fit_probability,
    fit_threshold,
    grouped_folds,
    load_cases,
    probabilities,
    proposals,
    sigmoid,
)


FEATURE_NAMES = ("ΔLM", "Δcost", "模型分差", "替代候選")
HARD_NEGATIVES = 3


def dot(weights, features):
    return sum(weight * value for weight, value in zip(weights, features, strict=True))


def rank_features(row):
    default = (0.0, 0.0, -max(item.delta_lm for item in row.candidates), 0.0)
    alternatives = [(*item.features(), 1.0) for item in row.candidates]
    return [default, *alternatives]


def training_pairs(row, baseline):
    if row.fallback or not row.candidates:
        return 0, []
    labels = [row.default_correct, *(item.correct for item in row.candidates)]
    positive = [i for i, label in enumerate(labels) if label]
    negative = [i for i, label in enumerate(labels) if not label]
    available = len(positive) * len(negative)
    if not available:
        return 0, []
    features = rank_features(row)
    cost_weight, switch_bias, _ = baseline
    fusion_weights = (1.0, -cost_weight, 0.0, -switch_bias)
    hardest = sorted(negative, key=lambda index: -dot(fusion_weights, features[index]))
    selected = hardest[:HARD_NEGATIVES]
    if not row.default_correct and 0 not in selected:
        selected.append(0)
    return available, [
        tuple(a - b for a, b in zip(features[i], features[j], strict=True))
        for i in positive
        for j in selected
    ]


def fit_ranker(pair_groups):
    groups = [pairs for pairs in pair_groups if pairs]
    if not groups:
        raise ValueError("分組訓練集沒有可用的正負候選對")
    training = [(pair, 1.0 / len(pairs)) for pairs in groups for pair in pairs]
    # Each sentence contributes the same total loss. Scale differences without centering
    # so that a zero difference always scores zero.
    scales = [
        math.sqrt(sum(weight * pair[i] ** 2 for pair, weight in training) / len(groups)) or 1.0
        for i in range(len(FEATURE_NAMES))
    ]
    training = [
        (tuple(value / scale for value, scale in zip(pair, scales, strict=True)), weight)
        for pair, weight in training
    ]
    weights = [0.0] * len(scales)
    for _ in range(160):
        gradient = [0.0] * len(scales)
        for pair, sentence_weight in training:
            error = -sigmoid(-dot(weights, pair)) * sentence_weight
            for i, value in enumerate(pair):
                gradient[i] += error * value
        weights = [
            weight - 0.5 * (change / len(groups) + 0.01 * weight)
            for weight, change in zip(weights, gradient, strict=True)
        ]
    return tuple(weight / scale for weight, scale in zip(weights, scales, strict=True))


def rank_proposals(examples, weights):
    choices = []
    for row in examples:
        if row.fallback or not row.candidates:
            choices.append((0.0, None))
            continue
        default, *alternatives = rank_features(row)
        margin, index = max(
            (dot(weights, features) - dot(weights, default), i)
            for i, features in enumerate(alternatives)
        )
        choices.append((sigmoid(margin), row.candidates[index]) if margin > 0 else (0.0, None))
    return choices


def cross_fitted_rank_proposals(folds, examples, pairs):
    choices = [(0.0, None)] * len(examples)
    for fold in folds:
        validation = set(fold)
        weights = fit_ranker(group for i, group in enumerate(pairs) if i not in validation)
        fold_choices = rank_proposals([examples[i] for i in fold], weights)
        for i, choice in zip(fold, fold_choices, strict=True):
            choices[i] = choice
    return choices


def normalized(text):
    return "".join(
        ch for ch in unicodedata.normalize("NFKC", text).casefold()
        if unicodedata.category(ch)[0] in "LN"
    )


def check_split(train, heldout):
    shared_keys = {row.keys for row in train} & {row.keys for row in heldout}
    train_gold = {normalized(gold) for row in train for gold in row.expected}
    heldout_gold = {normalized(gold) for row in heldout for gold in row.expected}
    shared_gold = (train_gold & heldout_gold) - {""}
    if shared_keys or shared_gold:
        raise ValueError(
            f"訓練集和保留集重疊：{len(shared_keys)} 組按鍵、{len(shared_gold)} 組正規化答案"
        )


def report(title, examples, baseline, score_choices, rank_choices, thresholds, harm_cost):
    defaults = sum(row.default_correct for row in examples)
    misses = len(examples) - defaults
    recoverable = sum(not row.default_correct and row.can_correct for row in examples)
    print(f"{title}　原解碼 {defaults}/{len(examples)}，錯句候選有正解 {recoverable}/{misses}")
    results = (
        ("既有融合", evaluate(examples, *baseline)),
        ("機率校準", evaluate_probability(examples, score_choices, thresholds[0], baseline)),
        ("對比排序", evaluate_probability(examples, rank_choices, thresholds[1], baseline)),
    )
    for label, result in results:
        print(
            f"  {label}　正確 {result.correct}/{len(examples)}，"
            f"修正 {result.fixed}/{misses}，誤改 {result.harmed}/{defaults}，"
            f"改成另一個錯誤 {result.wrong_to_wrong}/{misses}，效用 {result.utility(harm_cost)[0]:g}"
        )


def main():
    parser = argparse.ArgumentParser(description="以快取候選比較首輪對比排序與機率校準")
    parser.add_argument("--train", type=Path, required=True)
    parser.add_argument("--train-jobs", type=Path, required=True)
    parser.add_argument("--heldout", type=Path)
    parser.add_argument("--heldout-jobs", type=Path)
    parser.add_argument("--harm-cost", type=float, default=2.0, help="一次誤改的代價（預設 2）")
    args = parser.parse_args()
    if bool(args.heldout) != bool(args.heldout_jobs):
        parser.error("--heldout 和 --heldout-jobs 必須一起提供")
    if not math.isfinite(args.harm_cost) or args.harm_cost < 0:
        parser.error("--harm-cost 必須是有限非負數")

    try:
        train_cases = load_cases(args.train)
        heldout_cases = load_cases(args.heldout) if args.heldout else []
        check_split(train_cases, heldout_cases)
        settings, train = collect(None, train_cases, args.train_jobs)
        baseline = settings["cost_weight"], settings["switch_bias"], settings["switch_margin"]
        folds = grouped_folds(train_cases)
        if len(folds) < 2:
            raise ValueError("交叉驗證至少需要兩組按鍵")
        counts, pairs = zip(*(training_pairs(row, baseline) for row in train), strict=True)
        score_cv = cross_fitted_proposals(train_cases, train)
        rank_cv = cross_fitted_rank_proposals(folds, train, pairs)
        thresholds = tuple(
            fit_threshold(train, choices, args.harm_cost, baseline)
            for choices in (score_cv, rank_cv)
        )
        weights = fit_ranker(pairs)
        if heldout_cases:
            heldout_settings, heldout = collect(None, heldout_cases, args.heldout_jobs)
            if heldout_settings != settings:
                raise ValueError("保留集的基準設定與訓練集不同")
            intercept, calibration, _ = fit_probability(train)
            score_test = proposals(heldout, probabilities(heldout, intercept, calibration))
            rank_test = rank_proposals(heldout, weights)
    except (OSError, KeyError, ValueError) as err:
        parser.exit(1, f"對比實驗失敗：{err}\n")

    print(f"訓練集 {len(train)} 句，{len(folds)} 折，按鍵分組，誤改代價 {args.harm_cost:g}")
    print(f"  {sum(bool(group) for group in pairs)} 句有正負對，可用 {sum(counts)} 對，抽取 {sum(map(len, pairs))} 對")
    print(f"切換門檻　機率校準 {thresholds[0]:g}，對比排序 {thresholds[1]:g}")
    print("對比權重　" + "，".join(
        f"{name} {weight:.8g}" for name, weight in zip(FEATURE_NAMES, weights, strict=True)
    ))
    report("逐折開發預測（用於選門檻）", train, baseline, score_cv, rank_cv, thresholds, args.harm_cost)
    if heldout_cases:
        report("保留集（門檻固定）", heldout, baseline, score_test, rank_test, thresholds, args.harm_cost)


if __name__ == "__main__":
    main()
