# Corpus slot for `scripts/build_stats.sh`

`placeholder-generated.txt` holds 2,543 Traditional Chinese sentences in the style of Taiwanese news reports and PTT forum posts. **They are generated placeholder text, not real news or forum posts.** They were written by Claude (an AI model) on 2026-12-13 so that the corpus step of the statistics build has something to run on:

- 266 sentences were written one by one;
- 2,277 were produced from hand-written templates and word lists, so many share the same sentence frames.

None of them repeats an eight-character span of the evaluation sets used in the main README.

The file is far too small and too repetitive to stand in for a real corpus. With it, Common Voice whole-sentence accuracy moves from 81.6% to 82.0%, which is within noise. Replace it, or add real text next to it, with `--corpus`. The text needs one paragraph per line; lines starting with `#` are skipped.

Good candidates are native zh-TW text under licenses that allow statistics to be redistributed, for example Taiwanese web text from C4 or FineWeb-2 (ODC-By) and Taiwan government open data (Open Government Data License, version 1.0). Check each source's terms before shipping tables built from it.

The file is part of this repository and is under its MIT License.
