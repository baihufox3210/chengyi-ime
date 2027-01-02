use super::*;
use crate::lexicon::MemLexicon;
use std::collections::HashMap;
use std::sync::atomic::{AtomicUsize, Ordering};

fn zh_run(syls: &[&str]) -> Vec<Span> {
    syls.iter()
        .enumerate()
        .map(|(i, s)| Span {
            start: i,
            end: i + 1,
            kind: SpanKind::Zhuyin(Syllable::parse(s).unwrap()),
        })
        .collect()
}

fn lex(src: &str) -> MemLexicon {
    MemLexicon::from_tsv(src).unwrap()
}

fn texts(segs: &[Segment]) -> Vec<&str> {
    segs.iter().map(|s| s.text.as_str()).collect()
}

fn assert_covers(segs: &[Segment], n: usize) {
    let mut pos = 0;
    for s in segs {
        assert_eq!(s.raw.start, pos, "gap or overlap at {pos}");
        assert!(s.raw.end > s.raw.start, "empty segment at {}", s.raw.start);
        pos = s.raw.end;
    }
    assert_eq!(pos, n, "segments do not cover the input");
}

#[test]
fn bigrams_pick_the_word_that_usually_follows() {
    let base = lex("他\tㄊㄚ\t100\n再\tㄗㄞˋ\t60\n在\tㄗㄞˋ\t50\n");
    let spans = zh_run(&["ㄊㄚ", "ㄗㄞˋ"]);
    let cfg = DecodeConfig {
        grammar: false,
        ..DecodeConfig::default()
    };
    assert_eq!(texts(&decode_with(&spans, &base, &cfg)), ["他", "再"]);
    let learned = base.with_bigrams(HashMap::from([(("他".into(), "在".into()), 1.0)]));
    let segs = decode_with(&spans, &learned, &cfg);
    assert_eq!(texts(&segs), ["他", "在"]);
    assert_eq!(segs[1].alternatives[..2], ["在", "再"]);
}

#[test]
fn right_context_changes_the_best_segmentation_on_a_cached_lattice() {
    let base = lex("程式\tㄔㄥˊ ㄕˋ\t100\n和\tㄏㄜˊ\t100\n成\tㄔㄥˊ\t70\n適合\tㄕˋ ㄏㄜˊ\t70\n");
    let learned = base.with_bigrams(HashMap::from([(("適合".into(), "的人".into()), 2.0)]));
    let spans = zh_run(&["ㄔㄥˊ", "ㄕˋ", "ㄏㄜˊ"]);
    let mut decoder = Decoder::new(DecodeConfig {
        grammar: false,
        ..DecodeConfig::default()
    });
    for (right, expected) in [
        ("", ["程式", "和"]),
        ("的人選", ["成", "適合"]),
        ("。的人選", ["程式", "和"]),
    ] {
        let words =
            decoder.decode_without_alternatives(&spans, &learned, Constraints::words(&[]), right);
        assert_eq!(texts(&words), expected);
        let path = decoder
            .prefixes(&spans, &learned, Before::Nothing)
            .nbest_with_penalty(3, 1, After::right(right, true), |_| 0.0)
            .remove(0);
        assert_eq!(texts(&path.1), expected);
        assert!((path.0 - decoder.runs[0].cost).abs() < EPS);
    }
}

#[test]
fn incoming_bigram_can_promote_the_seventeenth_dictionary_entry() {
    let mut rows = String::from("他\tㄊㄚ\t100\n在\tㄗㄞˋ\t1\n");
    for (i, ch) in "甲乙丙丁戊己庚辛壬癸子丑寅卯辰巳".chars().enumerate() {
        rows.push_str(&format!("{ch}\tㄗㄞˋ\t{}\n", 30 - i));
    }
    let base = lex(&rows);
    let spans = zh_run(&["ㄊㄚ", "ㄗㄞˋ"]);
    let homophones = base.lookup(&[Syllable::parse("ㄗㄞˋ").unwrap()]);
    assert_eq!(homophones[16].text, "在");
    let learned = base.with_bigrams(HashMap::from([(("他".into(), "在".into()), 5.0)]));

    let mut decoder = Decoder::new(DecodeConfig {
        grammar: false,
        ..DecodeConfig::default()
    });
    let isolated = &spans[1..];
    assert_eq!(texts(&decoder.decode(isolated, &learned, &[])), ["甲"]);
    assert_eq!(decoder.nbest(isolated, &learned, &[], 20).len(), 16);

    let words = decoder.decode(&spans, &learned, &[]);
    assert_eq!(texts(&words), ["他", "在"]);
    assert_eq!(words[1].alternatives[0], "在");
    let paths = decoder.nbest(&spans, &learned, &[], 20);
    assert_eq!(texts(&paths[0]), ["他", "在"]);
    assert_eq!(paths.len(), 17);
    assert!(paths.iter().any(|path| texts(path) == ["他", "巳"]));

    decoder.set_lead("是他");
    assert_eq!(texts(&decoder.decode(isolated, &learned, &[])), ["在"]);
    let paths = decoder.nbest_scored_cached(isolated, &learned, Constraints::words(&[]), 1);
    assert_eq!(texts(&paths[0].1), ["在"]);
}

#[test]
fn boundary_bigram_probes_the_same_entries_at_sentence_start_and_after_punctuation() {
    let mut rows = String::new();
    for (i, ch) in "甲乙丙丁戊己庚辛壬癸子丑寅卯辰巳午未申酉戌"
        .chars()
        .enumerate()
    {
        rows.push_str(&format!("{ch}\tㄗㄞˋ\t{}\n", 30 - i));
    }
    let base = lex(&rows);
    let homophones = base.lookup(&[Syllable::parse("ㄗㄞˋ").unwrap()]);
    let bonuses = homophones[16..]
        .iter()
        .enumerate()
        .map(|(i, entry)| ((BOUNDARY.into(), entry.text.clone()), 2.0 + i as f32))
        .collect();
    let learned = base.with_bigrams(bonuses);
    let mut spans = zh_run(&["ㄗㄞˋ"]);
    spans[0].start += 1;
    spans[0].end += 1;
    spans.insert(
        0,
        Span {
            start: 0,
            end: 1,
            kind: SpanKind::English("！".into()),
        },
    );
    let mut decoder = Decoder::new(DecodeConfig {
        grammar: false,
        ..DecodeConfig::default()
    });
    for (lead, input) in [("", &spans[1..]), ("前文！", &spans[1..]), ("", &spans[..])] {
        decoder.set_lead(lead);
        let words = decoder.decode(input, &learned, &[]);
        assert_eq!(words.last().unwrap().text, homophones[19].text);
        let paths = decoder.nbest_scored_cached(input, &learned, Constraints::words(&[]), 21);
        assert_eq!(paths[0].1.last().unwrap().text, homophones[19].text);
        let candidates: HashSet<_> = paths
            .iter()
            .map(|(_, path)| path.last().unwrap().text.as_str())
            .collect();
        assert_eq!(candidates.len(), 20);
        assert!(
            homophones[..20]
                .iter()
                .all(|e| candidates.contains(e.text.as_str()))
        );
    }
}

#[test]
fn skipping_alternatives_preserves_configured_search_width() {
    let mut rows = String::from("他\tㄊㄚ\t100\n在\tㄗㄞˋ\t1\n");
    for (i, ch) in "甲乙丙丁戊己庚辛壬癸子丑寅卯辰巳午未申酉"
        .chars()
        .enumerate()
    {
        rows.push_str(&format!("{ch}\tㄗㄞˋ\t{}\n", 30 - i));
    }
    let learned = lex(&rows).with_bigrams(HashMap::from([(("他".into(), "在".into()), 5.0)]));
    let spans = zh_run(&["ㄊㄚ", "ㄗㄞˋ"]);
    let mut decoder = Decoder::new(DecodeConfig {
        grammar: false,
        max_alternatives: 21,
        ..DecodeConfig::default()
    });

    let lean = decoder.decode_without_alternatives(&spans, &learned, Constraints::words(&[]), "");
    assert_eq!(texts(&lean), ["他", "在"]);
    assert!(lean.iter().all(|g| g.alternatives.is_empty()));

    let mut full = decoder.decode(&spans, &learned, &[]);
    assert_eq!(full[1].alternatives.len(), 21);
    assert_eq!(full[1].alternatives[0], "在");
    for segment in &mut full {
        segment.alternatives.clear();
    }
    assert_eq!(lean, full);
}

struct Counting<'a> {
    inner: &'a MemLexicon,
    lookups: AtomicUsize,
    use_prefix: bool,
}

impl<'a> Counting<'a> {
    fn new(inner: &'a MemLexicon, use_prefix: bool) -> Self {
        Counting {
            inner,
            lookups: AtomicUsize::new(0),
            use_prefix,
        }
    }

    fn take(&self) -> usize {
        self.lookups.swap(0, Ordering::Relaxed)
    }
}

impl Lexicon for Counting<'_> {
    fn lookup(&self, syls: &[Syllable]) -> Vec<Entry> {
        self.lookups.fetch_add(1, Ordering::Relaxed);
        self.inner.lookup(syls)
    }

    fn max_word_len(&self) -> usize {
        self.inner.max_word_len()
    }

    fn has_prefix(&self, syls: &[Syllable]) -> bool {
        !self.use_prefix || self.inner.has_prefix(syls)
    }

    fn bigram(&self, prev: &str, next: &str) -> f32 {
        self.inner.bigram(prev, next)
    }

    fn bigram_cap(&self, prev: &str) -> Option<f32> {
        self.inner.bigram_cap(prev)
    }

    fn backoff(&self, prev: &str) -> f32 {
        self.inner.backoff(prev)
    }
}

#[test]
fn empty_input() {
    assert!(decode(&[], &MemLexicon::default()).is_empty());
}

#[test]
fn english_span_passes_through() {
    let spans = vec![Span {
        start: 0,
        end: 5,
        kind: SpanKind::English("hello".into()),
    }];
    let segs = decode(&spans, &MemLexicon::default());
    assert_eq!(segs.len(), 1);
    assert_eq!(segs[0].text, "hello");
    assert_eq!(segs[0].kind, SegKind::En);
    assert_eq!(segs[0].raw, 0..5);
    assert!(segs[0].syllables.is_empty());
    assert!(!segs[0].pending);
}

#[test]
fn longer_dictionary_word_beats_two_single_words() {
    let lex = lex("甲乙\tㄐㄧㄚˇ ㄧˇ\t100\n甲\tㄐㄧㄚˇ\t1\n乙\tㄧˇ\t1\n");
    let segs = decode(&zh_run(&["ㄐㄧㄚˇ", "ㄧˇ"]), &lex);
    assert_eq!(texts(&segs), vec!["甲乙"]);
    assert_eq!(segs[0].syllables.len(), 2);
    assert_covers(&segs, 2);
}

#[test]
fn unknown_syllables_fall_back_to_their_spelling() {
    let segs = decode(&zh_run(&["ㄍㄢˇ", "ㄐㄧㄚˇ"]), &MemLexicon::default());
    assert_eq!(texts(&segs), vec!["ㄍㄢˇ", "ㄐㄧㄚˇ"]);
    assert_eq!(segs[0].alternatives, vec!["ㄍㄢˇ"]);
    assert_covers(&segs, 2);
}

#[test]
fn pending_flag_reflects_last_syllable() {
    let lex = lex("感\tㄍㄢˇ\t1\n");
    let segs = decode(&zh_run(&["ㄍㄢ"]), &lex);
    assert_eq!(texts(&segs), vec!["感"]);
    assert!(segs[0].pending);

    let segs = decode(&zh_run(&["ㄍㄢˇ"]), &lex);
    assert!(!segs[0].pending);
}

#[test]
fn alternatives_are_ordered_by_cost() {
    let lex = lex("感\tㄍㄢˇ\t5\n敢\tㄍㄢˇ\t3\n");
    let segs = decode(&zh_run(&["ㄍㄢˇ"]), &lex);
    assert_eq!(segs[0].text, "感");
    assert_eq!(segs[0].alternatives, vec!["感", "敢"]);
}

#[test]
fn alternatives_are_capped_by_config() {
    let lex = lex("感\tㄍㄢˇ\t5\n敢\tㄍㄢˇ\t3\n");
    let cfg = DecodeConfig {
        max_alternatives: 1,
        ..Default::default()
    };
    let segs = decode_with(&zh_run(&["ㄍㄢˇ"]), &lex, &cfg);
    assert_eq!(segs[0].text, "感");
    assert_eq!(segs[0].alternatives, vec!["感"]);

    let cfg = DecodeConfig {
        max_alternatives: 0,
        ..Default::default()
    };
    let segs = decode_with(&zh_run(&["ㄍㄢˇ"]), &lex, &cfg);
    assert_eq!(segs[0].text, "感");
    assert!(segs[0].alternatives.is_empty());
}

#[test]
fn mixed_spans_form_separate_segments() {
    let spans = vec![
        Span {
            start: 0,
            end: 1,
            kind: SpanKind::Zhuyin(Syllable::parse("ㄍㄢˇ").unwrap()),
        },
        Span {
            start: 1,
            end: 6,
            kind: SpanKind::English("hello".into()),
        },
        Span {
            start: 6,
            end: 7,
            kind: SpanKind::Zhuyin(Syllable::parse("ㄐㄧㄚˇ").unwrap()),
        },
    ];
    let segs = decode(&spans, &MemLexicon::default());
    let kinds: Vec<SegKind> = segs.iter().map(|s| s.kind).collect();
    assert_eq!(kinds, vec![SegKind::Zh, SegKind::En, SegKind::Zh]);
    assert_eq!(texts(&segs), vec!["ㄍㄢˇ", "hello", "ㄐㄧㄚˇ"]);
    assert_covers(&segs, 7);
}

#[test]
fn unknown_syllable_cost_is_configurable() {
    let lex = lex("甲乙\tㄐㄧㄚˇ ㄧˇ\t1\n丙\tㄅㄧㄥˇ\t1\n");
    let cheap = DecodeConfig {
        unknown_syllable_cost: 0.0,
        ..Default::default()
    };
    let segs = decode_with(&zh_run(&["ㄐㄧㄚˇ", "ㄧˇ"]), &lex, &cheap);
    assert_eq!(texts(&segs), vec!["ㄐㄧㄚˇ", "ㄧˇ"]);

    let segs = decode(&zh_run(&["ㄐㄧㄚˇ", "ㄧˇ"]), &lex);
    assert_eq!(texts(&segs), vec!["甲乙"]);
}

#[test]
fn segment_penalty_favors_longer_words() {
    let lex = lex("甲乙\tㄐㄧㄚˇ ㄧˇ\t1\n甲\tㄐㄧㄚˇ\t10\n乙\tㄧˇ\t10\n");
    let spans = zh_run(&["ㄐㄧㄚˇ", "ㄧˇ"]);
    assert_eq!(texts(&decode(&spans, &lex)), vec!["甲", "乙"]);

    let cfg = DecodeConfig {
        segment_penalty: 2.0,
        ..Default::default()
    };
    assert_eq!(texts(&decode_with(&spans, &lex, &cfg)), vec!["甲乙"]);
}

#[test]
fn ties_prefer_fewer_segments() {
    let lex = lex("甲乙\tㄐㄧㄚˇ ㄧˇ\t1\n");
    let cfg = DecodeConfig {
        unknown_syllable_cost: 0.0,
        ..Default::default()
    };
    let segs = decode_with(&zh_run(&["ㄐㄧㄚˇ", "ㄧˇ"]), &lex, &cfg);
    assert_eq!(texts(&segs), vec!["甲乙"]);
}

#[test]
fn prefix_check_skips_lookups_without_changing_result() {
    let lex = lex("甲乙丙丁\tㄐㄧㄚˇ ㄧˇ ㄅㄧㄥˇ ㄉㄧㄥˉ\t1\n");
    let spans = zh_run(&["ㄍㄢˇ"; 6]);

    let without = Counting::new(&lex, false);
    let a = decode(&spans, &without);
    let with = Counting::new(&lex, true);
    let b = decode(&spans, &with);

    assert_eq!(a, b);
    let (n_without, n_with) = (without.take(), with.take());
    assert!(n_with < n_without, "{n_with} vs {n_without}");
}

fn counting_lex() -> MemLexicon {
    lex("一\tㄧˉ\t5\n二\tㄦˋ\t5\n三\tㄙㄢˉ\t5\n一二\tㄧˉ ㄦˋ\t3\n二三\tㄦˋ ㄙㄢˉ\t3\n")
}

#[test]
fn incremental_decode_matches_fresh_and_reuses_prefix() {
    let lex = counting_lex();
    let counting = Counting::new(&lex, true);
    let a = zh_run(&["ㄧˉ", "ㄦˋ", "ㄙㄢˉ", "ㄧˉ", "ㄦˋ"]);
    let b = zh_run(&["ㄧˉ", "ㄦˋ", "ㄙㄢˉ", "ㄧˉ", "ㄦˋ", "ㄙㄢˉ"]);

    let mut dec = Decoder::default();
    dec.decode(&a, &counting, &[]);
    counting.take();

    let incremental = dec.decode(&b, &counting, &[]);
    let n_incremental = counting.take();
    let fresh = Decoder::default().decode(&b, &counting, &[]);
    let n_fresh = counting.take();

    assert_eq!(incremental, fresh);
    assert!(n_incremental < n_fresh, "{n_incremental} vs {n_fresh}");
}

#[test]
fn identical_input_needs_no_lookups() {
    let lex = counting_lex();
    let counting = Counting::new(&lex, true);
    let spans = zh_run(&["ㄧˉ", "ㄦˋ", "ㄙㄢˉ"]);

    let mut dec = Decoder::default();
    let first = dec.decode(&spans, &counting, &[]);
    counting.take();
    let again = dec.decode(&spans, &counting, &[]);

    assert_eq!(first, again);
    assert_eq!(counting.take(), 0);
}

#[test]
fn edit_in_the_middle_matches_fresh() {
    let lex = counting_lex();
    let mut dec = Decoder::default();
    dec.decode(&zh_run(&["ㄧˉ", "ㄦˋ", "ㄙㄢˉ", "ㄧˉ"]), &lex, &[]);

    let changed = zh_run(&["ㄧˉ", "ㄙㄢˉ", "ㄙㄢˉ", "ㄧˉ"]);
    let incremental = dec.decode(&changed, &lex, &[]);
    assert_eq!(incremental, decode(&changed, &lex));
}

#[test]
fn set_config_invalidates_cache() {
    let lex = lex("感\tㄍㄢˇ\t5\n敢\tㄍㄢˇ\t3\n");
    let spans = zh_run(&["ㄍㄢˇ"]);
    let mut dec = Decoder::default();
    assert_eq!(dec.decode(&spans, &lex, &[])[0].alternatives.len(), 2);

    dec.set_config(DecodeConfig {
        max_alternatives: 1,
        ..Default::default()
    });
    assert_eq!(dec.decode(&spans, &lex, &[])[0].alternatives, vec!["感"]);
}

#[test]
fn nbest_cache_matches_fresh_with_changing_locks_and_spans() {
    let lex = counting_lex();
    let counting = Counting::new(&lex, true);
    let spans = zh_run(&["ㄧˉ", "ㄦˋ", "ㄙㄢˉ", "ㄧˉ"]);
    let mut dec = Decoder::default();
    let locks = [Lock {
        raw: 1..3,
        text: "二三".into(),
    }];

    let first = dec.nbest_scored_cached(&spans, &counting, Constraints::words(&locks), 4);
    assert_eq!(first, dec.nbest_scored(&spans, &counting, &locks, 4));
    dec.nbest_scored_cached(&spans, &counting, Constraints::words(&[]), 4);
    counting.take();
    assert_eq!(
        dec.nbest_scored_cached(&spans, &counting, Constraints::words(&locks), 4),
        first
    );
    assert_eq!(counting.take(), 0);

    for i in 0..=nbest::NBEST_SLOTS {
        let locks = [Lock {
            raw: 1..3,
            text: format!("二三{i}"),
        }];
        assert_eq!(
            dec.nbest_scored_cached(&spans, &counting, Constraints::words(&locks), 4),
            dec.nbest_scored(&spans, &counting, &locks, 4),
        );
    }

    let spans = zh_run(&["ㄧˉ", "ㄦˋ", "ㄦˋ"]);
    assert_eq!(
        dec.nbest_scored_cached(&spans, &counting, Constraints::words(&locks), 1),
        dec.nbest_scored(&spans, &counting, &locks, 1),
    );
}

#[test]
fn changing_picks_rebuilds_the_cached_lattice_and_takes_priority_over_word_locks() {
    let lex = lex("家具\tㄐㄧㄚ ㄐㄩˋ\t100\n加劇\tㄐㄧㄚ ㄐㄩˋ\t100\n");
    let spans = zh_run(&["ㄐㄧㄚˉ", "ㄐㄩˋ"]);
    let locks = [Lock {
        raw: 0..2,
        text: "家具".into(),
    }];
    let mut dec = Decoder::default();

    for (pick, expected, locked) in [
        ("家", "家具", true),
        ("加", "加劇", false),
        ("家", "家具", true),
    ] {
        let picks = [Lock {
            raw: 0..1,
            text: pick.into(),
        }];
        let constraints = Constraints {
            locks: &locks,
            picks: &picks,
        };
        let one = dec.decode_without_alternatives(&spans, &lex, constraints, "");
        let nbest = dec.nbest_scored_cached(&spans, &lex, constraints, 1);
        assert_eq!(texts(&one), [expected]);
        assert_eq!(texts(&nbest[0].1), [expected]);
        assert_eq!(one[0].locked, locked);
        assert_eq!(nbest[0].1[0].locked, locked);
    }
}

#[test]
fn nbest_cache_is_invalidated_with_lexicon_or_config_changes() {
    let original = lex("感\tㄍㄢˇ\t5\n");
    let replacement = lex("敢\tㄍㄢˇ\t5\n");
    let spans = zh_run(&["ㄍㄢˇ"]);
    let mut dec = Decoder::default();
    assert_eq!(
        dec.nbest_scored_cached(&spans, &original, Constraints::words(&[]), 1)[0].1[0].text,
        "感"
    );

    dec.invalidate();
    assert_eq!(
        dec.nbest_scored_cached(&spans, &replacement, Constraints::words(&[]), 1)[0].1[0].text,
        "敢",
    );

    dec.set_config(DecodeConfig {
        segment_penalty: 1.0,
        ..Default::default()
    });
    assert_eq!(
        dec.nbest_scored_cached(&spans, &replacement, Constraints::words(&[]), 1),
        dec.nbest_scored(&spans, &replacement, &[], 1),
    );
}

#[test]
fn locked_segment_keeps_user_choice() {
    let lex = lex("感\tㄍㄢˇ\t5\n敢\tㄍㄢˇ\t3\n");
    let spans = zh_run(&["ㄍㄢˇ", "ㄍㄢˇ"]);
    let locks = [Lock {
        raw: 1..2,
        text: "敢".into(),
    }];
    let segs = Decoder::default().decode(&spans, &lex, &locks);
    assert_eq!(texts(&segs), vec!["感", "敢"]);
    let locked: Vec<bool> = segs.iter().map(|s| s.locked).collect();
    assert_eq!(locked, vec![false, true]);
    assert_covers(&segs, 2);
}

#[test]
fn lock_blocks_words_that_would_cross_it() {
    let lex = lex("甲乙\tㄐㄧㄚˇ ㄧˇ\t100\n甲\tㄐㄧㄚˇ\t1\n乙\tㄧˇ\t1\n");
    let locks = [Lock {
        raw: 0..1,
        text: "丁".into(),
    }];
    let segs = Decoder::default().decode(&zh_run(&["ㄐㄧㄚˇ", "ㄧˇ"]), &lex, &locks);
    assert_eq!(texts(&segs), vec!["丁", "乙"]);
}

#[test]
fn lock_can_span_more_than_max_word_len() {
    let locks = [Lock {
        raw: 0..3,
        text: "一二三".into(),
    }];
    let spans = zh_run(&["ㄧˉ", "ㄦˋ", "ㄙㄢˉ"]);
    let segs = Decoder::default().decode(&spans, &MemLexicon::default(), &locks);
    assert_eq!(texts(&segs), vec!["一二三"]);
    assert_eq!(segs[0].syllables.len(), 3);
    assert!(segs[0].locked);
}

#[test]
fn misaligned_and_overlapping_locks_are_ignored() {
    let lex = lex("感\tㄍㄢˇ\t5\n");
    let spans = zh_run(&["ㄍㄢˇ", "ㄍㄢˇ"]);

    let misaligned = [Lock {
        raw: 0..5,
        text: "X".into(),
    }];
    let segs = Decoder::default().decode(&spans, &lex, &misaligned);
    assert_eq!(texts(&segs), vec!["感", "感"]);

    let overlapping = [
        Lock {
            raw: 0..2,
            text: "AB".into(),
        },
        Lock {
            raw: 1..2,
            text: "X".into(),
        },
    ];
    let segs = Decoder::default().decode(&spans, &lex, &overlapping);
    assert_eq!(texts(&segs), vec!["AB"]);
}

#[test]
fn changing_locks_invalidates_cache() {
    let lex = lex("感\tㄍㄢˇ\t5\n敢\tㄍㄢˇ\t3\n");
    let spans = zh_run(&["ㄍㄢˇ", "ㄍㄢˇ"]);
    let mut dec = Decoder::default();
    assert_eq!(texts(&dec.decode(&spans, &lex, &[])), vec!["感", "感"]);

    let locks = [Lock {
        raw: 1..2,
        text: "敢".into(),
    }];
    assert_eq!(texts(&dec.decode(&spans, &lex, &locks)), vec!["感", "敢"]);
}

#[test]
fn candidates_at_lists_longer_words_first() {
    let lex = lex("甲乙\tㄐㄧㄚˇ ㄧˇ\t3\n甲\tㄐㄧㄚˇ\t5\n假\tㄐㄧㄚˇ\t2\n");
    let spans = zh_run(&["ㄐㄧㄚˇ", "ㄧˇ"]);
    let cands = Decoder::default().candidates_at(&spans, &lex, 0);

    let got: Vec<(&str, usize, Range<usize>)> = cands
        .iter()
        .map(|c| (c.text.as_str(), c.syllables, c.raw.clone()))
        .collect();
    assert_eq!(
        got,
        vec![("甲乙", 2, 0..2), ("甲", 1, 0..1), ("假", 1, 0..1)]
    );
}

#[test]
fn rare_homophones_beyond_the_top_nine_are_still_candidates() {
    let mut src = String::new();
    for c in ["儀", "姨", "怡", "疑", "移", "宜", "遺", "咦", "一"] {
        src += &format!("{c}\tㄧˊ\t100\n");
    }
    src += "誼\tㄧˊ\t0.5\n";
    let lex = lex(&src);
    let spans = zh_run(&["ㄧˊ"]);
    let dec = Decoder::default();

    let at: Vec<String> = dec
        .candidates_at(&spans, &lex, 0)
        .into_iter()
        .map(|c| c.text)
        .collect();
    assert!(at.contains(&"誼".to_string()), "{at:?}");

    let ending: Vec<String> = dec
        .candidates_ending_at(&spans, &lex, 1)
        .into_iter()
        .map(|c| c.text)
        .collect();
    assert!(ending.contains(&"誼".to_string()), "{ending:?}");
    assert_eq!(ending.len(), 10);
}

#[test]
fn candidates_at_falls_back_and_rejects_non_zhuyin_positions() {
    let lex = lex("甲\tㄐㄧㄚˇ\t1\n");
    let mut spans = zh_run(&["ㄐㄧㄚˇ", "ㄧˇ"]);
    spans.push(Span {
        start: 2,
        end: 7,
        kind: SpanKind::English("hello".into()),
    });
    let dec = Decoder::default();

    let cands = dec.candidates_at(&spans, &lex, 1);
    assert_eq!(cands.len(), 1);
    assert_eq!(cands[0].text, "ㄧˇ");

    assert!(dec.candidates_at(&spans, &lex, 2).is_empty());
    assert!(dec.candidates_at(&spans, &lex, 99).is_empty());
}
fn sentence(segs: &[Segment]) -> String {
    segs.iter().map(|s| s.text.as_str()).collect()
}

const SPLIT: &str = "你\tㄋㄧˇ\t10\n妳\tㄋㄧˇ\t5\n好\tㄏㄠˇ\t10\n郝\tㄏㄠˇ\t1\n";

#[test]
fn nbest_enumerates_multi_word_edits_in_cost_order() {
    let lex = lex(SPLIT);
    let spans = zh_run(&["ㄋㄧˇ", "ㄏㄠˇ"]);
    let got: Vec<String> = Decoder::default()
        .nbest(&spans, &lex, &[], 10)
        .iter()
        .map(|s| sentence(s))
        .collect();
    assert_eq!(got, ["你好", "妳好", "你郝", "妳郝"]);
}

#[test]
fn nbest_first_matches_decode_and_respects_k() {
    let lex = lex(SPLIT);
    let spans = zh_run(&["ㄋㄧˇ", "ㄏㄠˇ"]);
    let best = Decoder::default().nbest(&spans, &lex, &[], 2);
    assert_eq!(best.len(), 2);
    assert_eq!(sentence(&best[0]), sentence(&decode(&spans, &lex)));
    assert!(Decoder::default().nbest(&spans, &lex, &[], 0).is_empty());
}

#[test]
fn nbest_dedups_same_text_from_different_segmentations() {
    let lex = lex("天氣\tㄊㄧㄢ ㄑㄧˋ\t50\n天\tㄊㄧㄢ\t10\n氣\tㄑㄧˋ\t10\n");
    let spans = zh_run(&["ㄊㄧㄢˉ", "ㄑㄧˋ"]);
    let all = Decoder::default().nbest(&spans, &lex, &[], 10);
    assert_eq!(all.len(), 1);
    assert_eq!(texts(&all[0]), ["天氣"]);
}

#[test]
fn nbest_keeps_locked_segments() {
    let lex = lex(SPLIT);
    let spans = zh_run(&["ㄋㄧˇ", "ㄏㄠˇ"]);
    let locks = [Lock {
        raw: 0..1,
        text: "妳".into(),
    }];
    let all = Decoder::default().nbest(&spans, &lex, &locks, 10);
    let got: Vec<String> = all.iter().map(|s| sentence(s)).collect();
    assert_eq!(got, ["妳好", "妳郝"]);
    assert!(all.iter().all(|s| s[0].locked));
}

#[test]
fn nbest_combines_runs_around_english() {
    let lex = lex(SPLIT);
    let mut spans = zh_run(&["ㄋㄧˇ"]);
    spans.push(Span {
        start: 1,
        end: 3,
        kind: SpanKind::English("hi".into()),
    });
    spans.push(Span {
        start: 3,
        end: 4,
        kind: SpanKind::Zhuyin(Syllable::parse("ㄏㄠˇ").unwrap()),
    });
    let got: Vec<String> = Decoder::default()
        .nbest(&spans, &lex, &[], 3)
        .iter()
        .map(|s| sentence(s))
        .collect();
    assert_eq!(got, ["你hi好", "妳hi好", "你hi郝"]);
}

#[test]
fn candidates_ending_at_lists_words_that_end_there() {
    let lex = lex("天氣\tㄊㄧㄢ ㄑㄧˋ\t50\n天\tㄊㄧㄢ\t10\n氣\tㄑㄧˋ\t10\n器\tㄑㄧˋ\t5\n");
    let spans = zh_run(&["ㄊㄧㄢˉ", "ㄑㄧˋ"]);
    let d = Decoder::default();
    let end: Vec<(String, Range<usize>)> = d
        .candidates_ending_at(&spans, &lex, 2)
        .into_iter()
        .map(|c| (c.text, c.raw))
        .collect();
    assert_eq!(
        end,
        [
            ("天氣".to_string(), 0..2),
            ("氣".to_string(), 1..2),
            ("器".to_string(), 1..2)
        ]
    );
    let first: Vec<String> = d
        .candidates_ending_at(&spans, &lex, 1)
        .into_iter()
        .map(|c| c.text)
        .collect();
    assert_eq!(first, ["天"]);
    assert!(d.candidates_ending_at(&spans, &lex, 5).is_empty());
}

fn paired(pairs: &[(&str, &str, f32)]) -> MemLexicon {
    lex("一\tㄧ\t100\n衣\tㄧ\t50\n二\tㄦˋ\t100\n貳\tㄦˋ\t50\n").with_bigrams(
        pairs
            .iter()
            .map(|&(a, b, w)| ((a.to_string(), b.to_string()), w))
            .collect(),
    )
}

#[test]
fn bigram_from_a_runner_up_word_can_win() {
    let lex = paired(&[("衣", "貳", 3.0)]);
    let spans = zh_run(&["ㄧ", "ㄦˋ"]);
    assert_eq!(texts(&decode(&spans, &lex)), ["衣", "貳"]);
}

#[test]
fn nbest_costs_include_bigrams_and_agree_with_decode() {
    let lex = paired(&[("衣", "貳", 3.0), ("一", "貳", 0.5)]);
    let spans = zh_run(&["ㄧ", "ㄦˋ"]);
    let dec = Decoder::default();
    let all = dec.nbest_scored(&spans, &lex, &[], 4);
    assert_eq!(sentence(&all[0].1), sentence(&decode(&spans, &lex)));
    for (cost, segs) in &all {
        let want = dec.path_cost(segs, &lex, Before::Nothing, None).unwrap();
        assert!(
            (cost - want).abs() < 1e-4,
            "{} {cost} {want}",
            sentence(segs)
        );
    }
    assert!(all.windows(2).all(|w| w[0].0 <= w[1].0 + 1e-6));
}

#[test]
fn words_around_a_window_change_its_ranking() {
    let lex = paired(&[("貳", "衣", 3.0), ("衣", "一", 3.0)]);
    let spans = zh_run(&["ㄧ"]);
    let dec = Decoder::default();
    let top = |before, next| sentence(&dec.nbest_between(&spans, &lex, &[], 1, before, next)[0].1);
    assert_eq!(top(Before::Nothing, None), "一");
    assert_eq!(top(Before::Word("貳"), None), "衣");
    assert_eq!(top(Before::Nothing, Some("一")), "衣");
}

#[test]
fn sentence_boundaries_pick_the_word_that_starts_or_ends_a_sentence() {
    let base = lex(
        "再\tㄗㄞˋ\t50\n在\tㄗㄞˋ\t60\n說\tㄕㄨㄛ\t100\n好\tㄏㄠˇ\t100\n的\tㄉㄜ˙\t50\n得\tㄉㄜ˙\t60\n",
    );
    let start = zh_run(&["ㄗㄞˋ", "ㄕㄨㄛ"]);
    let end = zh_run(&["ㄏㄠˇ", "ㄉㄜ˙"]);
    assert_eq!(texts(&decode(&start, &base)), ["在", "說"]);
    assert_eq!(texts(&decode(&end, &base)), ["好", "得"]);
    let bounded = base
        .with_corpus_bigrams_tsv("。\t再\t1.0\n的\t。\t1.0\n")
        .unwrap();
    assert_eq!(texts(&decode(&start, &bounded)), ["再", "說"]);
    assert_eq!(texts(&decode(&end, &bounded)), ["好", "的"]);
    let d = Decoder::default();
    let best = d.nbest_scored(&end, &bounded, &[], 1);
    assert_eq!(texts(&best[0].1), ["好", "的"]);
}

#[test]
fn back_off_cost_is_paid_by_the_word_after() {
    let base = lex("假乙\tㄐㄧㄚˇ ㄧˇ\t20\n甲\tㄐㄧㄚˇ\t100\n乙\tㄧˇ\t100\n");
    let run = zh_run(&["ㄐㄧㄚˇ", "ㄧˇ"]);
    assert_eq!(texts(&decode(&run, &base)), ["甲", "乙"]);
    let backed = base.with_corpus_bigrams_tsv("甲\t\t2.0\n").unwrap();
    assert_eq!(texts(&decode(&run, &backed)), ["假乙"]);
    let d = Decoder::default();
    let paths = d.nbest_scored(&run, &backed, &[], 2);
    assert_eq!(texts(&paths[1].1), ["甲", "乙"]);
    let cost = d
        .path_cost(&paths[1].1, &backed, Before::Nothing, None)
        .unwrap();
    assert!((paths[1].0 - cost).abs() < 1e-4);
    let unbacked = d
        .path_cost(&paths[1].1, &base, Before::Nothing, None)
        .unwrap();
    assert!((cost - unbacked - 2.0).abs() < 1e-4);
}

#[test]
fn changing_a_suffix_lock_reuses_the_unaffected_prefix() {
    let lex = counting_lex();
    let counting = Counting::new(&lex, true);
    let spans = zh_run(&["ㄧˉ", "ㄦˋ", "ㄙㄢˉ", "ㄧˉ", "ㄦˋ", "ㄙㄢˉ"]);
    let mut decoder = Decoder::default();
    decoder.decode(&spans, &counting, &[]);
    for text in [Some("貳參"), Some("二三"), None] {
        let lock = text.map(|word| Lock {
            raw: 4..6,
            text: word.into(),
        });
        counting.take();
        let got = decoder.decode(&spans, &counting, lock.as_slice());
        let reused = counting.take();
        let fresh = Decoder::default().decode(&spans, &counting, lock.as_slice());
        let full = counting.take();
        assert_eq!(got, fresh);
        assert!(reused < full, "{reused} vs {full}");
    }
}

#[test]
fn packed_span_keeps_utf8_boundaries_after_lookup_is_dropped() {
    let words = {
        let entries = [
            Entry {
                text: "甲".into(),
                cost: 1.0,
            },
            Entry {
                text: String::from("𠮷野").into(),
                cost: 2.0,
            },
            Entry {
                text: "a".into(),
                cost: 3.0,
            },
        ];
        SpanWords::new(&entries)
    };
    assert_eq!(words.word(0), "甲");
    assert_eq!(words.word(1), "𠮷野");
    assert_eq!(words.word(2), "a");
    assert_eq!(words.ends[1].1, 2.0);
}

#[test]
fn reused_rows_match_fresh_decodes_after_edits_and_misses() {
    let base =
        lex("他\tㄊㄚ\t100\n她\tㄊㄚ\t50\n在\tㄗㄞˋ\t100\n再\tㄗㄞˋ\t50\n他在\tㄊㄚ ㄗㄞˋ\t300\n");
    let mut decoder = Decoder::default();
    for input in [
        &["ㄊㄚ", "ㄗㄞˋ", "ㄊㄚ", "ㄗㄞˋ"][..],
        &["ㄊㄚ", "ㄇㄚ", "ㄗㄞˋ"],
        &["ㄊㄚ"],
        &["ㄗㄞˋ", "ㄊㄚ", "ㄗㄞˋ"],
        &["ㄇㄚ", "ㄇㄚ", "ㄊㄚ"],
        &["ㄊㄚ", "ㄗㄞˋ"],
    ] {
        let spans = zh_run(input);
        assert_eq!(decoder.decode(&spans, &base, &[]), decode(&spans, &base));
    }
}

#[test]
fn positions_from_unrelated_words_resolve_an_unlisted_compound() {
    let mut rows = String::from("枝\tㄓˉ\t110\n芝\tㄓˉ\t100\n步\tㄅㄨˋ\t100\n基\tㄐㄧˉ\t100\n");
    let spans = zh_run(&["ㄓˉ", "ㄅㄨˋ", "ㄐㄧˉ"]);
    let pairs = HashMap::from([
        (("枝".into(), "步".into()), 3.5),
        (("芝".into(), "步".into()), 3.0),
        (("步".into(), "基".into()), 3.0),
        (("步".into(), "步".into()), 3.0),
        (("枝".into(), "基".into()), 3.5),
        (("芝".into(), "基".into()), 3.0),
    ]);
    let sparse = lex(&rows).with_bigrams(pairs.clone());
    assert_eq!(texts(&decode(&spans, &sparse)), ["枝", "步", "基"]);
    // Synthetic index entries supply positional evidence without the target
    // or either of its adjacent character pairs.
    for c in "甲乙丙丁戊己庚辛壬癸".chars() {
        rows.push_str(&format!("芝{c}枝\tㄓˉ ㄐㄧㄚˇ ㄓˉ\t1\n{c}步衣\tㄐㄧㄚˇ ㄅㄨˋ ㄧ\t1\n{c}飛基\tㄐㄧㄚˇ ㄈㄟ ㄐㄧˉ\t1\n"));
    }
    let full = lex(&rows).with_bigrams(pairs);
    assert!(
        full.lookup(&[
            Syllable::parse("ㄓˉ").unwrap(),
            Syllable::parse("ㄅㄨˋ").unwrap(),
            Syllable::parse("ㄐㄧˉ").unwrap()
        ])
        .is_empty()
    );
    assert_eq!(texts(&decode(&spans, &full)), ["芝", "步", "基"]);
    // One weak internal pair should not hide the suffix from the first
    // character, but a string of weak links must not merge unrelated words.
    let weak = lex(&rows)
        .with_corpus_bigrams_tsv("枝\t步\t3.5\n芝\t步\t3\n步\t\t1\n步\t步\t0.8\n步\t基\t3\n")
        .unwrap();
    let linked = zh_run(&["ㄓˉ", "ㄅㄨˋ", "ㄅㄨˋ", "ㄐㄧˉ"]);
    assert_eq!(texts(&decode(&linked, &weak)), ["芝", "步", "步", "基"]);
    let separated = zh_run(&["ㄓˉ", "ㄅㄨˋ", "ㄅㄨˋ", "ㄅㄨˋ", "ㄐㄧˉ"]);
    assert_eq!(decode(&separated, &weak)[0].text, "枝");
    // Only the first character is ambiguous. The suffix must influence it
    // even beyond the dictionary and the old fixed k-best search budget.
    for len in [2, 4, 5, 8, 17, 65, 1024] {
        let mut reading = vec!["ㄅㄨˋ"; len];
        reading[0] = "ㄓˉ";
        reading[len - 1] = "ㄐㄧˉ";
        let input = zh_run(&reading);
        let result = decode(&input, &full);
        assert_eq!(result[0].text, "芝", "length {len}");
        assert_covers(&result, len);
        assert_eq!(
            decode(&input[..len - 1], &full)[0].text,
            "枝",
            "length {len}"
        );
    }
    let lock = Lock {
        raw: 0..1,
        text: "枝".into(),
    };
    assert_eq!(
        texts(&Decoder::default().decode(&spans, &full, &[lock])),
        ["枝", "步", "基"]
    );
}

#[test]
fn unseen_pairs_require_independent_evidence_on_both_sides() {
    let mut rows = String::from("枝\tㄓˉ\t110\n芝\tㄓˉ\t100\n步\tㄅㄨˋ\t100\n基\tㄐㄧˉ\t100\n");
    let spans = zh_run(&["ㄓˉ", "ㄅㄨˋ", "ㄐㄧˉ"]);
    // No bigram table. The target and both its adjacent pairs are absent
    // even inside the longer dictionary entries.
    for ch in "甲乙丙".chars() {
        rows.push_str(&format!(
            "芝{ch}枝\tㄓˉ ㄐㄧㄚˇ ㄓˉ\t1\n{ch}飛基\tㄐㄧㄚˇ ㄈㄟ ㄐㄧˉ\t1\n"
        ));
    }
    assert_eq!(texts(&decode(&spans, &lex(&rows))), ["枝", "步", "基"]);
    for ch in "甲乙丙".chars() {
        rows.push_str(&format!("{ch}步衣\tㄐㄧㄚˇ ㄅㄨˋ ㄧˉ\t1\n"));
    }
    let dict = lex(&rows);
    assert_eq!(texts(&decode(&spans, &dict)), ["芝", "步", "基"]);
    let long = zh_run(&["ㄓˉ", "ㄅㄨˋ", "ㄅㄨˋ", "ㄅㄨˋ", "ㄐㄧˉ"]);
    assert_eq!(decode(&long, &dict)[0].text, "芝");
    let locked = Lock {
        raw: 0..1,
        text: "枝".into(),
    };
    assert_eq!(
        Decoder::default().decode(&spans, &dict, &[locked])[0].text,
        "枝"
    );
    let stronger = lex(&rows.replace("枝\tㄓˉ\t110", "枝\tㄓˉ\t100000"));
    assert_eq!(decode(&spans, &stronger)[0].text, "枝");
}

fn suffix_rows() -> String {
    let mut rows = String::from("芝步\tㄓˉ ㄅㄨˋ\t500\n機\tㄐㄧˉ\t110\n基\tㄐㄧˉ\t100\n");
    for c in "甲乙丙丁戊己庚辛壬癸".chars() {
        rows.push_str(&format!(
            "機{c}衣\tㄐㄧˉ ㄐㄧㄚˇ ㄧˉ\t1\n芝{c}衣\tㄓˉ ㄐㄧㄚˇ ㄧˉ\t1\n{c}飛基\tㄐㄧㄚˇ ㄈㄟ ㄐㄧˉ\t1\n"
        ));
    }
    rows.push_str("車\tㄔㄜˉ\t100\n");
    rows
}

#[test]
fn sparse_suffix_can_preserve_an_intact_stem() {
    let rows = suffix_rows();
    let input = zh_run(&["ㄓˉ", "ㄅㄨˋ", "ㄐㄧˉ"]);
    assert_eq!(texts(&decode(&input, &lex(&rows))), ["芝步", "機"]);
    assert_eq!(texts(&decode(&input, &suffix_lexicon(""))), ["芝步", "基"]);
}

fn suffix_lexicon(extra: &str) -> MemLexicon {
    let mut rows = suffix_rows();
    for c in "甲乙丙".chars() {
        rows.push_str(&format!("{c}步衣\tㄐㄧㄚˇ ㄅㄨˋ ㄧˉ\t1\n"));
    }
    rows.push_str(extra);
    lex(&rows)
}

#[test]
fn isolated_next_character_reopens_the_suffix_boundary() {
    let lex = suffix_lexicon("");
    let input = zh_run(&["ㄓˉ", "ㄅㄨˋ", "ㄐㄧˉ", "ㄔㄜˉ"]);
    let mut decoder = Decoder::default();
    for n in 1..=input.len() {
        let incremental = decoder.decode(&input[..n], &lex, &[]);
        assert_eq!(incremental, decode(&input[..n], &lex));
        match n {
            3 => assert_eq!(texts(&incremental), ["芝步", "基"]),
            4 => assert_eq!(texts(&incremental), ["芝步", "機", "車"]),
            _ => {}
        }
    }
}

#[test]
fn weaker_suffix_evidence_only_applies_at_the_end_of_the_run() {
    // One initial use of 基 rules out the usual 9:1 suffix threshold.
    let lex = suffix_lexicon("基甲衣\tㄐㄧˉ ㄐㄧㄚˇ ㄧˉ\t1\n車站\tㄔㄜˉ ㄓㄢˋ\t500\n");
    let input = zh_run(&["ㄓˉ", "ㄅㄨˋ", "ㄐㄧˉ", "ㄔㄜˉ", "ㄓㄢˋ"]);
    assert_eq!(texts(&decode(&input[..3], &lex)), ["芝步", "基"]);
    assert_eq!(texts(&decode(&input, &lex)), ["芝步", "機", "車站"]);
}

#[test]
fn suffix_inference_respects_a_manual_choice() {
    let lex = suffix_lexicon("");
    let input = zh_run(&["ㄓˉ", "ㄅㄨˋ", "ㄐㄧˉ"]);
    let mut decoder = Decoder::default();
    let locks = [Lock {
        raw: 2..3,
        text: "機".into(),
    }];
    assert_eq!(texts(&decoder.decode(&input, &lex, &[])), ["芝步", "基"]);
    let chosen = decoder.decode(&input, &lex, &locks);
    assert_eq!(texts(&chosen), ["芝步", "機"]);
    assert!(chosen[1].locked);
}

#[test]
fn directional_context_uses_verb_evidence_across_commits_and_respects_locks() {
    let base = lex("跑來\tㄆㄠˇ ㄌㄞˊ\t500\n奏\tㄗㄡˋ\t100\n揍\tㄗㄡˋ\t20\n");
    let rows = zh_run(&["ㄆㄠˇ", "ㄌㄞˊ", "ㄗㄡˋ"]);
    let one = zh_run(&["ㄗㄡˋ"]);
    let mut pairs = HashMap::from([(("不要".into(), "揍".into()), 4.0)]);
    let weak = base.with_bigrams(pairs.clone());
    assert_eq!(texts(&decode(&rows, &weak)), ["跑來", "奏"]);
    pairs.insert(("揍".into(), "了".into()), 3.0);
    pairs.insert(("揍".into(), "他".into()), 3.0);
    let strong = base.with_bigrams(pairs);
    assert_eq!(texts(&decode(&rows, &strong)), ["跑來", "揍"]);
    assert_eq!(texts(&decode(&one, &strong)), ["奏"]);
    let mut decoder = Decoder::default();
    decoder.set_lead("他跑來");
    assert_eq!(texts(&decoder.decode(&one, &strong, &[])), ["揍"]);
    let locks = [Lock {
        raw: 0..1,
        text: "奏".into(),
    }];
    assert_eq!(texts(&decoder.decode(&one, &strong, &locks)), ["奏"]);
    decoder.set_lead("他跑來，");
    assert_eq!(texts(&decoder.decode(&one, &strong, &[])), ["奏"]);
}

#[test]
fn a_frequency_winning_verb_keeps_its_evidence_for_reranking() {
    let base = lex("接\tㄐㄧㄝˉ\t200\n街\tㄐㄧㄝˉ\t100\n");
    let lex = base.with_bigrams(HashMap::from([
        (("幫忙".into(), "接".into()), 3.0),
        (("接".into(), "走".into()), 3.0),
        (("接".into(), "我".into()), 2.5),
    ]));
    let spans = zh_run(&["ㄐㄧㄝˉ"]);
    let mut decoder = Decoder::default();
    decoder.set_lead("跑來");
    assert_eq!(texts(&decoder.decode(&spans, &lex, &[])), ["接"]);
    let shown = [(0..1, '接')];
    let edit = [(0..1, '街')];
    assert!(crate::grammar::preference(decoder.agreements(), &shown, &edit) < 0.0);
    decoder.set_lead("跑來。");
    decoder.decode(&spans, &lex, &[]);
    assert_eq!(
        crate::grammar::preference(decoder.agreements(), &shown, &edit),
        0.0
    );
}

#[test]
fn directional_inference_requires_multiple_independent_links() {
    let base = lex("宜\tㄧˊ\t100\n移\tㄧˊ\t40\n過來\tㄍㄨㄛˋ ㄌㄞˊ\t500\n");
    let input = zh_run(&["ㄧˊ", "ㄍㄨㄛˋ", "ㄌㄞˊ"]);
    let with_links = |n| {
        base.with_bigrams(
            ["往前", "往上", "往外"]
                .into_iter()
                .take(n)
                .map(|p| ((p.to_owned(), "移".to_owned()), 5.0))
                .collect(),
        )
    };
    assert_eq!(texts(&decode(&input, &with_links(1))), ["宜", "過來"]);
    let supported = with_links(3);
    assert_eq!(texts(&decode(&input, &supported)), ["移", "過來"]);
    let manual = Lock {
        raw: 0..1,
        text: "宜".into(),
    };
    assert_eq!(
        texts(&Decoder::default().decode(&input, &supported, &[manual])),
        ["宜", "過來"]
    );
}

#[test]
fn a_fronted_object_uses_the_reversed_pair_only_in_a_disposal_clause() {
    let base = lex(
        "把\tㄅㄚˇ\t100\n雨傘\tㄩˇ ㄙㄢˇ\t500\n鞋\tㄒㄧㄝˊ\t100\n攜\tㄒㄧㄝˊ\t40\n回去\tㄏㄨㄟˊ ㄑㄩˋ\t500\n",
    );
    let input = zh_run(&["ㄅㄚˇ", "ㄩˇ", "ㄙㄢˇ", "ㄒㄧㄝˊ", "ㄏㄨㄟˊ", "ㄑㄩˋ"]);
    let pairs = base.with_bigrams(HashMap::from([(("攜".into(), "雨傘".into()), 4.0)]));
    assert_eq!(texts(&decode(&input, &base)), ["把", "雨傘", "鞋", "回去"]);
    assert_eq!(texts(&decode(&input, &pairs)), ["把", "雨傘", "攜", "回去"]);
    assert_eq!(texts(&decode(&input[1..], &pairs)), ["雨傘", "鞋", "回去"]);
}

#[test]
fn prior_roles_require_the_same_predicate_and_respect_a_manual_choice() {
    let base = lex("他\tㄊㄚˉ\t100\n她\tㄊㄚˉ\t60\n問\tㄨㄣˋ\t100\n");
    let input = zh_run(&["ㄊㄚˉ", "ㄨㄣˋ", "ㄊㄚˉ"]);
    let mut decoder = Decoder::default();
    decoder.set_lead("他看到她。");
    assert_eq!(
        texts(&decoder.decode(&input, &base, &[])),
        ["他", "問", "他"]
    );
    decoder.set_lead("他問過她。");
    assert_eq!(
        texts(&decoder.decode(&input, &base, &[])),
        ["他", "問", "她"]
    );
    decoder.set_lead("她問過他。");
    assert_eq!(
        texts(&decoder.decode(&input, &base, &[])),
        ["她", "問", "他"]
    );
    let lock = Lock {
        raw: 0..1,
        text: "他".into(),
    };
    assert_eq!(
        texts(&decoder.decode(&input, &base, &[lock])),
        ["他", "問", "他"]
    );
}

fn ambiguous_readings() -> MemLexicon {
    lex(
        "只\tㄓˇ\t10000\n指\tㄓˇ\t5000\n到\tㄉㄠˋ\t20000\n導\tㄉㄠˋ\t10\n\
         導\tㄉㄠˇ\t15000\n指導\tㄓˇ ㄉㄠˋ\t3000\n指導\tㄓˇ ㄉㄠˇ\t6000\n甲\tㄐㄧㄚˇ\t1000000\n",
    )
}

#[test]
fn compound_competes_with_supported_independent_readings() {
    let base = ambiguous_readings();
    let spans = zh_run(&["ㄓˇ", "ㄉㄠˋ"]);
    assert_eq!(texts(&decode(&spans, &base)), ["指導"]);
    let learned = base.with_bigrams(HashMap::from([(("只".into(), "到".into()), 1.3)]));
    assert_eq!(texts(&decode(&spans, &learned)), ["只", "到"]);
    assert_eq!(
        texts(&decode(&zh_run(&["ㄓˇ", "ㄉㄠˇ"]), &learned)),
        ["指導"]
    );
    let lock = Lock {
        raw: 0..2,
        text: "指導".into(),
    };
    let mut decoder = Decoder::new(DecodeConfig::default());
    assert_eq!(texts(&decoder.decode(&spans, &learned, &[lock])), ["指導"]);
}

#[test]
fn reranking_the_same_readings_keeps_the_same_evidence() {
    let lex = ambiguous_readings().with_bigrams(HashMap::from([(("只".into(), "到".into()), 1.3)]));
    let spans = zh_run(&["ㄓˇ", "ㄉㄠˋ"]);
    let mut decoder = Decoder::default();
    let shown = [(0..1, '只'), (1..2, '到')];
    let edit = [(0..1, '指'), (1..2, '導')];
    let score = |d: &Decoder| crate::grammar::preference(d.agreements(), &shown, &edit);
    decoder.decode(&spans, &lex, &[]);
    let original = score(&decoder);
    assert!(original < 0.0);
    let picks = [Lock {
        raw: 0..1,
        text: "只".into(),
    }];
    let constraints = Constraints {
        locks: &[],
        picks: &picks,
    };
    let split = decoder.decode_without_alternatives(&spans, &lex, constraints, "");
    assert_eq!(texts(&split), ["只", "到"]);
    assert_eq!(score(&decoder), original);
    decoder.decode_without_alternatives(&spans, &lex, constraints, "老師");
    assert_eq!(score(&decoder), 0.0);
}

#[test]
fn same_reading_split_yields_to_surrounding_context() {
    let lex = lex("已\tㄧˇ\t10000\n以\tㄧˇ\t1000\n為\tㄨㄟˊ\t10000\n以為\tㄧˇ ㄨㄟˊ\t2000\n甲\tㄐㄧㄚˇ\t1000000\n")
        .with_bigrams(HashMap::from([(("已".into(), "為".into()), 1.5)]));
    let spans = zh_run(&["ㄧˇ", "ㄨㄟˊ"]);
    let mut decoder = Decoder::default();
    assert_eq!(texts(&decoder.decode(&spans, &lex, &[])), ["已", "為"]);
    decoder.set_lead("我");
    assert_eq!(texts(&decoder.decode(&spans, &lex, &[])), ["以為"]);
}

#[test]
fn secondary_reading_evidence_survives_an_overlapping_word() {
    let spans = zh_run(&["ㄓˇ", "ㄉㄠˋ", "ㄌㄨˋ"]);
    let entries = "只\tㄓˇ\t10000\n指\tㄓˇ\t5000\n到\tㄉㄠˋ\t20000\n導\tㄉㄠˋ\t10\n\
                    導\tㄉㄠˇ\t15000\n指導\tㄓˇ ㄉㄠˋ\t30\n道\tㄉㄠˋ\t1000\n\
                    路\tㄌㄨˋ\t10000\n道路\tㄉㄠˋ ㄌㄨˋ\t2000\n甲\tㄐㄧㄚˇ\t1000000\n";
    let build =
        |src: &str| lex(src).with_bigrams(HashMap::from([(("只".into(), "到".into()), 1.3)]));
    let lex = build(entries);
    let fuzzy = build(&entries.replace("指導\tㄓˇ ㄉㄠˋ", "指導\tㄓˇ ㄉㄠˇ"));
    let mut decoder = Decoder::default();
    assert_eq!(texts(&decoder.decode(&spans, &fuzzy, &[])), ["只", "道路"]);
    // A dictionary update must invalidate even a cached negative lookup.
    decoder.invalidate();
    let cfg = DecodeConfig {
        grammar: false,
        ..Default::default()
    };
    assert_eq!(texts(&decode_with(&spans, &lex, &cfg)), ["只", "道路"]);
    assert_eq!(
        texts(&decoder.decode(&spans, &lex, &[])),
        ["只", "到", "路"]
    );
    let lock = Lock {
        raw: 1..3,
        text: "道路".into(),
    };
    assert_eq!(
        texts(&decoder.decode(&spans, &lex, &[lock])),
        ["只", "道路"]
    );
}

#[test]
fn same_dictionary_spelling_gets_evidence_even_on_separate_edges() {
    let spans = zh_run(&["ㄓˇ", "ㄓㄨˋ", "ㄧˉ"]);
    let base = lex("只\tㄓˇ\t10000\n止\tㄓˇ\t2000\n住\tㄓㄨˋ\t10000\n\
                    止住\tㄓˇ ㄓㄨˋ\t1\n一\tㄧˉ\t10000\n甲\tㄐㄧㄚˇ\t1000000\n");
    let lex = base.with_bigrams(HashMap::from([
        (("只".into(), "住".into()), 1.2),
        (("止".into(), "住".into()), 3.5),
    ]));
    let cfg = DecodeConfig {
        grammar: false,
        ..Default::default()
    };
    assert_eq!(texts(&decode_with(&spans, &lex, &cfg)), ["止", "住", "一"]);
    assert_eq!(texts(&decode(&spans, &lex)), ["只", "住", "一"]);
}

#[test]
fn open_word_requires_both_a_crossing_and_a_likely_continuation() {
    let entries = "住\tㄓㄨˋ\t10000\n到\tㄉㄠˋ\t10000\n道\tㄉㄠˋ\t1000\n\
                   明\tㄇㄧㄥˊ\t9000\n名\tㄇㄧㄥˊ\t10000\n道明\tㄉㄠˋ ㄇㄧㄥˊ\t3000\n\
                   甲\tㄐㄧㄚˇ\t1000000\n";
    let crossing = "住到\tㄓㄨˋ ㄉㄠˋ\t1\n";
    let continuation = "明年\tㄇㄧㄥˊ ㄋㄧㄢˊ\t20000\n";
    let build = |extra: &str| {
        lex(&format!("{entries}{extra}")).with_bigrams(HashMap::from([
            (("住".into(), "到".into()), 1.0),
            (("到".into(), "明年".into()), 2.0),
        ]))
    };
    let spans = zh_run(&["ㄓㄨˋ", "ㄉㄠˋ", "ㄇㄧㄥˊ"]);
    for partial in [crossing, continuation] {
        assert_eq!(texts(&decode(&spans, &build(partial))), ["住", "道明"]);
    }
    let lex = build(&format!("{crossing}{continuation}"));
    let mut decoder = Decoder::default();
    for _ in 0..2 {
        let result = decoder.decode(&spans, &lex, &[]);
        assert_eq!(texts(&result), ["住", "到", "明"]);
        assert_covers(&result, spans.len());
    }
    assert_eq!(
        texts(&decode(&zh_run(&["ㄉㄠˋ", "ㄇㄧㄥˊ"]), &lex)),
        ["道明"]
    );
}

#[test]
fn a_pair_inside_a_long_word_does_not_break_the_word_apart() {
    let lex = lex("資料夾\tㄗ ㄌㄧㄠˋ ㄐㄧㄚˊ\t20\n資料\tㄗ ㄌㄧㄠˋ\t40\n夾\tㄐㄧㄚˊ\t5\n是\tㄕˋ\t50\n式\tㄕˋ\t20\n")
        .with_bigrams(
            [("資料", "夾", 2.0), ("夾", "式", 2.0)]
                .map(|(a, b, w)| ((a.to_string(), b.to_string()), w))
                .into(),
        );
    let spans = zh_run(&["ㄗˉ", "ㄌㄧㄠˋ", "ㄐㄧㄚˊ", "ㄕˋ"]);
    assert_eq!(texts(&decode(&spans, &lex)), ["資料夾", "是"]);
}

#[test]
fn a_verb_before_its_object_may_split_a_listed_phrase() {
    let lex = lex("加一點\tㄐㄧㄚ ㄧ ㄉㄧㄢˇ\t5\n加\tㄐㄧㄚ\t30\n一點\tㄧ ㄉㄧㄢˇ\t40\n糖\tㄊㄤˊ\t5\n堂\tㄊㄤˊ\t6\n")
        .with_bigrams(
            [("一點", "糖", 1.0)]
                .map(|(a, b, w)| ((a.to_string(), b.to_string()), w))
                .into(),
        );
    let spans = zh_run(&["ㄐㄧㄚˉ", "ㄧˉ", "ㄉㄧㄢˇ", "ㄊㄤˊ"]);
    assert_eq!(texts(&decode(&spans, &lex)), ["加", "一點", "糖"]);
}

#[test]
fn subject_links_reach_across_adverbs() {
    let base = lex(
        "在\tㄗㄞˋ\t9000\n載\tㄗㄞˋ\t900\n想\tㄒㄧㄤˇ\t900\n響\tㄒㄧㄤˇ\t100\n電話\tㄉㄧㄢˋ ㄏㄨㄚˋ\t900\n記\tㄐㄧˋ\t900\n季\tㄐㄧˋ\t300\n",
    );
    let lex = base
        .with_corpus_bigrams_tsv(
            "電話\t\t1\n電話\t響\t4\n爸爸\t\t1\n爸爸\t想\t2\n公車\t\t1\n公車\t載\t3\n公車\t在\t1\n在\t\t1.4\n載\t\t1.6\n載\t到\t3\n小朋友\t\t1\n小朋友\t季\t4\n記\t\t1\n記\t住\t5\n季\t\t1\n季\t住\t1.2\n",
        )
        .unwrap();
    let mut d = Decoder::new(DecodeConfig::default());
    for (lead, reading, right, expected) in [
        ("電話一直在", "ㄒㄧㄤˇ", "", "響"),
        ("爸爸一直在", "ㄒㄧㄤˇ", "", "想"),
        // Punctuation separates the clauses.
        ("電話。一直在", "ㄒㄧㄤˇ", "", "想"),
        ("公車只", "ㄗㄞˋ", "到火車站", "載"),
        ("公車只", "ㄗㄞˋ", "，到火車站", "在"),
        ("小朋友都", "ㄐㄧˋ", "住了", "記"),
    ] {
        d.set_lead(lead);
        let shown: String = d
            .decode_without_alternatives(&zh_run(&[reading]), &lex, Constraints::words(&[]), right)
            .into_iter()
            .map(|g| g.text)
            .collect();
        assert_eq!(shown, expected, "{lead}[]{right}");
    }
}

fn shown_between(lex: &dyn Lexicon, lead: &str, typed: &[&str], right: &str) -> String {
    let mut d = Decoder::new(DecodeConfig::default());
    d.set_lead(lead);
    d.decode_without_alternatives(&zh_run(typed), lex, Constraints::words(&[]), right)
        .into_iter()
        .map(|g| g.text)
        .collect()
}

#[test]
fn a_lone_character_uses_the_words_around_it() {
    let base = lex(
        "班\tㄅㄢˉ\t900\n搬\tㄅㄢˉ\t300\n例\tㄌㄧˋ\t900\n利\tㄌㄧˋ\t300\n襲\tㄒㄧˊ\t900\n熄\tㄒㄧˊ\t300\n吹襲\tㄔㄨㄟˉ ㄒㄧˊ\t500\n吹熄\tㄔㄨㄟˉ ㄒㄧˊ\t100\n吹\tㄔㄨㄟˉ\t500\n蠟燭\tㄌㄚˋ ㄓㄨˊ\t100\n颱風\tㄊㄞˊ ㄈㄥˉ\t100\n桌子\tㄓㄨㄛˉ ㄗ˙\t500\n桌\tㄓㄨㄛˉ\t100\n子\tㄗ˙\t100\n",
    );
    let lex = base
        .with_corpus_bigrams_tsv(
            "搬\t\t1\n搬\t桌子\t5\n班\t\t1\n班\t次\t2\n蠟燭\t\t1\n蠟燭\t吹熄\t6\n颱風\t\t1\n颱風\t吹襲\t6\n很\t\t0.5\n很\t利\t2\n太\t\t0.5\n太\t利\t2\n更\t\t0.5\n更\t利\t2\n非常\t\t0.5\n非常\t例\t2\n",
        )
        .unwrap();
    for (lead, typed, right, expected) in [
        ("請幫我", "ㄅㄢˉ", "這張桌子", "搬"),
        ("請幫我", "ㄅㄢˉ", "，這張桌子", "班"),
        ("蠟燭被風吹", "ㄒㄧˊ", "了", "熄"),
        ("颱風昨天吹", "ㄒㄧˊ", "了", "襲"),
        // An adjective is known after several degree adverbs.
        ("這把刀很", "ㄌㄧˋ", "", "利"),
        ("這把刀", "ㄌㄧˋ", "", "例"),
    ] {
        let shown = shown_between(&lex, lead, &[typed], right);
        assert_eq!(shown, expected, "{lead}[]{right}");
    }
}

#[test]
fn a_finished_action_is_followed_by_another() {
    let base = lex(
        "在\tㄗㄞˋ\t9000\n再\tㄗㄞˋ\t900\n的\tㄉㄜ˙\t9000\n地\tㄉㄜ˙\t900\n先\tㄒㄧㄢˉ\t500\n生\tㄕㄥˉ\t500\n先生\tㄒㄧㄢˉ ㄕㄥˉ\t900\n睡覺\tㄕㄨㄟˋ ㄐㄧㄠˋ\t500\n睡\tㄕㄨㄟˋ\t100\n覺\tㄐㄧㄠˋ\t100\n家裡\tㄐㄧㄚˉ ㄌㄧˇ\t500\n家\tㄐㄧㄚˉ\t100\n裡\tㄌㄧˇ\t100\n安靜\tㄢˉ ㄐㄧㄥˋ\t500\n安\tㄢˉ\t100\n靜\tㄐㄧㄥˋ\t100\n閱讀\tㄩㄝˋ ㄉㄨˊ\t500\n閱\tㄩㄝˋ\t100\n讀\tㄉㄨˊ\t100\n",
    );
    let lex = base
        .with_corpus_bigrams_tsv(
            "想\t\t1\n想\t睡覺\t4\n再\t\t1\n再\t睡覺\t2\n在\t\t1\n在\t家裡\t4\n在\t睡覺\t2.5\n安靜\t\t1\n安靜\t地\t4\n安靜\t的\t2\n地\t\t1\n地\t閱讀\t4\n的\t\t1\n的\t閱讀\t2\n",
        )
        .unwrap();
    for (lead, typed, right, expected) in [
        ("吃完藥", "ㄗㄞˋ", "睡覺", "再"),
        ("先洗澡", "ㄗㄞˋ", "睡覺", "再"),
        ("陳先生", "ㄗㄞˋ", "睡覺", "在"),
        ("吃完藥他", "ㄗㄞˋ", "睡覺", "在"),
        ("吃完藥", "ㄗㄞˋ", "家裡", "在"),
        ("吃完藥", "ㄗㄞˋ", "睡覺的時候", "在"),
        ("學生安靜", "ㄉㄜ˙", "閱讀", "地"),
        ("有一個安靜", "ㄉㄜ˙", "閱讀", "的"),
    ] {
        let shown = shown_between(&lex, lead, &[typed], right);
        assert_eq!(shown, expected, "{lead}[]{right}");
    }
}

#[test]
fn a_degree_rises_and_a_subject_meets_its_predicate() {
    let base = lex(
        "在\tㄗㄞˋ\t90000\n再\tㄗㄞˋ\t900\n載\tㄗㄞˋ\t900\n高\tㄍㄠˉ\t500\n一點\tㄧˉ ㄉㄧㄢˇ\t500\n與\tㄩˇ\t9000\n雨\tㄩˇ\t500\n一直\tㄧˉ ㄓˊ\t900\n下\tㄒㄧㄚˋ\t900\n",
    );
    let lex = base
        .with_corpus_bigrams_tsv(
            "很\t\t0.5\n很\t高\t2\n太\t\t0.5\n太\t高\t2\n更\t\t0.5\n更\t高\t2\n再\t\t1\n再\t高\t2\n在\t\t1\n掛\t\t1\n掛\t在\t1.5\n掛\t載\t9\n找\t\t1\n找\t再\t6\n與\t\t1\n與\t一直\t0.5\n雨\t\t1\n雨\t一直\t2.5\n雨\t下\t2.5\n",
        )
        .unwrap();
    for (lead, typed, right, expected) in [
        ("他們", &["ㄗㄞˋ"][..], "高一點", "再"),
        ("他們", &["ㄗㄞˋ"], "高一點的地方", "在"),
        (
            "",
            &["ㄩˇ", "ㄧˉ", "ㄓˊ", "ㄗㄞˋ", "ㄒㄧㄚˋ"],
            "",
            "雨一直在下",
        ),
        (
            "你",
            &["ㄩˇ", "ㄧˉ", "ㄓˊ", "ㄗㄞˋ", "ㄒㄧㄚˋ"],
            "",
            "與一直在下",
        ),
    ] {
        assert_eq!(
            shown_between(&lex, lead, typed, right),
            expected,
            "{lead}[]{right}"
        );
    }
}

#[test]
fn followers_count_the_known_next_words() {
    let lex = lex("一\tㄧˉ\t5\n二\tㄦˋ\t5\n一二\tㄧˉ ㄦˋ\t3\n")
        .with_corpus_bigrams_tsv("一\t\t1\n一\t二\t2\n一\t三\t2\n二\t\t1\n二\t一\t2\n")
        .unwrap();
    assert_eq!(
        ["一", "二", "三", "四"].map(|w| lex.followers(w)),
        [2, 1, 0, 0]
    );
    assert_eq!(["一二", "二一"].map(|w| lex.lists(w)), [true, false]);
}
