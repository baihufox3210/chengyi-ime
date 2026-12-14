<img src="shells/fcitx5/icons/hicolor/scalable/apps/chengyi-ime.svg" alt="chengyi-ime" width="96">

# 澄意輸入法 Chengyi IME

[![CI](https://github.com/baihufox3210/chengyi-ime/actions/workflows/ci.yml/badge.svg)](https://github.com/baihufox3210/chengyi-ime/actions/workflows/ci.yml)
[![Rust 2024](https://img.shields.io/badge/Rust-2024_edition-DEA584?logo=rust&logoColor=white)](https://www.rust-lang.org/)
[![fcitx5](https://img.shields.io/badge/fcitx5-addon-2E7D32)](https://fcitx-im.org/)
[![Qt 6](https://img.shields.io/badge/Qt-6.5%2B-41CD52?logo=qt&logoColor=white)](https://www.qt.io/)
[![Arch Linux](https://img.shields.io/badge/Arch_Linux-PKGBUILD-1793D1?logo=archlinux&logoColor=white)](#arch-linux-recommended)
[![License: MIT](https://img.shields.io/badge/License-MIT-green.svg)](LICENSE)

A mixed Chinese–English Zhuyin (Bopomofo) input method for fcitx5, using the Dachen keyboard layout. There is no mode switch: type Chinese and English together, with a small on-device language model helping to pick characters. **All data stays on your computer and nothing is sent over the network** (the only network access is a model download you start yourself in the manager).

## Features

- **Mixed typing**: typing `hello su3cl3` gives "hello 你好". The engine decides which keys are English words and which are Zhuyin.
- **Whole-sentence conversion**: picks the most fluent sentence from word frequencies and context, and remembers the characters you choose.
- **Sliding preedit**: once the preedit holds more than 20 characters (English counts as half; adjustable in the settings), the first whole word is committed as you keep typing, so long sentences flow into the text instead of being cut off. Committed words stay as context for the next ones. Moving the cursor back into the preedit pauses this.
- **Context-aware candidates** (no language model needed): the candidate list is ordered by the words around the one you are fixing, including text already in the document, and by what you chose recently. Homophones with the same dictionary frequency (在/再) are told apart by how many dictionary words use each character. Recent choices count more than old ones (the weight halves every 60 days).
- **Language model assistance** (optional): runs a GGUF model locally through llama.cpp (on the CPU; a Vulkan GPU build is optional) to refine character choices, and shows a gray ghost-text hint after the cursor for what you may type next. A hint appears only when the model is confident enough. Phrases you have typed at least three times the same way are suggested straight from your own history, without waiting for the model. Pressing Backspace on an automatic fix twice for the same change stops that fix from being made again.
- **English candidates**: ships with a frequency-ranked word list of about 47,000 words. Press `↓` on an English word to list spelling fixes (teh → the), inflections (go → went) and completions (hel → hello).
- **Context-aware English**: finished English words are passed to the language model, which fixes inflections and commonly confused words from context, for example "I go to school yesterday" → went and "their is a cat" → there. Press Backspace to undo. Sentence starts and `i` are capitalized automatically.
- **Full-width punctuation**: like Microsoft Zhuyin, use `Ctrl` plus a punctuation key (`Ctrl` `Shift` for symbols that need Shift). Plain punctuation keys stay half-width.
- **Typo tolerance**: wrong tones, adjacent-key slips and one extra or missing key are all recovered automatically. Correctly typed readings always win.
- **Personalization**: ranking adapts to the words you choose, remembers words you often put together (for example "他" is often followed by "在"), and learns new words you compose yourself, such as names. Input history is encrypted before it is written to disk. Input in password fields, terminals and password managers is never recorded, and history is kept for 180 days. Terminals and password managers are recognised both by the flags fcitx5 reports and by program name (`data/privacy.txt`), because many terminals do not set the terminal flag.

## Installation

### Arch Linux (recommended)

Download the prebuilt package from the latest release and install it:

```sh
curl -LO https://github.com/baihufox3210/chengyi-ime/releases/latest/download/chengyi-ime-x86_64.pkg.tar.zst
curl -LO https://github.com/baihufox3210/chengyi-ime/releases/latest/download/SHA256SUMS
sha256sum -c SHA256SUMS
sudo pacman -U chengyi-ime-x86_64.pkg.tar.zst
systemctl --user enable --now chengyi-ime-daemon
fcitx5 -rd
```

Then add the "澄意注音" input method in the fcitx5 configuration (`fcitx5-configtool`). To upgrade, run the same `curl` and `pacman -U` commands again and restart the daemon with `systemctl --user restart chengyi-ime-daemon`.

To build the package yourself instead:

```sh
git clone https://github.com/baihufox3210/chengyi-ime.git
cd chengyi-ime/dist/arch
makepkg -si
```

The package contains the daemon (with llama.cpp, running on the CPU), the fcitx5 addon, the systemd user service, the Chinese lexicon and word-pair table built by `scripts/build_stats.sh --ptt` (downloaded from the GitHub release `data-stats-66d527b`; only word frequencies and word-pair numbers, no corpus text), the English word list (downloaded from FrequencyWords at build time and converted), and the language model chengyi-di Q4_K_M (about 15 MB, CC-BY-NC-SA-4.0, non-commercial use only). Every download is pinned to a fixed version and verified by SHA-256.

### Manual installation

Requires Rust (stable), CMake, clang, the fcitx5 development files, Qt 6.5 or newer (Qt Quick Controls, only for the personal dictionary manager) and Python 3.

```sh
cargo build --release --locked -p ime-daemon --features llama
sudo install -Dm755 target/release/chengyi-ime-daemon /usr/bin/chengyi-ime-daemon

cmake -S shells/fcitx5 -B build/fcitx5 -DCMAKE_INSTALL_PREFIX=/usr
cmake --build build/fcitx5
sudo cmake --install build/fcitx5

cmake -S shells/manager -B build/manager -DCMAKE_INSTALL_PREFIX=/usr
cmake --build build/manager
sudo cmake --install build/manager

install -Dm644 dist/systemd/chengyi-ime-daemon.service ~/.config/systemd/user/chengyi-ime-daemon.service
systemctl --user enable --now chengyi-ime-daemon

scripts/fetch_lexicon.sh
```

On a machine without network access, download the three files listed by `scripts/fetch_lexicon.sh --help` on another machine, copy them into one folder and run `scripts/fetch_lexicon.sh --from FOLDER`. The checksums are still verified.

`scripts/fetch_lexicon.sh` installs the plain libchewing-data lexicon. For the more accurate lexicon and word pairs that the package uses, download `lexicon-0e8a910.tsv` and `bigram-66d527b.tsv` from the release [`data-stats-66d527b`](https://github.com/baihufox3210/chengyi-ime/releases/tag/data-stats-66d527b) and save them as `~/.local/share/chengyi-ime/lexicon.tsv` and `~/.local/share/chengyi-ime/bigram.tsv`, or build them yourself (see [Building the statistics from open sources](#building-the-statistics-from-open-sources)). Remove any older `~/.local/share/chengyi-ime/unigram.tsv`, because these frequencies already include the corpus.

Put the language model at `~/.local/share/chengyi-ime/models/model.gguf`. Use `chengyi-di-Q4_K_M.gguf` from [baihufox/chengyi-di](https://huggingface.co/baihufox/chengyi-di), or the larger and more accurate `chengyi-lan-Q4_K_M.gguf` from [baihufox/chengyi-lan](https://huggingface.co/baihufox/chengyi-lan) (both CC-BY-NC-SA-4.0, non-commercial use only). Other Qwen3.5-architecture GGUF files also load, but the ggml-org build of Qwen3.5-0.8B merges `ssm_alpha` and `ssm_beta` into a single tensor, which the bundled llama.cpp cannot load; use the unsloth build of it instead. Without a model the input method still works, just without model assistance.

## Usage

| Key | Action |
|---|---|
| Zhuyin keys (Dachen) | Type Zhuyin; pressing a tone key converts the syllable to Chinese |
| Uppercase letter | Force English |
| `Tab` | Accept the gray hint when one is shown at the end; otherwise toggle the word before the cursor between Chinese and English, or after punctuation toggle full-width/half-width |
| `↓` | Open candidates (Chinese or English): with the cursor at the end it selects the word before the cursor, elsewhere the word after it. The last Chinese candidate is the Zhuyin itself (such as ㄅㄚˋ), for typing the symbols; it is not recorded in the input history. Choose with `1`–`9`, Space or `Enter`; `PageUp`/`PageDown` change page |
| `←` `→` (in candidates) | Previous/next page; the top of the window shows "page a/b". `↑` `↓` move the highlight one by one |
| `←` `→` `Home` `End` | Move the cursor by syllable (when candidates are closed) |
| `Tab` or `→` (at the end) | Accept the gray hint |
| `Shift` + `Tab` or `Shift` + `→` (at the end) | Accept only the next word of the gray hint; the rest stays shown |
| `Backspace` `Delete` | Delete one character at a time for converted text, one key at a time for Zhuyin and English still being typed |
| `Enter` | Commit |
| `Esc` | Clear the whole input |

Full-width punctuation (the mapping is in `data/zh/punctuation.txt`):

| Key | Output | Key | Output |
|---|---|---|---|
| `Ctrl` `,` | ， | `Ctrl` `Shift` `/` | ？ |
| `Ctrl` `.` | 。 | `Ctrl` `Shift` `1` | ！ |
| `Ctrl` `;` | ； | `Ctrl` `Shift` `;` | ： |
| `Ctrl` `'` | 、 | `Ctrl` `Shift` `[` `]` | 『 』 |
| `Ctrl` `[` `]` | 「 」 | `Ctrl` `Shift` `9` `0` | （ ） |
| `Ctrl` `/` | ／ | `Ctrl` `Shift` `,` `.` | 《 》 |
| | | `Ctrl` `Shift` `` ` `` | ～ |

When the composition is empty the punctuation is committed immediately; otherwise it is added to the composition and committed with the sentence. In a terminal `Ctrl` `[` is the same as Esc, so it is passed straight to the program. The fcitx5 clipboard addon uses `Ctrl` `;` by default; to type "；" you first need to change its trigger key in the fcitx5 settings.

## Personal dictionary manager

`chengyi-ime-manager` is a small Qt/QML window (it follows the system dark or light theme) that manages what the input method remembers through the daemon:

- **Personal words**: lists automatically learned and manually added words. "Forget" removes every trace of a word from the history (learned word, chosen characters, word pairings) immediately. "Clear all learned words" keeps selection frequencies and word pairings. "Clear all input history" wipes everything.
- **Add a word**: enter the word and its Zhuyin separated by spaces. If the Zhuyin is left empty, the most common reading of each character is filled in from the lexicon. Manually added words are exempt from the 180-day retention period and can only be removed by hand.
- **Language model**: shows the model in use and its state, lists the `.gguf` files in `~/.local/share/chengyi-ime/models/` and `/usr/share/chengyi-ime/models/`, and switches to the one you pick right away, without restarting the daemon. If the new model fails to load, the current one keeps running. The choice is remembered in `~/.config/chengyi-ime/model`; switching back to the bundled model removes that file. The official chengyi-lan builds (Q4_K_M, Q8_0, BF16) can be downloaded from Hugging Face into the personal folder; each download is pinned to a fixed revision and verified by SHA-256. Models you downloaded or added yourself can be deleted, except the one in use. `--model` and `IME_LLAMA_MODEL` take precedence and lock the choice.
- **Input test**: the input box at the bottom of the window is an ordinary text field for checking that the selected input method works. Sent messages appear above and can be deleted one by one or all at once; they disappear when the window closes. Input is recorded as usual by default. Checking "Don't record while testing" marks the box as a sensitive field, so input is neither written to the history nor sent to the language model.

A forgotten word can be learned again if you later compose it the same way.

The personal words page needs the daemon to be running without `--no-history`; the language model page needs it running without `--no-llm`.

## Configuration

Daemon options (`chengyi-ime-daemon --help`):

| Option | Description |
|---|---|
| `--lexicon FILE` | Chinese lexicon |
| `--bigram FILE` | Corpus word-pair bonuses, `bigram.bin` or `bigram.tsv` (optional; without it only your own word pairs are used) |
| `--unigram FILE` | Corpus frequency corrections (optional; without it the lexicon frequencies are used as they are) |
| `--english FILE` | English word list |
| `--model FILE` | GGUF language model (or the environment variable `IME_LLAMA_MODEL`). Set `IME_LLAMA_LOG` to any value to show llama.cpp's log, which is silent by default |
| `--llm-threads N` | Threads used by the language model |
| `--gpu-layers N` | Model layers placed on the GPU (Vulkan builds; all by default, `0` for CPU only). Without a usable GPU the model runs on the CPU |
| `--llm-idle SECS` | Unload the language model after this many idle seconds to free memory; it reloads in the background when typing resumes (default `300`, `0` keeps it loaded) |
| `--endpoint PATH` | IPC address |
| `--no-llm` | Disable the language model |
| `--no-history` | Disable input history |
| `--no-harden` | Keep core dumps and ptrace enabled (for debugging) |

To change the systemd service arguments, run `systemctl --user edit chengyi-ime-daemon`.

### Settings file

The typo tolerance switches and the preedit length can be changed in the fcitx5 configuration tool (澄意注音 → Configure), which writes `~/.config/chengyi-ime/config`. The file can also be edited by hand:

```
wrong_tones = on      # accept a syllable typed with the wrong tone
typo_fixing = off     # adjacent-key slips and one extra or missing key
preedit_chars = 20    # 0 to 50; past this many characters the first word is committed (0 = never)
```

The values above are the defaults. The daemon notices a changed file the next time a text field gets focus, so no restart is needed. Lines starting with `#` are comments (saving from the configuration tool rewrites the file without them). A line the daemon cannot understand is ignored and reported in a notification.

### Word weights

To reorder candidates without touching the lexicon, list words in `~/.config/chengyi-ime/weights.tsv`, one per line, as a word and a multiplier on its frequency:

```
哼    5      # rank 哼 above 亨
亨    0.2
```

A multiplier above 1 moves the word up, below 1 moves it down; it applies to every reading of that word, on top of what the daemon learns from your input. The daemon re-reads the file the next time a text field gets focus. Lines it cannot understand are ignored and reported in the log.

### Notifications

The daemon sends a desktop notification (through fcitx5) when something needs your attention: only the sample lexicon is installed, the input history is disabled because the key could not be obtained, or the settings file has a problem. The first time the daemon runs it also shows a short list of the main keys. Nothing is shown in password fields or terminals.

### Data file locations

The daemon looks for these files in `~/.local/share/chengyi-ime/` and then `/usr/share/chengyi-ime/`; the user directory wins:

| File | Content | If missing |
|---|---|---|
| `lexicon.tsv` | Chinese lexicon: `word<TAB>zhuyin<TAB>frequency` | Built-in sample (a few dozen words) |
| `english.txt` | English word list: one word per line, optional `<TAB>frequency` | Built-in sample (a few dozen words) |
| `bigram.bin` or `bigram.tsv` | Corpus word-pair bonuses: `previous<TAB>next<TAB>bonus`, where `。` stands for the start or end of a sentence; a row with an empty next word, `previous<TAB><TAB>cost`, is the back-off cost every word after `previous` pays. `ime-cli compile-bigram bigram.tsv bigram.bin` turns the text into a compact binary (5 bytes per pair, lossless for bonuses with up to 4 decimals) that the daemon memory-maps instead of parsing; within a directory `bigram.bin` is preferred | Not used |
| `unigram.tsv` | Corpus frequency corrections: `word<TAB>bonus` | Not used |
| `models/model.gguf` | Language model (unless another one is chosen in the manager) | Language model disabled |

See `data/zh/lexicon.sample.tsv` and `data/en/words.sample.txt` for the formats.

A lexicon may start with `#! word-penalty <ln>`, which adds that cost to every word; older versions read the line as a comment.

### Building the statistics from open sources

`scripts/build_stats.sh` rebuilds `lexicon.tsv` and `bigram.tsv` from sources with permissive licenses only, with no data from other input methods:

- the libchewing-data lexicon from `scripts/fetch_lexicon.sh` for words and readings (LGPL-2.1-or-later);
- McBopomofo's `phrase.occ` word counts and `BPMFMappings.txt` extra words (MIT);
- libchewing-data's `chewing_v4/bigram_p50.arpa` word-pair probabilities (CC BY 4.0);
- with `--ptt`, the PTT Gossiping question-and-reply corpus ([zake7749/Gossiping-Chinese-Corpus](https://github.com/zake7749/Gossiping-Chinese-Corpus), pinned and checked by SHA-256, about 60 MB), with lines that share 8 Han characters with the `eval/` sets left out;
- any corpus you add with `--corpus` (one paragraph per line).

The corpora are segmented and counted by `ime-cli ngram --counts`.

Word frequencies are a weighted mix of McBopomofo and the corpus (2:1). The word pairs form an interpolated bigram model, P(word | previous) = P\*(word | previous) + left(previous) × P(word), where P\* is chewing_v4's listed probabilities or the corpus counts after absolute discounting (D = 0.75), and left(previous) is the probability mass they leave over. The two sources are mixed linearly (3:3); a source that has never seen `previous` contributes P(word) alone. `bigram.tsv` stores ln(1 + P\* / (left × P(word))) for each pair and −ln left for each previous word, so the decoder's cost is exactly −ln P(word | previous), including the end of the sentence. Use the two files together and leave `unigram.tsv` out, because the corpus frequencies are already in the lexicon.

With `--kn`, the corpus share of the word frequencies uses Kneser-Ney continuation counts (how many different words come before a word) in place of raw counts. It measures about the same as raw counts (`--ptt --kn`: 83.9% / 85.8% against 83.8% / 85.1% below, and the same 87.5% / 92.9% with the language model), so it is off by default.

```sh
scripts/fetch_lexicon.sh /tmp/chengyi-base
IME_CLI=$PWD/target/release/ime-cli scripts/build_stats.sh --base /tmp/chengyi-base/lexicon.tsv \
  --ptt ~/.local/share/chengyi-ime
```

The package ships the output of this command as the release `data-stats-66d527b`. One input differs from a local run: the cloud machine that built it could not reach Codeberg, so its chewing_v4 word pairs come from the filtered copy `bigram/chewing-v4.tsv` in the 0c-ime-data release `bigram-20261019` (only pairs whose two words are both in 0c's lexicon, SHA-256 `67fc25d6…`), not from the full `bigram_p50.arpa`. A local run therefore produces slightly different tables. The `bigram.tsv` holds about 7.5 million rows (150 MB). The package converts it to a 40 MB `bigram.bin` at build time; the daemon maps it read-only, so loading takes about 0.3 seconds and no extra memory, and the pages it reads are file cache the kernel can reclaim. Parsing the text instead needs about 400 MB while loading and keeps about 55 MB more resident.

The PTT text covers conversation; news text is still missing, so add a news corpus with `--corpus` if you have one. `data/zh/corpus/placeholder-generated.txt` is a small generated placeholder for that kind of text; see [its README](data/zh/corpus/README.md).

Measured with `ime-cli eval`, decoder only (no language model), whole-sentence accuracy on 2,094 Common Voice zh-TW sentences and a 141-sentence held-out set:

| Data | Common Voice | Held-out |
|---|---|---|
| Older release tables (`data-bigram-610b008`, `data-unigram-3f95c51`) | 79.8% | 80.9% |
| `build_stats.sh` without a corpus | 81.5% | 79.4% |
| `build_stats.sh` with the placeholder corpus | 81.4% | 83.7% |
| `build_stats.sh --ptt` (release `data-stats-66d527b`, shipped) | 83.8% | 85.1% |

With the chengyi-lan language model (`ime-cli eval --llm`), `build_stats.sh --ptt` measures 87.5% on Common Voice and 92.9% on the held-out set. It has not been measured with chengyi-di yet.

### History key

The input history (`~/.local/share/chengyi-ime/history.log`) is encrypted with ChaCha20-Poly1305. The key is created automatically on first run in `~/.config/chengyi-ime/keys/` (mode 0600); there is nothing to set up.

## Development

```sh
cargo test --workspace
cargo clippy --workspace --all-targets -- -D warnings
cargo fmt --check

IME_LLAMA_MODEL=$PWD/dist/arch/chengyi-di-Q4_K_M-2be7348.gguf \
  cargo test --release -p ime-predictor --features llama -- --ignored --test-threads=1

IME_LEXICON=~/.local/share/chengyi-ime/lexicon.tsv cargo run -p ime-cli -- nbest 3 su3cl3

IME_LEXICON=~/.local/share/chengyi-ime/lexicon.tsv IME_ENGLISH=~/.local/share/chengyi-ime/english.txt \
  cargo run --release -p ime-cli -- eval eval/homophones.tsv
```

`ime-cli` reads `IME_LEXICON`, `IME_ENGLISH`, `IME_BIGRAM` (corpus word-pair bonuses, optional) and `IME_UNIGRAM` (corpus frequency corrections, optional) for the data files, `IME_LLAMA_MODEL` for `--llm`, and `IME_LLAMA_LOG` to show llama.cpp's log. `IME_SWITCH_BIAS`, `IME_COST_WEIGHT`, `IME_SWITCH_MARGIN` and `IME_GHOST_MIN_PROB` override the model weights and thresholds for tuning (see `ime-cli --help`).

The eval files are `keys<TAB>expected text[<TAB>text before the cursor]`. `eval/cases.tsv` and `eval/homophones.tsv` only hold cases that pass and guard against regressions; `eval/hard.tsv` lists everyday sentences the decoder alone still gets wrong, to track progress. Add `--llm` to run the cases through the full input engine with the language model:

```sh
IME_LEXICON=/usr/share/chengyi-ime/lexicon.tsv IME_ENGLISH=/usr/share/chengyi-ime/english.txt \
IME_LLAMA_MODEL=/usr/share/chengyi-ime/models/model.gguf \
  cargo run --release -p ime-cli --features vulkan -- eval --llm eval/hard.tsv
```

`replay` measures accuracy on your own typing. It decrypts your local input history, turns each committed sentence back into Dachen keys using the lexicon's readings, types it again and prints only totals. With `--llm` it also counts how many sentences the language model fixed or broke. `--show` additionally prints the sentences it got wrong, to the terminal only. History only keeps Chinese words, so text around English and punctuation is joined together.

```sh
IME_LEXICON=/usr/share/chengyi-ime/lexicon.tsv IME_ENGLISH=/usr/share/chengyi-ime/english.txt \
IME_LLAMA_MODEL=/usr/share/chengyi-ime/models/model.gguf \
  cargo run --release -p ime-cli --features vulkan -- replay --llm
```

| Crate | Content |
|---|---|
| `ime-protocol` | Wire protocol between the daemon and the input method shells |
| `ime-core` | Zhuyin parsing, mixed-language segmentation, sentence decoding, input engine |
| `ime-predictor` | Language model scoring and ghost-text prediction (the `llama` feature enables llama.cpp, `vulkan` adds GPU support) |
| `ime-history` | Encrypted input history and personal word frequencies |
| `ime-platform` | Paths, IPC, key storage |
| `ime-daemon` | Background service |
| `ime-client-ffi` | C ABI used by the input method shells |
| `ime-cli` | Command-line tool: decode, list candidates, run the eval set |
| `shells/fcitx5` | fcitx5 addon (C++) |
| `shells/manager` | Personal dictionary and input test window (Qt 6/QML) |

### Releases

Pushing a tag `v<version>` that matches `pkgver` in `dist/arch/PKGBUILD` makes the `release` workflow build the package in an Arch Linux container and publish it with its checksum as a GitHub release:

```sh
git tag v1.1.0
git push origin v1.1.0
```

Running the workflow by hand from the Actions page builds the package without publishing it and keeps it as a workflow artifact. The lexicon and word-pair tables are not in the repository; the PKGBUILD downloads them from the release `data-stats-<hash>`, which holds the output of `scripts/build_stats.sh --ptt`. The older corpus tables (`data-bigram-<hash>`, `data-unigram-<hash>`) are no longer packaged.

## License

The code is released under the MIT license, see [LICENSE](LICENSE). The full list of third-party licenses is in [THIRD_PARTY_LICENSES.md](THIRD_PARTY_LICENSES.md).

Data used in addition:

- The Chinese lexicon is converted from [libchewing-data](https://github.com/chewing/libchewing-data), LGPL-2.1-or-later, Copyright (c) libchewing Core Team. It is not compiled into the program and is downloaded only at install or packaging time.
- The packaged word frequencies and word pairs also use [McBopomofo](https://github.com/openvanilla/McBopomofo) word counts (MIT, Copyright (c) 2011-2026 Mengjuei Hsieh et al.), libchewing-data chewing_v4 word pairs (CC BY 4.0, libchewing Core Team) and counts from the [Gossiping-Chinese-Corpus](https://github.com/zake7749/Gossiping-Chinese-Corpus) (repository Apache-2.0, Kai-Chou Yang; text by PTT users; DOI 10.34740/DVS/676336). Only numbers derived from the corpus are shipped, never its text.
- The English word list is converted from [FrequencyWords](https://github.com/hermitdave/FrequencyWords), CC-BY-SA-4.0, Copyright (c) Hermit Dave. It is likewise downloaded only at install or packaging time.
- The language model [chengyi-di](https://huggingface.co/baihufox/chengyi-di), CC-BY-NC-SA-4.0 (non-commercial use only), distilled from [chengyi-lan](https://huggingface.co/baihufox/chengyi-lan). Both are trained from scratch and are not derived from Qwen weights.
