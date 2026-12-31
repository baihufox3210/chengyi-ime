# Third-party licenses

chengyi-ime itself is released under the [MIT License](LICENSE). This file lists everything else that is downloaded, linked or loaded when you build, package or run it, and what each license asks of you.

Last reviewed: 2026-12-15.

## At a glance

| Component | License | Ships as | Obligation when redistributing |
|---|---|---|---|
| [FrequencyWords](https://github.com/hermitdave/FrequencyWords) word list | CC-BY-SA-4.0 | Data file `english.txt`, downloaded at install time | Credit the authors and keep the converted list under CC-BY-SA-4.0 |
| [Concised Mandarin Chinese Dictionary](https://dict.concised.moe.edu.tw/) | CC BY-ND 3.0 Taiwan | Original workbook archive and usage notice in `moe/` | Credit the Ministry of Education and keep the original notice and version |
| [chengyi-di](https://huggingface.co/baihufox/chengyi-di) model | CC-BY-NC-SA-4.0 | Data file `model.gguf`, downloaded at install time | Non-commercial use only; credit and share alike |
| Self-built statistics (`scripts/build_stats.sh --ptt`) | LGPL-2.1-or-later lexicon, with MIT, CC-BY-4.0 and Apache-2.0 inputs, see below | Data files `lexicon.tsv` and `bigram.bin` (converted from `bigram.tsv`), downloaded at build time from the release `data-stats-66d527b` | Keep the libchewing-data notice; credit McBopomofo, libchewing-data chewing_v4 and the Gossiping-Chinese-Corpus |
| [Faker](https://github.com/joke2k/faker) `zh_TW` name lists | MIT | Part of `data/zh/names.tsv`, whose names end up in `lexicon.bin` and `bigram.bin` | Include the MIT notice below |
| [llama.cpp](https://github.com/ggml-org/llama.cpp) | MIT | Statically linked into the daemon (`llama` feature) | Include the MIT notice |
| Rust crates (77) | Permissive, see below | Statically linked into every binary | Include each crate's notice |
| Qt 6 | LGPL-3.0 or commercial | Dynamically linked by `chengyi-ime-manager` | Link dynamically; allow relinking |
| fcitx5 | LGPL-2.1-or-later | Loaded as a plugin host by `shells/fcitx5` | None beyond normal use |

The data and model files are installed under `~/.local/share/chengyi-ime/` or `/usr/share/chengyi-ime/`.

## Data and model files

### Chinese lexicon

- **Source**: `tsi.csv` and `word.csv` from libchewing-data, tag `v2026.3.22`.
- **License**: LGPL-2.1-or-later, Copyright (c) libchewing Core Team.
- **How it was checked**: the `dc:license` and `dc:rights` header lines of the downloaded `tsi.csv`. The repository has no separate license file.
- **Conversion**: `scripts/convert_chewing.py` produces `lexicon.tsv`. The converted file keeps the original license.
- **Integrity**: `scripts/fetch_lexicon.sh` pins the tag and verifies SHA-256. The packaged `lexicon.tsv` is the self-built one below, which starts from this lexicon and keeps its license.

### Ministry of Education dictionary

- Ministry of Education, R.O.C. [Concised Mandarin Chinese Dictionary](https://dict.concised.moe.edu.tw/), version `2014_20260929`.
- The package retains the original ZIP and the complete usage notice in `moe/`. The Ministry publishes them under [CC BY-ND 3.0 Taiwan](https://creativecommons.org/licenses/by-nd/3.0/tw/) with the conditions in its [usage notice](https://language.moe.gov.tw/001/Upload/Files/site_content/M0001/respub/conciseddict_10312.pdf).
- The input method uses headwords and readings as lookup keys with its own weights. The curated spelling table also cites individual entries in the [Revised Mandarin Chinese Dictionary](https://dict.revised.moe.edu.tw/).

### English word list

- **Source**: `content/2018/en/en_50k.txt` from FrequencyWords, pinned to commit `525f9b5`.
- **License**: CC-BY-SA-4.0 for the content, MIT for the repository's code. Copyright (c) Hermit Dave.
- **Origin of the data**: word counts from OpenSubtitles via OPUS. Downstream projects credit OpenSubtitles as well, so this file does the same.
- **Conversion**: `scripts/convert_english.py` produces `english.txt`. Because CC-BY-SA is a share-alike license, the converted list must stay under CC-BY-SA-4.0.

### Self-built statistics

- **Built by**: `scripts/build_stats.sh` and `scripts/build_stats.py`, which write `lexicon.tsv` and `bigram.tsv`. The files are not committed. The output of `--ptt` is published as `lexicon-0e8a910.tsv` and `bigram-66d527b.tsv` in the GitHub release `data-stats-66d527b`, which the PKGBUILD downloads, checks by SHA-256 and installs, with the reading weights in `data/zh/reading-adjust.tsv` appended, as `/usr/share/chengyi-ime/lexicon.tsv` and, converted losslessly by `ime-cli compile-bigram`, `/usr/share/chengyi-ime/bigram.bin`. They hold only word frequencies and word-pair numbers, no corpus text.
- **McBopomofo**: `Source/Data/phrase.occ` and `Source/Data/BPMFMappings.txt` from [openvanilla/McBopomofo](https://github.com/openvanilla/McBopomofo), pinned to commit `34fad82` and checked by SHA-256. MIT License, Copyright (c) 2011-2026 Mengjuei Hsieh et al. Used for word frequencies and for words the libchewing lexicon lacks.
- **OpenCC** (only for `data/zh/simplified-only.txt`): `STCharacters.txt`, `TSCharacters.txt` and `TWVariants.txt` from [BYVoid/OpenCC](https://github.com/BYVoid/OpenCC) commit `d2d21fd`, Apache License 2.0, Copyright (c) Carbo Kuo and contributors, together with the `big5` marks in McBopomofo's `BPMFBase.txt`. `scripts/build_simplified_list.py` turns them into the list of simplified-only characters that the lexicon leaves out. Only the list of characters is committed.
- **libchewing-data chewing_v4**: `dict/chewing_v4/bigram_p50.arpa` from [libchewing-data on Codeberg](https://codeberg.org/chewing/libchewing-data), pinned to commit `e5d726d`. CC BY 4.0, libchewing Core Team. Used for word-pair probabilities. Its SHA-256 is pinned in the script as `ce25ad7e282cfc710f61eea20ba666b3116ffc37de02f92e2df889fbeb811ee5`; `--chewing-v4-sha256` or the environment variable `CHEWING_V4_SHA256` overrides it. The tables in `data-stats-66d527b` were built where Codeberg could not be reached, from the filtered copy `bigram/chewing-v4.tsv` in the [0c-ime-data](https://github.com/0c-biggo/0c-ime-data) release `bigram-20261019` (SHA-256 `67fc25d67d002bb45421ba725d9f815df829adf521e1274f5248fa52916eecec`), which keeps only the pairs of this same file whose two words are both in 0c's lexicon and is likewise CC BY 4.0, credited to libchewing-data.
- **PTT Gossiping corpus** (only with `--ptt`): `data/Gossiping-QA-Dataset-2_0.csv` from [zake7749/Gossiping-Chinese-Corpus](https://github.com/zake7749/Gossiping-Chinese-Corpus), pinned to commit `65b7e36` and checked by SHA-256. The repository is under the Apache License 2.0 (Kai-Chou Yang); the text itself was written by PTT users. It is downloaded at build time, never committed, never packaged, and only word and word-pair counts end up in the built files. The release `data-stats-66d527b` is built with it, so this notice serves as its citation: Gossiping-Chinese-Corpus, Kai-Chou Yang, DOI 10.34740/DVS/676336, Apache License 2.0.
- **Corpus**: whatever you pass with `--corpus`; its license decides what the resulting tables may be used for. The bundled `data/zh/corpus/placeholder-generated.txt` was generated for this repository (see its README) and is under the repository's MIT License.
- **Libchewing lexicon**: words and readings come from the lexicon above (LGPL-2.1-or-later), so the built `lexicon.tsv` keeps that license.
- **Obligation**: when you ship the built files, credit McBopomofo (MIT notice) and libchewing-data chewing_v4 (CC BY 4.0), and with `--ptt` the Gossiping-Chinese-Corpus (Apache-2.0 notice).

### Common names

- **Source**: the surnames and the first block of given names in `data/zh/names.tsv`, with their population percentages, come from `faker/providers/person/zh_TW` in Faker 40.83.0. Its comments cite the National Name Statistics of June 2023 by the Department of Household Registration, Ministry of the Interior, R.O.C. The original report was not checked.
- **License**: MIT. The Zhuyin readings and the second block of given names were written for this repository.

```text
Copyright (c) 2012 Daniele Faraglia

Permission is hereby granted, free of charge, to any person obtaining a copy
of this software and associated documentation files (the "Software"), to deal
in the Software without restriction, including without limitation the rights
to use, copy, modify, merge, publish, distribute, sublicense, and/or sell
copies of the Software, and to permit persons to whom the Software is
furnished to do so, subject to the following conditions:

The above copyright notice and this permission notice shall be included in
all copies or substantial portions of the Software.

THE SOFTWARE IS PROVIDED "AS IS", WITHOUT WARRANTY OF ANY KIND, EXPRESS OR
IMPLIED, INCLUDING BUT NOT LIMITED TO THE WARRANTIES OF MERCHANTABILITY,
FITNESS FOR A PARTICULAR PURPOSE AND NONINFRINGEMENT. IN NO EVENT SHALL THE
AUTHORS OR COPYRIGHT HOLDERS BE LIABLE FOR ANY CLAIM, DAMAGES OR OTHER
LIABILITY, WHETHER IN AN ACTION OF CONTRACT, TORT OR OTHERWISE, ARISING FROM,
OUT OF OR IN CONNECTION WITH THE SOFTWARE OR THE USE OR OTHER DEALINGS IN
THE SOFTWARE.
```

### Older corpus word pairs and frequency corrections (no longer packaged)

- **Files**: `bigram.tsv`, about 2.8 million word pairs with a log-ratio bonus (`。` marks the start or end of a sentence), and `unigram.tsv`, about 110,000 words with the log ratio between their corpus and lexicon frequencies. Both are built by `ime-cli ngram` (pairs seen at least 5 times, weight 0.8) and were packaged as `/usr/share/chengyi-ime/bigram.tsv` and `/usr/share/chengyi-ime/unigram.tsv`.
- **What they contain**: only counts-derived numbers for lexicon words and pairs of them. They hold no sentences and no text from the corpus beyond the one or two words of each row.
- **Built from**: native Traditional Chinese web text, the first two shards of [erhwenkuo/c4-chinese-zhtw](https://huggingface.co/datasets/erhwenkuo/c4-chinese-zhtw) (zh-TW C4, ODC-By 1.0, which asks for attribution).
- **Not reproducible from this repository**: the corpus is about a gigabyte and lives outside it, so the files are not committed. They are published as assets of the GitHub releases `data-bigram-610b008` and `data-unigram-3f95c51`, which earlier versions of the PKGBUILD downloaded. The package now uses the self-built statistics above instead.

### Language model

- **Source**: `chengyi-di-Q4_K_M.gguf` from [baihufox/chengyi-di](https://huggingface.co/baihufox/chengyi-di), pinned to revision `2be7348`. A 19M-parameter student distilled from [chengyi-lan](https://huggingface.co/baihufox/chengyi-lan) (264M parameters, pretrained from scratch with the project's own tokenizer) on the same corpus, then quantized.
- **License**: CC-BY-NC-SA-4.0, because the training corpus, and the teacher model, included Taiwan-Text-Excellence-2B, which forbids commercial use. The package as a whole therefore may not be used commercially while this model is the default. Replace `model.gguf` with another model to lift that limit.
- **Not derived from Qwen weights**: the architecture follows Qwen3.5 (Gated DeltaNet), but the weights are trained from scratch.

## Linked code

### llama.cpp

Built from source by the `llama-cpp-2` crate when the daemon is compiled with `--features llama`. MIT License, Copyright (c) The ggml authors.

### Qt 6

Used only by `shells/manager`. The manager links Qt dynamically, which is what the LGPL-3.0 requires for a closed or differently licensed application. Do not statically link Qt into it.

The Windows preview bundles the Qt 6.8.3 runtime DLLs and Qt Quick modules. You can replace those DLLs with compatible builds. Corresponding source and upstream notices are in the [Qt 6.8.3 source archive](https://download.qt.io/archive/qt/6.8/6.8.3/single/). The LGPL and GPL texts are in `licenses/qt/` in the preview ZIP.

### fcitx5

`shells/fcitx5` builds a plugin that fcitx5 loads. fcitx5 is LGPL-2.1-or-later.

## Rust crates

All 77 crates.io packages in `Cargo.lock` carry permissive licenses. Where a crate offers a choice, chengyi-ime takes the MIT option.

| License expression | Crates |
|---|---|
| `MIT OR Apache-2.0` | 47 |
| `Apache-2.0 OR MIT` | 6 |
| `MIT` | 6 |
| `Unlicense OR MIT` | 3 |
| `BSD-3-Clause` | 2 |
| `MIT/Apache-2.0` | 2 |
| `MIT OR Apache-2.0 OR LGPL-2.1-or-later` | 2 |
| `Unlicense/MIT` | 2 |
| `Apache-2.0 WITH LLVM-exception OR Apache-2.0 OR MIT` | 2 |
| `Zlib OR Apache-2.0 OR MIT` | 1 |
| `Apache-2.0/MIT` | 1 |
| `Apache-2.0` | 1 |
| `ISC` | 1 |
| `(MIT OR Apache-2.0) AND Unicode-3.0` | 1 |

- `bindgen` and `subtle` use BSD-3-Clause.
- `clang-sys` uses Apache-2.0 and `libloading` uses ISC.
- `unicode-ident` also includes data under Unicode-3.0, which asks for its notice to be kept.

Regenerate the table after changing dependencies:

```sh
cargo metadata --format-version 1 --locked --all-features | python3 -I -c "
import json, sys, collections
m = json.load(sys.stdin)
c = collections.Counter(p['license'] or 'NONE' for p in m['packages'] if p['source'])
for k, v in c.most_common(): print(v, k)"
```

### bytemuck 1.25.2

MIT License

Copyright (c) 2019 Daniel "Lokathor" Gee.

Permission is hereby granted, free of charge, to any person obtaining a copy of this software and associated documentation files (the "Software"), to deal in the Software without restriction, including without limitation the rights to use, copy, modify, merge, publish, distribute, sublicense, and/or sell copies of the Software, and to permit persons to whom the Software is furnished to do so, subject to the following conditions:

The above copyright notice and this permission notice (including the next paragraph) shall be included in all copies or substantial portions of the Software.

THE SOFTWARE IS PROVIDED "AS IS", WITHOUT WARRANTY OF ANY KIND, EXPRESS OR IMPLIED, INCLUDING BUT NOT LIMITED TO THE WARRANTIES OF MERCHANTABILITY, FITNESS FOR A PARTICULAR PURPOSE AND NONINFRINGEMENT. IN NO EVENT SHALL THE AUTHORS OR COPYRIGHT HOLDERS BE LIABLE FOR ANY CLAIM, DAMAGES OR OTHER LIABILITY, WHETHER IN AN ACTION OF CONTRACT, TORT OR OTHERWISE, ARISING FROM, OUT OF OR IN CONNECTION WITH THE SOFTWARE OR THE USE OR OTHER DEALINGS IN THE SOFTWARE.

## Verification status

| Item | Checked against |
|---|---|
| libchewing-data | License header of the downloaded `tsi.csv` |
| FrequencyWords | Repository README via web search |
| Faker | License file and `zh_TW` provider in the downloaded 40.83.0 wheel |
| llama.cpp | Repository page via web search |
| Rust crates | `cargo metadata` on `Cargo.lock` |
| Qt 6, fcitx5 | Not checked at the source; taken from general knowledge |

## Unicode Emoji data

The emoji list in `data/plugins/emoji/entries.tsv` is derived from the fully qualified
and component entries in the Unicode Emoji 18.0 test data.

Copyright © 1991–2026 Unicode, Inc. Distributed under the Unicode License V3.
See [LICENSE-UNICODE.txt](data/plugins/emoji/LICENSE-UNICODE.txt).
