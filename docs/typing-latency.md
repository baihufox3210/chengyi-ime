# Bundled model typing latency

The Linux IPC client timed the synchronous request for every key, then observed the first asynchronous preedit text change after the final key. The latter includes queueing, preparation, inference and delivery through the daemon. It excludes compositor and display latency. Polling resolution is about 1 ms. An unchanged preedit contributes no update sample. All times below are in milliseconds.

## Results

The baseline already included batched graph expansion and KV sharing. The new build also reuses two search results, preserves short recurrent prefixes, reuses matching logits at terminal groups and dispatches an idle completed request up to 3 ms sooner. The update delta therefore includes scheduling. Mean rerank time comes from the worker log and includes cache hits and interrupted work.

| Workload | Keys per build | Key p95 | Updates per build | Update median | Update p95 | Mean rerank |
| --- | ---: | ---: | ---: | ---: | ---: | ---: |
| Correction bursts | 990 | 0.275 → 0.252 | 84 | 25.00 → 19.90 | 38.56 → 36.96 | 10.62 → 9.61 |
| Mixed short inputs, 40 ms/key | 286 | 0.373 → 0.340 | 14 | 18.99 → 14.80 | 22.60 → 17.28 | 3.18 → 2.48 |
| Longer sentences, 40 ms/key | 306 | 0.487 → 0.468 | 0 | — | — | 4.93 → 4.39 |

The short sets ran in baseline, new, new, baseline order with a fresh daemon each time. The longer set had one pass per build. Treat small key timing differences and the short paced update tail as noisy. The burst set deliberately selects cases where the baseline model corrected the decoder. Its update rate does not estimate correction frequency in ordinary use.

The two builds produced the same final text on the IPC workloads. In offline `ime-cli eval --llm` both scored 1091/1172 on split inputs, 32/32 on cases, 124/124 on homophones and 309/309 on grammar homophones.

## Reproduction

- Ryzen 5 7500F, x86-64-v3 release builds, two model threads, packaged lexicon and frequency tables, chengyi-di Q4_K_M from revision `2be7348`. The installed GGUF matched the package SHA-256 `407844af936a89a8d9d946112878046c753ab2272b640fe9d60f93417df440a3`.
- Use an isolated endpoint and configuration, `--no-history --llm-idle 0` and `IME_LLM_TIMING=1`. Wait for the model load and use the [latency client](development.md#evals) with one round per input. Exclude ghost text. No user history is needed.
- Generate `split.tsv` with `python scripts/build_boundary_eval.py "$work"`. The burst rows below are the 6–22 key decoder misses corrected by the baseline model. The mixed set takes every fourth burst case and every 240th split input. Use the first ten data rows of `eval/homophones.tsv` for longer sentences.

```python
from pathlib import Path

lines = Path("split.tsv").read_text().splitlines(keepends=True)
indices = [
    31, 37, 67, 69, 70, 71, 74, 75, 76, 150, 174, 175, 189, 238, 282,
    333, 343, 358, 363, 391, 392, 394, 423, 440, 459, 476, 482, 510, 527,
    548, 591, 598, 600, 620, 635, 644, 710, 711, 727, 749, 954, 1114,
]
burst = [lines[i - 1] for i in indices]
Path("burst.tsv").write_text("".join(burst))
Path("paced.tsv").write_text("".join(burst[::4] + lines[::240]))
```

## v1.15.11 CPU tuning

The installed x86-64-v3 daemon ran the same 42 correction bursts twice per setting with seven branches. Each run used a fresh private socket and home directory. All eight runs produced 42 correct final compositions and 42 first updates, with no further visible changes. The table averages the two per-run statistics for each setting. CPU seconds include all daemon threads during playback and settling, excluding startup.

| Threads | First update median (ms) | First update p95 (ms) | CPU seconds per 42 cases |
| --- | ---: | ---: | ---: |
| 2 | 20.61 | 36.23 | 3.00 |
| 3 | 18.44 | 31.55 | 3.97 |
| 4 | 17.44 | 29.29 | 5.10 |
| auto | 20.37 | 36.68 | 3.12 |

Four threads saved about 3.2 ms on the median at a 70% increase in CPU time on this host. For the longer sentences at 40 ms/key (two runs, 612 keys per setting), switching from two to four threads reduced worker rerank p95 from 15.41 to 11.53 ms and interrupted inferences from 15 to 6. Both settings finished all 20 inputs correctly. Check the tradeoff on the target CPU before changing defaults.

Build the [latency client](development.md#evals) and generate `burst.tsv` as above. The Linux runner reads CPU time from procfs and emits one JSON record per run. Supply short inputs that remain in preedit throughout the case. Scoring compares the final preedit against the target and optional alternatives following the left context. It cannot account for text already committed to the application or right context.

```sh
python3 scripts/bench_typing.py burst.tsv \
    --daemon /usr/lib/chengyi-ime/x86-64-v3/chengyi-ime-daemon \
    --threads 2 4 3 auto auto 3 4 2
```

### Branch width and repeated corrections

With two threads, offline evaluation of the 1,172 split cases scored 1,091 with seven branches, 1,090 with five and 1,088 with three. Narrowing to five lost row 620. Three also lost rows 394 and 644. Neither width gained a correct answer. Keep seven branches for this model.

A temporary CLI trace recorded the composition before and after each predictor call and result application. With seven branches, 69 split cases triggered a second pass. Only one changed again, and it remained incorrect. Follow-up passes took 0.77 s out of 9.32 s of measured predictor and result processing. These passes happen after the first correction, so skipping them would mainly reduce background work.

The broader sample gives a reason to keep the second pass. Running `ime-cli keys` on `eval/bench/corpora/commonvoice.txt` yielded 2,057 speech fragments after excluding the two fragments from the header. Of 127 second passes, 12 changed text. Six fixed a mismatch, one introduced a mismatch and five still missed the reference. Exact matches rose from 1,790 to 1,795. All 12 third passes left text unchanged. Follow-up passes accounted for 3.34 s of 31.45 s in the trace. These timings exclude candidate preparation.

For a scheduling experiment, try three threads on the first correction and two on follow-up work. The existing auto policy waits at least 24 ms before increasing the thread count, by which time many first corrections have finished. Measure CPU time, first update p95 and final text together. Include cases that need a second correction, such as `以車為家的銀髮打工客`, and the regression `因為許多人都病了沒藥醫`.
