"""Compare Linux daemon CPU use, key latency and corrections on an eval TSV.

Example after building the release daemon and ime-client-ffi latency client:
python scripts/bench_typing.py cases.tsv --threads 2 4 --interval 40
The JSON output includes timings and counts only. No input history is used.
"""

import argparse
import json
import math
import os
from pathlib import Path
import re
import statistics
import subprocess
import tempfile
import time


def cpu_seconds(pid):
    stat = (Path("/proc") / str(pid) / "stat").read_text()
    return sum(map(int, stat.rsplit(")", 1)[1].split()[11:13])) / os.sysconf("SC_CLK_TCK")


def summary(ms):
    if not ms:
        return {"n": 0}
    return dict(n=len(ms), mean=round(statistics.mean(ms), 3),
                median=round(statistics.median(ms), 3),
                p95=sorted(ms)[math.ceil(len(ms) * .95) - 1])


def measure(args, threads, rows):
    with tempfile.TemporaryDirectory() as home:
        endpoint = home + "/ime.sock"
        log = Path(home) / "daemon.log"
        env = dict(PATH=os.environ["PATH"], HOME=home, XDG_RUNTIME_DIR=home,
                   XDG_DATA_DIRS=str(args.data.resolve()), LANG="C.UTF-8",
                   IME_LLM_TIMING="1", IME_LLAMA_BRANCHES=str(args.branches))
        cmd = [args.daemon, "--endpoint", endpoint, "--no-history", "--llm-idle", "0",
               "--llm-threads", threads, "--model", args.data / "chengyi-ime/models/model.gguf"]
        with log.open("w") as output:
            daemon = subprocess.Popen(cmd, env=env, stderr=output)
        try:
            deadline = time.monotonic() + 30
            while "model.gguf（CPU）" not in log.read_text():
                if daemon.poll() is not None or time.monotonic() >= deadline:
                    raise RuntimeError("CPU model did not load: " + log.read_text()[-500:])
                time.sleep(.05)
            time.sleep(.1)
            start = cpu_seconds(daemon.pid)
            samples = subprocess.check_output(
                [args.client, endpoint, "1", "--tsv", str(args.interval)],
                env=env, input="\n".join(rows) + "\n", text=True,
                timeout=30 + 5 * len(rows) + sum(map(len, rows)) * args.interval / 1000)
            cpu = cpu_seconds(daemon.pid) - start
        finally:
            daemon.terminate()
            try:
                daemon.wait(timeout=10)
            except subprocess.TimeoutExpired:
                daemon.kill()
                daemon.wait()
        timing = log.read_text()
    return summarize(args, threads, rows, samples, timing, cpu)


def summarize(args, threads, rows, samples, timing, cpu):
    keys, updates, correct = [], [], 0
    multiple = 0
    count = 0
    for line in samples.splitlines():
        kind, index, us, *rest = line.split("\t")
        if kind == "key":
            keys.append(int(us) / 1000)
        elif kind == "update":
            if int(index) != count:
                raise ValueError("Unexpected case order")
            count += 1
            fields = rows[int(index)].split("\t")
            correct += rest[1] == fields[1] or rest[1] in filter(None, fields[3:])
            multiple += us != rest[0]
            if us != "-":
                updates.append(int(us) / 1000)
    if count != len(rows) or len(keys) != sum(len(r.split("\t")[0]) for r in rows):
        raise ValueError("Incomplete IPC samples")
    stages = {stage: summary([float(v) for v in re.findall(
        r"\[ime-llm\] " + stage + r" ([.0-9]+) ms", timing)])
        for stage in ("prepare", "rerank", "ghost")}
    return dict(threads=threads, branches=args.branches, interval_ms=args.interval,
                cpu_seconds=round(cpu, 3), correct=correct, cases=count,
                multiple_updates=multiple, cancelled=timing.count("cancelled during inference"),
                key_ms=summary(keys), update_ms=summary(updates), stages_ms=stages)


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("tsv", type=Path)
    parser.add_argument("--client", type=Path, default=Path("target/release/examples/latency"))
    parser.add_argument("--daemon", type=Path, default=Path("target/release/chengyi-ime-daemon"))
    parser.add_argument("--data", type=Path, default=Path("/usr/share"))
    parser.add_argument("--threads", nargs="+", default=["2", "4"])
    parser.add_argument("--branches", type=int, choices=range(1, 8), default=7)
    parser.add_argument("--interval", type=int, default=0)
    args = parser.parse_args()
    rows = [r for r in args.tsv.read_text().splitlines() if r and not r.startswith("#")]
    if not rows or args.interval < 0 or any(not r.split("\t")[0] or "\t" not in r for r in rows):
        parser.error("Expected keys and target text in each TSV row and a nonnegative interval")
    for threads in args.threads:
        print(json.dumps(measure(args, threads, rows)), flush=True)


if __name__ == "__main__":
    main()
