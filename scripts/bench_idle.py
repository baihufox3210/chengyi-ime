"""Linux daemon idle RSS and synchronous key latency with synthetic IPC input.

Build the release daemon and ime-client-ffi example memory_input first.
Pass the directory containing chengyi-ime/ as the data root. Each run gets
a private home. Only these short-lived benchmark daemons use --no-harden.
"""

import argparse
import json
import os
from pathlib import Path
import subprocess
import tempfile
import time


def memory(pid):
    root = Path("/proc") / str(pid)
    fields = {}
    for line in (root / "smaps_rollup").read_text().splitlines():
        key, _, value = line.partition(":")
        if key in ("Rss", "Pss", "Anonymous"):
            fields[key] = int(value.split()[0])
    files = ("bigram.bin", "lexicon.bin", "model.gguf")
    fields.update(dict.fromkeys(files, 0))
    name = ""
    for line in (root / "smaps").read_text().splitlines():
        if "-" in line.split()[0]:
            name = Path(line.split()[-1]).name
        elif name in files and line.startswith("Rss:"):
            fields[name] += int(line.split()[1])
    return fields


def run(binary, args, keys):
    with tempfile.TemporaryDirectory() as home:
        endpoint = home + "/ime.sock"
        env = dict(PATH=os.environ["PATH"], HOME=home, XDG_RUNTIME_DIR=home,
                   XDG_DATA_DIRS=str(args.data.resolve()), LANG="C.UTF-8")
        cmd = [binary, "--endpoint", endpoint, "--no-harden", "--llm-idle", str(args.idle)]
        if args.timing:
            env["IME_LLM_TIMING"] = "1"
        if args.threads is not None:
            cmd.extend(["--llm-threads", str(args.threads)])
        if args.no_llm:
            cmd.append("--no-llm")
        started = time.monotonic_ns()
        daemon = subprocess.Popen(cmd, env=env)
        try:
            for _ in range(5000):
                if Path(endpoint).exists():
                    break
                if daemon.poll() is not None:
                    raise RuntimeError("Daemon exited before binding")
                time.sleep(0.001)
            else:
                raise TimeoutError("Daemon startup timed out")
            bound_ms = (time.monotonic_ns() - started) / 1e6

            def drive(raw, pause=args.pause_ms):
                output = subprocess.check_output(
                    ["target/release/examples/memory_input", endpoint, str(pause)],
                    env=env, input=raw, timeout=60,
                )
                return list(map(int, output.splitlines()))

            first = drive(b"s\n", 0)[0]
            first_ms = (time.monotonic_ns() - started) / 1e6
            time.sleep(0.35)
            result = dict(binary=binary, bound_ms=bound_ms, first_us=first, first_probe_ms=first_ms,
                          ready=memory(daemon.pid), keys_us=drive(keys))
            time.sleep(0.25)
            result["active"] = memory(daemon.pid)
            # Process CPU time includes startup and background work through
            # the active snapshot. The comm field can contain spaces.
            stat = (Path("/proc") / str(daemon.pid) / "stat").read_text()
            ticks = sum(map(int, stat.rsplit(")", 1)[1].split()[11:13]))
            result["cpu_seconds"] = ticks / os.sysconf("SC_CLK_TCK")
            result["wakes"] = []
            for _ in range(args.wakes):
                time.sleep((args.idle or 2) + 0.4)
                idle = memory(daemon.pid)
                stat = (Path("/proc") / str(daemon.pid) / "stat").read_text()
                now = sum(map(int, stat.rsplit(")", 1)[1].split()[11:13]))
                idle_cpu = (now - ticks) / os.sysconf("SC_CLK_TCK")
                times = drive(b"ji394su3\n")
                time.sleep(0.45)
                result["wakes"].append(dict(idle=idle, idle_cpu_seconds=idle_cpu,
                                            keys_us=times, wake=memory(daemon.pid)))
                stat = (Path("/proc") / str(daemon.pid) / "stat").read_text()
                ticks = sum(map(int, stat.rsplit(")", 1)[1].split()[11:13]))
            print(json.dumps(result), flush=True)
        finally:
            daemon.terminate()
            daemon.wait(timeout=5)


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("data", type=Path)
    parser.add_argument("binaries", nargs="+")
    parser.add_argument("--idle", type=int, default=2)
    parser.add_argument("--sentences", type=int, default=100)
    parser.add_argument("--pause-ms", default="45", help="pause after each sentence, or a comma-separated cycle")
    parser.add_argument("--wakes", type=int, default=3)
    parser.add_argument("--no-llm", action="store_true")
    parser.add_argument("--threads", help="override daemon model threads")
    parser.add_argument("--timing", action="store_true", help="log inference stages to stderr")
    args = parser.parse_args()
    if not all(p.isascii() and p.isdigit() for p in args.pause_ms.split(",")) or args.sentences < 1:
        parser.error("Use a nonnegative pause and a positive sentence count")
    keys = [row.split(b"\t", 1)[0] for path in sorted(Path("eval").glob("*.tsv"))
            for row in path.read_bytes().splitlines()
            if b"\t" in row and not row.startswith(b"#")]
    if not keys:
        parser.error("Run from the project root")
    for binary in args.binaries:
        run(binary, args, b"\n".join(keys[::14][:args.sentences]) + b"\n")


if __name__ == "__main__":
    main()
