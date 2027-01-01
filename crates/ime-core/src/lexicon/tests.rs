use super::*;

#[test]
fn preferred_spelling_is_ranked_first_without_hiding_the_variant() {
    let lex = MemLexicon::from_tsv(
        "台灣\tㄊㄞˊ ㄨㄢ\t10\n臺灣\tㄊㄞˊ ㄨㄢ\t2\n#! prefer-spelling 台灣 臺灣\n",
    )
    .unwrap();
    let key = ["ㄊㄞˊ", "ㄨㄢ"].map(|s| Syllable::parse(s).unwrap());
    assert_eq!(lex.preferred_spelling("台灣"), Some("臺灣"));
    let entries = lex.lookup(&[key[0], key[1].with_tone(Tone::T1)]);
    assert_eq!(
        entries
            .iter()
            .map(|entry| entry.text.as_str())
            .collect::<Vec<_>>(),
        ["臺灣", "台灣"]
    );
}

#[test]
fn preferred_spelling_shares_the_word_pairs_of_its_variants() {
    let lex = MemLexicon::from_tsv(
        "明天\tㄇㄧㄥˊ ㄊㄧㄢ\t10\n公布\tㄍㄨㄥ ㄅㄨˋ\t10\n公佈\tㄍㄨㄥ ㄅㄨˋ\t10\n\
         #! prefer-spelling 公佈 公布\n",
    )
    .unwrap()
    .with_corpus_bigrams_tsv("明天\t公佈\t4\n今天\t公佈\t1\n今天\t公布\t3\n")
    .unwrap();
    assert!((lex.bigram("明天", "公布") - 4.0).abs() < 1e-3);
    assert!((lex.bigram("明天", "公佈") - 4.0).abs() < 1e-3);
    assert!((lex.bigram("今天", "公布") - 3.0).abs() < 1e-3);
    assert!((lex.bigram("今天", "公佈") - 1.0).abs() < 1e-3);
    assert!(lex.bigram_cap("明天").unwrap() >= lex.bigram("明天", "公布"));

    let own = lex.with_bigrams([(("明天".into(), "公佈".into()), 5.0)].into());
    assert!(own.bigram("明天", "公佈") > own.bigram("明天", "公布"));
}

fn syl(s: &str) -> Syllable {
    Syllable::parse(s).unwrap()
}

fn syls(s: &str) -> Vec<Syllable> {
    s.split_whitespace().map(syl).collect()
}

fn texts(v: &[Entry]) -> Vec<&str> {
    v.iter().map(|e| e.text.as_str()).collect()
}

#[test]
fn complements_use_the_base_word_reading_and_keep_explicit_frequency() {
    let lex =
        MemLexicon::from_tsv("借書\tㄐㄧㄝˋ ㄕㄨ\t80\n借不到書\tㄐㄧㄝˋ ㄅㄨˋ ㄉㄠˋ ㄕㄨ\t5\n")
            .unwrap()
            .with_exact_tones(true);
    let citation = syls("ㄐㄧㄝˋ ㄅㄨˋ ㄉㄠˋ ㄕㄨ");
    let spoken = syls("ㄐㄧㄝˋ ㄅㄨˊ ㄉㄠˋ ㄕㄨ");
    let positive = syls("ㄐㄧㄝˋ ㄉㄜ˙ ㄉㄠˋ ㄕㄨ");
    let base = lex.lookup(&syls("ㄐㄧㄝˋ ㄕㄨ"));
    let negative = lex.lookup(&citation);
    assert_eq!(texts(&negative), ["借不到書"]);
    assert!((negative[0].cost - base[0].cost - (80.0_f32 / 5.0).ln()).abs() < 1e-4);
    assert_eq!(texts(&lex.lookup(&spoken)), ["借不到書"]);
    assert_eq!(texts(&lex.lookup(&positive)), ["借得到書"]);
    assert!(lex.has_prefix(&spoken[..3]));
    assert!(lex.reads_as_typed("借不到書", &spoken));
    assert!(lex.completions(&spoken[..3], "", 5).is_empty());
}

#[test]
fn complements_require_compatible_readings_for_both_parts() {
    let lex = MemLexicon::from_tsv(
        "寫\tㄒㄧㄝˇ\t40\n寫\tㄒㄧㄝˋ\t2\n作業\tㄗㄨㄛˋ ㄧㄝˋ\t20\n嚇\tㄒㄧㄚˋ\t10\n嚇\tㄏㄜˋ\t10\n我\tㄨㄛˇ\t30\n電池\tㄉㄧㄢˋ ㄔˊ\t1\n",
    )
    .unwrap();
    assert_eq!(
        texts(&lex.lookup(&syls("ㄒㄧㄝˇ ㄅㄨˋ ㄨㄢˊ ㄗㄨㄛˋ ㄧㄝˋ"))),
        ["寫不完作業"]
    );
    assert!(lex.lookup(&syls("ㄒㄧㄚˋ ㄅㄨˋ ㄌㄧㄠˇ ㄨㄛˇ")).is_empty());
    assert!(lex.lookup(&syls("ㄉㄧㄢˋ ㄅㄨˋ ㄌㄧㄠˇ ㄔˊ")).is_empty());
}

#[test]
fn completions_extend_the_typed_syllables_and_report_their_share() {
    let lex = MemLexicon::from_tsv(
        "謝\tㄒㄧㄝˋ\t100\n謝謝\tㄒㄧㄝˋ ㄒㄧㄝˋ\t300\n謝意\tㄒㄧㄝˋ ㄧˋ\t100\n謝謝你\tㄒㄧㄝˋ ㄒㄧㄝˋ ㄋㄧˇ\t0.001\n",
    )
    .unwrap();
    let typed = syls("ㄒㄧㄝˋ");
    let got = lex.completions(&typed, "", 5);
    assert_eq!(got[0].text, "謝謝");
    assert_eq!(got[0].extra, 1);
    assert!((got[0].conf - 0.6).abs() < 0.01, "{}", got[0].conf);
    assert_eq!(got[1].text, "謝意");
    assert!(lex.completions(&syls("ㄧˋ"), "", 5).is_empty());
    assert!(lex.completions(&[], "", 5).is_empty());
}

#[test]
fn has_prefix_matches_word_starts() {
    let lex = MemLexicon::from_tsv("甲乙丙\tㄐㄧㄚˇ ㄧˇ ㄅㄧㄥˇ\t1\n").unwrap();
    assert!(lex.has_prefix(&syls("ㄐㄧㄚˇ")));
    assert!(lex.has_prefix(&syls("ㄐㄧㄚˇ ㄧˇ")));
    assert!(lex.has_prefix(&syls("ㄐㄧㄚˇ ㄧˇ ㄅㄧㄥˇ")));
    assert!(!lex.has_prefix(&syls("ㄧˇ")));
    assert!(!lex.has_prefix(&syls("ㄐㄧㄚˇ ㄧˇ ㄅㄧㄥˇ ㄅㄧㄥˇ")));
    assert!(lex.has_prefix(&[syl("ㄐㄧㄚˇ"), syl("ㄧ")]));
    assert!(!MemLexicon::default().has_prefix(&syls("ㄐㄧㄚˇ")));
}

#[test]
fn entries_without_tone_mark_are_first_tone() {
    let lex = MemLexicon::from_tsv("天\tㄊㄧㄢ\t1\n").unwrap();
    assert_eq!(texts(&lex.lookup(&syls("ㄊㄧㄢˉ"))), vec!["天"]);
    assert_eq!(texts(&lex.lookup(&syls("ㄊㄧㄢ"))), vec!["天"]);
    let exact = lex.lookup(&syls("ㄊㄧㄢˉ"))[0].cost;
    let other = lex.lookup(&syls("ㄊㄧㄢˊ"));
    assert_eq!(texts(&other), vec!["天"]);
    assert!((other[0].cost - exact - LONE_TONE_PENALTY).abs() < 1e-4);
}

#[test]
fn other_tones_rank_after_the_typed_tone() {
    let lex = MemLexicon::from_tsv("打\tㄉㄚˇ\t20\n大\tㄉㄚˋ\t100\n").unwrap();
    assert_eq!(texts(&lex.lookup(&syls("ㄉㄚˇ"))), vec!["打", "大"]);
    assert_eq!(texts(&lex.lookup(&syls("ㄉㄚˋ"))), vec!["大", "打"]);
}

#[test]
fn other_tones_fill_in_when_the_typed_tone_has_no_entry() {
    let lex = MemLexicon::from_tsv("誒\tㄝˋ\t9\n一個\tㄧ ㄍㄜ˙\t500\n各\tㄍㄜˋ\t50\n").unwrap();
    assert_eq!(texts(&lex.lookup(&syls("ㄝ"))), vec!["誒"]);
    assert_eq!(texts(&lex.lookup(&syls("ㄧ ㄍㄜˋ"))), vec!["一個"]);
    assert!(lex.has_prefix(&syls("ㄧ ㄍㄜˋ")));
}

#[test]
fn empty_lexicon() {
    let lex = MemLexicon::default();
    assert!(lex.is_empty());
    assert_eq!(lex.len(), 0);
    assert!(lex.lookup(&syls("ㄍㄢˇ")).is_empty());
    assert_eq!(lex.max_word_len(), 1);
}

#[test]
fn skips_comments_blanks_and_crlf() {
    let lex = MemLexicon::from_tsv("# 註解\r\n\r\n甲\tㄐㄧㄚˇ\t2\r\n").unwrap();
    assert_eq!(lex.len(), 1);
    assert_eq!(texts(&lex.lookup(&syls("ㄐㄧㄚˇ"))), vec!["甲"]);
}

#[test]
fn max_word_len_is_longest_word_in_syllables() {
    let lex =
        MemLexicon::from_tsv("一\tㄧ\t1\n甲乙丙\tㄐㄧㄚˇ ㄧˇ ㄅㄧㄥˇ\t1\n甲乙\tㄐㄧㄚˇ ㄧˇ\t1\n")
            .unwrap();
    assert_eq!(lex.max_word_len(), 3);
}

#[test]
fn duplicate_rows_sum_frequency() {
    let lex = MemLexicon::from_tsv("甲\tㄐㄧㄚˇ\t1\n甲\tㄐㄧㄚˇ\t1\n乙\tㄐㄧㄚˇ\t1\n").unwrap();
    assert_eq!(lex.len(), 2);
    let out = lex.lookup(&syls("ㄐㄧㄚˇ"));
    assert_eq!(texts(&out), vec!["甲", "乙"]);
    assert!((out[0].cost - (3.0f32 / 2.0).ln()).abs() < 1e-5);
    assert!((out[1].cost - 3.0f32.ln()).abs() < 1e-5);
}

#[test]
fn exact_tone_lookup_has_no_penalty() {
    let lex = MemLexicon::from_tsv("感\tㄍㄢˇ\t1\n").unwrap();
    let out = lex.lookup(&syls("ㄍㄢˇ"));
    assert_eq!(texts(&out), vec!["感"]);
    assert!(out[0].cost.abs() < 1e-6);
}

#[test]
fn pending_lookup_dedups_non_adjacent_duplicates() {
    let lex = MemLexicon::from_tsv("感\tㄍㄢˋ\t20\n敢\tㄍㄢˇ\t8\n感\tㄍㄢ\t1\n").unwrap();
    let out = lex.lookup(&[syl("ㄍㄢ")]);
    assert_eq!(texts(&out), vec!["感", "敢"]);
    assert!((out[0].cost - ((29.0f32 / 20.0).ln() + PENDING_PENALTY)).abs() < 1e-5);
}

#[test]
fn boost_reorders_candidates() {
    let mut lex = MemLexicon::from_tsv("甲\tㄐㄧㄚˇ\t2\n乙\tㄐㄧㄚˇ\t1\n").unwrap();
    assert_eq!(texts(&lex.lookup(&syls("ㄐㄧㄚˇ"))), vec!["甲", "乙"]);
    lex.set_boost(HashMap::from([("乙".to_string(), 1.0)]));
    assert_eq!(texts(&lex.lookup(&syls("ㄐㄧㄚˇ"))), vec!["乙", "甲"]);
}

#[test]
fn lookup_edge_cases() {
    let lex = MemLexicon::from_tsv("感\tㄍㄢˇ\t1\n").unwrap();
    assert!(lex.lookup(&[]).is_empty());
    assert!(lex.lookup(&syls("ㄅㄨˋ")).is_empty());
}

#[test]
fn rejects_bad_rows_with_line_number() {
    let cases: [(&str, &str); 11] = [
        ("詞", "缺少注音欄"),
        ("\tㄍㄢˇ\t1", "詞不可為空"),
        ("詞\tㄍx", "注音音節無效"),
        ("詞\t\t1", "注音音節無效"),
        ("詞\tㄍㄢˇ\t0", FREQ_ERR),
        ("詞\tㄍㄢˇ\t-1", FREQ_ERR),
        ("詞\tㄍㄢˇ\tnan", FREQ_ERR),
        ("詞\tㄍㄢˇ\tinf", FREQ_ERR),
        ("詞\tㄍㄢˇ\tabc", FREQ_ERR),
        ("詞\tㄍㄢˇ\t1\textra", "欄位過多"),
        ("詞\tㄍㄢˇ\t1\t\t", "欄位過多"),
    ];
    for (row, reason) in cases {
        let src = format!("# 註解\n\n{row}\n");
        let err = MemLexicon::from_tsv(&src).unwrap_err();
        assert_eq!(err, LexiconError { line: 3, reason }, "row {row:?}");
    }
}

#[test]
fn error_message_includes_line() {
    let err = MemLexicon::from_tsv("甲\tㄐㄧㄚˇ\t0\n").unwrap_err();
    assert_eq!(err.to_string(), format!("字典第 1 行：{FREQ_ERR}"));
}

#[test]
fn english_list_is_case_insensitive_and_keeps_max_freq() {
    let lex = EnglishLexicon::from_list("Hello\t5\nhello\t3\n# c\nworld\n").unwrap();
    assert!(lex.contains("HELLO"));
    assert!(lex.contains("world"));
    assert!(!lex.contains("nope"));
    assert_eq!(lex.freq("hello"), Some(5.0));
}

#[test]
fn english_list_rejects_bad_rows() {
    assert_eq!(
        EnglishLexicon::from_list("\t1").unwrap_err(),
        LexiconError {
            line: 1,
            reason: "詞不可為空"
        }
    );
    assert_eq!(
        EnglishLexicon::from_list("word\t0").unwrap_err(),
        LexiconError {
            line: 1,
            reason: FREQ_ERR
        }
    );
    assert!(EnglishLexicon::from_list("word\t1\textra").is_err());
}

#[test]
fn english_add_trims_and_keeps_existing_frequency() {
    let mut lex = EnglishLexicon::from_list("rust\t9\n").unwrap();
    lex.add("  Rust  ");
    assert_eq!(lex.freq("rust"), Some(9.0));
    lex.add("Tokio");
    assert!(lex.contains("tokio"));
    lex.add("   ");
    assert_eq!(lex.ends.len(), 2);
}

#[test]
fn small_lists_treat_every_word_as_common() {
    let lex = EnglishLexicon::from_list("rare\t1\nfrequent\t99\n").unwrap();
    assert!(lex.is_common("rare") && lex.is_common("frequent"));
    assert!(!lex.is_common("missing"));
}

#[test]
fn only_the_top_ranked_words_are_common() {
    let src: String = (0..COMMON_RANK + 10)
        .map(|i| format!("w{i}\t{}\n", COMMON_RANK + 10 - i))
        .collect();
    let lex = EnglishLexicon::from_list(&src).unwrap();
    assert!(lex.is_common("w0"));
    assert!(lex.is_common(&format!("w{}", COMMON_RANK - 1)));
    assert!(!lex.is_common(&format!("w{}", COMMON_RANK)));
}

fn english() -> EnglishLexicon {
    EnglishLexicon::from_list(
        "the\t100\nthen\t40\nthey\t60\ntea\t5\nhello\t30\nhelp\t50\nhell\t10\nhe\t80\ndon't\t20\n",
    )
    .unwrap()
}

#[test]
fn completions_are_ranked_by_frequency_and_exclude_the_prefix() {
    let lex = english();
    assert_eq!(lex.completions("hel", 9), ["help", "hello", "hell"]);
    assert_eq!(lex.completions("He", 2), ["help", "hello"]);
    assert_eq!(lex.completions("the", 9), ["they", "then"]);
    assert!(lex.completions("xyz", 9).is_empty());
    assert!(lex.completions("", 9).is_empty());
}

#[test]
fn corrections_cover_single_edits() {
    let lex = english();
    assert_eq!(lex.corrections("teh", 9), ["the", "tea"]);
    assert_eq!(lex.corrections("thew", 9), ["the", "they", "then"]);
    assert_eq!(lex.corrections("dont", 9), ["don't"]);
    assert!(lex.corrections("the", 9).iter().all(|w| w != "the"));
}

#[test]
fn common_syllables_need_a_frequent_single_character() {
    let lex = MemLexicon::from_tsv("音\tㄧㄣ\t300\n塞\tㄙㄟ\t1\n因為\tㄧㄣ ㄨㄟˋ\t500\n").unwrap();
    assert!(lex.is_common_syllable(&syl("ㄧㄣˉ")));
    assert!(!lex.is_common_syllable(&syl("ㄙㄟˉ")));
    assert!(!lex.is_common_syllable(&syl("ㄨㄟˋ")));
}

#[test]
fn tolerances_do_not_stack_within_a_word() {
    let lex = MemLexicon::from_tsv("偏離\tㄆㄧㄢ ㄌㄧˊ\t10\n天氣\tㄊㄧㄢ ㄑㄧˋ\t10\n").unwrap();
    assert_eq!(texts(&lex.lookup(&syls("ㄆㄧㄢ ㄌㄧˇ"))), vec!["偏離"]);
    assert!(lex.lookup(&syls("ㄆㄧㄢˋ ㄌㄧˇ")).is_empty());
    assert!(lex.lookup(&syls("ㄆㄧㄢ ㄋㄧˊ")).is_empty());
    assert_eq!(texts(&lex.lookup(&syls("ㄊㄧㄢˋ ㄑㄧˋ"))), vec!["天氣"]);
    assert!(lex.lookup(&syls("ㄊㄧㄢˋ ㄑㄧˇ")).is_empty());
}

#[test]
fn exact_tones_turn_off_wrong_tone_matching() {
    let base = MemLexicon::from_tsv("你\tㄋㄧˇ\t900\n").unwrap();
    assert_eq!(texts(&base.lookup(&syls("ㄋㄧˊ"))), vec!["你"]);
    let tones = base.with_exact_tones(true);
    assert!(tones.lookup(&syls("ㄋㄧˊ")).is_empty());
    assert_eq!(texts(&tones.lookup(&syls("ㄋㄧˇ"))), vec!["你"]);
}

#[test]
fn tied_homophones_rank_by_how_many_words_use_them() {
    let lex = MemLexicon::from_tsv(
        "再\tㄗㄞˋ\t100\n在\tㄗㄞˋ\t100\n現在\tㄒㄧㄢˋ ㄗㄞˋ\t800\n存在\tㄘㄨㄣˊ ㄗㄞˋ\t500\n再見\tㄗㄞˋ ㄐㄧㄢˋ\t200\n",
    )
    .unwrap();
    assert_eq!(texts(&lex.lookup(&syls("ㄗㄞˋ")))[..2], ["在", "再"]);
}

#[test]
fn clearly_more_frequent_homophones_are_not_overturned_by_word_counts() {
    let lex = MemLexicon::from_tsv(
        "睡\tㄕㄨㄟˋ\t900\n稅\tㄕㄨㄟˋ\t300\n稅金\tㄕㄨㄟˋ ㄐㄧㄣ\t800\n稅務\tㄕㄨㄟˋ ㄨˋ\t800\n",
    )
    .unwrap();
    assert_eq!(texts(&lex.lookup(&syls("ㄕㄨㄟˋ")))[0], "睡");
}

#[test]
fn corpus_bigrams_add_to_user_bigrams_and_survive_user_refresh() {
    let base = MemLexicon::from_tsv("他\tㄊㄚ\t10\n在\tㄗㄞˋ\t10\n").unwrap();
    let lex = base
        .with_corpus_bigrams_tsv("# c\n他\t在\t0.5\n")
        .unwrap()
        .with_bigrams(HashMap::from([(("他".into(), "在".into()), 1.5)]));
    assert!((lex.bigram("他", "在") - 2.0).abs() < 1e-6);
    assert_eq!(lex.bigram("在", "他"), 0.0);
    assert!(base.with_corpus_bigrams_tsv("他\t在\n").is_err());
}

#[test]
fn corpus_bigrams_read_back_off_rows() {
    let base = MemLexicon::from_tsv("他\tㄊㄚ\t10\n在\tㄗㄞˋ\t10\n").unwrap();
    let lex = base
        .with_corpus_bigrams_tsv("他\t\t0.7\n他\t在\t0.5\n")
        .unwrap();
    assert!((lex.backoff("他") - 0.7).abs() < 1e-6);
    assert!((lex.bigram("他", "在") - 0.5).abs() < 1e-6);
    assert_eq!(lex.backoff("在"), 0.0);
    assert_eq!(lex.bigram("他", ""), 0.0);
    assert_eq!(
        base.with_corpus_bigrams_tsv("他\t在\t1\n")
            .unwrap()
            .backoff("他"),
        0.0
    );
    assert!(base.with_corpus_bigrams_tsv("他\t\t-1\n").is_err());
}

#[test]
fn bigrams_are_looked_up_by_previous_and_next_word() {
    let base = MemLexicon::from_tsv("在\tㄗㄞˋ\t1\n").unwrap();
    let lex = base.with_bigrams(HashMap::from([(("他".into(), "在".into()), 1.5)]));
    assert_eq!(lex.bigram("他", "在"), 1.5);
    assert_eq!(lex.bigram("在", "他"), 0.0);
    assert_eq!(base.bigram("他", "在"), 0.0);
    assert!(Arc::ptr_eq(&base.index, &lex.index));
}

#[test]
fn a_single_learned_word_keeps_a_common_homophone_first() {
    let base =
        MemLexicon::from_tsv("王曉明\tㄨㄤˊ ㄒㄧㄠˇ ㄇㄧㄥˊ\t900\n王\tㄨㄤˊ\t500\n").unwrap();
    let mut words = vec![
        ("ㄨㄤˊ ㄒㄧㄠˇ ㄇㄧㄥˊ".to_string(), "王小明".to_string(), 1),
        (
            "ㄨㄤˊ ㄉㄚˋ ㄇㄧㄥˊ ㄖㄣˊ".to_string(),
            "王大明人".to_string(),
            1,
        ),
        ("壞掉".to_string(), "x".to_string(), 1),
    ];
    let lex = base.with_user_words(&words);
    assert_eq!(
        texts(&lex.lookup(&syls("ㄨㄤˊ ㄒㄧㄠˇ ㄇㄧㄥˊ"))),
        vec!["王曉明", "王小明"]
    );
    assert_eq!(
        texts(&lex.lookup(&syls("ㄨㄤˊ ㄉㄚˋ ㄇㄧㄥˊ ㄖㄣˊ"))),
        vec!["王大明人"]
    );
    assert!(lex.has_prefix(&syls("ㄨㄤˊ ㄉㄚˋ")));
    assert_eq!(lex.max_word_len(), 4);
    assert_eq!(
        texts(&base.lookup(&syls("ㄨㄤˊ ㄒㄧㄠˇ ㄇㄧㄥˊ"))),
        vec!["王曉明"]
    );
    assert!(Arc::ptr_eq(&base.index, &lex.index));

    words[0].2 = 2;
    let confirmed = lex.with_user_words(&words);
    assert_eq!(
        texts(&confirmed.lookup(&syls("ㄨㄤˊ ㄒㄧㄠˇ ㄇㄧㄥˊ"))),
        ["王小明", "王曉明"]
    );

    words[0].2 = 1;
    let plugin = base.with_plugin_words(&words);
    assert_eq!(
        texts(&plugin.lookup(&syls("ㄨㄤˊ ㄒㄧㄠˇ ㄇㄧㄥˊ"))),
        ["王小明", "王曉明"]
    );
}

#[test]
fn refreshing_personal_words_keeps_plugin_words_and_completions() {
    let base = MemLexicon::from_tsv("王\tㄨㄤˊ\t500\n")
        .unwrap()
        .with_plugin_words(&[("ㄨㄤˊ ㄒㄧㄠˇ ㄇㄧㄥˊ".into(), "王小明".into(), 5)]);
    let learned = base.with_user_words(&[
        ("ㄨㄤˊ ㄒㄧㄠˇ ㄇㄧㄥˊ".into(), "王曉明".into(), 1),
        ("ㄨㄤˊ ㄒㄧㄠˇ ㄇㄧㄥˊ".into(), "王小明".into(), 1),
    ]);
    assert_eq!(
        texts(&learned.lookup(&syls("ㄨㄤˊ ㄒㄧㄠˇ ㄇㄧㄥˊ"))),
        ["王小明", "王曉明"]
    );

    let cleared = learned.with_user_words(&[]);
    assert_eq!(
        texts(&cleared.lookup(&syls("ㄨㄤˊ ㄒㄧㄠˇ ㄇㄧㄥˊ"))),
        ["王小明"]
    );
    assert_eq!(cleared.completions(&syls("ㄨㄤˊ"), "", 1)[0].text, "王小明");
    assert!(Arc::ptr_eq(&base.plugins, &cleared.plugins));
}

#[test]
fn word_readings_keep_the_reading_of_each_word() {
    let lex = MemLexicon::from_tsv(
        "行\tㄒㄧㄥˊ\t90\n行\tㄏㄤˊ\t10\n銀行\tㄧㄣˊ ㄏㄤˊ\t50\n銀\tㄧㄣˊ\t5\n",
    )
    .unwrap();
    let readings = lex.word_readings();
    let text = |w: &str| -> Vec<String> { readings[w].iter().map(ToString::to_string).collect() };
    assert_eq!(text("銀行"), ["ㄧㄣˊ", "ㄏㄤˊ"]);
    assert_eq!(text("行"), ["ㄒㄧㄥˊ"]);
    assert!(!readings.contains_key("銀行行"));
}

#[test]
fn readings_pick_the_most_frequent_reading_of_each_character() {
    let lex = MemLexicon::from_tsv("行\tㄒㄧㄥˊ\t90\n行\tㄏㄤˊ\t10\n王\tㄨㄤˊ\t5\n").unwrap();
    let got = lex.readings("王行").unwrap();
    let text: Vec<String> = got.iter().map(ToString::to_string).collect();
    assert_eq!(text, ["ㄨㄤˊ", "ㄒㄧㄥˊ"]);
    assert_eq!(lex.readings("王?"), None);
    assert_eq!(lex.readings(""), Some(Vec::new()));
}

#[test]
fn weights_reorder_candidates_and_survive_boosts() {
    let base = MemLexicon::from_tsv("甲\tㄐㄧㄚˇ\t9\n乙\tㄐㄧㄚˇ\t1\n").unwrap();
    let weighted = base.with_weights(HashMap::from([("乙".to_string(), 3.0)]));
    assert_eq!(texts(&weighted.lookup(&syls("ㄐㄧㄚˇ"))), vec!["乙", "甲"]);
    let boosted = weighted.with_boost(HashMap::from([("甲".to_string(), 0.5)]));
    assert_eq!(texts(&boosted.lookup(&syls("ㄐㄧㄚˇ"))), vec!["乙", "甲"]);
    assert_eq!(texts(&base.lookup(&syls("ㄐㄧㄚˇ"))), vec!["甲", "乙"]);
}

#[test]
fn with_boost_shares_entries_and_leaves_the_original_unchanged() {
    let base = MemLexicon::from_tsv("甲\tㄐㄧㄚˇ\t2\n乙\tㄐㄧㄚˇ\t1\n").unwrap();
    let boosted = base.with_boost(HashMap::from([("乙".to_string(), 5.0)]));
    assert!(Arc::ptr_eq(&base.index, &boosted.index));
    assert_eq!(texts(&base.lookup(&syls("ㄐㄧㄚˇ"))), vec!["甲", "乙"]);
    assert_eq!(texts(&boosted.lookup(&syls("ㄐㄧㄚˇ"))), vec!["乙", "甲"]);
}

#[test]
fn wrong_tone_characters_are_listed_but_do_not_read_as_typed() {
    let lex = MemLexicon::from_tsv("可\tㄎㄜˇ\t1000\n咳\tㄎㄜˊ\t10\n").unwrap();
    let typed = [Syllable::parse("ㄎㄜˊ").unwrap()];
    assert!(lex.lookup(&typed).iter().any(|e| e.text == "可"));
    assert!(lex.reads_as_typed("咳", &typed));
    assert!(!lex.reads_as_typed("可", &typed));
    let pending = Syllable {
        tone: None,
        ..typed[0]
    };
    assert!(lex.reads_as_typed("可", &[pending]));
}

#[test]
fn a_lone_character_keeps_its_typed_tone_over_a_common_homophone() {
    let lex = MemLexicon::from_tsv("是\tㄕˋ\t182405\n使\tㄕˇ\t1000\n").unwrap();
    let hits = lex.lookup(&[Syllable::parse("ㄕˇ").unwrap()]);
    let texts: Vec<&str> = hits.iter().map(|e| e.text.as_str()).collect();
    assert_eq!(texts, ["使", "是"]);
    let only_other_tone = lex.lookup(&[Syllable::parse("ㄕˊ").unwrap()]);
    assert_eq!(only_other_tone.first().map(|e| e.text.as_str()), Some("是"));
}

#[test]
fn corpus_unigrams_shift_the_cost_of_a_word() {
    let base = MemLexicon::from_tsv("在\tㄗㄞˋ\t10\n再\tㄗㄞˋ\t10\n").unwrap();
    let typed = [Syllable::parse("ㄗㄞˋ").unwrap()];
    let tuned = base
        .with_corpus_unigrams_tsv("# x\n在\t1.5\n再\t-0.5\n")
        .unwrap();
    let cost = |lex: &MemLexicon, w: &str| {
        lex.lookup(&typed)
            .into_iter()
            .find(|e| e.text == w)
            .unwrap()
            .cost
    };
    assert!((cost(&base, "在") - cost(&tuned, "在") - 1.5).abs() < 1e-4);
    assert!((cost(&tuned, "再") - cost(&base, "再") - 0.5).abs() < 1e-4);
    assert!(base.with_corpus_unigrams_tsv("在\n").is_err());
}

#[test]
fn text_ending_outside_a_han_run_counts_as_a_sentence_start() {
    let lex = MemLexicon::from_tsv("再\tㄗㄞˋ\t10\n")
        .unwrap()
        .with_corpus_bigrams_tsv("。\t再\t1.0\n好\t再\t2.0\n")
        .unwrap();
    assert_eq!(bigram_after(&lex, "", "再"), 1.0);
    assert_eq!(bigram_after(&lex, "你好，", "再"), 1.0);
    assert_eq!(bigram_after(&lex, "ok ", "再"), 1.0);
    assert_eq!(bigram_after(&lex, "你好", "再"), 2.0);
}

#[test]
fn word_penalty_adds_to_every_cost() {
    let plain = MemLexicon::from_tsv("天\tㄊㄧㄢ\t1\n地\tㄉㄧˋ\t3\n").unwrap();
    let fined = MemLexicon::from_tsv("#! word-penalty 1.5\n天\tㄊㄧㄢ\t1\n地\tㄉㄧˋ\t3\n").unwrap();
    for key in ["ㄊㄧㄢ", "ㄉㄧˋ"] {
        let a = plain.lookup(&syls(key))[0].cost;
        let b = fined.lookup(&syls(key))[0].cost;
        assert!((b - a - 1.5).abs() < 1e-4, "{key}: {a} {b}");
    }
}

#[test]
fn word_penalty_must_be_a_non_negative_number() {
    for bad_line in [
        "#! word-penalty",
        "#! word-penalty x",
        "#! word-penalty -1",
        "#! word-penalty 1 2",
    ] {
        let err = MemLexicon::from_tsv(&format!("{bad_line}\n天\tㄊㄧㄢ\t1\n")).unwrap_err();
        assert_eq!(err.line, 1, "{bad_line}");
    }
    assert!(MemLexicon::from_tsv("# word-penalty x\n#! other 1\n天\tㄊㄧㄢ\t1\n").is_ok());
}

#[test]
fn sentence_particles_take_a_smaller_penalty_for_a_typed_tone() {
    let lex =
        MemLexicon::from_tsv("嗎\tㄇㄚ˙\t10\n馬\tㄇㄚˇ\t100\n媽\tㄇㄚ\t100\n麻\tㄇㄚˊ\t100\n")
            .unwrap();
    let exact = lex.lookup(&syls("ㄇㄚ˙"))[0].cost;
    let out = lex.lookup(&syls("ㄇㄚˇ"));
    assert_eq!(texts(&out)[0], "馬");
    let ma = out.iter().find(|e| e.text == "嗎").unwrap();
    assert!(
        (ma.cost - exact - PARTICLE_TONE_PENALTY).abs() < 1e-4,
        "{}",
        ma.cost
    );
    let ma = lex.lookup(&syls("ㄇㄚ"));
    assert!(ma.iter().any(|e| e.text == "嗎"));
    let mabi = lex.lookup(&syls("ㄇㄚˊ"));
    let hemp = mabi.iter().find(|e| e.text == "嗎").unwrap();
    assert!(hemp.cost - exact < LONE_TONE_PENALTY);
    assert!(
        lex.with_exact_tones(true)
            .lookup(&syls("ㄇㄚˇ"))
            .iter()
            .all(|e| e.text != "嗎")
    );
}

#[test]
fn other_neutral_tone_words_keep_the_full_penalty() {
    let lex = MemLexicon::from_tsv("的\tㄉㄜ˙\t100\n得\tㄉㄜˊ\t100\n").unwrap();
    let exact = lex.lookup(&syls("ㄉㄜ˙"))[0].cost;
    let de = lex.lookup(&syls("ㄉㄜˊ"));
    let de = de.iter().find(|e| e.text == "的").unwrap();
    assert!(
        (de.cost - exact - LONE_TONE_PENALTY).abs() < 1e-4,
        "{}",
        de.cost
    );
}

#[test]
fn compiled_lexicon_round_trips_byte_for_byte_and_behaves_the_same() {
    let src = "你\tㄋㄧˇ\t10\n妳\tㄋㄧˇ\t5\n好\tㄏㄠˇ\t100\n你好\tㄋㄧˇ ㄏㄠˇ\t50\n\
               台灣\tㄊㄞˊ ㄨㄢ\t10\n臺灣\tㄊㄞˊ ㄨㄢ\t2\n\
               #! word-penalty 0.5\n#! prefer-spelling 台灣 臺灣\n";
    let lex = MemLexicon::from_tsv(src).unwrap();
    let bytes = lex.to_bytes();
    let back = MemLexicon::from_bytes(&bytes).unwrap();

    assert_eq!(bytes, back.to_bytes());

    assert_eq!(lex.len(), back.len());
    assert_eq!(lex.total, back.total);
    assert_eq!(
        texts(&lex.lookup(&syls("ㄋㄧˇ ㄏㄠˇ"))),
        texts(&back.lookup(&syls("ㄋㄧˇ ㄏㄠˇ")))
    );
    assert_eq!(texts(&back.lookup(&syls("ㄋㄧˇ"))), ["你", "妳"]);
    assert_eq!(back.preferred_spelling("台灣"), Some("臺灣"));
    assert!(back.is_preferred_spelling("臺灣"));
    assert_eq!(
        back.is_common_syllable(&syl("ㄏㄠˇ")),
        lex.is_common_syllable(&syl("ㄏㄠˇ"))
    );
}

#[test]
fn from_bytes_rejects_corrupt_input() {
    assert!(MemLexicon::from_bytes(b"").is_err());
    assert!(MemLexicon::from_bytes(b"not a lexicon bin file").is_err());
    let mut good = MemLexicon::from_tsv("好\tㄏㄠˇ\t1\n").unwrap().to_bytes();
    good.truncate(good.len() - 1);
    assert!(MemLexicon::from_bytes(&good).is_err(), "截斷的檔案應被拒絕");
}

#[test]
fn candidate_buffer_replaces_results_and_reuses_capacity() {
    let lex = MemLexicon::from_tsv("他\tㄊㄚ\t10\n她\tㄊㄚ\t5\n").unwrap();
    let hit = [Syllable::parse("ㄊㄚ").unwrap()];
    let mut buf = LookupBuffer::default();
    lex.candidates_into(&hit, &mut buf);
    assert_eq!(buf.entries.len(), 2);
    let capacity = (buf.entries.capacity(), buf.best.capacity());
    lex.candidates_into(&[Syllable::parse("ㄇㄚ").unwrap()], &mut buf);
    assert!(buf.entries.is_empty());
    assert_eq!((buf.entries.capacity(), buf.best.capacity()), capacity);
    lex.candidates_into(&hit, &mut buf);
    assert_eq!(owned_entries(buf.entries), lex.lookup(&hit));
}

#[test]
fn mapped_lexicon_owns_backing_and_rejects_truncation() {
    let lex = MemLexicon::from_tsv("𠮷\tㄐㄧˊ\t8\n吉\tㄐㄧˊ\t4\n你好\tㄋㄧˇ ㄏㄠˇ\t10\n").unwrap();
    let bytes = Arc::new(lex.to_bytes());
    for n in 0..bytes.len() {
        assert!(MemLexicon::from_mapped(Arc::new(bytes[..n].to_vec())).is_err());
    }
    let weak = Arc::downgrade(&bytes);
    let mapped = MemLexicon::from_mapped(bytes).unwrap();
    assert!(weak.upgrade().is_some());
    assert_eq!(mapped.to_bytes(), lex.to_bytes());
    assert_eq!(mapped.lookup(&syls("ㄐㄧˊ")), lex.lookup(&syls("ㄐㄧˊ")));
    drop(mapped);
    assert!(weak.upgrade().is_none());
}

#[test]
fn english_pool_keeps_boundaries_and_frequency_after_insertions() {
    let mut lex = EnglishLexicon::from_list("Zoo\t5\nCAFÉ\t7\ncafé\t8\ncafeteria\t8\n").unwrap();
    for word in ["éclair", "aardvark", "middle", "ZOO", "cafe", "can't"] {
        lex.add(word);
    }
    assert_eq!(lex.freq("Café"), Some(8.0));
    assert_eq!(lex.freq("zoo"), Some(5.0));
    assert_eq!(lex.freq("ÉCLAIR"), Some(1.0));
    assert_eq!(lex.completions("ca", 2), ["cafeteria", "café"]);
    assert_eq!(
        lex.completions("ca", 4),
        ["cafeteria", "café", "cafe", "can't"]
    );
    assert!(lex.completions("ca", 0).is_empty());
    assert_eq!(lex.corrections("cant", 1), ["can't"]);
    for i in 0..lex.ends.len() {
        assert_eq!(lex.find(lex.word(i)), Some(i));
    }
}

#[test]
fn repeated_edit_paths_do_not_consume_the_correction_limit() {
    let lex = EnglishLexicon::from_list("a\t10\naba\t5\naaa\t2\n").unwrap();
    assert_eq!(lex.corrections("aa", 2), ["a", "aba"]);
}

#[test]
fn compact_hash_table_has_room_for_unsuccessful_probes() {
    for n in 1..=4096 {
        let size = hash_capacity(n);
        assert!(size.is_power_of_two());
        assert!(size * 2 >= n * 3);
    }
    assert_eq!(hash_capacity(138_459), 262_144);
    let list: String = (0..2700).map(|i| format!("item{i}\t{}\n", i + 1)).collect();
    let lex = EnglishLexicon::from_list(&list).unwrap();
    assert_eq!(lex.slots.len(), 4096);
    for i in 0..2700 {
        assert_eq!(lex.freq(&format!("ITEM{i}")), Some((i + 1) as f32));
        assert_eq!(lex.freq(&format!("item{i}x")), None);
    }
}

#[test]
fn shared_partner_requires_both_orders_and_discounts_common_characters() {
    let mut rows = String::from("甲丙\tㄐㄧㄚˇ ㄅㄧㄥˇ\t1\n乙丙\tㄧˇ ㄅㄧㄥˇ\t1\n");
    let score = |text: &str| {
        MemLexicon::from_tsv(text)
            .unwrap()
            .partner_bonus('甲', '乙')
    };
    // Keep the number of distinct heads constant as the partner becomes common.
    for ch in "天地玄黃宇宙洪荒".chars() {
        rows.push_str(&format!("{ch}丁\tㄧˉ ㄉㄧㄥˉ\t1\n"));
    }
    assert_eq!(score(&rows), 0.0);
    rows.push_str("丙乙\tㄅㄧㄥˇ ㄧˇ\t1\n");
    let rare = score(&rows);
    assert!(rare > 0.0);
    let packed = MemLexicon::from_tsv(&rows).unwrap().to_bytes();
    let mapped = MemLexicon::from_bytes(&packed).unwrap();
    assert_eq!(mapped.partner_bonus('甲', '乙'), rare);
    assert_eq!(mapped.partner_bonus('乙', '甲'), 0.0);
    rows.push_str("天丙\tㄊㄧㄢˉ ㄅㄧㄥˇ\t1\n");
    assert!(score(&rows) < rare);
}

#[test]
fn the_model_is_not_offered_a_character_at_a_seldom_used_reading() {
    let lex = MemLexicon::from_tsv(
        "噁\tㄜˇ\t400\n我\tㄜˇ\t100\n我\tㄨㄛˇ\t100000\n得\tㄉㄜ˙\t100000\n得\tㄉㄟˇ\t1000\n",
    )
    .unwrap();
    assert!(lex.is_rare_reading("我", &syls("ㄜˇ")));
    assert!(!lex.is_rare_reading("我", &syls("ㄨㄛˇ")));
    assert!(!lex.is_rare_reading("噁", &syls("ㄜˇ")));
    // Still the first choice for its reading, however seldom it is used.
    assert!(!lex.is_rare_reading("得", &syls("ㄉㄟˇ")));
    // It can still be chosen by hand.
    assert_eq!(texts(&lex.lookup(&syls("ㄜˇ"))), vec!["噁", "我"]);
}
