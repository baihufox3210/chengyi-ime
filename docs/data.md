# Data files

The daemon reads these from `~/.local/share/chengyi-ime/`, then `/usr/share/chengyi-ime/`. The user directory wins.

| File | Format | If missing |
|---|---|---|
| `lexicon.tsv` | `word<TAB>zhuyin<TAB>frequency` | Built-in sample (a few dozen words) |
| `english.txt` | One word per line, optional `<TAB>frequency` | Built-in sample |
| `bigram.bin` or `bigram.tsv` | Word pairs, see below. `bigram.bin` is preferred | Only your own word pairs are used |
| `unigram.tsv` | `word<TAB>bonus` (older tables only) | Not used |
| `models/model.gguf` | Language model, unless another is chosen in the manager | No model assistance |

Examples: `data/zh/lexicon.sample.tsv`, `data/en/words.sample.txt`.

- A lexicon may start with `#! word-penalty <ln>`, which adds that cost to every word. Older versions read the line as a comment.
- `bigram.tsv` rows are `previous<TAB>next<TAB>bonus`, with `。` for the start or end of a sentence. A row with an empty next word, `previous<TAB><TAB>cost`, is the back-off cost for every word after `previous`.
- `ime-cli compile-bigram bigram.tsv bigram.bin` writes a compact binary (5 bytes per pair, lossless up to 4 decimals) that the daemon memory-maps instead of parsing.

## Building the statistics

`scripts/build_stats.sh` rebuilds `lexicon.tsv` and `bigram.tsv` from openly licensed sources, with no data from other input methods:

| Source | Used for | License |
|---|---|---|
| libchewing-data lexicon (`scripts/fetch_lexicon.sh`) | Words and readings | LGPL-2.1-or-later |
| McBopomofo `phrase.occ`, `BPMFMappings.txt` | Word counts, extra words | MIT |
| libchewing-data `chewing_v4/bigram_p50.arpa` | Word-pair probabilities | CC BY 4.0 |
| `--ptt`: [Gossiping-Chinese-Corpus](https://github.com/zake7749/Gossiping-Chinese-Corpus) | Conversation counts (pinned, SHA-256 checked, about 60 MB; lines sharing 8 Han characters with `eval/` are dropped) | Apache-2.0 repository, PTT users' text |
| `--corpus FILE` | Your own text, one paragraph per line | Yours |

```sh
scripts/fetch_lexicon.sh /tmp/chengyi-base
IME_CLI=$PWD/target/release/ime-cli scripts/build_stats.sh --base /tmp/chengyi-base/lexicon.tsv \
  --ptt ~/.local/share/chengyi-ime
```

Use the two output files together and leave `unigram.tsv` out; the corpus frequencies are already in the lexicon.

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
<summary><b>The shipped release <code>data-stats-66d527b</code></b></summary>

<br>

It is the output of the command above, with one difference: the machine that built it could not reach Codeberg, so its chewing_v4 pairs come from the filtered copy `bigram/chewing-v4.tsv` in the 0c-ime-data release `bigram-20261019` (pairs whose words are both in 0c's lexicon, SHA-256 `67fc25d6…`), not the full `bigram_p50.arpa`. A local run gives slightly different tables.

`bigram.tsv` has about 7.5 million rows (150 MB). The package turns it into a 40 MB `bigram.bin`, which loads in about 0.3 s; the pages it reads are file cache the kernel can reclaim. Parsing the text instead takes about 400 MB while loading and keeps about 55 MB more resident.

News text is still missing. Add a news corpus with `--corpus` if you have one; [`data/zh/corpus/`](../data/zh/corpus/README.md) holds only a generated placeholder.

</details>

## Accuracy

`ime-cli eval`, whole-sentence accuracy on 2,094 Common Voice zh-TW sentences and a 141-sentence held-out set, no surrounding context:

| Tables | Common Voice | Held-out |
|---|---|---|
| Older release tables (`data-bigram-610b008`, `data-unigram-3f95c51`) | 79.8% | 80.9% |
| `build_stats.sh`, no corpus | 81.5% | 79.4% |
| `build_stats.sh`, placeholder corpus | 81.4% | 83.7% |
| `build_stats.sh --ptt` (shipped) | 83.8% | 85.1% |
| `build_stats.sh --ptt` + chengyi-lan (`--llm`) | 87.5% | 92.9% |

chengyi-di has not been measured yet.
