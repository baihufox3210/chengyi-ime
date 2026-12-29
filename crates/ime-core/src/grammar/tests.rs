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
