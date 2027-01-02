mod candidates;
mod correction;
mod editing;
mod english;
mod history;
mod language;
mod prediction;
use super::*;
use crate::keymap::Dachen;
use crate::lexicon::MemLexicon;

const CTX: CtxId = 1;
const LEX: &str = "你\tㄋㄧˇ\t10\n妳\tㄋㄧˇ\t5\n好\tㄏㄠˇ\t10\n你好\tㄋㄧˇ ㄏㄠˇ\t50\n";
const LEX_SPLIT: &str = "你\tㄋㄧˇ\t10\n妳\tㄋㄧˇ\t5\n好\tㄏㄠˇ\t10\n郝\tㄏㄠˇ\t1\n";

fn lex(src: &str) -> Arc<dyn Lexicon> {
    Arc::new(MemLexicon::from_tsv(src).unwrap())
}

fn engine_with(src: &str, cfg: EngineConfig) -> Engine {
    let mut e = Engine::new(
        Box::new(Dachen),
        lex(src),
        Arc::new(EnglishLexicon::default()),
        cfg,
    );
    focus(&mut e, 0);
    e
}

fn engine() -> Engine {
    engine_with(
        LEX,
        EngineConfig {
            word_completion: None,
            ..EngineConfig::default()
        },
    )
}

const LEX_COMPLETE: &str = "謝\tㄒㄧㄝˋ\t100\n謝謝\tㄒㄧㄝˋ ㄒㄧㄝˋ\t300\n謝意\tㄒㄧㄝˋ ㄧˋ\t10\n";

const EN: &str =
    "the\t100\ntea\t5\nhelp\t50\nhello\t30\ngo\t90\nwent\t60\ni\t200\nlove\t40\nyou\t150\n";

fn engine_en() -> Engine {
    let mut e = Engine::new(
        Box::new(Dachen),
        lex(LEX),
        Arc::new(EnglishLexicon::from_list(EN).unwrap()),
        EngineConfig::default(),
    );
    focus(&mut e, 0);
    e
}

fn focus(e: &mut Engine, caps: u32) {
    e.handle(ShellMsg::FocusIn {
        ctx: CTX,
        program: "test".into(),
        caps,
    });
}

fn press(e: &mut Engine, key: KeyEvent) -> Response {
    e.handle(ShellMsg::Key { ctx: CTX, key })
}

fn named(e: &mut Engine, k: NamedKey) -> Response {
    press(e, KeyEvent::named(k))
}

fn type_str(e: &mut Engine, s: &str) {
    for c in s.chars() {
        press(e, KeyEvent::char(c));
    }
}

fn preedit_cursor(r: &Response) -> u32 {
    r.actions
        .iter()
        .find_map(|a| match a {
            Action::Preedit { cursor, .. } => Some(*cursor),
            _ => None,
        })
        .expect("沒有 Preedit")
}

fn last_job(e: &mut Engine) -> LlmJob {
    e.take_effects()
        .into_iter()
        .rev()
        .find_map(|f| match f {
            Effect::Llm(j) => Some(j),
            _ => None,
        })
        .expect("沒有 LLM 工作")
}

fn auto_correct_ni(e: &mut Engine) {
    type_str(e, "su3");
    let job = last_job(e);
    let best = job.candidates.iter().position(|c| c == "妳");
    assert!(best.is_some(), "候選應包含 妳：{:?}", job.candidates);
    let res = LlmResult {
        best,
        ..LlmResult::empty(&job)
    };
    assert!(e.apply_llm(res).is_some());
    assert_eq!(e.composition(CTX), "妳");
}

#[test]
fn keys_pass_through_when_composition_is_empty() {
    let mut e = engine();
    assert!(!named(&mut e, NamedKey::Enter).handled);
    assert!(!press(&mut e, KeyEvent::char(' ')).handled);
    assert!(!named(&mut e, NamedKey::Left).handled);
}

#[test]
fn composition_length_is_bounded() {
    let mut e = engine_with(
        LEX,
        EngineConfig {
            max_raw_keys: 3,
            preedit_chars: 0,
            ..EngineConfig::default()
        },
    );
    for c in "ABCDEFGH".chars() {
        press(&mut e, KeyEvent::char(c));
        assert!(e.composition(CTX).chars().count() <= 3);
    }
}

#[test]
fn set_lexicon_invalidates_decoder_cache() {
    let mut e = engine();
    type_str(&mut e, "su3");
    assert_eq!(e.composition(CTX), "你");
    e.set_lexicon(lex("妳\tㄋㄧˇ\t1\n好\tㄏㄠˇ\t1\n八八\tㄅㄚ ㄅㄚ\t1\n"));
    type_str(&mut e, "cl3");
    assert_eq!(e.composition(CTX), "妳好");
}

fn ctrl(e: &mut Engine, c: char) -> Response {
    let shift = if c.is_ascii_punctuation() && !",.;'[]/".contains(c) {
        mods::SHIFT
    } else {
        0
    };
    press(
        e,
        KeyEvent {
            ch: Some(c),
            named: NamedKey::None,
            mods: mods::CTRL | shift,
        },
    )
}

#[test]
fn comma_and_period_keys_stay_zhuyin() {
    let mut e = engine();
    type_str(&mut e, "su3,.");
    assert_eq!(e.composition(CTX), "你,.");
}

#[test]
fn edit_before_chosen_word_keeps_it_locked() {
    let mut e = engine();
    type_str(&mut e, "su3");
    named(&mut e, NamedKey::Down);
    press(&mut e, KeyEvent::char('2'));
    named(&mut e, NamedKey::Home);
    type_str(&mut e, "cl3");
    assert_eq!(e.composition(CTX), "好妳");
}

#[test]
fn clearing_composition_cancels_preparation_without_a_replacement_job() {
    let mut e = engine();
    type_str(&mut e, "su3");
    let request = e
        .take_deferred_effects()
        .into_iter()
        .rev()
        .find_map(|effect| match effect {
            Effect::PrepareLlm(request) => Some(request),
            _ => None,
        })
        .unwrap();
    let old = e.snapshot_llm(request).unwrap();
    named(&mut e, NamedKey::Escape);
    assert!(e.take_deferred_effects().is_empty());
    assert!(old.prepare_if_current().is_none());
}

fn with_ghost(e: &mut Engine, ghost: &str, breaks: Vec<usize>) {
    type_str(e, "su3");
    let job = last_job(e);
    let res = LlmResult {
        ghost: Some(ghost.into()),
        ghost_breaks: breaks,
        ..LlmResult::empty(&job)
    };
    assert!(e.apply_llm(res).is_some());
}

fn shift_right(e: &mut Engine) -> Response {
    press(
        e,
        KeyEvent {
            mods: mods::SHIFT,
            ..KeyEvent::named(NamedKey::Right)
        },
    )
}

fn commits(r: &Response) -> Vec<&str> {
    r.actions
        .iter()
        .filter_map(|a| match a {
            Action::Commit(t) => Some(t.as_str()),
            _ => None,
        })
        .collect()
}

#[test]
fn tab_accepts_a_phrase_the_user_types_often() {
    let mut e = engine();
    e.set_phrases(PhraseBook::new(&["你好嗎朋友"; 3]));
    type_str(&mut e, "su3cl3");
    assert_eq!(commits(&named(&mut e, NamedKey::Tab)), ["你好嗎朋友"]);
}

#[test]
fn other_keys_after_a_partial_accept_still_reach_the_app() {
    let mut e = engine();
    with_ghost(&mut e, "明天去", vec![2]);
    shift_right(&mut e);
    assert!(!named(&mut e, NamedKey::Enter).handled);
    assert_eq!(e.ghost(CTX), None);
}

const LEX_PRONOUNS: &str = "他	ㄊㄚ	1000
她	ㄊㄚ	150
它	ㄊㄚ	90
牠	ㄊㄚ	7
不	ㄅㄨˋ	100
不	ㄅㄨˊ	100
見	ㄐㄧㄢˋ	100
了	ㄌㄜ˙	100
很	ㄏㄣˇ	100
可	ㄎㄜˇ	100
愛	ㄞˋ	100
可愛	ㄎㄜˇ ㄞˋ	100
說	ㄕㄨㄛ	100
";

#[test]
fn no_antecedent_defaults_to_the_personal_pronoun() {
    // Make the non-human pronoun more frequent to test the default explicitly.
    let lex = LEX_PRONOUNS.replace("它\tㄊㄚ\t90", "它\tㄊㄚ\t2000");
    for keys in ["w8 ", "w8 1j6ru04xk7", "w8 cp3dk394"] {
        let mut e = engine_with(&lex, EngineConfig::default());
        type_str(&mut e, keys);
        assert!(e.composition(CTX).starts_with('他'), "{keys:?}");
    }
}

#[test]
fn a_recent_referent_and_compatible_predicate_together_guide_pronouns() {
    for (context, keys, expected) in [
        ("我的手機放在桌上，", "w8 1j6ru04xk7", "它不見了"),
        ("我養了一隻貓，", "w8 cp3dk394", "牠很可愛"),
        ("弟弟抱著一隻小貓，", "w8 cp3dk394", "他很可愛"),
        ("我看見一隻小貓，他也看到了，", "w8 cp3dk394", "他很可愛"),
        ("她抱著一隻小貓，", "w8 cp3dk394", "她很可愛"),
        ("手機響了，", "w8 gji ", "他說"),
        ("我養了一隻貓，", "w8 gji ", "他說"),
    ] {
        let mut e = engine_with(LEX_PRONOUNS, EngineConfig::default());
        surrounding(&mut e, context);
        type_str(&mut e, keys);
        assert_eq!(e.composition(CTX), expected, "{context}");
        assert_eq!(last_job(&mut e).candidates[0], expected);
    }
}

#[test]
fn future_reply_does_not_merge_into_download() {
    let words = "\
我\tㄨㄛˇ\t100
等\tㄉㄥˇ\t100
下\tㄒㄧㄚˋ\t100
等下\tㄉㄥˇ ㄒㄧㄚˋ\t100
再\tㄗㄞˋ\t100
載\tㄗㄞˋ\t100
下載\tㄒㄧㄚˋ ㄗㄞˋ\t10000
回\tㄏㄨㄟˊ\t100
你\tㄋㄧˇ\t100
完\tㄨㄢˊ\t100
成\tㄔㄥˊ\t100
完成\tㄨㄢˊ ㄔㄥˊ\t100
";
    for (keys, expected) in [
        ("ji32/3vu84y94cjo6su3", "我等下再回你"),
        ("ji32/3vu84y94j06t/6", "我等下載完成"),
    ] {
        let mut e = engine_with(words, EngineConfig::default());
        type_str(&mut e, keys);
        assert_eq!(e.composition(CTX), expected);
        assert_eq!(commits(&named(&mut e, NamedKey::Enter)), [expected]);
    }
}

const LEX_CROWD: &str = "舊址\tㄐㄧㄡˋ ㄓˇ\t50\n就\tㄐㄧㄡˋ\t10\n舊\tㄐㄧㄡˋ\t5\n只\tㄓˇ\t10\n址\tㄓˇ\t1\n計\tㄐㄧˋ\t10\n技\tㄐㄧˋ\t10\n際\tㄐㄧˋ\t10\n記\tㄐㄧˋ\t10\n紀\tㄐㄧˋ\t10\n季\tㄐㄧˋ\t10\n寄\tㄐㄧˋ\t10\n劑\tㄐㄧˋ\t10\n";

#[test]
fn joint_edits_with_an_unchanged_middle_word_yield_to_local_changes() {
    let words = concat!(
        "甲	ㄐㄧㄚˇ	100
假	ㄐㄧㄚˇ	90
",
        "乙	ㄧˇ	100
已	ㄧˇ	30
",
        "丙	ㄅㄧㄥˇ	100
餅	ㄅㄧㄥˇ	90
",
    );
    let mut e = engine_with(words, EngineConfig::default());
    type_str(&mut e, "ru83u31u/3");
    let job = last_job(&mut e);
    assert_eq!(job.candidates[0], "甲乙丙");
    let rank = |text: &str| job.candidates.iter().position(|s| s == text).unwrap();
    assert!(rank("甲已丙") < rank("假乙餅"), "{:?}", job.candidates);
}

const LEX_WORD: &str =
    "天氣\tㄊㄧㄢ ㄑㄧˋ\t50\n天\tㄊㄧㄢ\t10\n添\tㄊㄧㄢ\t5\n氣\tㄑㄧˋ\t10\n器\tㄑㄧˋ\t5\n";

fn segment_texts(e: &Engine) -> Vec<String> {
    e.ctxs[&CTX]
        .segments
        .iter()
        .map(|g| g.text.clone())
        .collect()
}

fn candidate_items(r: &Response) -> Vec<String> {
    r.actions
        .iter()
        .find_map(|a| match a {
            Action::Candidates { items, .. } => Some(items.clone()),
            _ => None,
        })
        .expect("沒有 Candidates")
}

#[test]
fn pronoun_i_and_sentence_starts_are_capitalized() {
    let mut e = engine_en();
    type_str(&mut e, "i love you");
    assert_eq!(e.composition(CTX), "I love you");
    named(&mut e, NamedKey::Escape);
    type_str(&mut e, "su3cl3");
    ctrl(&mut e, '.');
    type_str(&mut e, "the");
    assert_eq!(e.composition(CTX), "你好。The");
    named(&mut e, NamedKey::Escape);
    type_str(&mut e, "su3cl3the");
    assert_eq!(e.composition(CTX), "你好the");
}

fn surrounding(e: &mut Engine, text: &str) {
    e.handle(ShellMsg::Surrounding {
        ctx: CTX,
        text: text.into(),
        cursor: text.len() as u32,
    });
}

#[test]
fn segment_penalty_groups_characters_into_words() {
    let src = format!("{LEX_SPLIT}你好\tㄋㄧˇ ㄏㄠˇ\t3\n");
    let mut e = engine_with(&src, EngineConfig::default());
    type_str(&mut e, "su3cl3");
    assert_eq!(segment_texts(&e), ["你好"]);

    let mut flat = engine_with(
        &src,
        EngineConfig {
            decode: DecodeConfig::default(),
            ..EngineConfig::default()
        },
    );
    type_str(&mut flat, "su3cl3");
    assert_eq!(segment_texts(&flat), ["你", "好"]);
}

const LEX_HOMOPHONES: &str =
    "再\tㄗㄞˋ\t100\n在\tㄗㄞˋ\t90\n他\tㄊㄚ\t100\n見\tㄐㄧㄢˋ\t100\n建\tㄐㄧㄢˋ\t90\n";

fn bigram_engine(pairs: &[(&str, &str)]) -> Engine {
    bigram_engine_with(LEX_HOMOPHONES, pairs)
}

fn bigram_engine_with(tsv: &str, pairs: &[(&str, &str)]) -> Engine {
    let base = MemLexicon::from_tsv(tsv).unwrap();
    let lex = base.with_bigrams(
        pairs
            .iter()
            .map(|&(a, b)| ((a.to_string(), b.to_string()), 3.0))
            .collect(),
    );
    let mut e = Engine::new(
        Box::new(Dachen),
        Arc::new(lex),
        Arc::new(EnglishLexicon::default()),
        EngineConfig {
            decode: DecodeConfig {
                grammar: false,
                ..EngineConfig::default().decode
            },
            ..EngineConfig::default()
        },
    );
    focus(&mut e, 0);
    e
}

const LEX_NAMES: &str = "揚\tㄧㄤˊ\t90\n楊\tㄧㄤˊ\t60\n洋\tㄧㄤˊ\t50\n他\tㄊㄚ\t90\n她\tㄊㄚ\t30\n";

#[test]
fn a_name_in_the_text_before_the_composition_is_typed_the_same_way() {
    let mut e = engine_with(LEX_NAMES, EngineConfig::default());
    type_str(&mut e, "u;6u;6");
    assert_eq!(e.composition(CTX), "揚揚");

    let mut e = engine_with(LEX_NAMES, EngineConfig::default());
    surrounding(&mut e, "導演是楊洋，");
    type_str(&mut e, "u;6u;6");
    assert_eq!(e.composition(CTX), "楊洋");
    assert_eq!(last_job(&mut e).candidates[0], "楊洋");
}

#[test]
fn changed_text_before_the_composition_is_noticed() {
    let mut e = engine_with(LEX_NAMES, EngineConfig::default());
    surrounding(&mut e, "她來了。");
    type_str(&mut e, "w8 ");
    assert_eq!(e.composition(CTX), "她");
    let r = named(&mut e, NamedKey::Down);
    assert_eq!(candidate_items(&r)[..2], ["她", "他"]);
    named(&mut e, NamedKey::Escape);
    named(&mut e, NamedKey::Escape);

    surrounding(&mut e, "他來了。");
    type_str(&mut e, "w8 ");
    assert!(e.composition(CTX).ends_with('他'));
}

#[test]
fn text_before_the_composition_steers_the_first_word() {
    let mut e = bigram_engine(&[("他", "在")]);
    e.handle(ShellMsg::Surrounding {
        ctx: CTX,
        text: "他".into(),
        cursor: 3,
    });
    type_str(&mut e, "y94");
    assert_eq!(segment_texts(&e), ["在"]);

    let mut other = bigram_engine(&[("他", "在")]);
    type_str(&mut other, "y94");
    assert_eq!(segment_texts(&other), ["再"]);
}

fn learned(e: &mut Engine) -> Vec<(String, String)> {
    e.take_effects()
        .into_iter()
        .filter_map(|f| match f {
            Effect::WordLearned { zhuyin, text, .. } => Some((zhuyin, text)),
            _ => None,
        })
        .collect()
}

fn candidate_selected(r: &Response) -> u32 {
    r.actions
        .iter()
        .find_map(|a| match a {
            Action::Candidates { selected, .. } => Some(*selected),
            _ => None,
        })
        .expect("沒有 Candidates")
}

const LEX_CHONG: &str = "蟲\tㄔㄨㄥˊ\t20\n崇\tㄔㄨㄥˊ\t10\n重\tㄔㄨㄥˊ\t5\n\
                         新\tㄒㄧㄣ\t30\n心\tㄒㄧㄣ\t30\n重新\tㄔㄨㄥˊ ㄒㄧㄣ\t3000\n";

fn pick_auto(e: &mut Engine, want: &str) {
    pick_while_typing(e, want, want);
}

fn pick_while_typing(e: &mut Engine, candidate: &str, shown: &str) {
    let job = last_job(e);
    let best = job.candidates.iter().position(|c| c == candidate);
    assert!(
        best.is_some(),
        "候選應包含 {candidate}：{:?}",
        job.candidates
    );
    let res = LlmResult {
        best,
        ..LlmResult::empty(&job)
    };
    assert!(e.apply_llm(res).is_some());
    assert_eq!(e.composition(CTX), shown);
}

const LEX_JIA: &str = "家\tㄐㄧㄚ\t20\n加\tㄐㄧㄚ\t10\n劇\tㄐㄩˋ\t10\n具\tㄐㄩˋ\t10\n\
                       家具\tㄐㄧㄚ ㄐㄩˋ\t50\n加劇\tㄐㄧㄚ ㄐㄩˋ\t40\n";

#[test]
fn half_typed_syllable_does_not_flip_the_finished_word() {
    let lex = "並\tㄅㄧㄥˋ\t20\n病\tㄅㄧㄥˋ\t10\n病號\tㄅㄧㄥˋ ㄏㄠˋ\t50\n好\tㄏㄠˇ\t30\n";
    let mut e = engine_with(lex, EngineConfig::default());
    type_str(&mut e, "1u/4");
    assert_eq!(e.composition(CTX), "並");
    type_str(&mut e, "cl");
    assert!(
        e.composition(CTX).starts_with('並'),
        "{}",
        e.composition(CTX)
    );
    type_str(&mut e, "4");
    assert_eq!(e.composition(CTX), "病號");
}

#[test]
fn toggling_back_to_chinese_covers_the_whole_toggled_run() {
    let mut e = engine();
    type_str(&mut e, "su3");
    named(&mut e, NamedKey::Tab);
    assert_eq!(e.composition(CTX), "su3");
    named(&mut e, NamedKey::Tab);
    assert_eq!(e.composition(CTX), "你");
}

#[test]
fn tab_skips_trailing_space_and_toggles_the_word() {
    let mut e = engine_with(LEX, EngineConfig::default());
    type_str(&mut e, "su3 ");
    let before = e.composition(CTX);
    named(&mut e, NamedKey::Tab);
    assert_ne!(e.composition(CTX), before);
    assert!(e.composition(CTX).starts_with("su3"));
}

#[test]
fn least_recently_used_context_is_evicted_at_the_limit() {
    let mut e = engine_with(
        LEX,
        EngineConfig {
            max_contexts: 2,
            ..EngineConfig::default()
        },
    );
    let key = |e: &mut Engine, ctx, c| {
        e.handle(ShellMsg::Key {
            ctx,
            key: KeyEvent::char(c),
        })
    };
    key(&mut e, 2, 's');
    key(&mut e, CTX, 's');
    key(&mut e, 3, 's');
    assert_eq!(e.ctxs.len(), 2);
    assert_eq!(e.composition(CTX), "s");
    assert_eq!(e.composition(3), "s");
    assert_eq!(e.composition(2), "");
}

fn committed(e: &mut Engine) -> Vec<(Vec<String>, bool)> {
    e.take_effects()
        .into_iter()
        .filter_map(|f| match f {
            Effect::Committed { words, record, .. } => Some((words, record)),
            _ => None,
        })
        .collect()
}

fn focus_program(e: &mut Engine, program: &str) {
    e.handle(ShellMsg::FocusIn {
        ctx: CTX,
        program: program.into(),
        caps: 0,
    });
}

#[test]
fn terminals_are_recognised_by_program_name_even_without_the_flag() {
    let mut e = engine();
    focus_program(&mut e, "org.kde.konsole");
    type_str(&mut e, "su3");
    assert!(!e.take_effects().iter().any(|f| matches!(f, Effect::Llm(_))));
    named(&mut e, NamedKey::Enter);
    assert_eq!(committed(&mut e), [(vec!["你".to_string()], false)]);
    let r = ctrl(&mut e, '[');
    assert!(!r.handled);
}

const LEX_TONES: &str = "可\tㄎㄜˇ\t1000\n殼\tㄎㄜˊ\t20\n咳\tㄎㄜˊ\t10\n了\tㄌㄜ˙\t100\n";

const LEX_RETONED_WORD: &str =
    "企管科\tㄑㄧˋ ㄍㄨㄢˇ ㄎㄜ\t20000\n氣管\tㄑㄧˋ ㄍㄨㄢˇ\t50\n咳\tㄎㄜˊ\t50\n科\tㄎㄜ\t10\n";

fn type_collect(e: &mut Engine, keys: &str) -> Vec<String> {
    let mut out = Vec::new();
    for c in keys.chars() {
        let r = press(e, KeyEvent::char(c));
        out.extend(commits(&r).into_iter().map(String::from));
    }
    out
}

#[test]
fn a_multi_word_change_lists_variants_and_applies_only_the_kept_words() {
    let tied =
        "你\tㄋㄧˇ\t100\n妳\tㄋㄧˇ\t100\n好\tㄏㄠˇ\t100\n嗎\tㄇㄚˋ\t100\n豪嗎\tㄏㄠˇ ㄇㄚˋ\t1\n";
    let mut e = engine_with(
        tied,
        EngineConfig {
            word_completion: None,
            ..EngineConfig::default()
        },
    );
    type_str(&mut e, "su3cl3a84");
    let job = last_job(&mut e);
    let shown = job.candidates[0].clone();
    let both = (1..job.candidates.len())
        .find(|&i| !job.split(i).is_empty())
        .unwrap_or_else(|| panic!("候選應有改了兩個詞的句子：{:?}", job.candidates));
    let variants = job.split(both).to_vec();
    assert_eq!(variants.len(), 2);
    assert!(
        variants
            .iter()
            .all(|v| *v != shown && *v != job.candidates[both])
    );
    assert!(job.split(0).is_empty());

    let res = LlmResult {
        best: Some(both),
        keep: vec![true, false],
        ..LlmResult::empty(&job)
    };
    assert!(e.apply_llm(res).is_some());
    assert_eq!(e.composition(CTX), variants[1]);
}

#[test]
fn changes_that_share_a_shown_word_are_not_split() {
    let tied = "你好\tㄋㄧˇ ㄏㄠˇ\t100\n嗎\tㄇㄚˋ\t100\n妳\tㄋㄧˇ\t100\n好嗎\tㄏㄠˇ ㄇㄚˋ\t100\n";
    let mut e = engine_with(
        tied,
        EngineConfig {
            word_completion: None,
            ..EngineConfig::default()
        },
    );
    type_str(&mut e, "su3cl3a84");
    let job = last_job(&mut e);
    assert!(job.candidates.len() > 1);
    assert!(job.splits.iter().all(Vec::is_empty));
}

const LEX_JIA_PICK: &str = "家	ㄐㄧㄚ	200
加	ㄐㄧㄚ	100
劇	ㄐㄩˋ	50
具	ㄐㄩˋ	100
家具	ㄐㄧㄚ ㄐㄩˋ	1000
加具	ㄐㄧㄚ ㄐㄩˋ	600
加劇	ㄐㄧㄚ ㄐㄩˋ	500
";

fn choose(e: &mut Engine, text: &str) {
    let r = named(e, NamedKey::Down);
    let index = candidate_items(&r).iter().position(|c| c == text).unwrap();
    for _ in 0..index {
        named(e, NamedKey::Down);
    }
    named(e, NamedKey::Enter);
}

#[test]
fn changing_the_first_char_of_a_word_keeps_its_suffix_editable() {
    let mut e = engine_with(LEX_JIA_PICK, EngineConfig::default());
    type_str(&mut e, "ru8 rm4");
    assert_eq!(segment_texts(&e), ["家具"]);
    let stale = last_job(&mut e);
    named(&mut e, NamedKey::Home);
    choose(&mut e, "加");
    assert_eq!(segment_texts(&e), ["加具"]);
    assert!(
        e.apply_llm(LlmResult {
            best: Some(1),
            ..LlmResult::empty(&stale)
        })
        .is_none()
    );

    let job = last_job(&mut e);
    assert!(job.candidates.iter().all(|c| c.starts_with('加')));
    assert!(!job.want_prediction);
    let best = job
        .candidates
        .iter()
        .position(|c| c == "加劇")
        .expect("後半字仍可修正");
    e.apply_llm(LlmResult {
        best: Some(best),
        ..LlmResult::empty(&job)
    })
    .unwrap();
    assert_eq!(segment_texts(&e), ["加劇"]);
    named(&mut e, NamedKey::Backspace);
    assert_eq!(e.composition(CTX), "加具");
}

#[test]
fn accepting_a_pending_syllable_keeps_it_when_more_keys_arrive() {
    let mut e = engine_with(LEX_JIA_PICK, EngineConfig::default());
    type_str(&mut e, "ru8");
    choose(&mut e, "加");
    assert_eq!(last_job(&mut e).candidates, ["加"]);
    type_str(&mut e, "rm4");
    assert_eq!(segment_texts(&e), ["加具"]);
    pick_auto(&mut e, "加劇");
}

#[test]
fn review_inactive_surrounding_does_not_prime() {
    let mut e = engine();
    e.handle(ShellMsg::FocusOut { ctx: CTX });
    e.take_effects();
    e.handle(ShellMsg::Surrounding {
        ctx: CTX,
        text: "測試".to_owned(),
        cursor: 6,
    });
    assert!(!e.take_effects().iter().any(|f| matches!(f, Effect::Llm(_))));
}

#[test]
fn changing_privacy_without_focus_out_discards_old_jobs_and_text() {
    let mut e = engine();
    type_str(&mut e, "su3");
    let job = last_job(&mut e);
    focus(&mut e, caps::SENSITIVE);
    assert!(e.composition(CTX).is_empty());
    surrounding(&mut e, "private");
    assert!(e.ctxs[&CTX].context.text().is_empty());
    focus(&mut e, 0);
    assert!(e.take_effects().is_empty());
    type_str(&mut e, "cl3");
    assert!(
        e.apply_llm(LlmResult {
            ghost: Some("過期".into()),
            ..LlmResult::empty(&job)
        })
        .is_none()
    );
    assert_eq!(e.composition(CTX), "好");
}

#[test]
fn full_composition_home_edit_preserves_syllables_and_bounds_growth() {
    let mut e = engine_with(
        LEX,
        EngineConfig {
            preedit_chars: 0,
            ..Default::default()
        },
    );
    type_str(&mut e, &"su3cl3".repeat(13));
    type_str(&mut e, "su");
    named(&mut e, NamedKey::Home);
    type_str(&mut e, "cl3");
    assert!(e.composition(CTX).starts_with("好你好"));
    type_str(&mut e, &"s".repeat(INSERT_RESERVE - 3));
    let before = e.composition(CTX);
    let full = press(&mut e, KeyEvent::char('c'));
    assert!(full.actions.iter().any(|a| matches!(a, Action::Notice(_))));
    assert_eq!(e.composition(CTX), before);
    assert_eq!(e.ctxs[&CTX].raw.len(), 80 + INSERT_RESERVE);
}

#[test]
fn a_lone_interjection_comes_first_until_the_user_prefers_another_word() {
    let words = "喝\tㄏㄜ\t5000\n呵\tㄏㄜ\t2000\n我想\tㄨㄛˇ ㄒㄧㄤˇ\t900\n";
    let typed = |lexicon: MemLexicon, before: &str| {
        let mut e = Engine::new(
            Box::new(Dachen),
            Arc::new(lexicon),
            Arc::new(EnglishLexicon::default()),
            EngineConfig::default(),
        );
        focus(&mut e, 0);
        surrounding(&mut e, before);
        type_str(&mut e, "ck ");
        e
    };
    let plain = || MemLexicon::from_tsv(words).unwrap();

    let mut e = typed(plain(), "");
    assert_eq!(e.composition(CTX), "呵");
    let r = named(&mut e, NamedKey::Down);
    assert!(candidate_items(&r).iter().any(|c| *c == "喝"));

    assert_eq!(typed(plain(), "我想").composition(CTX), "喝");

    let boost = [("喝".to_string(), 3.0)].into_iter().collect();
    assert_eq!(typed(plain().with_boost(boost), "").composition(CTX), "喝");
}

#[test]
fn a_seldom_used_reading_is_never_sent_to_the_model() {
    let mut e = engine_with(
        "噁\tㄜˇ\t400\n我\tㄜˇ\t100\n惡\tㄜˇ\t200\n我\tㄨㄛˇ\t100000\n",
        EngineConfig::default(),
    );
    focus(&mut e, 0);
    type_str(&mut e, "k3");
    let job = last_job(&mut e);
    assert!(
        job.candidates.iter().any(|c| c == "惡"),
        "{:?}",
        job.candidates
    );
    assert!(
        !job.candidates.iter().any(|c| c == "我"),
        "{:?}",
        job.candidates
    );
}

#[test]
fn a_character_used_inside_words_is_listed_earlier_after_the_first_choice() {
    let mut e = engine_with(
        "是\tㄕˋ\t100\n市\tㄕˋ\t10\n試\tㄕˋ\t5\n考試\tㄎㄠˇ ㄕˋ\t80\n",
        EngineConfig::default(),
    );
    type_str(&mut e, "g4");
    let r = named(&mut e, NamedKey::Down);
    assert_eq!(candidate_items(&r)[..3], ["是", "試", "市"]);
}
