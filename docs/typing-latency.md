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
