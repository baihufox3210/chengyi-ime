"""Compare decoder accuracy and model output under reproducible typing schedules."""

import argparse
from concurrent.futures import ThreadPoolExecutor
import hashlib
import json
import os
from pathlib import Path
import subprocess
import sys
import tempfile

ROOT = Path(__file__).resolve().parents[2]
SETS = ["eval/*.tsv", "eval/boundary/*.tsv", "eval/lm/*.tsv"]
RIGHT = {"eval/boundary/cursor.tsv", "eval/lm/selection-cursor.tsv",
         "eval/lm/right.tsv", "eval/lm/cursor-pairs.tsv"}
TEXTS = {"eval/lm/heldout.txt": 1, "eval/bench/corpora/commonvoice.txt": 5}
MIXED = ("2", "5", "tone", "random")


def count_returns(screens):
    """Count each return to a previously displayed Han character at its offset."""
    returns = 0
    seen = {}
    last = {}
    for screen in screens:
        for i, char in enumerate(screen):
            if not '一' <= char <= '鿿':
                continue
            history = seen.setdefault(i, set())
            if char in history and last[i] != char:
                returns += 1
            history.add(char)
            last[i] = char
    return returns


def oscillates(screens):
    return count_returns(screens) > 0


def parse(log, expected):
    rows = {}
    for line in log.split('\n'):
        if not line:
            continue
        row = json.loads(line)
        number = row["line"]
        if number in rows or row["expected"] != expected.get(number):
            raise ValueError(f"重複或不符的題目：{number}")
        rows[number] = row
    if not rows or rows.keys() != expected.keys():
        raise ValueError("評估未完成")
    return rows


def compare(results):
    decoder, fast = results["decoder"], results["fast"]
    if any(rows.keys() != decoder.keys() for rows in results.values()):
        raise ValueError("各模式題目不同")
    counts = {"cases": len(decoder)}
    differences = {}
    for mode, rows in results.items():
        counts[mode] = sum(row["correct"] for row in rows.values())
        if mode not in ("decoder", "fast"):
            differences[mode] = [n for n in fast if fast[n]["actual"] != rows[n]["actual"]]
    counts["broken"] = sum(decoder[n]["correct"] and not fast[n]["correct"] for n in fast)
    counts["fixed"] = sum(not decoder[n]["correct"] and fast[n]["correct"] for n in fast)
    counts["chars"] = sum(len(row["expected"]) for row in fast.values())
    counts["edits"] = sum(row["edits"] for row in fast.values())
    if differences:
        counts["differ"] = len(set().union(*differences.values()))
    if "slow" in results:
        returns = [count_returns(r["screens"]) for r in results["slow"].values()]
        counts["oscillating"] = sum(n > 0 for n in returns)
        counts["returns"] = sum(returns)
    return counts, differences


def run(cli, path, flags, expected):
    result = subprocess.run(
        [cli, "eval", "--jsonl", *flags, path], capture_output=True, text=True, check=False
    )
    if result.returncode not in (0, 1):
        raise ValueError(f"{path}：{result.stderr.strip()}")
    try:
        rows = parse(result.stdout, expected)
    except ValueError as exc:
        raise ValueError(f"{path} {flags}：{exc} {result.stderr.strip()}") from exc
    if result.returncode != int(any(not r["correct"] for r in rows.values())):
        raise ValueError(f"{path}：評估狀態不符 {result.stderr.strip()}")
    return rows


def sets(cli, directory, only):
    def selected(name):
        return not only or any(word in name for word in only)

    for pattern in SETS:
        for path in sorted(ROOT.glob(pattern)):
            name = str(path.relative_to(ROOT))
            if selected(name):
                yield name, path
    for name, step in TEXTS.items():
        label = name if step == 1 else f"{name} (1/{step})"
        if not selected(label):
            continue
        keys = subprocess.run(
            [cli, "keys"], input=(ROOT / name).read_text(encoding="utf-8"),
            capture_output=True, text=True, check=True,
        ).stdout.splitlines()
        path = directory / f"{Path(name).stem}.tsv"
        path.write_text("\n".join(keys[::step]) + "\n", encoding="utf-8")
        yield label, path


def changes(before, after):
    """Compare only identical inputs, data and schedules."""
    if before["data"] != after["data"] or before["sets"].keys() != after["sets"].keys():
        raise ValueError("詞庫、模型或題庫清單不同")
    totals = before["total"].copy()
    for name, new in after["sets"].items():
        old = before["sets"][name]
        keys = set(old["counts"])
        # Older reports contain the screens needed to recover this metric.
        if "returns" in new["counts"] and "returns" not in keys and "oscillating" in keys:
            rows = old.get("results", {}).get("slow")
            if rows is None:
                raise ValueError(f"{name} 缺少逐鍵畫面")
            totals["returns"] = totals.get("returns", 0) + sum(
                count_returns(r["screens"]) for r in rows.values()
            )
            keys.add("returns")
        if old["sha256"] != new["sha256"] or keys != new["counts"].keys():
            raise ValueError(f"{name} 按鍵、題目或排程不同")
    return {k: v - totals[k] for k, v in after["total"].items()}


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--cli", default=str(ROOT / "target/release/ime-cli"))
    parser.add_argument("--jobs", type=int, default=min(2, max(1, (os.cpu_count() or 1) // 4)))
    parser.add_argument("--skip-slow", action="store_true", help="略過逐鍵評分")
    parser.add_argument("--mixed", action="store_true", help="加測每兩鍵、五鍵、聲調鍵及固定亂數")
    parser.add_argument("--report", type=Path, help="儲存逐題結果與統計 JSON")
    parser.add_argument("only", nargs="*", help="只跑名稱含有這些字串的題庫")
    parser.add_argument("--against", type=Path, help="比對同一組輸入的舊報告")
    args = parser.parse_args()
    previous = json.loads(args.against.read_text(encoding="utf-8")) if args.against else None
    if args.jobs < 1:
        parser.error("--jobs 必須大於零")
    modes = {"decoder": [], "fast": ["--llm"]}
    if not args.skip_slow:
        modes["slow"] = ["--llm", "--paced"]
    if args.mixed:
        modes.update({s: ["--llm", "--schedule", s] for s in MIXED})

    hashes = {}
    for name in ("IME_LEXICON", "IME_BIGRAM", "IME_UNIGRAM", "IME_ENGLISH", "IME_LLAMA_MODEL"):
        value = os.environ.get(name)
        if not value:
            sys.exit(f"請設定 {name}")
        with open(value, "rb") as data:
            hashes[name] = hashlib.file_digest(data, "sha256").hexdigest()
            print(f"{hashes[name]}  {name}")

    total, reports = {}, {}
    with tempfile.TemporaryDirectory() as tmp, ThreadPoolExecutor(args.jobs) as pool:
        for name, path in sets(args.cli, Path(tmp), args.only):
            right = ["--right"] if name in RIGHT else []
            source = path.read_text(encoding="utf-8")
            expected = {i: line.split("\t")[1] for i, line in enumerate(source.split("\n"), 1)
                        if line.strip() and not line.lstrip().startswith("#")}
            jobs = {mode: pool.submit(run, args.cli, path, flags + right, expected)
                    for mode, flags in modes.items()}
            results = {k: f.result() for k, f in jobs.items()}
            counts, differences = compare(results)
            if not total:
                print("set", *counts, sep="\t")
            for key, value in counts.items():
                total[key] = total.get(key, 0) + value
            print(name, *counts.values(), sep="\t", flush=True)
            for mode, lines in differences.items():
                if lines:
                    print(f"# {name} fast / {mode} 不同的行號：{lines}")
            if args.report or args.against:
                report = dict(sha256=hashlib.sha256(source.encode()).hexdigest(),
                              counts=counts, differences=differences)
                if args.report:
                    report["results"] = results
                reports[name] = report
    if not total:
        sys.exit("沒有符合的題庫")
    print("total", *total.values(), sep="\t")
    report = dict(data=hashes, sets=reports, total=total)
    if previous is not None:
        delta = changes(previous, report)
        print("delta", *(f"{v:+d}" for v in delta.values()), sep="\t")
        report["delta"] = delta
    if args.report:
        args.report.write_text(json.dumps(report, ensure_ascii=False) + "\n", encoding="utf-8")


if __name__ == "__main__":
    main()
