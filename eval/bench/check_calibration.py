"""Compare complete ime-cli eval logs without rerunning model inference."""

import argparse
from pathlib import Path
import re
import sys

from compare import mcnemar


def misses(log, cases, source):
    lines = log.splitlines()
    total = re.fullmatch(r"整句正確 (\d+)/(\d+)（.*）", lines[-1] if lines else "")
    if not total or int(total[2]) != len(cases):
        raise ValueError(f"{source} 的評估未完成或總數不符")
    failed = set()
    for i, line in enumerate(lines):
        if not line.startswith("✗ "):
            continue
        match = re.match(r'^✗ .*?:(\d+) "', line)
        number = int(match[1]) if match else None
        if number not in cases or number in failed or i + 2 >= len(lines):
            raise ValueError(f"{source} 有無效的錯題編號")
        if lines[i + 1] != cases[number] or not lines[i + 2].startswith("    得到 "):
            raise ValueError(f"{source} 第 {number} 題的期望文字與題庫不符")
        failed.add(number)
    if len(failed) + int(total[1]) != len(cases):
        raise ValueError(f"{source} 的錯題數與總分不符")
    return failed


def expected(tsv):
    cases = {}
    for i, line in enumerate(tsv.splitlines(), 1):
        if not line.strip() or line.lstrip().startswith("#"):
            continue
        _, gold, *rest = line.split("\t")
        context, *alts = rest or [""]
        answers = "] 或 [".join([gold, *filter(None, alts)])
        cases[i] = f"    期望 {context}[{answers}]"
    if not cases:
        raise ValueError("題庫為空")
    return cases


def correction_summary(total, decoder, model):
    correct = total - len(decoder)
    broken = len(model - decoder)
    changes = f"模型修正 {len(decoder - model)} 句"
    if not correct:
        return f"{changes}，無原本正確的句子"
    return f"{changes}，誤改 {broken}/{correct} 句（{broken / correct:.2%}）"


def main():
    parser = argparse.ArgumentParser(description="比較同一份題庫的完整重排結果，請使用同一份未修改的 TSV")
    parser.add_argument("cases", type=Path)
    parser.add_argument("decoder", type=Path)
    parser.add_argument("baseline", type=Path)
    parser.add_argument("profiles", type=Path, nargs="*")
    args = parser.parse_args()
    try:
        cases = expected(args.cases.read_text(encoding="utf-8"))

        def load(path):
            return misses(path.read_text(encoding="utf-8"), cases, path)

        decoder = load(args.decoder)
        baseline = load(args.baseline)
        if not args.profiles:
            print(correction_summary(len(cases), decoder, baseline))
            return
        for path in [args.baseline, *args.profiles]:
            errors = baseline if path == args.baseline else load(path)
            lost, gained, p = mcnemar([i not in baseline for i in cases], [i not in errors for i in cases])
            print(f"{path.name}  正確 {len(cases)-len(errors)}/{len(cases)}  "
                  f"誤改 {len(errors-decoder)}  修正 {len(decoder-errors)}  "
                  f"相較基準新增正確 {gained}  退步 {lost}  配對 p={p:.4g}")
    except (OSError, ValueError) as error:
        sys.exit(str(error))


if __name__ == "__main__":
    main()
