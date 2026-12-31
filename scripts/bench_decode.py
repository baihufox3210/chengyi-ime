"""Compare two Linux ime-cli release builds with the same IME_* environment.

Run from the project root with IME_LEXICON and IME_BIGRAM set:
    taskset -c 2 python3 scripts/bench_decode.py /tmp/old target/release/ime-cli
"""

import argparse
import os
from pathlib import Path
from statistics import median
import subprocess
import tempfile
import time


def measure(binary: str, keys: bytes, lexicon: str | None):
    with tempfile.TemporaryFile() as output:
        start = time.perf_counter()
        with subprocess.Popen(
            [binary, "decode"], stdin=subprocess.PIPE, stdout=output,
            env=dict(os.environ, IME_LEXICON=lexicon) if lexicon else None,
        ) as child:
            proc = Path("/proc") / str(child.pid)

            def wait_for_input():
                # A regular file for stdout leaves stdin as the only pipe.
                while "pipe" not in (proc / "wchan").read_text():
                    if child.poll() is not None or time.perf_counter() - start > 60:
                        child.kill()
                        raise RuntimeError(f"Cannot observe {binary} waiting for stdin")
                    time.sleep(0.0002)
                return time.perf_counter()

            def memory():
                stats = (proc / "smaps_rollup").read_text()
                return tuple(int(stats.split(key)[1].split()[0]) / 1024
                             for key in ("Rss:", "Anonymous:"))

            load = wait_for_input() - start
            idle, idle_anon = memory()
            assert child.stdin is not None
            begin = time.perf_counter()
            child.stdin.write(keys)
            child.stdin.flush()
            elapsed = wait_for_input() - begin
            active, active_anon = memory()
            child.stdin.close()
            if child.wait() != 0:
                raise RuntimeError(f"{binary} failed")
        output.seek(0)
        return (load * 1000, idle, elapsed * 1000, active, idle_anon, active_anon), output.read()


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("binaries", nargs=2)
    parser.add_argument("--lexicons", nargs=2, default=(None, None),
                        help="Override IME_LEXICON for each binary")
    args = parser.parse_args()
    keys = b"".join(
        line.split(b"\t", 1)[0] + b"\n"
        for path in sorted(Path("eval").glob("*.tsv"))
        for line in path.read_bytes().splitlines()
        if not line.startswith(b"#") and b"\t" in line
    )
    if not keys:
        parser.error("No eval/*.tsv inputs")
    print(len(keys.splitlines()), "inputs")
    samples = [[], []]
    reference = None
    for index in [0, 1, 1, 0] * 4:
        stats, output = measure(args.binaries[index], keys, args.lexicons[index])
        if reference is None:
            reference = output
        if not output or reference != output:
            raise RuntimeError("Empty or inconsistent decode output")
        samples[index].append(stats)
    print("Median startup ms, idle RSS MiB, decode ms, final RSS MiB, idle/final anonymous MiB")
    for binary, rows in zip(args.binaries, samples):
        print(binary, *(round(median(column), 3) for column in zip(*rows)))


if __name__ == "__main__":
    main()
