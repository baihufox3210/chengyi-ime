# Development

```sh
cargo test --workspace
cargo clippy --workspace --all-targets -- -D warnings
cargo fmt --check
```

Model tests need a GGUF file:

```sh
IME_LLAMA_MODEL=$PWD/dist/arch/chengyi-di-Q4_K_M-2be7348.gguf \
  cargo test --release -p ime-predictor --features llama -- --ignored --test-threads=1
```

## Layout

| Path | Content |
|---|---|
| `crates/ime-protocol` | Wire protocol between the daemon and the shells |
| `crates/ime-core` | Zhuyin parsing, mixed-language segmentation, sentence decoding, input engine |
| `crates/ime-predictor` | Model scoring and ghost text (`llama` enables llama.cpp, `vulkan` adds GPU) |
| `crates/ime-history` | Encrypted history and personal word frequencies |
| `crates/ime-platform` | Paths, IPC, key storage |
| `crates/ime-daemon` | Background service |
| `crates/ime-client-ffi` | C ABI for the shells |
| `crates/ime-cli` | Decode, list candidates, run evals |
| `shells/fcitx5` | fcitx5 addon (C++) |
| `shells/manager` | Manager window (Qt 6 / QML) |

## ime-cli

`ime-cli` reads `IME_LEXICON`, `IME_ENGLISH`, `IME_BIGRAM` and `IME_UNIGRAM` (both optional), `IME_LLAMA_MODEL` for `--llm` and `IME_LLAMA_LOG` for llama.cpp's log. `IME_SWITCH_BIAS`, `IME_COST_WEIGHT`, `IME_SWITCH_MARGIN` and `IME_GHOST_MIN_PROB` override model weights and thresholds (see `ime-cli --help`).

```sh
IME_LEXICON=~/.local/share/chengyi-ime/lexicon.tsv cargo run -p ime-cli -- nbest 3 su3cl3
```

### Evals

Each eval row starts with the keys and expected text in separate tab-delimited columns. The optional third column is the text before the cursor. Subsequent columns list accepted spellings for that case. Leave the third column empty when listing alternate spellings without context. `eval/cases.tsv` and `eval/homophones.tsv` guard against regressions. `eval/hard.tsv` tracks ambiguous everyday sentences separately from the regression suites. Run `python3 -I scripts/test_pipeline.py` to check for duplicate cases across suites. Add `--llm` to run the full engine with the model.

For [offline reranking calibration](../eval/bench/calibrate.md), `ime-cli jobs --llm` reads one line of keystrokes and optional tab-separated context per case. It prints the model settings followed by one JSON object per line with candidates, decoder costs and raw scores. Use separate training and evaluation files to compare corrections and unwanted changes.

`ime-cli eval --candidates eval/hard.tsv` counts decoder misses whose expected text appears in the first model candidate list. `eval/moe.tsv` checks exact preferred spellings with the Ministry of Education lexicon data enabled. `eval/readings.tsv` checks polyphonic characters used on their own. `eval/context.tsv` checks choices that depend on the text before the cursor. `eval/spoken.tsv` types everyday words with their spoken readings, `eval/mixed.tsv` checks that English inside Chinese text stays as typed, `eval/everyday.tsv` covers common names and single-character verbs such as 寄, 載 and 叫, and `eval/grammar.tsv` covers the sentence patterns in `data/zh/grammar.txt` (verb objects, verb slots, formulas) together with counterexamples that must not trigger them. All seven need the packaged lexicon and word pairs; `data/zh/grammar.txt` itself is compiled into the binary, so changing it needs a rebuild.

```sh
IME_LEXICON=/usr/share/chengyi-ime/lexicon.bin IME_ENGLISH=/usr/share/chengyi-ime/english.txt \
IME_BIGRAM=/usr/share/chengyi-ime/bigram.bin IME_UNIGRAM=/usr/share/chengyi-ime/unigram.tsv \
IME_LLAMA_MODEL=/usr/share/chengyi-ime/models/model.gguf \
  cargo run --release -p ime-cli --features llama -- eval --llm eval/hard.tsv
```

CI reports decoder and local model accuracy for the challenge set and measures key round trips through a temporary daemon with history disabled. Shared runner timings are diagnostic. The packaged regression cases must all pass.

Model benchmarks live in [`eval/lm`](../eval/lm/README.md) and [`eval/bench`](../eval/bench/README.md).

Set `IME_LLM_TIMING=1` on the daemon to log model reload and warm-up, candidate preparation, reranking and prediction times. Queue time includes the debounce and any reload that overlaps it. The timing logs contain durations and stage names. Use the `ime-client-ffi` example `latency` to measure from the last key to the first asynchronous preedit update. On a test daemon, use `--llm-idle 1` to measure idle reloads, or `--llm-idle 0` to measure a resident model.

### Testing homophones across a composition boundary

Use the packaged dictionary, English list, bigrams and unigram overrides from `dist/arch/PKGBUILD` with the four environment variables above. The following commands use the decoder with the model disabled.

```sh
cli=target/release/ime-cli
"$cli" eval --right eval/boundary/cursor.tsv
"$cli" eval --right eval/boundary/words.tsv
"$cli" eval --right eval/boundary/zai.tsv
python3 -I scripts/build_boundary_eval.py target/probes
"$cli" eval target/probes/split.tsv
"$cli" eval --right target/probes/insert.tsv
python3 -I scripts/build_boundary_eval.py --right-chars 8 target/full
"$cli" eval --right target/full/insert.tsv
"$cli" keys 1 <eval/lm/heldout.txt >target/heldout.tsv
python3 -I scripts/build_boundary_eval.py target/held target/heldout.tsv
"$cli" eval target/held/split.tsv
"$cli" eval --right target/held/insert.tsv
```

For 在, 再 and 載, count rows whose key field starts with `y94`. A split case passes only when the entire retyped suffix is correct. The two no-context pronoun cases in `eval/hard.tsv` expect 他. Keep them separate when comparing with versions that expected 它 and 牠.

The generator selects 21 Daqian readings in aligned Han sentences and uses the first expected spelling. Split cases commit a nonempty prefix and retype the entire remaining suffix. Insertion cases type one syllable between the original prefix and up to two or eight following characters. Identical rows count once. Truncation can leave different answers with identical visible context. Keep the generated files fixed across decoder versions. These are diagnostics and the CLI exits with status 1 when any row fails.

With `--right` the fourth column is required and contains existing text after the cursor. Later columns list acceptable alternatives. The same format works with `--llm --right`.

### Replay your own typing

`replay` decrypts your local history, turns each committed sentence back into Dachen keys, types it again and prints totals only. `--llm` also counts sentences the model fixed or broke; `--show` prints the misses to the terminal. History keeps Chinese words only, so text around English and punctuation is joined.

```sh
IME_LEXICON=/usr/share/chengyi-ime/lexicon.bin IME_ENGLISH=/usr/share/chengyi-ime/english.txt \
IME_BIGRAM=/usr/share/chengyi-ime/bigram.bin IME_UNIGRAM=/usr/share/chengyi-ime/unigram.tsv \
IME_LLAMA_MODEL=/usr/share/chengyi-ime/models/model.gguf \
  cargo run --release -p ime-cli --features llama -- replay --llm
```

## Releases

Pushing a tag `v<version>` that matches `pkgver` in `dist/arch/PKGBUILD` starts the Arch package build and the reusable CI workflow for the same commit. Publication requires both to pass, a valid `SHA256SUMS`, and a tag that still points to the tested commit.

```sh
git tag v1.6.6
git push origin v1.6.6
```

Running the `release` workflow by hand builds without publishing and keeps the package as an artifact. The lexicon and word-pair tables are not in the repository; the PKGBUILD downloads them from the release `data-stats-<hash>` (see [data.md](data.md)).

### Measuring selective reranking

For completed Chinese input with editor text to the right, the daemon caps the wait at 3 ms when no complete job is pending or running for the same field. This includes a completed syllable replacing its unfinished input. During bursts, or without right context, completed input requesting a prediction keeps a 6 ms cap. Other jobs use the configured wait (15 ms by default). In the default scoring mode, same-length Han alternatives without surrounding context can skip reranking when their combined weight relative to the decoder choice is at most `exp(-6)`. Completion and ghost prediction remain independent. Mixed input, missing costs, custom fusion weights and explicit calibration profiles keep model scoring.

Use `ime-cli jobs --gate` with the llama feature to inspect the first pass without loading a model. It accepts keystrokes and optional tab-separated context. Count `skip_rerank` among jobs with at least two candidates. For full conversion, compare `IME_RERANK_MIN_GAP=0 ime-cli eval --llm cases.tsv` with the default. Raw `jobs --llm` scores used for training always include skipped candidates.

On CPUs, recurrent and hybrid models with at least 200 million parameters score candidates in batches of up to five branches to reduce recurrent state memory. The 0.26B and 0.8B models were measured with this setting. All other runs, including the bundled compact model and GPU runs, default to seven branches. Set `IME_LLAMA_BRANCHES=3` to reduce memory further at the cost of more batches, or use any integer from 1 to 7 to compare memory and latency. Each batch size scores the full candidate list.

On Linux the daemon releases read-only bigram mappings from its resident set after validating all entries. Later lookups fault pages back in. Compare anonymous and file-backed PSS separately after identical typing workloads. Short runs underestimate the number of file pages touched during a long session.
