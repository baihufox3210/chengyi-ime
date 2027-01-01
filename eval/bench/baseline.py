"""Measure accuracy, broken corrections and typing-speed parity on public sets.

Every case is converted three times: without the model, with the model scoring
the finished input (typing faster than it), and with the model finishing after
every key (typing slower). Set the IME_* data variables as for `ime-cli eval`.
"""

import argparse
from concurrent.futures import ThreadPoolExecutor
import hashlib
import os
from pathlib import Path
import re
import subprocess
import sys
import tempfile

ROOT = Path(__file__).resolve().parents[2]
SETS = [
    "eval/*.tsv",
    "eval/boundary/*.tsv",
    "eval/lm/selection.tsv",
    "eval/lm/selection-cursor.tsv",
    "eval/lm/right.tsv",
]
RIGHT = {"eval/boundary/cursor.tsv", "eval/lm/selection-cursor.tsv", "eval/lm/right.tsv"}
TEXTS = {"eval/lm/heldout.txt": 1, "eval/bench/corpora/commonvoice.txt": 5}
MODES = {"decoder": [], "fast": ["--llm"], "slow": ["--llm", "--paced"]}
CHUNK = 100


def failures(log):
    """Failed line number to converted text, and the number of cases."""
    lines = log.splitlines()
    total = re.fullmatch(r"整句正確 \d+/(\d+)（.*）", lines[-1] if lines else "")
    if not total:
        raise ValueError("評估未完成")
    failed = {}
    for i, line in enumerate(lines):
        if line.startswith("✗ "):
            number = int(re.match(r'✗ .*?:(\d+) "', line)[1])
            failed[number] = lines[i + 2].removeprefix("    得到 ")
    return failed, int(total[1])


def compare(decoder, fast, slow=None):
    """Counts for one set, from the failures() of each mode."""
    (dec, total), (quick, _) = decoder, fast
    counts = {
        "cases": total,
        "decoder": total - len(dec),
        "fast": total - len(quick),
        "broken": len(quick.keys() - dec.keys()),
        "fixed": len(dec.keys() - quick.keys()),
    }
    differ = []
    if slow:
        paced = slow[0]
        counts["slow"] = total - len(paced)
        differ = sorted(n for n in quick.keys() | paced.keys() if quick.get(n) != paced.get(n))
        counts["differ"] = len(differ)
    return counts, differ


def run(cli, path, flags):
    result = subprocess.run(
        [cli, "eval", *flags, path], capture_output=True, text=True, check=False
    )
    # Mismatched cases exit with 1 and still report every one of them.
    if result.returncode not in (0, 1):
        raise ValueError(f"{path}：{result.stderr.strip()}")
    return failures(result.stdout)


def chunks(source, directory):
    """Split a long set, keeping its line numbers with blank lines."""
    lines = source.read_text(encoding="utf-8").splitlines()
    for start in range(0, len(lines), CHUNK):
        part = directory / f"{source.stem}-{start}.tsv"
        part.write_text("\n" * start + "\n".join(lines[start : start + CHUNK]) + "\n", encoding="utf-8")
        if any(line.strip() and not line.startswith("#") for line in lines[start : start + CHUNK]):
            yield part


def sets(cli, directory, only):
    for pattern in SETS:
        for path in sorted(ROOT.glob(pattern)):
            yield str(path.relative_to(ROOT)), path
    for name, step in TEXTS.items():
        keys = subprocess.run(
            [cli, "keys"], input=(ROOT / name).read_text(encoding="utf-8"),
            capture_output=True, text=True, check=True,
        ).stdout.splitlines()
        path = directory / f"{Path(name).stem}.tsv"
        path.write_text("\n".join(keys[::step]) + "\n", encoding="utf-8")
        yield name if step == 1 else f"{name} (1/{step})", path


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--cli", default=str(ROOT / "target/release/ime-cli"))
    parser.add_argument("--jobs", type=int, default=max(1, (os.cpu_count() or 1) // 4))
    parser.add_argument("--skip-slow", action="store_true", help="略過逐鍵評分（最花時間）")
    parser.add_argument("only", nargs="*", help="只跑名稱含有這些字串的題庫")
    args = parser.parse_args()
    modes = {k: v for k, v in MODES.items() if not (args.skip_slow and k == "slow")}

    for name in ("IME_LEXICON", "IME_BIGRAM", "IME_UNIGRAM", "IME_ENGLISH", "IME_LLAMA_MODEL"):
        value = os.environ.get(name)
        if not value:
            sys.exit(f"請設定 {name}")
        with open(value, "rb") as data:
            print(f"{hashlib.file_digest(data, 'sha256').hexdigest()}  {name}")

    total = {}
    with tempfile.TemporaryDirectory() as tmp, ThreadPoolExecutor(args.jobs) as pool:
        directory = Path(tmp)
        pending = []
        for name, path in sets(args.cli, directory, args.only):
            if args.only and not any(word in name for word in args.only):
                continue
            right = ["--right"] if name in RIGHT else []
            parts = list(chunks(path, directory))
            pending.append((name, {
                mode: [pool.submit(run, args.cli, str(p), flags + right) for p in parts]
                for mode, flags in modes.items()
            }))
        columns = ["cases", "decoder", "fast", "slow", "broken", "fixed", "differ"]
        columns = [c for c in columns if not (args.skip_slow and c in ("slow", "differ"))]
        print("\t".join(["set", *columns]))
        for name, jobs in pending:
            merged = {}
            for mode, futures in jobs.items():
                failed, cases = {}, 0
                for future in futures:
                    part, count = future.result()
                    failed.update(part)
                    cases += count
                merged[mode] = (failed, cases)
            counts, differ = compare(**merged)
            for key, value in counts.items():
                total[key] = total.get(key, 0) + value
            print("\t".join([name, *(str(counts[c]) for c in columns)]), flush=True)
            if differ:
                print(f"# {name} 快打與慢打不同的行號：{differ}")
    if not total:
        sys.exit("沒有符合的題庫")
    print("\t".join(["total", *(str(total[c]) for c in columns)]))


if __name__ == "__main__":
    main()
