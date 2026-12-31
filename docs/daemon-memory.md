# Linux daemon memory study

## Irregular input in automatic thread mode

If two consecutive qualifying pauses differ by more than 20% of the earlier pause, the daemon stops predicting the next key. It uses up to two inference threads for the first 180 ms of quiet, three until 450 ms, then four. Three consecutive comparisons within tolerance restore the regular policy. A new mismatch restarts recovery. A gap over 1,200 ms clears the history. Keys closer than 32 ms still reset the quiet timer but do not contribute a sample. Fixed thread counts are unaffected.

This follow-up compares the previous predictive policy with the new recovery behavior on the same four-CPU Linux host and Q4_K_M model. Each workload used four fresh processes with 40 sentences and one idle wake per process. The order was old/new/new/old, reversed for the random sample. Each pair below is previous → new. Latencies pool 1,658 synchronous keys per version per workload. CPU seconds and memory are means per process. Rerank and ghost times include interrupted attempts, and the number of attempts reaching each stage can change.

| Pause | Key p95 ms | Key p99 ms | CPU s | Active RSS MiB | Anonymous MiB | Idle RSS MiB | Rerank ms | Ghost ms |
| --- | --- | --- | --- | --- | --- | --- | --- | --- |
| Mixed | 0.477 → 0.400 | 1.003 → 0.697 | 7.84 → 7.04 | 113.58 → 113.05 | 34.85 → 34.34 | 22.30 → 22.76 | 59.25 → 65.27 | 19.66 → 22.63 |
| Alternating | 0.534 → 0.393 | 1.560 → 1.059 | 6.89 → 5.95 | 113.56 → 113.49 | 34.87 → 34.80 | 23.13 → 23.20 | 53.59 → 59.17 | 19.51 → 20.77 |
| Random | 0.590 → 0.400 | 1.714 → 0.717 | 7.80 → 6.64 | 112.96 → 112.29 | 34.22 → 33.60 | 22.30 → 21.64 | 62.17 → 61.85 | 22.59 → 20.26 |
| 150 ms control | 0.374 → 0.380 | 0.948 → 0.911 | 8.27 → 8.39 | 112.39 → 112.34 | 33.64 → 33.62 | 21.73 → 21.46 | 68.00 → 70.01 | 21.10 → 20.92 |

Pooling the three irregular workloads gives 4,974 keys per version. Key p95 fell from 0.509 to 0.398 ms and p99 from 1.462 to 0.757 ms. CPU time averaged 7.51 versus 6.55 seconds. Active RSS averaged 113.37 versus 112.94 MiB, with no change to allocated model buffers. Reranks averaged 58.34 versus 62.16 ms (238 versus 235 attempts) and ghost attempts 20.60 versus 21.22 ms (163 versus 152 attempts). The results favor synchronous typing latency at the cost of slower background processing. These synthetic pauses occur between sentences, with only two runs per version per pattern.

Use the mixed command below for the first row. For the second and third rows substitute these respective pause lists. Reverse the binary order for the third row.

```text
220,38,125,70,310,55,180,90,42,250,60,130,85,175,50,400,115,36,160,80
92,47,175,160,149,106,87,79,251,51,50,82,146,154,293,48,136,249,147,264,177,38,116,251,209,177,114,145,207,87,82,229,84,218,211,170,57,270,98,228
```

## Previous timing changes for automatic inference threads

The daemon normally promotes from two to three threads after 50 ms and to four after 150 ms. It ignores intervals shorter than 32 ms when estimating pauses, but every key restarts the quiet timer. If the last two qualifying gaps differ by at most 20% of the earlier one, their mean predicts the next pause. A gap over 1,200 ms clears the estimate. Only timing values are retained. All clients share the estimate.

For a predicted pause of at least 350 ms, the limits rise after 24 and 96 ms. From 30 ms before the predicted key through 40 ms after it, the limit falls back to two. If the key does not arrive, the next decode resumes the appropriate level. These are heuristic thresholds. Changes occur between graphs, with no timer thread or extra model allocation. The fixed two-thread default is unchanged.

The previous 50/150 ms policy and the new one ran with the same model and four available CPUs, in old/new/new/old order per workload. Each version ran twice with a fresh home and one idle wake. The 45 and 150 ms runs used 100 sentences each, the 700 ms runs used 20 and the mixed runs used 40. All characters in each sentence were sent back-to-back. The mixed test cycles through ten synthetic pauses. Real users may have different rhythms. Compare results within each row. All pairs show previous → new.

| Pause | Key p95 ms | Key p99 ms | CPU s | Active RSS MiB | Anonymous MiB | Idle RSS MiB | Rerank ms | Ghost ms |
| --- | --- | --- | --- | --- | --- | --- | --- | --- |
| 45 ms | 0.367 → 0.351 | 0.832 → 0.733 | 7.19 → 7.17 | 113.43 → 113.47 | 33.44 → 33.44 | 21.99 → 21.80 | 23.36 → 23.74 | 18.68 → 19.33 |
| 150 ms | 0.482 → 0.366 | 1.052 → 0.594 | 18.42 → 17.46 | 115.15 → 113.82 | 35.14 → 33.76 | 23.42 → 22.08 | 57.05 → 55.40 | 18.46 → 19.91 |
| 700 ms | 0.533 → 0.456 | 2.542 → 0.653 | 9.79 → 7.60 | 109.10 → 109.49 | 33.14 → 33.55 | 20.88 → 21.52 | 171.58 → 88.22 | 35.94 → 31.78 |
| 700 ms repeat | 0.453 → 0.459 | 0.602 → 0.562 | 7.07 → 7.16 | 109.60 → 109.51 | 33.54 → 33.57 | 22.30 → 20.86 | 102.14 → 96.04 | 19.06 → 17.67 |
| Mixed | 0.430 → 0.501 | 1.052 → 1.009 | 7.71 → 7.74 | 113.81 → 113.68 | 35.06 → 34.96 | 23.39 → 22.36 | 57.95 → 59.52 | 21.45 → 19.66 |

The first 700 ms set included a 1,508 ms baseline rerank and a 514 ms new ghost attempt. The repeat reversed the run order and recorded 40 reranks per version. The repeat is a better indication of the scale of the improvement, though its slowest baseline rerank still reached 736 ms. The stage means include skipped and interrupted attempts. CPU and memory values are process means using the active and idle snapshots below. Changes in working set may vary between runs. No model buffers were removed.

At 150 ms, pooled key p99 dropped by 43.5%. Mixed input had worse p95 despite a small p99 improvement. These synthetic runs cannot establish gains for all typing styles. To repeat the mixed test, rebuild the release memory_input example and use the following command.

```sh
python3 scripts/bench_idle.py "$DATA" "$OLD" "$NEW" "$NEW" "$OLD" --threads auto --timing --sentences 40 --pause-ms 45,48,43,150,162,140,110,380,420,95 --wakes 1
```

## Previous dynamic inference thresholds

On Linux GNU CPU builds, `llm_threads = auto` uses up to two threads during a burst, up to three after 50 ms without a key and up to four after 150 ms. All counts respect the available CPU limit sampled at model load. The daemon tracks the latest key across clients independently of the idle page timer. At the next decode boundary it updates both single-token and batch thread counts on the existing llama.cpp context. This reuses the model, recurrent state and prefix cache. A key cannot preempt a graph already in flight.

The pinned Rust binding does not expose a runtime setter. The daemon uses the GNU linker’s `--wrap=llama_decode` to access the context for the duration of the call, with the C types from llama-cpp-sys-2. Recheck this hook when upgrading the binding. Explicit numeric settings bypass adaptation. With GPU offload or outside GNU Linux, auto falls back to two threads.

An initial policy raised the limit to three at 16 ms and four at 50 ms. With a 45 ms pause this raised mean CPU seconds from 7.21 to 8.03 and key p95 from 0.354 to 0.481 ms. The next trial jumped directly from two to four at 50 ms. The final policy delays the three-thread stage until 50 ms.

The comparison used four Linux CPUs with the same Q4_K_M model. The fixed two-thread baseline and direct jump ran in A-B-B-A order at each pause. Two runs per pause of the three-stage policy followed separately. System load can affect the differences. Each process started with an isolated home. Timing logs exclude the idle wake. CPU time includes startup through the active snapshot. Key percentiles pool synchronous IPC calls. The reranking timer includes skipped and cancelled attempts. A ghost attempt means work reached the next stage and does not imply a suggestion was shown.

| Pause | Policy | Mean rerank ms | Mean ghost ms | Key p95 / p99 ms | CPU seconds | Active RSS / anonymous MiB |
| --- | --- | ---: | ---: | --- | ---: | --- |
| 45 ms | 2 | 23.14 | 18.81 | 0.402 / 1.007 | 7.17 | 113.44 / 33.44 |
| 45 ms | 2 → 4 | 23.31 | 18.60 | 0.347 / 0.588 | 7.22 | 113.40 / 33.44 |
| 45 ms | 2 → 3 → 4 | 24.86 | 19.08 | 0.381 / 1.054 | 7.42 | 114.18 / 34.10 |
| 150 ms | 2 | 59.80 | 19.19 | 0.373 / 0.655 | 15.53 | 113.55 / 33.53 |
| 150 ms | 2 → 4 | 66.90 | 19.56 | 0.758 / 2.000 | 22.50 | 114.38 / 34.40 |
| 150 ms | 2 → 3 → 4 | 56.51 | 18.16 | 0.422 / 1.362 | 18.41 | 114.34 / 34.40 |
| 700 ms | 2 | 115.45 | 22.34 | 0.403 / 0.599 | 5.84 | 108.50 / 32.49 |
| 700 ms | 2 → 4 | 92.41 | 22.69 | 0.470 / 0.591 | 7.44 | 109.42 / 33.45 |
| 700 ms | 2 → 3 → 4 | 102.58 | 17.75 | 0.445 / 0.680 | 7.11 | 109.47 / 33.56 |

At 45 ms the staged runs included a 343 ms outlier and three fewer rerank attempts than the baseline. At 150 ms the fixed, direct and staged policies recorded 200, 187 and 200 rerank attempts, respectively, and 144, 155 and 158 ghost attempts. At 700 ms all policies recorded 40 reranks and 38 ghost attempts. The staged policy had one 629 ms rerank. The small sample and high variance limit generalization. Fixed two remains the default for lower CPU use and predictable typing latency.

Rebuild the release memory_input example before running. Use 100 sentences with 45 or 150 ms and the first 20 with 700 ms. Compare within each pause because the workloads differ. Pass either 2 or auto to the current daemon. The direct jump was an intermediate build.

```sh
python3 scripts/bench_idle.py "$DATA" "$DAEMON" --threads auto --timing --wakes 1 --pause-ms 150 --sentences 100
```

## Daemon CPU scheduling and asynchronous cancellation

The daemon and settings UI now default to two inference threads. Explicit settings still win. The library and CLI keep their existing defaults. A single predictor worker owns the running job. Submitting a newer generation for that context or cancelling it sets an atomic flag. Checking for stale work no longer acquires the queue mutex or looks up a second map. The worker resets the flag under the queue lock when dispatching the next job. Cancellation remains cooperative between inference steps.

On Linux with four available CPUs and the same Q4_K_M model, four fresh processes per version ran in A-B-B-A then B-A-A-B order. Each processed 100 sentences and one idle wake. Both builds logged inference stages. CPU time sums process user and system time from startup through the active snapshot, before the idle wake. Key latencies pool 7,816 synchronous IPC calls per build.

| Metric | Previous default (4) | New default (2) |
| --- | ---: | ---: |
| CPU seconds per run | 13.06 | 7.24 |
| Active RSS (MiB) | 113.55 | 113.43 |
| Active anonymous (MiB) | 33.51 | 33.44 |
| Idle RSS (MiB) | 22.11 | 21.52 |
| Key p50 (ms) | 0.184 | 0.144 |
| Key p95 (ms) | 1.635 | 0.356 |
| Key p99 (ms) | 2.048 | 0.967 |

Individual p95s ranged from 1.049 to 1.999 ms before and 0.336 to 0.433 ms after. Mean time to dequeue a job, including debounce, rose from 7.98 to 8.85 ms. The worker dispatched 357 versus 393 non-priming jobs before idle. Keystrokes can supersede pending jobs, so stage averages have different sample mixes. Use a fixed workload to compare model speed.

On the fixed eval/lm set, two runs per thread count (4, 2, 2, 4) averaged 24.00 versus 35.15 ms per reranking task and 36.80 versus 55.85 ms per ghost attempt. All runs scored 95/100 raw and 90/100 with production thresholds. No ghost suggestion passed the display threshold. This tradeoff favors typing latency on a busy four-CPU machine. Larger systems and GPU offload were not tested.

With both builds forced to two threads (A-B-B-A, 3,908 keys each), CPU time averaged 7.21 seconds each. Key p50/p95/p99 went from 0.146/0.355/0.999 to 0.155/0.358/0.703 ms. The thread count explains most of the improvement. Two samples per build cannot establish a consistent tail benefit from the cancellation change alone.

To reproduce, use the release binaries and data paths described below. Repeat the daemon command in reverse order and add `--threads 2` for the equal-thread control. Run the model benchmark with both 4 and 2.

```sh
python3 scripts/bench_idle.py "$DATA" "$OLD" "$NEW" "$NEW" "$OLD" --timing --wakes 1
IME_BENCH_THREADS=2 cargo run --release --locked -p ime-predictor --features llama --example lm_bench -- "$MODEL" eval/lm
```

## CPU recurrent model tuning

With the bundled Q4_K_M model, three branches plus the root replace seven plus the root. A 16-token microbatch and a 16-row limit on dense tree scores bound scratch memory. Longer paths continue across batches. The context remains 512 tokens. The llama.cpp startup log reported 2.57 MiB of recurrent state, 2.09 MiB of compute buffers and 0.50 MiB of initial output space, down from 5.13, 4.19 and 1.00 MiB respectively. The 0.75 MiB KV allocation was unchanged. These sizes are capacities, not additional RSS.

Four isolated Linux CPU runs per release build used the idle benchmark below with one wake, 100 sentences per process and four model threads. A baseline run overlapping another model process was discarded and replaced. Mean RSS after input fell from 121.04 to 113.52 MiB, anonymous from 41.04 to 33.50 MiB, and idle RSS from 22.23 to 22.06 MiB. Across 7,816 synchronous keys per build the median fell from 0.194 to 0.180 ms, but p95 rose from 1.212 to 1.694 ms and p99 from 2.002 to 2.369 ms. Individual run p95s varied from 1.00 to 1.41 ms before and 1.01 to 2.00 ms after.

Two runs per build of the release lm_bench example (old, new, new, old) averaged 28.1 versus 23.6 ms per reranking task. Both scored 95/100 raw and 90/100 with production thresholds. Ghost attempts averaged 34.35 versus 36.90 ms with zero displayed suggestions in both builds. This does not establish suggestion quality or an across-the-board speedup. GPU and larger models were not benchmarked.

## English word storage and Bigram slot sizing

This follow-up compared the idle-release build with pooled English spellings, offset and frequency arrays, and smaller hash tables. Both use the same text and binary data files. Two runs per build followed the A-B-B-A order below with one wake per process. The mean daemon RSS at startup went from 55.46 to 52.54 MiB, after typing from 121.27 to 120.45 MiB and at idle from 23.53 to 22.12 MiB. Median synchronous key time went from 201 to 195 microseconds and p99 from 2,003 to 2,064 microseconds. These small timing changes varied by run.

In a separate startup control with model and history disabled, six launches per condition gave median anonymous memory of 8.07 versus 4.91 MiB with the English list, and 4.50 versus 3.52 MiB with an empty list. The estimated English contribution fell from 3.57 to 1.39 MiB, including the effect of dropping the source string. The 138,459-word Bigram slot array fell from 2 to 1 MiB. The on-disk Bigram format is unchanged.

For microbenchmarks run `cargo run --release -p ime-core --example lookup -- english.txt bigram.bin bigram.tsv` with the matching TSV starting with backoff rows. The median of four process medians on a fixed CPU showed English hit time falling from 78.08 to 54.61 ns and two-character prefix completion from 17.09 to 6.02 microseconds. Bigram backoff lookup improved from 122.42 to 101.62 ns on hits. Synthetic misses (appending a tilde) slowed from 29.39 to 35.17 ns as occupancy increased.

## Implemented idle page release

The Linux daemon now reuses the results thread to release both read-only dictionary mappings' resident pages after a key-free interval. Every key across all connections resets the timer. The thread checks the deadline under the engine lock before calling `MappedFile::release_pages()` once per idle period. Weak references avoid retaining temporary TSV or legacy sources. The next lookup faults in the pages it needs.

The timer uses the startup value of `llm_idle` (default 300 seconds). The predictor still uses its own activity clock. Dictionary page release works with `--no-llm` and `--no-history`. Setting `--llm-idle 0` disables both idle actions. In a separate test with the model and history disabled, repeated bursts across connections kept the dictionaries resident for longer than a 1-second timeout. After typing stopped, dictionary RSS fell from 19.31 MiB to zero. With the timeout disabled, all 19.31 MiB stayed resident.

### Release comparison

The following measurements use the workload below with a 2-second timeout, two fresh daemon runs per build in A-B-B-A order and three wake cycles per run. Memory figures average the first cycle of each process after the full input batch. Later cycles follow only eight keys. All six idle samples on the new build had zero resident pages for both dictionary files. Later idle RSS was 28.07–28.30 MiB, compared with 85.99–86.40 MiB on the old build.

| Metric | Previous | Idle release |
|---|---:|---:|
| RSS after 100 sentences, MiB | 122.07 | 121.54 |
| First idle RSS, MiB | 81.48 | 23.37 |
| First idle PSS, MiB | 77.48 | 19.38 |
| First idle anonymous, MiB | 14.17 | 14.06 |
| RSS after first wake, MiB | 112.16 | 73.51 |
| Active key median, ms | 0.182 | 0.182 |
| Active key p95, ms | 1.943 | 1.545 |
| Active key p99, ms | 2.290 | 2.240 |
| First key after idle, median ms | 0.214 | 0.413 |

The memory gain comes from reclaimable file pages. Synchronous IPC latency covers 3,908 character keys per build and six wake-first keys. The p95 varied considerably across runs, so these measurements establish no consistent typing speedup. The kernel file cache was warm. Cold storage and asynchronous model completion remain unmeasured.

To reproduce, save the previous release executable as `/tmp/daemon-before` and point the script at a package data root containing `chengyi-ime/` with both compiled tables, the model and plugins.

```sh
cargo build --release --locked -p ime-daemon --features llama
cargo build --release --locked -p ime-client-ffi --example memory_input
new=target/release/chengyi-ime-daemon
python3 scripts/bench_idle.py /usr/share /tmp/daemon-before "$new" "$new" /tmp/daemon-before > idle.jsonl
```

The script writes one JSON object per process. Memory values are KiB and key times are microseconds. Only use trusted local binaries and tables. The test disables process hardening in its isolated child processes to allow smaps inspection.

## Earlier prototype study

### Scope and method

The test used the release daemon built with `cargo build --release --locked -p ime-daemon --features llama`. It ran on CPU with four model threads, the chengyi-di Q4_K_M model (2be7348), 188,511 Lexicon V2 entries, 12,077,652 Bigram V2 pairs, the English and unigram lists, both bundled plugins and an empty history. Measurements cover the daemon process alone.

Each run used a temporary home and IPC endpoint, an isolated data directory, and a 4-second model idle timeout in place of the default 300 seconds. The test process used `--no-harden` so its parent could sample Linux `/proc/PID/smaps` at approximately 50 ms intervals. No installed service or personal input history was used.

The synthetic client sent FocusIn, then one synchronous Key request per character. The input was every 14th non-comment tab-separated row starting at row 1 across sorted `eval/*.tsv` files, capped at 100 sentences (1,954 keys). It waited 45 ms before Escape after each sentence. This exercises composition and asynchronous inference. It excludes growing history, committed text and real typing pauses. The warm snapshot was taken 250 ms after disconnect, followed by another 4.4 seconds of inactivity. The wake test sent `ji394su3` and waited 450 ms after the client exited.

### Observations

All figures are MiB. RSS counts resident pages, PSS divides shared pages among their mappings, and Anonymous is a subset of RSS. The three dictionary and model columns are resident file pages. File-backed memory can be reclaimed by Linux. A decrease in RSS after dropping a mapping's pages does not imply the same amount of physical memory immediately became free.

| Stage | RSS | PSS | Anonymous | Bigram | Lexicon | GGUF |
|---|---:|---:|---:|---:|---:|---:|
| Ready | 53.53 | 49.68 | 31.56 | 0 | 0 | 13.01 |
| After 100 sentences | 122.27 | 118.26 | 41.65 | 52.86 | 5.50 | 13.01 |
| Model unloaded | 81.88 | 77.87 | 14.28 | 52.86 | 5.50 | 0 |
| Wake | 112.45 | 108.45 | 31.84 | 52.86 | 5.50 | 13.01 |
| Experimental idle page release | 23.57 | 19.59 | 14.14 | 0 | 0 | 0 |
| Experimental wake | 74.10 | 70.12 | 31.97 | 16.94 | 2.75 | 13.01 |

The remaining RSS includes the daemon executable, libraries and special mappings. The warm RSS varied from 117.93 to 122.27 across baseline runs. With the model disabled the same workload reached 76.27 RSS and 10.44 anonymous. A separate three-sentence run reached only 80.04 RSS with the model active. Dictionary access patterns explain much of the variation.

### Prototype findings

1. **Idle RSS.** The existing loader calls `MappedFile::release_pages()` after validation. An isolated prototype repeated this call on both current tables when `Reloader::unloaded` ran. Idle RSS fell by 58.31 MiB. Anonymous memory changed by only 0.14 MiB. The prototype retained both mappings and the daemon reloaded the model on demand. In a single eight-key wake sample the slowest synchronous request took 0.447 ms versus 0.174 ms on the baseline. This excludes completion of asynchronous inference. Test repeated wakes with cold caches before shipping. Tie release to actual input inactivity since the predictor can be idle while other input is active. Cover the model-disabled path separately.
2. **Active anonymous memory.** The llama.cpp log reported 5.13 MiB of recurrent state, 4.19 MiB of compute buffers, 1.00 MiB of output and 0.75 MiB of KV storage. These capacities overlap the RSS accounting above. The default seven branches plus the root use eight sequences. With `IME_LLAMA_BRANCHES=3` anonymous memory after 100 sentences measured 37.71 MiB, and with one branch it measured 31.15 MiB. Single runs and variable working sets limit the comparison. Verify reranking quality, cancellation and asynchronous latency before changing defaults.
3. **English dictionary.** In a short three-sentence control, omitting the English list reduced anonymous memory from 35.46 to 31.89 MiB. This bounds the opportunity for a compact byte pool and mapped offsets. It includes the cost of the input text and allocator overhead. Measure dropping the source string immediately after parsing first. The existing variable in `run` stays in scope while the service runs.
4. **Pair lookup slots.** The current 138,459-word dictionary rounds up to 524,288 four-byte slots. A 262,144-slot table would save 1 MiB at about 53% occupancy. Benchmark misses and probe lengths before adopting it. The 512-token KV cache and thread count are lower priorities. One model thread changed anonymous memory by just 0.03 MiB in the short control.

The prototype ran in a separate build. No runtime defaults or installed service were changed.
