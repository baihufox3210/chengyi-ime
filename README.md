<div align="center">

<img src="shells/fcitx5/icons/hicolor/scalable/apps/chengyi-ime.svg" width="88" alt="澄意注音">

<h1>澄意輸入法 · Chengyi IME</h1>

<p>Mixed Chinese–English Zhuyin input for fcitx5, with a small on-device language model.<br>
No mode switch. Nothing leaves your computer.</p>

<p>
<a href="https://github.com/baihufox3210/chengyi-ime/actions/workflows/ci.yml"><img src="https://github.com/baihufox3210/chengyi-ime/actions/workflows/ci.yml/badge.svg" alt="CI"></a>
<a href="https://github.com/baihufox3210/chengyi-ime/releases/latest"><img src="https://img.shields.io/github/v/release/baihufox3210/chengyi-ime?color=355c8c" alt="Release"></a>
<a href="#install"><img src="https://img.shields.io/badge/Arch_Linux-PKGBUILD-355c8c?logo=archlinux&logoColor=white" alt="Arch Linux"></a>
<a href="LICENSE"><img src="https://img.shields.io/badge/license-MIT-355c8c" alt="MIT"></a>
</p>

<p>
<a href="#install">Install</a> ·
<a href="#keys">Keys</a> ·
<a href="#configuration">Configuration</a> ·
<a href="docs/data.md">Data</a> ·
<a href="docs/development.md">Development</a>
</p>

<img src="docs/assets/preview.svg" width="760" alt="Typing hello su3cl3 gives hello 你好, with a gray hint after the cursor">

</div>

## Features

- **No mode switch.** Type `hello su3cl3` and get "hello 你好". English and Dachen Zhuyin are told apart key by key.
- **Whole-sentence conversion** from word frequencies, word pairs and the text around the cursor.
- **Sentence patterns.** Built-in rules look at what a verb acts on and where it stands, so 幫我寄一下明信片 is not written with 記, and 你載了小孩沒有 is not written with 在.
- **On-device language model** (optional, llama.cpp). It refines character choices, can fix English word choices in context and shows likely continuations as gray ghost text.
- **Type it the way you say it.** 播放 works as ㄅㄛ or ㄅㄛˋ, 暫時 as ㄗㄢˋ or ㄓㄢˋ, 氣氛 as ㄈㄣ or ㄈㄣˋ.
- **Follows the text before the cursor.** It prefers the names, 她 or 他, and 台 or 臺 you have just used. With history enabled, repeated manual choices also guide 台／臺, 裡／裏 and 了解／瞭解 in new fields. For example, choosing 這裏 can promote 那裏. Local spelling cues take priority. Clearing automatic history resets these preferences.
- **Forgiving.** Wrong tones, adjacent-key slips and one extra or missing key are recovered.
- **Learns from you.** Chosen words, word pairs and new words such as names. History is encrypted, kept 180 days, and never recorded in password fields or terminals.
- **Sliding preedit.** Long sentences flow into the text instead of being cut off.
- **Manager window** (Qt 6) to edit learned words, switch models and test input.

## Install

### Windows 11 x64

Download [the latest Windows x64 installer](https://github.com/baihufox3210/chengyi-ime/releases/latest/download/chengyi-ime-windows-x64-setup.exe). Run it again to repair registration and startup. Use **檢查更新** in the manager to upgrade. Reopen running applications to load the new input method. Verify the installer against SHA256SUMS on the same release. See the [Windows guide](shells/windows-tsf/README.md) for details.

### Arch Linux

Run `./install.sh --repair` from a checkout to enable the installed service and reload the current desktop session without a download. Save any unfinished composition first. The manager’s **複製診斷資訊** button copies platform, version and connection states to the clipboard. It leaves out typed text and file paths.

```sh
curl -fsSL https://raw.githubusercontent.com/baihufox3210/chengyi-ime/master/install.sh | bash
```

This downloads the latest release package, checks its SHA-256, installs it (sudo is asked only for `pacman -U`), enables the daemon and restarts fcitx5 with the patched Classic UI. No re-login needed. Run it again to upgrade, or use the update button at the bottom of the manager's sidebar (**更新 vX.Y.Z**). The latter requires a pacman installation, curl, polkit and a desktop authentication agent. It checks GitHub for a newer stable version, verifies the package checksum, name and version, then asks for system authorization to install with pacman. The manager can reuse a verified package if authorization or installation fails. After installation it checks that the daemon responds and that Fcitx has loaded the new addon. If that check fails, **重新載入輸入法** in the same sidebar area retries the desktop reload. Reopen the manager to use the new interface.

Then add **澄意注音** in `fcitx5-configtool`.

The package includes a patched Classic UI so the [symbol-picker grid](docs/plugins.md) is on by default — no extra setup. It installs as a private fcitx5 addon (it does not touch the stock `fcitx5` package) and is enabled through `/usr/lib/environment.d/50-chengyi-ime.conf` and `/etc/profile.d/chengyi-ime.sh`. `install.sh` applies it to the running session immediately; if you install the package by hand with `pacman -U`, run `/usr/lib/chengyi-ime/reload-session` as your desktop user. It links only against fcitx5's stable public libraries, like the input method addon itself, so it keeps working across fcitx5 5.x updates.

The package includes the `chengyi-light` and `chengyi-dark` candidate-panel themes. The patched Classic UI follows the desktop color scheme by default. Existing Fcitx5 theme settings take precedence until you select a theme in the manager.

To keep a theme across restarts, open **澄意注音** from the application menu and select **淺色** (Light) or **深色** (Dark). This applies to the manager and to candidate windows for all input methods using Fcitx5 Classic UI. Select **跟隨系統** (Follow system) to switch with the desktop color scheme again.

Or build the package yourself:

```sh
git clone https://github.com/baihufox3210/chengyi-ime.git
cd chengyi-ime
./install.sh --build
```

`install.sh --build` builds the package from the checkout instead of downloading it, installs it, enables the daemon, applies the symbol-grid environment to your running session and restarts fcitx5, so nothing needs a re-login.

The package holds the daemon, the fcitx5 addon, the manager, the systemd user service, the lexicon and word-pair tables from release [`data-stats-9f0b7c9`](https://github.com/baihufox3210/chengyi-ime/releases/tag/data-stats-9f0b7c9), the English word list and the chengyi-di language model (about 15 MB). The release package also has a second daemon for processors with AVX2 (x86-64-v3), which the first one switches to at startup. The PKGBUILD pins and checks its data downloads. The quick installer fetches the package and its checksum from the same release. To verify against an independently trusted SHA-256, run `CHENGYI_PACKAGE_SHA256="$trusted_digest" ./install.sh` from a trusted checkout.

<details>
<summary><b>Other distributions (manual build)</b></summary>

<br>

Needs Rust (stable), CMake, clang, fcitx5 development files, `rsvg-convert` (librsvg), Qt 6.5+ (Qt Quick Controls and Qt SVG, for the manager only) and Python 3.

Run Cargo from the repository root. On x86-64 Linux with glibc, Cargo uses the build machine's CPU features by default, including AVX2 when available. Rebuild on the destination machine if its CPU differs. For a portable single binary, set `RUSTFLAGS="-C target-cpu=x86-64"`. For automatic selection at startup, use the Arch package, which builds both variants by default.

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
scripts/fetch_lexicon.sh
systemctl --user daemon-reload
systemctl --user enable --now chengyi-ime-daemon
```

`scripts/fetch_lexicon.sh` installs the libchewing-data lexicon with Ministry of Education word choices. For offline installation, download the files listed by `scripts/fetch_lexicon.sh --help` and run `scripts/fetch_lexicon.sh --from FOLDER`.

The packaged word frequencies and pairs come from release [`data-stats-9f0b7c9`](https://github.com/baihufox3210/chengyi-ime/releases/tag/data-stats-9f0b7c9). For a manual installation, put `bigram-9f0b7c9.tsv` in the data directory as `bigram.tsv`. Run `scripts/build_stats.py adjust` on `lexicon-f6f4f55.tsv` and append the reading adjustments and supplement before applying the Ministry of Education word choices and installing the result as `lexicon.tsv`. See [the data guide](docs/data.md#ministry-of-education-word-choices).

Put a model at `~/.local/share/chengyi-ime/models/model.gguf`: `chengyi-di-Q4_K_M.gguf` from [baihufox/chengyi-di](https://huggingface.co/baihufox/chengyi-di), or the larger, more accurate `chengyi-lan-Q4_K_M.gguf` from [baihufox/chengyi-lan](https://huggingface.co/baihufox/chengyi-lan). After adding or updating data files, run `systemctl --user restart chengyi-ime-daemon` to reload them. Other Qwen3.5-architecture GGUF files load too, but for Qwen3.5-0.8B use the unsloth build, not the ggml-org one. Without a model the input method still works, just without model assistance.

</details>

## Keys

| Key | Action |
|---|---|
| Dachen keys | Type Zhuyin; a tone key converts the syllable |
| Uppercase letter | Force English |
| `↓` | Chinese character and word candidates, or English word candidates; pick with `1`–`9`, Space or `Enter` |
| `Tab` or `→` at the end | Accept the gray hint (add `Shift` to take one word) |
| `Tab` with no hint | Toggle the word before the cursor between Chinese and English |
| `Ctrl` + punctuation | Full-width punctuation (`Ctrl` `Shift` for shifted symbols) |
| `Ctrl` + `Alt` + `E` | Open the emoji picker |
| `Ctrl` + `Alt` + `K` | Open the kaomoji picker |
| `Enter` / `Esc` | Commit / clear |

<details>
<summary><b>All keys and punctuation</b></summary>

<br>

| Key | Action |
|---|---|
| `↓` | At the end, Chinese candidates ending at the cursor. Elsewhere, move to the first syllable of the word you want to select. Single characters and whole words appear in the same list. The last Chinese candidate is the Zhuyin itself (such as ㄅㄚˋ) and is not recorded in history |
| `←` `→` in candidates | Previous / next page ("page a/b" at the top). `↑` `↓` move the highlight; `PageUp` `PageDown` also change page |
| `←` `→` `Home` `End` | Move the cursor by syllable |
| `Tab` after punctuation | Toggle full-width / half-width |
| Numeric keypad | Types digits and `.` `+` `-` `*` `/` themselves, never Zhuyin. In an open candidate list, digits pick as usual |
| `Backspace` `Delete` | One character of converted text, one key of Zhuyin or English still being typed. On an automatic fix, Backspace undoes it; undoing the same fix twice stops it for good |

| Key | Output | Key | Output |
|---|---|---|---|
| `Ctrl` `,` | ， | `Ctrl` `Shift` `/` | ？ |
| `Ctrl` `.` | 。 | `Ctrl` `Shift` `1` | ！ |
| `Ctrl` `;` | ； | `Ctrl` `Shift` `;` | ： |
| `Ctrl` `'` | 、 | `Ctrl` `Shift` `[` `]` | 『 』 |
| `Ctrl` `[` `]` | 「 」 | `Ctrl` `Shift` `9` `0` | （ ） |
| `Ctrl` `/` | ／ | `Ctrl` `Shift` `,` `.` | 《 》 |
| | | `Ctrl` `Shift` `` ` `` | ～ |

The mapping is in `data/zh/punctuation.txt`. With an empty composition, punctuation is committed at once. In a terminal `Ctrl` `[` is Esc and goes to the program. The fcitx5 clipboard addon uses `Ctrl` `;` by default; change its trigger key to type "；".

</details>

## Manager

`chengyi-ime-manager` works through the daemon:

- **Personal words.** When you change a candidate and commit the Chinese phrase, input history can remember the phrase with its typed Zhuyin. A newly learned phrase appears in the candidates immediately. Selecting and committing it again gives it priority over common words with the same reading. You can forget a word or phrase, add a word with its Zhuyin, or clear learned words or all history. Leave Zhuyin blank to use the most common reading. Words you add stay until you remove them.
- **Language model.** Switch between the `.gguf` files in `~/.local/share/chengyi-ime/models/` and `/usr/share/chengyi-ime/models/` without a restart, or download the official chengyi-di and chengyi-lan builds. To repair a personal copy, switch away from it and choose **修復** (size mismatch) or **重新下載** in the catalog. A model that failed to load can be removed directly. The manager checks the size and SHA-256 before replacing a file. `--model` and `IME_LLAMA_MODEL` override the choice.
- **Input settings.** Choose right-context scoring, the preedit length limit, wrong-tone tolerance and nearby-key correction. Advanced controls cover candidate pages, predictive text, history recording and model resources.
- **Input test.** A plain text field for trying the input method. Test input stays out of history. The local model can still assist with character selection.
- **Plugins.** See the plugins loaded by the daemon and open your plugin folder.

## Configuration

The manager and the Fcitx 5 configuration tool (澄意注音 → Configure) share `~/.config/chengyi-ime/config`. These are the defaults:

```
wrong_tones = on
typo_fixing = off
preedit_chars = 20
right_context = full
page_size = 9
ghost_chars = 8
history = on
auto_space = on
auto_casing = on
auto_correct = on
llm_idle = 300
llm_threads = 2
gpu_layers = 999
```

`wrong_tones` accepts a wrong tone. In mixed input, a nearby syllable can support a correction when the two readings form a word in the dictionary. For example, `hello s3cl3` (a missing key) and `hello us3cl3` (two keys in reverse order) both give "hello 你好". Turn on `typo_fixing` to also consider isolated typos. If a nearby key produces a valid syllable with the same tone, the engine can recover an unambiguous three- or four-syllable word. It preserves exact dictionary matches. Separate words can each receive a repair in one composition. Press Backspace immediately to undo the last repair while keeping earlier ones. `preedit_chars` (0–50, 0 = no character-based limit) sets the target preedit length. Sliding commits complete leading words. If a cut would split a possible compound or an unfinished dictionary word, the preedit can temporarily exceed both the character and keystroke limits. Changes apply the next time a text field gets focus.

Use `right_context = fast` (two characters), `full` (default, up to eight) or `off`. An explicit setting takes precedence over the legacy `IME_RIGHT_CONTEXT` environment variable.

The following changes also apply on the next focus.

- `page_size` sets the number of candidates per page (1–9). The symbol grid keeps 24 entries per page.
- `ghost_chars` limits predictive text (1–32). Set it to 0 to hide suggestions and keep model-assisted character selection. For model predictions, an English word counts as one unit.
- `auto_space` puts a space between Chinese and English letters or digits.
- `auto_casing` writes known names the usual way, such as `github` as GitHub. The list is in [`data/en/terms.txt`](data/en/terms.txt).
- `auto_correct` fixes clear English typos once the word is finished, and lets the language model read a syllable such as `ai` as the name it also spells.
- Repeated corrected phrases can promote adjacent characters in new sentences when you explicitly picked one of them. This bounded preference uses existing local history and decays with age.
- `history = off` pauses automatic recording. Existing personal words remain available and can still be edited. Use the daemon option `--no-history` to disable the history service entirely.

Restart the daemon with `systemctl --user restart chengyi-ime-daemon` after changing model resources. Explicit command-line options override the corresponding settings.

- `llm_idle` sets the idle interval in seconds (0–86400, default 300). The model unloads after predictor inactivity. On Linux, the daemon also releases resident dictionary pages after the same interval without key events across all clients, including with `--no-llm`. The mappings remain valid and pages return on demand. Set it to 0 to disable both actions.
- `llm_threads` sets the number of model CPU threads (1–64, default 2). The daemon favors responsive typing. A higher value can speed up individual predictions on machines with spare cores. Set `llm_threads = auto` (0 in the settings UI) to enable dynamic scheduling on Linux GNU CPU builds. During typing the daemon uses up to two threads. Normally it allows three threads after 50 ms and four after 150 ms, capped by available parallelism. Consistent long pauses allow earlier increases. When consecutive pauses differ by more than 20%, the daemon delays increases to 180 and 450 ms until three consecutive comparisons agree or the input history expires. Near a predicted keystroke the daemon temporarily returns to two threads. The change takes effect at the next decode. GPU offload and other platforms fall back to two threads in auto mode.
- `gpu_layers` sets how many layers to offload in Vulkan builds (0–999). Use 0 for CPU only or 999 for all layers.

To move a word up or down without touching the lexicon, give it a multiplier in `~/.config/chengyi-ime/weights.tsv`:

```
哼    5
亨    0.2
```

### Plugins

Drop a folder under `~/.local/share/chengyi-ime/plugins/` to add your own words, phrases, symbols and text macros (type a trigger such as `omw`, press <kbd>↓</kbd>, get its expansion). Plugins are pure data — nothing runs as code. See [docs/plugins.md](docs/plugins.md).

<details>
<summary><b>Daemon options</b></summary>

<br>

Change them with `systemctl --user edit chengyi-ime-daemon`.

| Option | Description |
|---|---|
| `--lexicon FILE` | Chinese lexicon |
| `--bigram FILE` | Word-pair table, `bigram.bin` or `bigram.tsv` |
| `--unigram FILE` | Frequency corrections (older tables only) |
| `--english FILE` | English word list |
| `--model FILE` | GGUF model (or `IME_LLAMA_MODEL`; set `IME_LLAMA_LOG` to see llama.cpp's log) |
| `--llm-threads N` | Model threads, or use `--llm-threads auto` for dynamic scheduling |
| `--gpu-layers N` | Layers on the GPU in Vulkan builds (all by default, `0` = CPU) |
| `--llm-idle SECS` | Idle interval for model unloading and Linux dictionary page release (default `300`, `0` disables both) |
| `--endpoint PATH` | IPC address |
| `--no-llm` | No language model |
| `--no-history` | No input history |
| `--no-harden` | Keep core dumps and ptrace (debugging) |

Data files are looked up in `~/.local/share/chengyi-ime/`, then `/usr/share/chengyi-ime/`. Their formats are in [docs/data.md](docs/data.md).

</details>

<details>
<summary><b>Privacy</b></summary>

<br>

- The manager checks GitHub for a new stable release at startup and every six hours while open. Package and model downloads start when you request them. No input history is sent.
- History (`~/.local/share/chengyi-ime/history.log`) is encrypted with ChaCha20-Poly1305. The key is created on first run in `~/.config/chengyi-ime/keys/` (mode 0600).
- Nothing is recorded in password fields, terminals or password managers. Terminals are also recognised by program name (`data/privacy.txt`), since many do not set fcitx5's terminal flag.
- **Right context** defaults to full mode. In eligible fields without a selection, Fcitx can send up to eight characters after the cursor to the local daemon for scoring. Fast mode limits this to two. Choose Off in the manager to disable it. This suffix stays out of history and ghost text. See [the evaluation procedure](eval/lm/README.md#游標右文實驗).
- History is kept for 180 days, except words you add by hand. **設定 → 資料 → 清除輸入紀錄** removes automatic learning, selection frequencies and word associations while keeping manually added words. **設定 → 資料 → 清除全部輸入紀錄** also deletes manually added words. Neither action changes the recording switch.

</details>

## Accuracy

Whole-sentence accuracy on fixed keystrokes with the packaged 1.6.6 data, without surrounding text. See [reproduction details](docs/data.md#accuracy).

| Mode | Common Voice zh-TW (2,059) | Held-out (139) |
|---|---:|---:|
| Decoder only | 83.3% | 89.2% |
| With chengyi-di Q4_K_M on CPU | 86.4% | 96.4% |

Earlier measurements used a different set of keystrokes and data tables.

| | Common Voice zh-TW (2,094) | Held-out (141) |
|---|---|---|
| Decoder only | 83.8% | 85.1% |
| With chengyi-lan | 87.5% | 92.9% |

Use the same keystrokes when comparing models. The sample counts differ between these two tables.

## License

The code is [MIT](LICENSE). Data is downloaded at install or packaging time, never compiled in:

- Chinese lexicon: [libchewing-data](https://github.com/chewing/libchewing-data), LGPL-2.1-or-later, libchewing Core Team.
- Standard word forms and readings: Ministry of Education, R.O.C., [Concised Mandarin Chinese Dictionary](https://dict.concised.moe.edu.tw/) version `2014_20260929`, CC BY-ND 3.0 Taiwan.
- Word frequencies and pairs: [McBopomofo](https://github.com/openvanilla/McBopomofo) word counts (MIT, Mengjuei Hsieh et al.), libchewing-data chewing_v4 word pairs (CC BY 4.0, libchewing Core Team) and counts from the [Gossiping-Chinese-Corpus](https://github.com/zake7749/Gossiping-Chinese-Corpus) (repository Apache-2.0, Kai-Chou Yang; text by PTT users; DOI 10.34740/DVS/676336). Only numbers are shipped, never corpus text.
- Common names: Taiwan name statistics as listed in [Faker](https://github.com/joke2k/faker) (MIT), plus names added by hand.
- English word list: [FrequencyWords](https://github.com/hermitdave/FrequencyWords), CC-BY-SA-4.0, Hermit Dave.
- Language models: [chengyi-di](https://huggingface.co/baihufox/chengyi-di) and [chengyi-lan](https://huggingface.co/baihufox/chengyi-lan), CC-BY-NC-SA-4.0, **non-commercial use only**. Trained from scratch, not derived from Qwen weights.

Everything else is in [THIRD_PARTY_LICENSES.md](THIRD_PARTY_LICENSES.md).

### Desktop performance checks

On Linux, build the release daemon with `--features llama` and run `cargo build --release -p ime-client-ffi --example memory_input`. From this checkout run:

```sh
python3 scripts/bench_idle.py /usr/share target/release/chengyi-ime-daemon --sentences 50 --pause-ms 0,15,45 --timing
```

Use a data root containing `chengyi-ime/`. The JSON reports socket readiness, a first key probe including client startup, per-key latency, resident memory and CPU time during the idle interval. Timing logs on stderr include dictionary and model loads, queued jobs replaced before inference and cancellations during inference. Omit `--timing` for latency comparisons. The Windows TSF connection test reports timer messages on the test thread while switching between simulated programs.
