"""Summarize IME_KEY_TIMING records from a single ime-cli replay."""

import argparse
import math
import re
import sys

RECORD = re.compile(r"\[ime-key\] ctx=(\d+) key=(\d+) handle_us=(\d+) total_us=(\d+)")


def samples(lines, warmup):
    contexts = set()
    for line in lines:
        match = RECORD.fullmatch(line.strip())
        if not match:
            continue
        ctx, _, handle, total = map(int, match.groups())
        contexts.add(ctx)
        if len(contexts) > warmup:
            yield handle, total


def percentiles(values):
    """Nearest-rank percentiles in milliseconds."""
    ordered = sorted(values)
    return [ordered[math.ceil(len(ordered) * q / 100) - 1] / 1000 for q in (50, 95, 99, 100)]


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--warmup", type=int, default=0, help="略過前 N 題")
    args = parser.parse_args()
    if args.warmup < 0:
        parser.error("暖機題數必須為非負數")
    rows = list(samples(sys.stdin, args.warmup))
    if not rows:
        parser.error("沒有可統計的按鍵計時資料")
    print("stage\tkeys\tp50_ms\tp95_ms\tp99_ms\tmax_ms")
    for name, column in zip(("handle", "total"), zip(*rows)):
        print(name, len(column), *(f"{v:.3f}" for v in percentiles(column)), sep="\t")


if __name__ == "__main__":
    main()
