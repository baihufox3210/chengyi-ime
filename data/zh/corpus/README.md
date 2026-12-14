# Corpus slot

Text for the corpus step of [`scripts/build_stats.sh`](../../../docs/data.md#building-the-statistics), one paragraph per line. Lines starting with `#` are skipped.

> [!WARNING]
> `placeholder-generated.txt` is **generated placeholder text**, not real news or forum posts. Claude (an AI model) wrote its 2,543 sentences on 2026-12-13 in the style of Taiwanese news and PTT posts: 266 one by one, 2,277 from templates and word lists. None repeats an eight-character span of the `eval/` sets.

It is far too small and repetitive to stand in for a real corpus: Common Voice accuracy moves from 81.6% to 82.0%, within noise. Replace it, or add real text with `--corpus`.

Good sources are native zh-TW text whose license allows redistributing statistics, such as Taiwanese web text from C4 or FineWeb-2 (ODC-By) and Taiwan government open data (Open Government Data License 1.0). Check each source's terms before shipping tables built from it.

The file is part of this repository and under its MIT License.
