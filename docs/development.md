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

## Clangd

Generate a compilation database for each frontend you edit. Clangd discovers the databases in the `build` subdirectories and uses the corresponding Fcitx or Qt headers.

```sh
cmake -S shells/fcitx5 -B shells/fcitx5/build -DCMAKE_EXPORT_COMPILE_COMMANDS=ON
cmake -S shells/manager -B shells/manager/build -DCMAKE_EXPORT_COMPILE_COMMANDS=ON
```

After moving or renaming the checkout, regenerate the build directories because the databases contain absolute paths. See the [TSF guide](../shells/windows-tsf/README.md#linux-上的-clangd-診斷) for the Windows frontend's cross-compilation settings.

## ime-cli

`ime-cli` reads `IME_LEXICON`, `IME_ENGLISH`, `IME_BIGRAM` and `IME_UNIGRAM` (both optional), `IME_LLAMA_MODEL` for `--llm` and `IME_LLAMA_LOG` for llama.cpp's log. `IME_SWITCH_BIAS`, `IME_COST_WEIGHT`, `IME_SWITCH_MARGIN` and `IME_GHOST_MIN_PROB` override model weights and thresholds (see `ime-cli --help`).

```sh
IME_LEXICON=~/.local/share/chengyi-ime/lexicon.tsv cargo run -p ime-cli -- nbest 3 su3cl3
```

### Evals

The ordinary eval summary includes the minimum number of character edits per 100 reference characters. Each Unicode scalar insertion, deletion or substitution costs one. Accepted alternatives use the lowest edit distance, with the primary reference length as denominator. Candidate mode reports top-three and top-five coverage in the first model list, including correct decoder defaults. These ranks can differ from the interactive candidate menu.

Run `ime-cli eval eval/compounds.tsv` twice with the packaged lexicon and unigram adjustments, once with the packaged pair table and once with `IME_BIGRAM` unset. Omit `--llm` for both runs. The second run checks whether dictionary structure alone can recover missing combinations. Compare the other regression suites under the same conditions to catch changes to unrelated words.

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

See [bundled model typing latency](typing-latency.md) for results and sample selection. For machine-readable IPC samples, build the latency client and pass a private test daemon endpoint. Wait for the model to finish loading. Use a separate configuration directory and `--no-history --llm-idle 0` on the test daemon. The client accepts the first three columns of eval TSV files (keys, expected text and optional left context). It prints each key round trip in microseconds, followed by the first and last changes after the final key and the observed composition. TSV mode excludes ghost text. A dash means no change during the observation period. Exclude these from update percentiles and report their count. Polling has approximately 1 ms resolution. A 200 ms quiet period ends each case, with a 4 s time limit. This measures through the client, excluding visual rendering. The example below uses a 40 ms interval. Use 0 for burst input.

```sh
cargo build --release -p ime-client-ffi --example latency
target/release/examples/latency "$endpoint" 1 --tsv 40 < eval/homophones.tsv
```

### Testing corrections while typing

`eval --llm` scores the finished input once. A person usually types slower than the model answers, so corrections land on unfinished input and later keys build on them. Add `--paced` to let the model finish after every key. Both modes should give the same text, and a row that passes only without `--paced` means that an early correction got in the way. `eval/paced.tsv` guards this and runs while packaging. The other suites accept the flag too, at several times the cost.

```sh
"$cli" eval --llm --paced eval/paced.tsv
"$cli" eval --llm --paced --right eval/lm/cursor-pairs.tsv
```

### Public-set baseline

Set the five `IME_*` data variables above and build the release CLI with `--features llama`. The default run covers the TSV sets, held-out text and every fifth converted Common Voice sentence. Each process handles one whole set in one mode. The default limit is two concurrent processes. Use `--jobs 1` on memory-constrained machines.

```sh
python3 eval/bench/baseline.py --report before.json
python3 eval/bench/baseline.py --against before.json --report after.json
python3 eval/bench/baseline.py --mixed paced cursor-pairs
python3 eval/bench/baseline.py --skip-slow continuation
```

The CLI writes one JSON object per case with `eval --jsonl`. The report retains per-key screens, so it may contain sensitive text if you supply private cases. The comparison checks hashes of the data, model and actual input sets. Keep runtime settings and hardware consistent.

- `decoder`, `fast` and `slow` count accepted answers without the model, after the final key only and after every key. `--mixed` adds model answers every two or five keys, on Dachen tone keys and on a deterministic pseudo-random subset of keys. All schedules settle after the final key. These simulations measure key ordering and omit wall-clock latency.
- `differ` counts each case once if any tested schedule differs from fast typing, even when both outputs are acceptable. The per-mode lists use the original TSV line numbers or generated corpus rows.
- `broken` and `fixed` compare fast typing with the decoder. Divide `broken` by the decoder-correct count to measure false corrections. Multiply `edits / chars` by 1,000 for the minimum edits per thousand reference characters. This measures text distance, not physical keystrokes.
- `oscillating` counts slow cases where a Han character changes to another Han character and returns at the same offset across settled keystrokes. Insertions and word boundary changes can shift offsets. This diagnostic does not capture intermediate frames within one key.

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

To compare the two context limits on identical rows, generate the eight-character set first and truncate only the fourth field. Generating each length separately deduplicates different rows. The menu test opens the actual Down-arrow list without the model and reports the top one, three and five for all insertions and for decoder misses separately.

```sh
python3 -I - <<'PYTHON'
from pathlib import Path
root = Path("target/full")
rows = (root / "insert.tsv").read_text(encoding="utf-8").splitlines()
with (root / "fast.tsv").open("w", encoding="utf-8") as dest:
    for row in rows:
        left, right = row.rsplit("\t", 1)
        print(left, right[:2], sep="\t", file=dest)
PYTHON
for cases in target/full/fast.tsv target/full/insert.tsv; do
    "$cli" eval --llm --right "$cases" || test $? = 1
    MENU_CASES="$PWD/$cases" cargo test --release -p ime-cli insertion_menu_coverage -- --ignored --nocapture
done
```

With `--right` the fourth column is required and contains existing text after the cursor. Later columns list acceptable alternatives. The same format works with `--llm --right`.

### Replay your own typing

`replay` decrypts your local history, turns each committed sentence back into Dachen keys, types it again and prints totals only. `--llm` also counts sentences the model fixed or broke; `--show` prints the misses to the terminal. Replay also counts actual candidate selections and automatic correction reversals per 100 recorded characters, including committed words without readings. These aggregate rates cover the scanned history, including selections that may never have been committed. History keeps Chinese words only, so text around English and punctuation is joined.

```sh
IME_LEXICON=/usr/share/chengyi-ime/lexicon.bin IME_ENGLISH=/usr/share/chengyi-ime/english.txt \
IME_BIGRAM=/usr/share/chengyi-ime/bigram.bin IME_UNIGRAM=/usr/share/chengyi-ime/unigram.tsv \
IME_LLAMA_MODEL=/usr/share/chengyi-ime/models/model.gguf \
  cargo run --release -p ime-cli --features llama -- replay --llm
```

## Releases

Pushing a tag `v<version>` that matches `pkgver` in `dist/arch/PKGBUILD` starts the Arch package build and the reusable CI workflow for the same commit. The tag must also match `version` in `Cargo.toml`, which the Windows manager compares with the latest release. Publication requires all of them to pass, a valid `SHA256SUMS`, and a tag that still points to the tested commit.

```sh
git tag v1.6.6
git push origin v1.6.6
```

Running the `release` workflow by hand builds without publishing and keeps the package as an artifact. The lexicon and word-pair tables are not in the repository; the PKGBUILD downloads them from the release `data-stats-<hash>` (see [data.md](data.md)).

Tagged releases build both Arch Linux and Windows. The workflow verifies the two assets and publishes them together from a draft after the checks pass. To build only the Windows installer without publishing, dispatch the workflow with `-f package=windows`. Keep the asset name `chengyi-ime-windows-x64-setup.exe` and its line in `SHA256SUMS` for the Windows updater.

### Measuring selective reranking

For completed input requesting prediction or a completed edit with text to the right, the daemon caps the wait at 3 ms when no complete job is pending or running for the same field. This includes a completed syllable replacing its unfinished input. When replacing completed work, prediction requests keep a 6 ms cap. Other jobs use the configured wait (15 ms by default). In the default scoring mode, same-length Han alternatives without surrounding context can skip reranking when their combined weight relative to the decoder choice is at most `exp(-5)`. Completion and ghost prediction remain independent. Mixed input, missing costs, custom fusion weights and explicit calibration profiles keep model scoring.

### Model-guided dictionary expansion

For completed Han input without editor text to the right, the daemon snapshots the current composition and releases the engine lock. The prediction worker walks the pronunciation graph before the dictionary's per-span limit. Each outgoing edge must have a matching reading. The llama backend ranks each edge by the highest next-token logit covering it, breaking ties by longer spelling and then dictionary order. The next decision uses the selected text as its prefix. A model token cannot introduce arbitrary output. User words, preferred spellings and explicit picks remain fixed during the walk.

The worker follows the top edge and retains up to two alternatives at each fork from the same logits. Alternatives share dictionary lookups by position and continue with their own text prefixes for up to five syllables, with at most two extra model queries across the snapshot. When this budget runs out, unambiguous steps can still continue. Edit windows consider paths rejoining existing segment boundaries even if the per-span or segmentation quota excluded them. Ordinary paths keep their original order and slots. Extra paths use remaining slots and pay the usual decoder costs. In default selection they get a separate batch with the same displayed composition as a reference. Subtracting each batch’s reference score accounts for different token boundaries and prevents new paths from crowding the original beam. Joint word checks spanning the two batches rescore the relevant variants together. An unavailable model or a missing token match leaves the ordinary decoder available. A new generation cancels the walk. The model keeps up to 1 MiB of prefix logits and caches up to 64 rankings keyed by exact prefix and ordered outgoing words. Keys over 4096 bytes including string headers for the words bypass the ranking cache. Changing the dictionary choices triggers fresh ranking even when the prefix logits are cached. Reset clears both caches.

The graph advances unambiguous words locally and batches independent forks in the same round. The two extra decisions now go to the earliest ready siblings before a deeper continuation. After ranking and logit cache hits, llama tokenizes each complete remaining prefix and finds the longest common token prefix. The main sequence retains this shared KV state. Each distinct nonempty suffix uses a scratch sequence copied from the main sequence and contributes only its last logit row to the batch output. Identical token sequences share a row but rank their legal edges independently. Scratch sequences are cleared after each group, including cancellation. The configured branch count bounds the group size. On the compact recurrent CPU model a single miss can also borrow a scratch sequence when the missing suffix is one or two tokens long and no longer than the resident prefix. This preserves the main sequence for reranking. Other single misses, incompatible prefixes, insufficient context and failed batches use individual scoring.

On that same model, reranking can reuse a graph logit row after beam pruning when its full token prefix matches and all candidates in that group need only their final score. A group with a continuing child still needs its KV state and runs through the decoder. Full scoring and right-context checks keep their original path. Quantized batch shapes can affect small score differences, so compare conversion outcomes as well as latency.

Run `cargo test -p ime-predictor --features llama edge_batch -- --ignored --nocapture --test-threads=1` with `IME_LLAMA_MODEL` set to compare serial and batched dictionary rankings. Timings exclude shared prefix setup and include suffix decoding. CPU speedups depend on model architecture and suffix lengths.

Compare the following commands on the same TSV and model. The first two measure candidate coverage, and the third measures the actual conversion. Include preparation in latency measurements because it now includes model calls. The daemon logs preparation separately from reranking with `IME_LLM_TIMING=1`.

```sh
ime-cli eval --candidates cases.tsv
ime-cli eval --llm --candidates cases.tsv
ime-cli eval --llm cases.tsv
```

### Reviewing corrections

Automatic corrections are tentative until the text is committed. They stay on screen while the next syllable is typed, and the decoder keeps their characters but may choose other word boundaries around them. A much cheaper longer word still replaces them, as 重新 replaces 崇 plus 新.

When a model result arrives, the engine remembers the end of the reviewed Han prefix. As long as the next syllable is incomplete and the earlier spans match, the decoder uses the displayed characters as temporary picks for that decode and skips a redundant model request. A pending syllable can look like a single ASCII initial or even an English word such as `up` (ㄧㄣ). The engine checks whether the entire ambiguous suffix fits one unfinished syllable. Explicit English input bypasses this check. If typing outruns the model, the first review can still run during a pause. The next tone, a changed segmentation, an edit or new surrounding text reopens the review. These temporary picks never enter the user's selections or history.

The first job for new input sets the tentative corrections aside. Candidate zero is the decoder's reading of all current keys. Only the current keys and context determine which candidates compete. `LlmJob::shown` records whether there was no earlier correction to review (`Unreviewed`), the screen matches a current candidate (`Ranked`), or the screen lies outside this list (`Missing`). The winner replaces the tentative corrections. Candidate zero takes them all back. Without a score, the screen stays as it is and a missing candidate cannot supply a completion.

Refinement rounds for the same keys build on the corrections from the previous round. A confirmed correction also gets one, without predicting the continuation again. Manual choices and corrections undone with Backspace are never set aside.

### Token search

For Han input without editor text to the right, the engine passes eligible window paths up to the candidate limit (32 by default) without charging repeated suffixes against the 64-character budget. The lexicon and window generator still constrain which paths can enter the search.

On CPU, uncalibrated equal-length Han paths with finite costs share a token tree. When more paths need decoding than there are scratch sequences and the tree fits in the context, the predictor searches one beam. At each fork it combines the prefix log probability with the best available decoder adjustment among descendants. The original composition always survives. Other paths can fall out of the beam before later context would favor them. Siblings share recurrent state until they diverge. Completed paths retain their original indices for word checks and undo.

While the user types a syllable the scored composition can remain unchanged. Each llama model caches two completed searches (up to 64 candidates and 4096 bytes of context and candidate text per search) so the ordinary and guided batches can both hit. A full hit requires identical scoring context, candidate order, text and cost adjustments. Only the latest computed search can supply completed scores to a smaller or reordered request that fits without beam pruning and matches the context and token boundary. Pruned scores never transfer to a different request. Word checks, cancellation and editor generation checks still run. Resetting the model or clearing its token cache discards both entries.

The existing long-sentence cost weight of 2.0 still breaks competition between viable corrections for default CPU jobs with no surrounding context, at least seven Han characters and more than ten candidates. Setting `IME_RERANK_MIN_GAP=0` disables the initial skip and this weight. Raw score exports and explicit calibration keep exhaustive scoring.

Use `ime-cli jobs --gate` with the llama feature to inspect the first pass without loading a model. It accepts keystrokes and optional tab-separated context. Count `skip_rerank` among jobs with at least two candidates. For full conversion, compare `IME_RERANK_MIN_GAP=0 ime-cli eval --llm cases.tsv` with the default. Raw `jobs --llm` scores used for training always include skipped candidates.

On CPU, recurrent and hybrid models below 200 million parameters use seven candidate branches plus the main sequence. The bundled model uses this path. It limits microbatches and dense score output to 16 tokens per call. Larger recurrent and hybrid CPU models keep five branches. Other CPU models and GPU runs keep seven branches. Set `IME_LLAMA_BRANCHES` to an integer from 1 to 7 to override branch count without changing the buffer limits. A single branch disables beam pruning and uses the batched fallback.

For a lower-latency comparison, run the same input through `IME_LLAMA_BRANCHES=3 IME_LLM_TIMING=1 ime-cli type` and the default seven-branch build. Each input line contains keys and optionally a tab followed by editor context. Measure the `rerank` timings separately from ghost prediction. Repeat with `ime-cli eval --llm` on labeled sentences to check for lost paths. Prefer interleaved runs on the same CPU set. A wider beam uses more recurrent memory and can retain alternatives whose supporting context appears later.

In the batched fallback for uncalibrated CPU selection without right context, the scorer evaluates the batch containing the decoder choice first. Each remaining token contributes a nonpositive log probability, so a partial score with its usual cost adjustment bounds the final score from above. Later batches check this bound at most two tokens apart. A strict loss stops that path. Ties remain eligible. If a joint word check needs a discarded score, the predictor scores the winner and its variants together. Calibration, right-context edits, GPU inference and raw score exports keep full scoring.

A decoded prefix also provides the probability of the first differing token in later batches. Selection looks ahead up to 32 candidates and checks the resulting bound before copying recurrent state. It adds 0.25 log units to cross-batch estimates to allow for differences between quantized batch shapes. This tolerance comes from the score parity tests. Surviving paths accumulate their own scores. A final token can represent a set of continuations, so the single-token estimate only applies to nonfinal tokens.

On GNU Linux with exactly two allowed logical CPUs and two inference threads, multi-branch CPU selection temporarily places the two GNU OpenMP workers on separate CPUs. The placement ends on return, including cancellation. The daemon's IPC threads keep their affinity. Setting any of `OMP_PROC_BIND`, `OMP_PLACES`, `GOMP_CPU_AFFINITY` or `OMP_DYNAMIC` bypasses this placement. Other CPU counts and backends without the GNU OpenMP entry point use normal scheduling.

On Linux the daemon releases read-only bigram mappings from its resident set after validating all entries. Later lookups fault pages back in. Compare anonymous and file-backed PSS separately after identical typing workloads. Short runs underestimate the number of file pages touched during a long session.

The Linux CPU comparison against `0224752` used the bundled Q4_K_M model, two available cores and `OMP_THREAD_LIMIT=2`. Take the first 100 key sequences selected by `scripts/bench_idle.py` (every 14th input row), omit editor context and run `IME_LLM_TIMING=1 ime-cli eval --llm` in old, new, new, old order. Use a fixed placeholder target to emit every conversion for comparison. All 100 outputs matched in all four runs. This checks output parity, not accuracy against reference text.

Across 200 rerank timings per build, including skips, the mean fell from 89.1 to 69.1 ms and p95 from 317.9 to 226.7 ms. Restricting both builds to the same 96 timings above 0.1 ms gave a median of 156.1 versus 130.3 ms and p95 of 365.4 versus 280.2 ms. Both builds had a maximum near 1.59 seconds. These measurements exclude ghost generation and queue time.

### Rerank tail latency

The follow-up measured all 100 rerank timings per replay, including skipped jobs, with the same inputs as above. Both binaries ran on logical CPUs 2 and 3 with `OMP_THREAD_LIMIT=2`. The order was old, new, new, old, new, old, old, new. The baseline was `4619636`. All 400 conversions per build matched. Percentiles use nearest rank.

| Runs per build | Build | Mean (ms) | p95 (ms) | p99 (ms) | Maximum (ms) | Above 500 ms |
| --- | --- | ---: | ---: | ---: | ---: | ---: |
| All four | Baseline | 119.60 | 429.76 | 1431.81 | 2949.59 | 18 |
| All four | Updated | 57.62 | 207.84 | 296.07 | 684.74 | 1 |
| Last two | Baseline | 62.90 | 225.11 | 276.46 | 358.28 | 0 |
| Last two | Updated | 54.24 | 188.44 | 229.13 | 443.49 | 0 |

Concurrent compilation, compression and evaluation made the load uneven, particularly in the first half. The last two runs per build followed compilation and compression. The higher maximum in that subset illustrates how individual stalls vary. These measurements do not establish an upper latency limit.

A final replay after the competing corpus evaluation ended used the order new, old, old, new. Over 200 calls per build, p95 went from 184.90 to 175.76 ms, p99 from 217.69 to 218.80 ms and maximum from 399.03 to 282.73 ms. Neither build exceeded 500 ms. Across all six runs per build, every conversion matched.

A separate daemon test used `scripts/bench_idle.py` on the same CPUs with `--threads 2 --timing --sentences 20 --pause-ms 1050 --wakes 0` in old, new, new, old order. Over 40 rerank calls per build, p95 fell from 591.31 to 351.06 ms and maximum from 952.41 to 499.46 ms. Synchronous key p95 rose from 264 to 285 microseconds over 764 keys per build. The sample is small and background load varied.

### Insertion scoring

When both sides of an insertion contain editor text, uncalibrated selection compares the joint log score of each candidate and the existing suffix minus the score of the same candidate without the suffix. This estimates relative suffix support and requires a second scoring pass. Joint edit checks use the same comparison. Explicit calibration and raw score exports retain the original joint scores.

### Valid-syllable typo evaluation

Use the same packaged TSV and binary dictionaries for both decoders. The generator
takes the 500 most frequent distinct three- and four-character entries and makes
every one-key Dachen neighbour substitution whose result is a single-character
dictionary reading with the same tone. The clean file contains the source words.
These synthetic probes measure recovery within the lexicon. Their error rate
does not estimate how often users mistype.

```sh
python3 scripts/build_typo_eval.py dist/arch/src/lexicon.tsv target/typos --double
IME_TYPO_FIX=1 ime-cli eval target/typos/clean.tsv
IME_TYPO_FIX=1 ime-cli eval target/typos/typo.tsv
IME_TYPO_FIX=1 ime-cli eval target/typos/double.tsv
```

The optional double set shuffles the single-error probes with seed 2027 and
joins consecutive pairs. It measures whether both words survive composition
and may contain unnatural word sequences. Run all cases with the same settings. Older CLIs need the same environment
switch wired to `cfg.costs.typo_fix` for a comparison with typo fixing enabled.
The CLI exits with status 1 when a case misses. Check the final case count and
compare clean sentence suites as well as recovery on the synthetic set.
