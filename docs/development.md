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

Each eval row starts with the keys and expected text in separate tab-delimited columns. The optional third column is the text before the cursor. Subsequent columns list accepted spellings for that case. Leave the third column empty when listing alternate spellings without context. `eval/cases.tsv` and `eval/homophones.tsv` guard against regressions. `eval/hard.tsv` holds everyday sentences the decoder alone still gets wrong. Add `--llm` to run the full engine with the model.

`ime-cli eval --candidates eval/hard.tsv` counts decoder misses whose expected text appears in the first model candidate list. `eval/moe.tsv` checks exact preferred spellings with the Ministry of Education lexicon data enabled.

```sh
IME_LEXICON=/usr/share/chengyi-ime/lexicon.tsv IME_ENGLISH=/usr/share/chengyi-ime/english.txt \
IME_LLAMA_MODEL=/usr/share/chengyi-ime/models/model.gguf \
  cargo run --release -p ime-cli --features vulkan -- eval --llm eval/hard.tsv
```

Model benchmarks live in [`eval/lm`](../eval/lm/README.md) and [`eval/bench`](../eval/bench/README.md).

Set `IME_LLM_TIMING=1` on the daemon to log model reload and warm-up, candidate preparation, reranking and prediction times. Queue time includes the debounce and any reload that overlaps it. The timing logs contain durations and stage names. Use the `ime-client-ffi` example `latency` to measure from the last key to the first asynchronous preedit update. On a test daemon, use `--llm-idle 1` to measure idle reloads, or `--llm-idle 0` to measure a resident model.

### Replay your own typing

`replay` decrypts your local history, turns each committed sentence back into Dachen keys, types it again and prints totals only. `--llm` also counts sentences the model fixed or broke; `--show` prints the misses to the terminal. History keeps Chinese words only, so text around English and punctuation is joined.

```sh
IME_LEXICON=/usr/share/chengyi-ime/lexicon.tsv IME_ENGLISH=/usr/share/chengyi-ime/english.txt \
IME_LLAMA_MODEL=/usr/share/chengyi-ime/models/model.gguf \
  cargo run --release -p ime-cli --features vulkan -- replay --llm
```

## Releases

Pushing a tag `v<version>` that matches `pkgver` in `dist/arch/PKGBUILD` builds the package in an Arch container and publishes it with `SHA256SUMS`:

```sh
git tag v1.4.0
git push origin v1.4.0
```

Running the `release` workflow by hand builds without publishing and keeps the package as an artifact. The lexicon and word-pair tables are not in the repository; the PKGBUILD downloads them from the release `data-stats-<hash>` (see [data.md](data.md)).

For a Windows 11 x64 preview, dispatch the same workflow with `-f package=windows-preview` on the branch to package. It builds the CPU bundle with the pinned release data, tests installation and startup on Windows, and uploads the ZIP and SHA-256 manifest in the `windows-x64-preview` artifact. Download both files and attach them to a GitHub prerelease with a tag of the form `windows-v<version>-preview.<number>`. Use the build run's commit as the tag target so the release's source matches the binaries.
