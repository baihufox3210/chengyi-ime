# Data files

The daemon reads these from `~/.local/share/chengyi-ime/`, then `/usr/share/chengyi-ime/`. The user directory wins.

| File | Format | If missing |
|---|---|---|
| `lexicon.bin` or `lexicon.tsv` | `word<TAB>zhuyin<TAB>frequency`; `lexicon.bin` is preferred | Built-in sample (a few dozen words) |
| `english.txt` | One word per line, optional `<TAB>frequency` | Built-in sample |
| `bigram.bin` or `bigram.tsv` | Word pairs, see below. `bigram.bin` is preferred | Only your own word pairs are used |
| `unigram.tsv` | `word<TAB>bonus` (older tables only) | Not used |
| `models/model.gguf` | Language model, unless another is chosen in the manager | No model assistance |

Examples: `data/zh/lexicon.sample.tsv`, `data/en/words.sample.txt`.

- A lexicon may start with `#! word-penalty <ln>`, which adds that cost to every word. Older versions read the line as a comment.
- `bigram.tsv` rows are `previous<TAB>next<TAB>bonus`, with `。` for the start or end of a sentence. A row with an empty next word, `previous<TAB><TAB>cost`, is the back-off cost for every word after `previous`.
- `ime-cli compile-bigram bigram.tsv bigram.bin` writes a compact binary (5 bytes per pair, lossless up to 4 decimals) that the daemon memory-maps instead of parsing.
- `ime-cli compile-lexicon lexicon.tsv lexicon.bin` writes the fully built lexicon (post-merge, with the character priors already computed) so the daemon loads it directly and skips parsing, sorting and prior computation at startup. Recompile whenever `lexicon.tsv` changes; the daemon prefers `lexicon.bin` when both are present.
  The CLI and daemon can read V1 and V2. Upgrade readers before publishing V2. Use the compiler's atomic replacement when updating a live dictionary. Overwriting or truncating a mapped inode can crash readers.
  V2 stores cumulative offsets for each reading group and word in two 8-byte tables. Each index has four columns (syllable codes, groups, word records and UTF-8 text) followed by padding to a 4-byte boundary. Aligned little-endian readers map these columns directly. Other readers decode into owned storage. Large indexes also build a small directory by first toneless syllable. Linux drops the validation pages after loading and faults them back in on demand.

## Grammar rules

[`data/zh/grammar.txt`](../data/zh/grammar.txt) lists sentence patterns that help decide between homophones: the objects a verb usually takes (寄 with 信 or 包裹, 記 with 名字 or 密碼), positions usually filled by a verb (誰＿了, 是誰＿的), classifiers and their nouns, sums (一加一, 二乘三) and words such as 在 and 事 at the end of a sentence. Cursor-specific rules live in [`data/zh/boundary.txt`](../data/zh/boundary.txt). A plus sign between right-context groups requires consecutive matches, as in `$@人+去|回`. Both files are compiled into the program and require a rebuild after edits.

Each pattern gives a weight and a sequence of required words, word classes (`@人`, `@衣物`…) or gaps; a verb line such as `動詞 甲丙丁 寄 信 包裹 …` expands into several patterns at once: `V 了/過… O`, `V 的 O`, `把 O V 了/好`, `幫 @人 V …` and the object-before-verb order (信已經寄了). The syntax is documented at the top of the file.

A matching pattern earns a bonus, so a strong enough word frequency or word pair can still win. The language model’s candidates are ranked with the same bonus. A character the user has picked is never changed. The rules only choose between words that are in the lexicon, and an object that is in none of the lists or noun classes gets no help from the verb patterns. `DecodeConfig::grammar` turns the rules off for comparison.

## Ministry of Education word choices

The package and the online lexicon installer use the Ministry of Education’s Concised Mandarin Chinese Dictionary (version `2014_20260929`) as the primary reference for current word forms and readings. The Revised Mandarin Chinese Dictionary supplies references for specialist entries such as 鉋刀. Corpus frequencies still rank contextual choices. The lexicon retains alternative spellings and users can select characters by syllable. The same table lists common misspellings found in the source lexicons, such as 按步就班 and 家俱: they rank below the dictionary form, share its word-pair statistics, and the language model never switches to them. The text before the cursor can override the word form for accepted variants only: after 台灣 the decoder writes 台南, and after 身份 it writes 身份 again, but a misspelling before the cursor is not repeated. The dictionary lists only the standard readings, so `scripts/add_spoken.py` adds the ones people in Taiwan also say, from [`data/zh/spoken-readings.tsv`](../data/zh/spoken-readings.tsv): 播放 ㄅㄛ ㄈㄤˋ, 暫時 ㄗㄢˋ ㄕˊ, 記得 ㄐㄧˋ ㄉㄜ˙. Unless marked as equally standard, a spoken reading never outranks a common word that is normally read that way, so 報到 still comes before 報導 for ㄅㄠˋ ㄉㄠˋ. `scripts/add_names.py` adds about 570 common given names from [`data/zh/names.tsv`](../data/zh/names.tsv) at low frequencies, and word pairs that link each of them to the most common surnames, so 莊志明 is not written 裝置名. Less common names still need to be picked once. [Concised dictionary](https://dict.concised.moe.edu.tw/) · [Revised dictionary](https://dict.revised.moe.edu.tw/) · [Spelling sources](../data/zh/moe-preferred.tsv)

The original workbook archive and its usage notice are retained in the installed `moe/` directory. `scripts/apply_moe.py` reads the workbook’s headwords and readings for the lookup table. To apply the same preferences to an existing lexicon, run it with the base TSV, the official ZIP and `--version 2014_20260929` and save its output to a separate TSV. [Official download](https://language.moe.gov.tw/001/Upload/Files/site_content/M0001/respub/dict_concised_download.html)

## Building the statistics

`scripts/build_stats.sh` rebuilds `lexicon.tsv` and `bigram.tsv` from openly licensed sources, with no data from other input methods:

| Source | Used for | License |
|---|---|---|
| libchewing-data lexicon (`scripts/fetch_lexicon.sh`) | Words and readings | LGPL-2.1-or-later |
| McBopomofo `phrase.occ`, `BPMFMappings.txt` | Word counts, extra words | MIT |
| `data/zh/char-readings.tsv` | Shares of each reading for polyphonic characters used on their own | MIT (this repository) |
| `data/zh/simplified-only.txt` (from OpenCC and McBopomofo `BPMFBase.txt`, `scripts/build_simplified_list.py`) | Simplified characters left out of the lexicon | Apache-2.0, MIT |
| libchewing-data `chewing_v4/bigram_p50.arpa` | Word-pair probabilities | CC BY 4.0 |
| `--ptt`: [Gossiping-Chinese-Corpus](https://github.com/zake7749/Gossiping-Chinese-Corpus) | Conversation counts (pinned, SHA-256 checked, about 60 MB; lines sharing 8 Han characters with `eval/` are dropped) | Apache-2.0 repository, PTT users' text |
| `--corpus FILE` (from `scripts/fetch_corpus.sh`) | zhwiki dump (CC BY-SA, OpenCC `s2twp`), C4 zh-TW (ODC-By), Python and MDN zh-TW docs (the technical vocabulary; the packaged build repeats them 3 times) | Statistics only, nothing redistributed |
| `--corpus FILE` | Your own text, one paragraph per line | Yours |

```sh
scripts/fetch_lexicon.sh --plain /tmp/chengyi-base
IME_CLI=$PWD/target/release/ime-cli scripts/build_stats.sh --base /tmp/chengyi-base/lexicon.tsv \
  --ptt ~/.local/share/chengyi-ime
```

Use the two output files together. The corpus frequencies are already in the lexicon. Apply `scripts/apply_moe.py`, `scripts/add_spoken.py` and `scripts/add_names.py lexicon` to the resulting lexicon, and `scripts/add_names.py pairs` to `bigram.tsv`, to add the same word choices, readings and names as the package.

The last lexicon step corrects single characters:

- It drops simplified characters such as 个 and 这. The libchewing lexicon carries them, and 个 ㄍㄜ˙ outweighed 個 ㄍㄜ˙.
- It redistributes the frequency of each polyphonic character over its readings. libchewing's split gives some characters to a rare reading (胖 to ㄆㄢˊ, 汗 to ㄏㄢˊ) and lets rare readings outrank common characters (比 ㄅㄧˋ over 必). The new shares follow how the character is read inside longer words (胖子, 流汗). Characters read differently on their own, such as 和, 得, 還 and 重, take their shares from [`data/zh/char-readings.tsv`](../data/zh/char-readings.tsv). Each character keeps its total frequency.

`build_stats.py adjust` applies the same step to a lexicon that is already built. The package runs it on the released lexicon. `scripts/fetch_lexicon.sh` runs it without `--readings`, which only drops the simplified characters: the shares are tuned for use with the word pairs and lower accuracy slightly without them.

```sh
python3 scripts/build_stats.py adjust --lexicon lexicon-words.tsv \
  --simplified data/zh/simplified-only.txt --readings data/zh/char-readings.tsv > lexicon-adjusted.tsv
```

### Fragments of longer words

`phrase.occ` also counts the pieces of longer words. 責人 inherits its count from 負責人, 看起 from 看起來, and 分之 from phrases such as 百分之五. Used as standalone frequencies, these counts beat real words with the same reading: 目前分支 became 目前分之.

`build_stats.py fragments` lowers the standalone frequency of a word when all of these hold:

- Far fewer different words precede it than usual for its frequency, and the word pairs explain less than half of its occurrences.
- Longer dictionary words that contain it after their first character are at least half as frequent as it is. The start of a longer word does not count, because typing 越來越 always passes through 越來.
- It is not a headword of the Concised Mandarin Chinese Dictionary.

Spelling variants share their evidence: characters listed in `moe-preferred.tsv` such as 台 and 臺, and characters that longer words spell both ways (琳瑯滿目, 琳琅滿目). No reading falls below a frequency of 100, which stays ahead of words known only from the dictionary.

The bonuses of listed pairs rise by the same amount, so a word keeps its probability after the words it is known to follow. The step writes a `word-penalty` that makes up for the smaller total, so the cost of every other word stays the same. The package runs it on the released tables before `adjust`. It changes 108 words. To repeat it by hand, keep the `#! word-penalty` line at the top of the final lexicon.

```sh
python3 scripts/build_stats.py fragments --lexicon lexicon-f6f4f55.tsv --bigram bigram-9f0b7c9.tsv \
  --variants data/zh/moe-preferred.tsv --headwords dict_concised_2014_20260929.zip \
  --lexicon-out lexicon-words.tsv --bigram-out bigram-words.tsv
```

### Wikipedia, web and technical text

```sh
scripts/fetch_corpus.sh /tmp/corpus
O=/tmp/corpus/out
IME_CLI=$PWD/target/release/ime-cli scripts/build_stats.sh --base /tmp/chengyi-base/lexicon.tsv --ptt \
  --corpus $O/zhwiki.txt --corpus $O/c4.txt --corpus $O/mdn.txt --corpus $O/python-docs.txt /tmp/stats
```

Each source also writes `<name>.heldout.txt` (about 1 in 50 articles or text samples). Within each source, held-out paragraphs are excluded from training even when another worker processes a duplicate first. `ime-cli keys [N] < heldout.txt > cases.tsv` turns it into keystrokes for `ime-cli eval`. Whole-sentence accuracy, decoder only, 4 to 24 Han characters without punctuation:

| Held-out text | Previous tables | With zhwiki, C4, news, docs |
|---|---|---|
| Wikipedia (10,974) | 60.7% | 74.1% |
| C4 (7,151) | 58.7% | 70.0% |
| News (1,620) | 77.6% | 80.2% |
| Technical docs (1,098) | 76.1% | 83.5% |
| Common Voice + chat (4,536) | 84.3% | 84.3% |

With the model, Common Voice + chat goes 87.3% to 86.7%, news 81.7%, docs 86.1%. The word pairs grow from 7.5 to 12 million (56 MB V2 `bigram.bin`, memory-mapped); keeping only pairs with a bonus of at least 2 or 3 loses 3 and 6 points on Wikipedia. The news set (`--news`) is a dataset without a stated license; use it for local runs only.

<details>
<summary><b>How the tables are computed</b></summary>

<br>

Corpora are segmented and counted by `ime-cli ngram --counts`.

Word frequencies mix McBopomofo and the corpus 2:1. The word pairs form an interpolated bigram model:

P(word | previous) = P\*(word | previous) + left(previous) × P(word)

P\* is chewing_v4's listed probability or the corpus count after absolute discounting (D = 0.75), and left(previous) is the mass they leave over. The two sources are mixed 3:3; a source that has never seen `previous` contributes P(word) alone. `bigram.tsv` stores ln(1 + P\* / (left × P(word))) per pair and −ln left per previous word, so the decoder's cost is exactly −ln P(word | previous), sentence end included.

`--kn` uses Kneser-Ney continuation counts for the corpus share of the frequencies. It measures about the same (`--ptt --kn`: 83.9% / 85.8%, and 87.5% / 92.9% with the model), so it is off by default.

</details>

<details>
<summary><b>The benchmark release <code>data-stats-66d527b</code></b></summary>

<br>

It is the output of the command above, with one difference: the machine that built it could not reach Codeberg, so its chewing_v4 pairs come from the filtered copy `bigram/chewing-v4.tsv` in the 0c-ime-data release `bigram-20261019` (pairs whose words are both in 0c's lexicon, SHA-256 `67fc25d6…`), not the full `bigram_p50.arpa`. A local run gives slightly different tables.

Run `ime-cli compile-bigram bigram.tsv bigram.bin` to rebuild a table. The current reader accepts both SNTPAIR V1 and V2. Upgrade the reader before installing a V2 file. Both formats support memory mapping.

V2 keeps the full ID width in the header and splits each source row into consecutive groups of 16,384 target IDs. Each 4-byte entry stores the low 14 ID bits and an 18-bit score delta. The compiler keeps the 5-byte V1 format if the score range exceeds 18 bits or if the extra group offsets would cancel the space savings. Scores retain the same four decimal places. On the 12,077,652-pair package table this reduces the file from 63,659,416 to 56,012,452 bytes.

News text is still missing. Add a news corpus with `--corpus` if you have one; [`data/zh/corpus/`](../data/zh/corpus/README.md) holds only a generated placeholder.

</details>

## Accuracy

For the 1.6.6 package data, build the CLI with local model support and run the public corpus comparison. This reads the two tracked corpora and never opens personal input history.

```sh
cargo build --release --locked -p ime-cli --features llama
p=/usr/share/chengyi-ime
export IME_LEXICON="$p/lexicon.bin" IME_ENGLISH="$p/english.txt"
export IME_BIGRAM="$p/bigram.bin" IME_UNIGRAM="$p/unigram.tsv"
export IME_LLAMA_MODEL="$p/models/model.gguf"
eval/bench/accuracy.sh
```

The script generates one TSV per corpus and reuses it for candidate coverage, plain decoding and model-assisted decoding. The run with chengyi-di Q4_K_M on CPU scored 1,716 and 1,778 correct out of 2,059 Common Voice sentences, respectively. The held-out set scored 124 and 134 out of 139. These are exact sentence matches after filtering for convertible runs. The generated TSV SHA-256 values are `5299d30557302b9a8458b409ae327446b123c037a3502d9348495f7e6caf609d` and `2e1deb3dc1ce09900fb7aa4277f28baa73e24f3b65767bb926d5f78a57ce14d3`, respectively.

### Historical results

`ime-cli eval`, whole-sentence accuracy on 2,094 Common Voice zh-TW sentences and a 141-sentence held-out set, no surrounding context:

| Tables | Common Voice | Held-out |
|---|---|---|
| Older release tables (`data-bigram-610b008`, `data-unigram-3f95c51`) | 79.8% | 80.9% |
| `build_stats.sh`, no corpus | 81.5% | 79.4% |
| `build_stats.sh`, placeholder corpus | 81.4% | 83.7% |
| `build_stats.sh --ptt` | 83.8% | 85.1% |
| `build_stats.sh --ptt` + chengyi-lan (`--llm`) | 87.5% | 92.9% |

These historical figures use the earlier tables listed above. Regenerating keys against a different lexicon can change both readings and sample count. For paired comparisons, generate one fixed TSV with `ime-cli keys` and reuse it for both runs. Record its SHA-256 and the exact lexicon, word tables and model used.
