use super::*;
use crate::keymap::Dachen;
use crate::lexicon::MemLexicon;

fn keys(s: &str, hint: LangHint) -> Vec<RawKey> {
    s.chars().map(|ch| RawKey { ch, hint }).collect()
}

fn seg(raw: &[RawKey], en: &EnglishLexicon) -> Vec<Span> {
    segment(raw, &Dachen, &MemLexicon::default(), en, &Costs::default())
}

fn texts(spans: &[Span]) -> Vec<String> {
    spans
        .iter()
        .map(|s| match &s.kind {
            SpanKind::Zhuyin(y) => y.to_string(),
            SpanKind::English(t) => t.clone(),
        })
        .collect()
}

fn assert_covers(spans: &[Span], n: usize) {
    let mut pos = 0;
    for s in spans {
        assert_eq!(s.start, pos, "gap or overlap at {pos}");
        assert!(s.end > s.start, "empty span at {}", s.start);
        pos = s.end;
    }
    assert_eq!(pos, n, "spans do not cover the input");
}

fn none() -> EnglishLexicon {
    EnglishLexicon::default()
}

#[test]
fn empty_input() {
    assert!(seg(&[], &none()).is_empty());
}

#[test]
fn punctuation_becomes_its_own_fullwidth_span() {
    let raw = keys("su3，cl3。", LangHint::Auto);
    let spans = seg(&raw, &none());
    assert_eq!(texts(&spans), vec!["ㄋㄧˇ", "，", "ㄏㄠˇ", "。"]);
    assert_covers(&spans, raw.len());
}

#[test]
fn punctuation_splits_english_words() {
    let raw = keys("hello！", LangHint::Auto);
    let spans = seg(&raw, &none());
    assert_eq!(texts(&spans), vec!["hello", "！"]);
}

#[test]
fn prerelease_versions_and_wifi_names_stay_in_one_span() {
    let en = EnglishLexicon::from_list("alpha\nbeta\nwi\nfi\n").unwrap();
    for token in ["v2.10.0-beta", "v1.2.3-rc.1", "v1.2.3+build.4", "Wi-Fi"] {
        let raw = keys(&format!("283d9 {token}"), LangHint::Auto);
        assert_eq!(texts(&seg(&raw, &en)), ["ㄉㄚˇ", "ㄎㄞ", token]);
    }
}

#[test]
fn structured_numbers_stay_in_one_span_at_token_boundaries() {
    for token in [
        "9:03", "24/7", "10.4", "12.7", "-12.7", "+12.7", "1.23e-4", "10:03:45",
    ] {
        let raw = keys(&format!("su3，{token}。"), LangHint::Auto);
        let spans = seg(&raw, &none());
        assert_eq!(texts(&spans), ["ㄋㄧˇ", "，", token, "。"]);
        assert_covers(&spans, raw.len());
    }
}

#[test]
fn decimal_shaped_toned_syllables_stay_zhuyin() {
    let raw = keys("2.4。", LangHint::Auto);
    assert_eq!(texts(&seg(&raw, &none())), ["ㄉㄡˋ", "。"]);
}

#[test]
fn apostrophe_inside_a_known_word_stays_english() {
    let en = EnglishLexicon::from_list("don't\nknow\n").unwrap();
    let raw = keys("don't know", LangHint::Auto);
    assert_eq!(texts(&seg(&raw, &en)), vec!["don't", " ", "know"]);
}

#[test]
fn plain_symbol_keys_stay_halfwidth() {
    let raw = keys("hello? it's [x]", LangHint::Auto);
    assert_eq!(texts(&seg(&raw, &none())).concat(), "hello? it's [x]");
}

#[test]
fn forced_english_turns_fullwidth_punctuation_back_to_halfwidth() {
    let raw = keys("，？", LangHint::En);
    assert_eq!(texts(&seg(&raw, &none())), vec![",", "?"]);
}

#[test]
fn unknown_words_are_not_split_into_dictionary_pieces() {
    let en = EnglishLexicon::from_list("rec\ni\neve\nprogram\ning\n").unwrap();
    assert_eq!(
        texts(&seg(&keys("recieve", LangHint::Auto), &en)),
        vec!["recieve"]
    );
    assert_eq!(
        texts(&seg(&keys("programing", LangHint::Auto), &en)),
        vec!["programing"]
    );
}

#[test]
fn digit_rime_with_tone_one_is_a_syllable() {
    for (input, want) in [("0 ", "ㄢ"), ("8 ", "ㄚ"), ("9 ", "ㄞ"), ("5 ", "ㄓ")] {
        let spans = seg(&keys(input, LangHint::Auto), &none());
        assert_eq!(texts(&spans), vec![want], "{input:?}");
    }
}

#[test]
fn common_chinese_syllables_beat_common_english_words() {
    let zh = MemLexicon::from_tsv("音\tㄧㄣ\t300\n").unwrap();
    let en = EnglishLexicon::from_list("up\ngo\n").unwrap();
    let run = |keys_: &str| {
        texts(&segment(
            &keys(keys_, LangHint::Auto),
            &Dachen,
            &zh,
            &en,
            &Costs::default(),
        ))
    };
    assert_eq!(run("up "), vec!["ㄧㄣ"]);
    assert_eq!(run("go "), vec!["go", " "]);
}

#[test]
fn english_neighbours_keep_ambiguous_words_english() {
    let zh = MemLexicon::from_tsv("音\tㄧㄣ\t300\n喔\tㄛ\t300\n").unwrap();
    let en = EnglishLexicon::from_list("up\ni\nlove\nyou\ngive\nto\ndate\n").unwrap();
    let run = |keys_: &str| {
        texts(&segment(
            &keys(keys_, LangHint::Auto),
            &Dachen,
            &zh,
            &en,
            &Costs::default(),
        ))
        .concat()
    };
    assert_eq!(run("give up"), "give up");
    assert_eq!(run("i love you"), "i love you");
    assert_eq!(run("up to date"), "up to date");
    let rare = EnglishLexicon::from_list(&format!(
        "{}i\t9999\nclock\t1\n",
        (0..2100)
            .map(|n| format!("w{n}\t100\n"))
            .collect::<String>()
    ))
    .unwrap();
    let out = segment(
        &keys("i clock", LangHint::Auto),
        &Dachen,
        &zh,
        &rare,
        &Costs::default(),
    );
    assert_eq!(texts(&out).concat(), "i clock");
    assert_eq!(run("up "), "ㄧㄣ");
}

#[test]
fn digit_runs_made_of_toned_syllables_are_zhuyin() {
    let run = |k: &str| texts(&seg(&keys(k, LangHint::Auto), &none()));
    assert_eq!(run("184184"), vec!["ㄅㄚˋ", "ㄅㄚˋ"]);
    assert_eq!(run("28604"), vec!["ㄉㄚˊ", "ㄢˋ"]);
    for number in ["2024", "1984", "100", "3"] {
        assert_eq!(run(number), vec![number], "{number}");
    }
}

#[test]
fn digit_runs_do_not_stop_inside_a_syllable() {
    let run = |k: &str| texts(&seg(&keys(k, LangHint::Auto), &none()));
    assert_eq!(run("284504294"), vec!["ㄉㄚˋ", "ㄓㄢˋ", "ㄉㄞˋ"]);
    assert_eq!(run("5654294"), vec!["ㄓˊ", "ㄓˋ", "ㄉㄞˋ"]);
    for number in ["2024", "123", "50000", "1987"] {
        assert_eq!(run(number), vec![number], "{number}");
    }
}

#[test]
fn digits_followed_by_a_space_that_completes_a_syllable_are_zhuyin() {
    let run = |k: &str| texts(&seg(&keys(k, LangHint::Auto), &none())).concat();
    assert_eq!(run("535 2l4"), "ㄓˇㄓㄉㄠˋ");
    for number in ["2024 ", "2020 ", "555 ", "100 ", "1818 ", "535"] {
        assert_eq!(run(number), number, "{number}");
    }
}

#[test]
fn invalid_syllables_before_a_tone_key_are_fixed_when_typo_fixing_is_on() {
    let zh = MemLexicon::from_tsv("你\tㄋㄧˇ\t900\n好\tㄏㄠˇ\t800\n").unwrap();
    let en = EnglishLexicon::from_list("ps\n").unwrap();
    let costs = Costs {
        typo_fix: true,
        ..Costs::default()
    };
    let run = |k: &str| {
        texts(&segment(
            &keys(k, LangHint::Auto),
            &Dachen,
            &zh,
            &en,
            &costs,
        ))
    };
    assert_eq!(run("s3"), vec!["ㄋㄧˇ"]);
    assert_eq!(run("us3"), vec!["ㄋㄧˇ"]);
    assert_eq!(run("cl3"), vec!["ㄏㄠˇ"]);
    assert_eq!(run("ps4").concat(), "ps4");
    assert_eq!(run("s ").concat(), "s ");
}

#[test]
fn typo_fixing_is_off_by_default() {
    let zh = MemLexicon::from_tsv("你\tㄋㄧˇ\t900\n好\tㄏㄠˇ\t800\n").unwrap();
    let en = EnglishLexicon::from_list("ps\n").unwrap();
    let costs = Costs::default();
    let run = |k: &str| {
        texts(&segment(
            &keys(k, LangHint::Auto),
            &Dachen,
            &zh,
            &en,
            &costs,
        ))
    };
    assert_eq!(run("s3").concat(), "s3");
    assert_eq!(run("us3").concat(), "us3");
    assert_eq!(run("su3"), vec!["ㄋㄧˇ"]);
}

#[test]
fn contextual_typo_recovery_uses_an_exact_neighbouring_word() {
    let zh =
        MemLexicon::from_tsv("你\tㄋㄧˇ\t900\n好\tㄏㄠˇ\t800\n你好\tㄋㄧˇ ㄏㄠˇ\t700\n").unwrap();
    let en = EnglishLexicon::from_list("hello\nps\n").unwrap();
    let run = |input: &str| {
        texts(&segment(
            &keys(input, LangHint::Auto),
            &Dachen,
            &zh,
            &en,
            &Costs::default(),
        ))
    };
    assert_eq!(run("hello s3cl3"), vec!["hello", " ", "ㄋㄧˇ", "ㄏㄠˇ"]);
    assert_eq!(run("hello us3cl3"), vec!["hello", " ", "ㄋㄧˇ", "ㄏㄠˇ"]);
    assert_eq!(run("hello s3"), vec!["hello", " ", "s3"]);
    assert_eq!(run("ps4"), vec!["ps4"]);
}

#[test]
fn space_tone_repair_does_not_borrow_the_end_of_a_complete_word() {
    let zh = MemLexicon::from_tsv(
        "地\tㄉㄧˋ\t1000\n圖\tㄊㄨˊ\t1000\n書\tㄕㄨ\t1000\n館\tㄍㄨㄢˇ\t1000\n地圖\tㄉㄧˋ ㄊㄨˊ\t1000\n圖書館\tㄊㄨˊ ㄕㄨ ㄍㄨㄢˇ\t1000\n",
    )
    .unwrap();
    let run = |input| {
        texts(&segment(
            &keys(input, LangHint::Auto),
            &Dachen,
            &zh,
            &none(),
            &Costs::default(),
        ))
    };
    assert_eq!(run("T wj6jg ej03"), ["T", " ", "ㄊㄨˊ", "ㄕㄨ", "ㄍㄨㄢˇ"]);
    assert_eq!(
        run("2u4wj6jg ej03"),
        ["ㄉㄧˋ", "ㄊㄨˊ", "jg", " ", "ㄍㄨㄢˇ"]
    );

    let costs = Costs {
        zh_typo: 0.5,
        ..Costs::default()
    };
    let en = EnglishLexicon::from_list("jg\n").unwrap();
    for (hint, en) in [(LangHint::Auto, en), (LangHint::En, none())] {
        let mut raw = keys("wj6", LangHint::Auto);
        raw.extend(keys("jg", hint));
        raw.extend(keys(" ej03", LangHint::Auto));
        let spans = segment(&raw, &Dachen, &zh, &en, &costs);
        assert_eq!(texts(&spans), ["ㄊㄨˊ", "jg", " ", "ㄍㄨㄢˇ"]);
        assert_covers(&spans, raw.len());
    }
}

#[test]
fn numbers_followed_by_a_space_stay_numbers() {
    let spans = seg(&keys("2024 ", LangHint::Auto), &none());
    assert_eq!(texts(&spans), vec!["2024", " "]);
}

#[test]
fn forced_english_punctuation_stays_halfwidth() {
    let raw = keys("hi!", LangHint::En);
    let spans = seg(&raw, &none());
    assert_eq!(texts(&spans), vec!["hi!"]);
}

#[test]
fn full_zhuyin_syllable() {
    let raw = keys("e03", LangHint::Auto);
    let spans = seg(&raw, &none());
    assert_eq!(texts(&spans), vec!["ㄍㄢˇ"]);
    assert_covers(&spans, 3);
}

#[test]
fn pending_zhuyin_syllable_without_tone() {
    let raw = keys("e0", LangHint::Auto);
    let spans = seg(&raw, &none());
    assert_eq!(texts(&spans), vec!["ㄍㄢ"]);
    match &spans[0].kind {
        SpanKind::Zhuyin(y) => assert!(y.is_pending()),
        other => panic!("expected zhuyin span, got {other:?}"),
    }
    assert_covers(&spans, 2);
}

#[test]
fn english_dictionary_word_is_one_span() {
    let lex = EnglishLexicon::from_list("hello\t5\n").unwrap();
    let spans = seg(&keys("hello", LangHint::En), &lex);
    assert_eq!(texts(&spans), vec!["hello"]);
    assert_covers(&spans, 5);
}

#[test]
fn space_after_word_is_its_own_span() {
    let lex = EnglishLexicon::from_list("hello\t5\nworld\t5\n").unwrap();
    let spans = seg(&keys("hello world", LangHint::En), &lex);
    assert_eq!(texts(&spans), vec!["hello", " ", "world"]);
    assert_covers(&spans, 11);
}

#[test]
fn space_after_word_is_not_read_as_first_tone() {
    let lex = EnglishLexicon::from_list("go\t5\n").unwrap();
    let spans = seg(&keys("go home", LangHint::Auto), &lex);
    assert_eq!(texts(&spans)[..2], ["go", " "]);
    assert_covers(&spans, 7);
}

#[test]
fn digits_form_one_number_span() {
    let spans = seg(&keys("123", LangHint::En), &none());
    assert_eq!(texts(&spans), vec!["123"]);
    assert_covers(&spans, 3);
}

#[test]
fn unmapped_zh_key_falls_back_to_single_char() {
    let raw = vec![RawKey {
        ch: '@',
        hint: LangHint::Zh,
    }];
    let spans = seg(&raw, &none());
    assert_eq!(texts(&spans), vec!["@"]);
    assert_covers(&spans, 1);
}

#[test]
fn long_english_run_is_split_within_limit() {
    let raw = keys(&"a".repeat(40), LangHint::En);
    let spans = seg(&raw, &none());
    assert_covers(&spans, 40);
    for s in &spans {
        assert!(s.end - s.start <= Costs::default().max_en_word);
    }
}

#[test]
fn mixed_input_covers_every_position() {
    let lex = EnglishLexicon::from_list("hello\t5\n").unwrap();
    let mut raw = keys("e03", LangHint::Auto);
    raw.push(RawKey {
        ch: ' ',
        hint: LangHint::En,
    });
    raw.extend(keys("hello", LangHint::En));

    let spans = seg(&raw, &lex);
    assert_eq!(texts(&spans), vec!["ㄍㄢˇ", " ", "hello"]);
    assert_covers(&spans, raw.len());
}

#[test]
fn incremental_matches_full_segmentation_after_each_edit() {
    let zh = MemLexicon::from_tsv(include_str!("../../../../data/zh/lexicon.sample.tsv")).unwrap();
    let en =
        EnglishLexicon::from_list(include_str!("../../../../data/en/words.sample.txt")).unwrap();
    let mut cache = SegmentCache::default();
    for typo_fix in [false, true] {
        let costs = Costs {
            typo_fix,
            ..Costs::default()
        };
        let mut check = |raw: &[RawKey]| {
            assert_eq!(
                cache.segment(raw, &Dachen, &zh, &en, &costs, std::iter::empty()),
                segment(raw, &Dachen, &zh, &en, &costs),
                "{raw:?}"
            );
        };
        for input in [
            "hello us3cl3su3",
            "su3cl3the2024 ",
            "rup wu0 fu4cp3cl3",
            "abcde3su3，cl3",
        ] {
            let mut raw = Vec::new();
            for ch in input.chars() {
                raw.push(RawKey::new(ch));
                check(&raw);
            }
            for i in (0..raw.len()).rev() {
                raw[i].hint = LangHint::En;
                check(&raw);
                raw[i].hint = LangHint::Zh;
                check(&raw);
                raw[i].hint = LangHint::Auto;
                raw.insert(i, RawKey::new('3'));
                check(&raw);
                raw.remove(i);
                check(&raw);
            }
            while raw.pop().is_some() {
                check(&raw);
            }
        }
    }
}

#[test]
fn a_pin_changes_the_parse_boundary_and_removing_it_restores_the_full_input() {
    let zh = MemLexicon::default();
    let en = EnglishLexicon::default();
    let costs = Costs::default();
    let raw = keys("su3cl3hello", LangHint::Auto);
    let mut cache = SegmentCache::default();
    let pin = Span {
        start: 1,
        end: 5,
        kind: SpanKind::English("fixed".into()),
    };
    for pins in [None, Some(&pin), None] {
        let cached = cache.segment(&raw, &Dachen, &zh, &en, &costs, pins.into_iter());
        let full = SegmentCache::default().solve(&raw, &Dachen, &zh, &en, &costs, pins.into_iter());
        assert_eq!(cached, full);
    }
}

#[test]
fn cached_scores_match_full_search_across_long_tokens_and_setting_changes() {
    let zh =
        MemLexicon::from_tsv("你\tㄋㄧˇ\t90\n好\tㄏㄠˇ\t80\n你好\tㄋㄧˇ ㄏㄠˇ\t500\n").unwrap();
    let en = EnglishLexicon::from_list("internationalization\nhello\n").unwrap();
    let raw = keys(
        "s3cl3su3cl3internationalization 2024 su3cl3su3cl3su3cl3",
        LangHint::Auto,
    );
    for max_en_word in [3, 20, 32] {
        let mut costs = Costs {
            max_en_word,
            ..Costs::default()
        };
        let mut cache = SegmentCache::default();
        for end in (1..=raw.len()).chain((1..=raw.len()).rev()) {
            costs.typo_fix = end > 35;
            let input = &raw[..end];
            let got = cache.segment(input, &Dachen, &zh, &en, &costs, std::iter::empty());
            assert_eq!(
                got,
                segment(input, &Dachen, &zh, &en, &costs),
                "end={end}, limit={max_en_word}"
            );
            if end == raw.len() {
                assert!(cache.lattice.stable > max_en_word);
            }
        }
    }
}
