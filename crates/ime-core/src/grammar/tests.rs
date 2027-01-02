use super::*;
use crate::decoder::{DecodeConfig, Decoder};
use crate::lexicon::MemLexicon;
use crate::syllable::Tone;

const WORDS: &str = "\
幫\tㄅㄤ\t500
我\tㄨㄛˇ\t9000
他\tㄊㄚ\t9000
他家\tㄊㄚ ㄐㄧㄚ\t300
撥\tㄅㄛ\t900
剝\tㄅㄛ\t60
一下\tㄧ ㄒㄧㄚˋ\t900
蒜頭\tㄙㄨㄢˋ ㄊㄡˊ\t50
電話\tㄉㄧㄢˋ ㄏㄨㄚˋ\t800
在\tㄗㄞˋ\t9000
載\tㄗㄞˋ\t90
去\tㄑㄩˋ\t3000
吃飯\tㄔ ㄈㄢˋ\t500
誰\tㄕㄟˊ\t900
是\tㄕˋ\t9000
差\tㄔㄚ\t900
插\tㄔㄚ\t100
的\tㄉㄜ˙\t9000
到\tㄉㄠˋ\t5000
倒\tㄉㄠˋ\t200
要\tㄧㄠˋ\t5000
加油站\tㄐㄧㄚ ㄧㄡˊ ㄓㄢˋ\t100
油\tㄧㄡˊ\t200
加\tㄐㄧㄚ\t900
綠豆湯\tㄌㄩˋ ㄉㄡˋ ㄊㄤ\t30
主\tㄓㄨˇ\t900
煮\tㄓㄨˇ\t100
了\tㄌㄜ˙\t9000
";

fn syllable(reading: &str) -> Syllable {
    let parsed = Syllable::parse(reading).unwrap();
    parsed.with_tone(parsed.tone.unwrap_or(Tone::T1))
}

fn run(reading: &str) -> Vec<Span> {
    let spans = reading.split_whitespace().enumerate().map(|(i, s)| Span {
        start: i,
        end: i + 1,
        kind: SpanKind::Zhuyin(syllable(s)),
    });
    spans.collect()
}

fn decode(reading: &str, grammar: bool, locks: &[Lock]) -> String {
    let lex = MemLexicon::from_tsv(WORDS).unwrap();
    let config = DecodeConfig {
        segment_penalty: 1.0,
        grammar,
        ..DecodeConfig::default()
    };
    let mut decoder = Decoder::new(config);
    let segments = decoder.decode(&run(reading), &lex, locks);
    segments.into_iter().map(|g| g.text).collect()
}

fn lock(raw: Range<usize>, text: &str) -> Lock {
    Lock {
        raw,
        text: text.into(),
    }
}

#[test]
fn builtin_rules_parse() {
    let grammar = Grammar::builtin();
    assert!(grammar.rules.len() > 500);
    assert!(!grammar.endings.is_empty());
}

#[test]
fn malformed_rules_are_rejected() {
    for text in [
        "載 我",
        "-1 載 我",
        "8",
        "8 ~2 載",
        "8 載? 我",
        "8 載 ~x 我",
        "8 載 @沒有的詞類",
        "8 載 *綠豆湯",
        "8 載 ^我",
        "8 載 $我 去",
        "跨界 8 載 我",
        "8 ^先~x 再",
        "8 再 $+x一次",
        "8 再 $+2",
        "8 再 $+0一次",
        "8 再 $一次+",
        "8 再 $一次++兩次",
        "樣板 甲",
        "動詞 甲 煮",
    ] {
        assert!(Grammar::parse(text).is_err(), "{text}");
    }
}

#[test]
fn objects_choose_their_verb_across_other_words() {
    let garlic = "ㄅㄤ ㄨㄛˇ ㄅㄛ ㄧ ㄒㄧㄚˋ ㄙㄨㄢˋ ㄊㄡˊ";
    assert_eq!(decode(garlic, false, &[]), "幫我撥一下蒜頭");
    assert_eq!(decode(garlic, true, &[]), "幫我剝一下蒜頭");
    let phone = "ㄅㄤ ㄨㄛˇ ㄅㄛ ㄧ ㄒㄧㄚˋ ㄉㄧㄢˋ ㄏㄨㄚˋ";
    assert_eq!(decode(phone, true, &[]), "幫我撥一下電話");
}

#[test]
fn noun_endings_stand_for_every_noun_they_head() {
    let soup = "ㄊㄚ ㄓㄨˇ ㄌㄜ˙ ㄌㄩˋ ㄉㄡˋ ㄊㄤ";
    assert_eq!(decode(soup, false, &[]), "他主了綠豆湯");
    assert_eq!(decode(soup, true, &[]), "他煮了綠豆湯");
}

#[test]
fn only_a_verb_fits_a_verb_slot() {
    let who = "ㄕˋ ㄕㄟˊ ㄔㄚ ㄉㄜ˙";
    assert_eq!(decode(who, false, &[]), "是誰差的");
    assert_eq!(decode(who, true, &[]), "是誰插的");
}

#[test]
fn a_function_word_is_kept_without_the_pattern() {
    assert_eq!(
        decode("ㄗㄞˋ ㄊㄚ ㄐㄧㄚ ㄔ ㄈㄢˋ", true, &[]),
        "在他家吃飯"
    );
    assert_eq!(decode("ㄗㄞˋ ㄊㄚ ㄑㄩˋ", true, &[]), "載他去");
}

#[test]
fn part_of_a_longer_word_is_not_an_object() {
    let station = "ㄧㄠˋ ㄉㄠˋ ㄐㄧㄚ ㄧㄡˊ ㄓㄢˋ";
    assert_eq!(decode(station, true, &[]), "要到加油站");
}

#[test]
fn chosen_text_wins_over_a_pattern() {
    let garlic = "ㄅㄤ ㄨㄛˇ ㄅㄛ ㄧ ㄒㄧㄚˋ ㄙㄨㄢˋ ㄊㄡˊ";
    assert_eq!(decode(garlic, true, &[lock(2..3, "撥")]), "幫我撥一下蒜頭");
    assert_eq!(
        decode(garlic, true, &[lock(5..7, "蒜頭")]),
        "幫我剝一下蒜頭"
    );
}

#[test]
fn preference_weighs_what_both_readings_satisfy() {
    let agreement = |text: &str, weight| Agreement {
        picks: vec![lock(0..1, text)],
        words: std::iter::once(0..1).collect(),
        weight,
    };
    let shown = [(0..1, '帶')];
    let edited = [(0..1, '戴')];
    let both = [agreement("戴", 8.0), agreement("帶", 6.0)];
    assert_eq!(preference(&both, &shown, &edited), 2.0);
    assert_eq!(preference(&both, &edited, &shown), -2.0);
    assert_eq!(preference(&both, &shown, &shown), 0.0);
    let allied = [agreement("戴", 8.0), agreement("戴", 8.0)];
    assert_eq!(preference(&allied, &shown, &edited), 8.0 + ALLIED_WEIGHT);
}

#[test]
fn standalone_rules_need_no_text_on_either_side() {
    let words = "喝\tㄏㄜ\t900\n呵\tㄏㄜ\t300\n想\tㄒㄧㄤˇ\t900\n水\tㄕㄨㄟˇ\t900\n";
    let lex = MemLexicon::from_tsv(words).unwrap();
    let typed = |i: usize, text: &str| Span {
        start: i,
        end: i + 1,
        kind: SpanKind::English(text.into()),
    };
    let he = |i: usize| Span {
        start: i,
        end: i + 1,
        kind: SpanKind::Zhuyin(syllable("ㄏㄜ")),
    };
    let show = |lead: &str, spans: &[Span]| -> String {
        let mut decoder = Decoder::new(DecodeConfig::default());
        decoder.set_lead(lead);
        let segments = decoder.decode(spans, &lex, &[]);
        segments.into_iter().map(|g| g.text).collect()
    };
    assert_eq!(show("", &[he(0)]), "呵");
    assert_eq!(show("你好。", &[he(0)]), "呵");
    assert_eq!(show("你好\n", &[he(0)]), "呵");
    assert_eq!(show("", &[he(0), typed(1, "，")]), "呵，");
    assert_eq!(show("", &[typed(0, "，"), he(1)]), "，呵");
    assert_eq!(show("我想", &[he(0)]), "喝");
    assert_eq!(show("", &[typed(0, "Tom"), he(1)]), "Tom喝");
    assert_eq!(show("", &[he(0), typed(1, "cola")]), "喝cola");
    assert_eq!(show("", &run("ㄏㄜ ㄕㄨㄟˇ")), "喝水");
    assert_eq!(show("", &run("ㄒㄧㄤˇ ㄏㄜ")), "想喝");
}

#[test]
fn exclusions_use_the_immediately_preceding_committed_text() {
    let lex =
        MemLexicon::from_tsv("衣\tㄧ\t1300\n一\tㄧ\t1000\n依\tㄧ\t100\n功能\tㄍㄨㄥ ㄋㄥˊ\t500\n")
            .unwrap();
    let mut decoder = Decoder::new(DecodeConfig::default());
    let spans = run("ㄧ ㄍㄨㄥ ㄋㄥˊ");
    for (lead, expected) in [
        ("我們", "依功能"),
        ("單", "一功能"),
        ("這是唯", "一功能"),
        ("單。", "依功能"),
    ] {
        decoder.set_lead(lead);
        let shown: String = decoder
            .decode(&spans, &lex, &[])
            .into_iter()
            .map(|g| g.text)
            .collect();
        assert_eq!(shown, expected, "{lead}");
    }
}

#[test]
fn fractions_need_a_number_before_them() {
    let words = "\
分之\tㄈㄣ ㄓ\t900
分支\tㄈㄣ ㄓ\t100
分\tㄈㄣ\t900
之\tㄓ\t900
三\tㄙㄢ\t900
得\tㄉㄜˊ\t900
刪除\tㄕㄢ ㄔㄨˊ\t900
後\tㄏㄡˋ\t900
";
    let lex = MemLexicon::from_tsv(words).unwrap();
    let mut decoder = Decoder::new(DecodeConfig::default());
    for (lead, reading, expected) in [
        ("", "ㄕㄢ ㄔㄨˊ ㄈㄣ ㄓ", "刪除分支"),
        ("刪除", "ㄈㄣ ㄓ", "分支"),
        ("", "ㄙㄢ ㄈㄣ ㄓ ㄙㄢ", "三分之三"),
        ("三", "ㄈㄣ ㄓ", "分之"),
        ("3", "ㄈㄣ ㄓ", "分之"),
        ("120", "ㄈㄣ ㄓ ㄙㄢ", "分之三"),
        ("v3，", "ㄈㄣ ㄓ", "分支"),
        ("", "ㄉㄜˊ ㄈㄣ ㄓ ㄏㄡˋ", "得分之後"),
    ] {
        let shown = at_cursor(&mut decoder, &lex, lead, reading, "", &[]);
        assert_eq!(shown, expected, "{lead} {reading}");
    }
}

fn at_cursor(
    decoder: &mut Decoder,
    lex: &dyn Lexicon,
    left: &str,
    reading: &str,
    right: &str,
    locks: &[Lock],
) -> String {
    decoder.set_lead(left);
    decoder
        .decode_without_alternatives(
            &run(reading),
            lex,
            crate::decoder::Constraints { locks, picks: &[] },
            right,
        )
        .into_iter()
        .map(|g| g.text)
        .collect()
}

#[test]
fn zai_across_composition_boundaries() {
    let lex = MemLexicon::from_tsv(&format!(
        "{WORDS}再\tㄗㄞˋ\t300\n討論\tㄊㄠˇ ㄌㄨㄣˋ\t900\n"
    ))
    .unwrap();
    let mut decoder = Decoder::new(DecodeConfig::default());
    let mut input = |left: &str, reading: &str, right: &str, locks: &[Lock]| {
        at_cursor(&mut decoder, &lex, left, reading, right, locks)
    };
    assert_eq!(input("明天", "ㄗㄞˋ ㄊㄠˇ ㄌㄨㄣˋ", "", &[]), "再討論");
    assert_eq!(input("明天", "ㄗㄞˋ", "討論", &[]), "再");
    assert_eq!(input("還", "ㄗㄞˋ", "討論", &[]), "在");
    assert_eq!(input("明天", "ㄗㄞˋ", "家", &[]), "在");
    assert_eq!(input("請", "ㄗㄞˋ", "一次", &[]), "再");
    assert_eq!(input("他", "ㄗㄞˋ", "一次會議中", &[]), "在");
    assert_eq!(input("請", "ㄗㄞˋ", "，一次", &[]), "在");
    for (lead, right, expected) in [
        ("我先安裝在電腦上", "測試", "再"),
        ("陳先生", "整理", "在"),
        ("他先前", "測試", "在"),
        ("我", "確認一下子就不見", "在"),
        ("可以", "我嗎", "載"),
        ("順路", "我回家", "載"),
        ("他", "我家", "在"),
        ("請問發票可以存", "具嗎", "載"),
        ("正在下", "檔案", "載"),
        ("你", "說一次", "再"),
        ("我正", "說一次", "在"),
    ] {
        assert_eq!(
            input(lead, "ㄗㄞˋ", right, &[]),
            expected,
            "{lead}[]{right}"
        );
    }
    assert_eq!(input("明天。", "ㄗㄞˋ", "討論", &[]), "在");
    assert_eq!(input("明天", "ㄗㄞˋ", "討論", &[lock(0..1, "在")]), "在");
}

#[test]
fn complement_and_adverb_rules_survive_either_boundary() {
    let lex = MemLexicon::from_tsv(&format!(
        "{WORDS}得\tㄉㄜ˙\t200\n地\tㄉㄜ˙\t200\n跑\tㄆㄠˇ\t300\n很\tㄏㄣˇ\t300\n"
    ))
    .unwrap();
    let mut decoder = Decoder::new(DecodeConfig::default());
    for (lead, reading, right, expected) in [
        ("他跑", "ㄉㄜ˙", "很快", "得"),
        ("他跑", "ㄉㄜ˙ ㄏㄣˇ", "", "得很"),
        ("他", "ㄆㄠˇ ㄉㄜ˙", "很快", "跑得"),
        ("他跑", "ㄉㄜ˙", "那條路", "的"),
        ("慢慢", "ㄉㄜ˙", "走", "地"),
        ("他回答", "ㄉㄜ˙", "問題", "的"),
    ] {
        let actual = at_cursor(&mut decoder, &lex, lead, reading, right, &[]);
        assert_eq!(actual, expected, "{lead}[]{right}");
    }
}

#[test]
fn dictionary_word_over_the_cursor_only_changes_typed_text() {
    let lex = MemLexicon::from_tsv(
        "意\tㄧˋ\t3000\n議\tㄧˋ\t900\n建\tㄐㄧㄢˋ\t900\n建議\tㄐㄧㄢˋ ㄧˋ\t5000\n員\tㄩㄢˊ\t900\n議員\tㄧˋ ㄩㄢˊ\t5000\n"
    ).unwrap();
    let mut decoder = Decoder::new(DecodeConfig::default());
    for (lead, right, expected) in [
        ("建", "", "議"),
        ("", "員", "議"),
        ("建。", "", "意"),
        ("", "，員", "意"),
    ] {
        let actual = at_cursor(&mut decoder, &lex, lead, "ㄧˋ", right, &[]);
        assert_eq!(actual, expected, "{lead}[]{right}");
    }
    decoder.set_lead("建");
    let locked = decoder.decode(&run("ㄧˋ"), &lex, &[lock(0..1, "意")]);
    assert_eq!(locked[0].text, "意");
}

#[test]
fn a_verb_with_an_object_beats_a_word_across_the_boundary() {
    let lex = MemLexicon::from_tsv(&format!(
        "{WORDS}得\tㄉㄜ˙\t3000\n得到\tㄉㄜ˙ ㄉㄠˋ\t9000\n垃圾\tㄌㄚ ㄐㄧ\t900\n"
    ))
    .unwrap();
    let mut decoder = Decoder::new(DecodeConfig::default());
    decoder.set_lead("記得");
    let words = decoder.decode(&run("ㄉㄠˋ ㄌㄚ ㄐㄧ"), &lex, &[]);
    assert_eq!(
        words.iter().map(|s| s.text.as_str()).collect::<String>(),
        "倒垃圾"
    );
}

#[test]
fn context_gaps_respect_word_and_clause_boundaries() {
    let grammar = Grammar::parse("@不可拆 = 先生 先前 領先\n9 ^先~3 再 $+2一次").unwrap();
    let lex = MemLexicon::from_tsv("再\tㄗㄞˋ\t1000\n").unwrap();
    let items = [(syllable("ㄗㄞˋ"), 0, 1)];
    let mut cache = WordCache::default();
    for (lead, right, matches) in [
        ("先備份檔", "測試一次", true),
        ("先", "一次", false),
        ("先備份檔案", "試一次", false),
        ("先備份", "重新試一次", false),
        ("陳先生", "試一次", false),
        ("他先前", "試一次", false),
        ("領先", "試一次", false),
        ("先，請", "試一次", false),
        ("先存", "試。一次", false),
        ("先A", "試一次", false),
        ("先", "A一次", false),
    ] {
        let mut reading = grammar.read(
            &items,
            &[items[0].0],
            &lex,
            (lead, right),
            false,
            &mut cache,
        );
        assert_eq!(
            !reading.agreements(&[(0..1, '再')], &[]).is_empty(),
            matches,
            "{lead}[]{right}"
        );
    }
}

#[test]
fn crossing_a_boundary_preserves_stronger_words_and_verb_spellings() {
    let lex = MemLexicon::from_tsv(concat!(
        "做\tㄗㄨㄛˋ\t900\n座\tㄗㄨㄛˋ\t100\n標\tㄅㄧㄠ\t800\n準\tㄓㄨㄣˇ\t800\n",
        "座標\tㄗㄨㄛˋ ㄅㄧㄠ\t1200\n標準\tㄅㄧㄠ ㄓㄨㄣˇ\t9000\n",
        "紀\tㄐㄧˋ\t2000\n記\tㄐㄧˋ\t500\n錄\tㄌㄨˋ\t800\n紀錄\tㄐㄧˋ ㄌㄨˋ\t9000\n",
        "林\tㄌㄧㄣˊ\t800\n到\tㄉㄠˋ\t900\n道\tㄉㄠˋ\t800\n林道\tㄌㄧㄣˊ ㄉㄠˋ\t9000\n",
    ))
    .unwrap();
    let mut decoder = Decoder::new(DecodeConfig::default());
    for (lead, reading, right, expected) in [
        ("從士林", "ㄉㄠˋ", "饒河", "到"),
        ("山林", "ㄉㄠˋ", "", "道"),
        ("先把動作", "ㄗㄨㄛˋ", "標準", "做"),
        ("地圖", "ㄗㄨㄛˋ", "標", "座"),
        ("", "ㄐㄧˋ", "錄一", "記"),
        ("這部", "ㄐㄧˋ", "錄片", "紀"),
    ] {
        let actual = at_cursor(&mut decoder, &lex, lead, reading, right, &[]);
        assert_eq!(actual, expected, "{lead}[]{right}");
    }
}

#[test]
fn right_context_matches_whole_sequences_and_alternate_word_lengths() {
    let grammar = Grammar::parse("@人 = 我 我們 你\n9 載 $@人+回|去").unwrap();
    let rule = &grammar.rules[0];
    for (text, ok) in [
        ("我們回家", true),
        ("我去", true),
        ("你家", false),
        ("你，去", false),
        ("我A回", false),
        ("我們", false),
    ] {
        assert_eq!(
            grammar.matches_right(text, &rule.right, rule.right_gap),
            ok,
            "{text}"
        );
    }
}

#[test]
fn three_character_word_supplies_only_the_missing_character() {
    let lex = MemLexicon::from_tsv(concat!(
        "會\tㄏㄨㄟˋ\t900\n議\tㄧˋ\t900\n室\tㄕˋ\t100\n是\tㄕˋ\t5000\n",
        "會議室\tㄏㄨㄟˋ ㄧˋ ㄕˋ\t1000\n",
    ))
    .unwrap();
    let mut decoder = Decoder::default();
    for (left, expected) in [("會議", "室"), ("會。議", "是"), ("會A議", "是")] {
        assert_eq!(
            at_cursor(&mut decoder, &lex, left, "ㄕˋ", "", &[]),
            expected
        );
    }
}

#[test]
fn only_fixed_characters_can_change_tone_at_a_boundary() {
    let lex = MemLexicon::from_tsv(concat!(
        "空\tㄎㄨㄥ\t5000\n空\tㄎㄨㄥˋ\t100\n白\tㄅㄞˊ\t900\n",
        "鍵\tㄐㄧㄢˋ\t100\n件\tㄐㄧㄢˋ\t5000\n剪\tㄐㄧㄢˇ\t5000\n",
        "空白鍵\tㄎㄨㄥˋ ㄅㄞˊ ㄐㄧㄢˋ\t1000\n",
    ))
    .unwrap();
    let mut decoder = Decoder::default();
    for (reading, expected) in [("ㄐㄧㄢˋ", "鍵"), ("ㄐㄧㄢˇ", "剪")] {
        assert_eq!(
            at_cursor(&mut decoder, &lex, "空白", reading, "", &[]),
            expected
        );
    }
}

#[test]
fn trailing_exclusions_see_the_next_word_across_the_cursor() {
    let grammar = Grammar::parse("8 將 註釋 !著|螢幕\n").unwrap();
    let lex = MemLexicon::from_tsv("將\tㄐㄧㄤ\t100\n註釋\tㄓㄨˋ ㄕˋ\t100\n").unwrap();
    let syls = ["ㄐㄧㄤ", "ㄓㄨˋ", "ㄕˋ"].map(syllable);
    let items = [(syls[0], 0, 1), (syls[1], 1, 2), (syls[2], 2, 3)];
    let shown = [(0..1, '僵'), (1..2, '住'), (2..3, '是')];
    let mut cache = WordCache::default();
    for (right, expected) in [
        ("", true),
        ("改成中文", true),
        ("著我", false),
        ("螢幕", false),
        ("，螢幕", true),
    ] {
        let mut reading = grammar.read(&items, &syls, &lex, ("", right), false, &mut cache);
        let matches = reading.agreements(&shown, &[]);
        assert_eq!(!matches.is_empty(), expected, "{right}");
        if let Some((agreement, _)) = matches.first() {
            assert_eq!(agreement.picks.len(), shown.len());
        }
    }
}

#[test]
fn editing_and_gaze_resegment_the_same_reading_without_overriding_manual_choices() {
    let lex = MemLexicon::from_tsv(
        "將\tㄐㄧㄤ\t1000\n僵住\tㄐㄧㄤ ㄓㄨˋ\t9000\n是\tㄕˋ\t9000\n\
         註釋\tㄓㄨˋ ㄕˋ\t500\n注視\tㄓㄨˋ ㄕˋ\t1000\n著\tㄓㄜ˙\t1000\n",
    )
    .unwrap();
    let mut decoder = Decoder::new(DecodeConfig::default());
    let keys = "ㄐㄧㄤ ㄓㄨˋ ㄕˋ";
    assert_eq!(
        at_cursor(&mut decoder, &lex, "", keys, "改成中文", &[]),
        "將註釋"
    );
    assert_eq!(
        at_cursor(&mut decoder, &lex, "", keys, "著我", &[]),
        "將注視"
    );
    assert_eq!(
        at_cursor(&mut decoder, &lex, "", "ㄐㄧㄤ ㄓㄨˋ ㄕˋ ㄓㄜ˙", "", &[]),
        "將注視著"
    );
    assert_eq!(
        at_cursor(&mut decoder, &lex, "", keys, "", &[lock(0..2, "僵住")]),
        "僵住是"
    );
}

#[test]
fn a_standalone_phrase_bridges_only_matching_unfinished_extensions() {
    let grammar = Grammar::parse("8 ^^ 要 到|倒 $\n12 ^^ 要 到 加油站 吃飯 $").unwrap();
    let lex =
        MemLexicon::from_tsv(&format!("{WORDS}加油\tㄐㄧㄚ ㄧㄡˊ\t90\n吃\tㄔ\t100\n")).unwrap();
    let syls = [
        "ㄧㄠˋ",
        "ㄉㄠˋ",
        "ㄐㄧㄚ",
        "ㄧㄡˊ",
        "ㄓㄢˋ",
        "ㄔ",
        "ㄈㄢˋ",
        "ㄌㄜ˙",
    ]
    .map(syllable);
    let items: Vec<_> = syls
        .iter()
        .enumerate()
        .map(|(i, &s)| (s, i, i + 1))
        .collect();
    let mut cache = WordCache::default();
    let mut matches = |text: &str, right: &str, alone| {
        let shown: Vec<_> = text
            .chars()
            .enumerate()
            .map(|(i, c)| (i..i + 1, c))
            .collect();
        let n = shown.len();
        let mut reading = grammar.read(
            &items[..n],
            &syls[..n],
            &lex,
            ("", right),
            alone,
            &mut cache,
        );
        reading
            .agreements(&shown, &[])
            .into_iter()
            .map(|(a, _)| (a.picks.len(), a.weight))
            .collect::<Vec<_>>()
    };
    for (text, weight) in [
        ("要到", 8.),
        ("要到加", 8.),
        ("要到加油", 8.),
        ("要到加油站", 10.),
        ("要到加油站吃", 10.),
    ] {
        assert_eq!(matches(text, "", true), [(2, weight)], "{text}");
    }
    // The longer rule gets the whole match, without a second bonus.
    assert_eq!(matches("要到加油站吃飯", "", true), [(7, 12.)]);
    assert!(matches("要到加油站吃飯了", "", true).is_empty());
    assert!(matches("要倒加", "", true).is_empty());
    assert!(matches("要到加", "油", true).is_empty());
    assert!(matches("要到加", "", false).is_empty());
}

#[test]
fn seating_and_exercises_stay_distinct_when_the_editor_supplies_context() {
    let lex = MemLexicon::from_tsv(&format!(
        "{WORDS}做\tㄗㄨㄛˋ\t800\n坐\tㄗㄨㄛˋ\t200\n一\tㄧ\t900\n下\tㄒㄧㄚˋ\t900\n"
    ))
    .unwrap();
    let mut decoder = Decoder::new(DecodeConfig::default());
    for (left, reading, right, want) in [
        ("有位子你先", "ㄗㄨㄛˋ ㄧ ㄒㄧㄚˋ", "", "坐一下"),
        ("我們", "ㄗㄨㄛˋ", "最後一排", "坐"),
        ("請", "ㄗㄨㄛˋ", "最後一排的題目", "做"),
        ("請", "ㄗㄨㄛˋ", "最前一列的練習", "做"),
        ("我們", "ㄗㄨㄛˋ", "最後一排的靠窗位", "坐"),
    ] {
        assert_eq!(
            at_cursor(&mut decoder, &lex, left, reading, right, &[]),
            want
        );
    }
}

#[test]
fn cursor_distinguishes_transport_repetition_and_ongoing_actions() {
    let lex = MemLexicon::from_tsv(&format!("{WORDS}再\tㄗㄞˋ\t200\n")).unwrap();
    let mut d = Decoder::new(DecodeConfig::default());
    for (left, right, want) in [
        ("下班順便", "孩子回家", "載"),
        ("可以", "行李上去", "載"),
        ("我們要", "他回來之前", "在"),
        ("她沒", "聽過", "再"),
        ("他沒", "做過敏測試", "在"),
        ("我沒有", "看過程", "在"),
    ] {
        assert_eq!(
            at_cursor(&mut d, &lex, left, "ㄗㄞˋ", right, &[]),
            want,
            "{left}＿{right}"
        );
    }
}

#[test]
fn right_context_distinguishes_locations_from_objects_and_broadcasts_from_formulas() {
    let lex = MemLexicon::from_tsv(&format!(
        "{WORDS}式\tㄕˋ\t60\n視\tㄕˋ\t80\n做\tㄗㄨㄛˋ\t100\n坐\tㄗㄨㄛˋ\t300\n"
    ))
    .unwrap();
    let mut d = Decoder::new(DecodeConfig::default());
    for (left, reading, right, want) in [
        ("請", "ㄉㄠˋ", "水給客人", "倒"),
        ("請", "ㄉㄠˋ", "茶館等我", "到"),
        ("記得", "ㄉㄠˋ", "水族館集合", "到"),
        ("這條公", "ㄕˋ", "怎麼算", "式"),
        ("我愛公", "ㄕˋ", "新聞", "視"),
        ("你先", "ㄗㄨㄛˋ", "一下實驗", "做"),
    ] {
        assert_eq!(
            at_cursor(&mut d, &lex, left, reading, right, &[]),
            want,
            "{left}＿{right}"
        );
    }
}

#[test]
fn segmented_action_uses_preceding_subject_or_negation() {
    let lex=MemLexicon::from_tsv(&format!("{WORDS}再\tㄗㄞˋ\t50000\n排隊\tㄆㄞˊ ㄉㄨㄟˋ\t200\n收到\tㄕㄡ ㄉㄠˋ\t200\n上網\tㄕㄤˋ ㄨㄤˇ\t200\n")).unwrap();
    let mut d = Decoder::new(DecodeConfig::default());
    for (left, reading, want) in [
        ("同事", "ㄗㄞˋ ㄆㄞˊ ㄉㄨㄟˋ", "在排隊"),
        ("我沒有", "ㄗㄞˋ ㄕㄤˋ ㄨㄤˇ", "在上網"),
        ("他沒", "ㄗㄞˋ ㄕㄡ ㄉㄠˋ", "再收到"),
    ] {
        assert_eq!(
            at_cursor(&mut d, &lex, left, reading, "", &[]),
            want,
            "{left}＿"
        );
    }
}

#[test]
fn end_of_text_rules_need_the_text_to_end() {
    let lex = MemLexicon::from_tsv("再\tㄗㄞˋ\t1000\n在\tㄗㄞˋ\t900\n").unwrap();
    let items = [(syllable("ㄗㄞˋ"), 0, 1)];
    let grammar = Grammar::parse("8 在 $").unwrap();
    for (right, matches) in [("", true), ("，到火車站", true), ("到火車站", false)] {
        let mut reading = grammar.read(
            &items,
            &[items[0].0],
            &lex,
            ("公車只", right),
            false,
            &mut WordCache::default(),
        );
        let found = reading.agreements(&[(0..1, '再')], &[]);
        assert_eq!(!found.is_empty(), matches, "{right}");
    }
}
