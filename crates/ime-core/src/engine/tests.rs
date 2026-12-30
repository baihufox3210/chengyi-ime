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

#[test]
fn half_typed_word_is_offered_to_the_model_to_confirm_as_a_ghost() {
    let mut e = engine_with(LEX_COMPLETE, EngineConfig::default());
    type_str(&mut e, "vu,4");
    assert_eq!(e.ghost(CTX), None);
    let job = last_job(&mut e);
    assert!(job.want_prediction);
    let hint = job.completion.clone().expect("補全提示");
    assert_eq!(hint.rest, "謝");
    assert!(hint.conf > 0.5);

    let res = LlmResult {
        ghost: Some(hint.rest),
        ..LlmResult::empty(&job)
    };
    assert!(e.apply_llm(res).is_some());
    let r = named(&mut e, NamedKey::Right);
    assert!(r.actions.contains(&Action::Commit("謝謝".into())));
}

#[test]
fn unlikely_completions_and_a_disabled_setting_leave_no_hint() {
    let mut e = engine_with(LEX_COMPLETE, EngineConfig::default());
    type_str(&mut e, "vu,4vu,4");
    assert_eq!(e.ghost(CTX), None);
    let job = last_job(&mut e);
    assert!(job.want_prediction);
    assert_eq!(job.completion, None);

    let off = EngineConfig {
        word_completion: None,
        ..EngineConfig::default()
    };
    let mut e = engine_with(LEX_COMPLETE, off);
    type_str(&mut e, "vu,4");
    let job = last_job(&mut e);
    assert!(job.want_prediction);
    assert_eq!(job.completion, None);
}

#[test]
fn completion_follows_a_correction_by_the_model() {
    let lex =
        "謝\tㄒㄧㄝˋ\t100\n瀉\tㄒㄧㄝˋ\t60\n謝謝\tㄒㄧㄝˋ ㄒㄧㄝˋ\t300\n瀉瀉\tㄒㄧㄝˋ ㄒㄧㄝˋ\t1\n";
    let mut e = engine_with(lex, EngineConfig::default());
    type_str(&mut e, "vu,4");
    let job = last_job(&mut e);
    let alt = job
        .candidates
        .iter()
        .position(|c| c == "瀉")
        .expect("瀉 在候選裡");
    let res = LlmResult {
        best: Some(alt),
        ..LlmResult::empty(&job)
    };
    e.apply_llm(res);
    assert_eq!(e.ghost(CTX), None);
}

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
fn tone_key_converts_syllable_and_pending_shows_raw_keys() {
    let mut e = engine();
    type_str(&mut e, "su3cl");
    assert_eq!(e.composition(CTX), "你cl");
    type_str(&mut e, "3");
    assert_eq!(e.composition(CTX), "你好");
}

#[test]
fn enter_commits_and_records_effect() {
    let mut e = engine();
    type_str(&mut e, "su3cl3");
    e.take_effects();
    let r = named(&mut e, NamedKey::Enter);
    assert!(r.handled);
    assert!(r.actions.contains(&Action::Commit("你好".into())));
    assert_eq!(e.composition(CTX), "");
    assert!(e.take_effects().iter().any(|f| matches!(
        f,
        Effect::Committed { text, record: true, .. } if text == "你好"
    )));
}

#[test]
fn keys_pass_through_when_composition_is_empty() {
    let mut e = engine();
    assert!(!named(&mut e, NamedKey::Enter).handled);
    assert!(!press(&mut e, KeyEvent::char(' ')).handled);
    assert!(!named(&mut e, NamedKey::Left).handled);
}

#[test]
fn password_field_disables_engine() {
    let mut e = engine();
    focus(&mut e, caps::PASSWORD);
    assert!(!press(&mut e, KeyEvent::char('s')).handled);
    assert_eq!(e.composition(CTX), "");
}

#[test]
fn chosen_candidate_survives_resegmentation() {
    let mut e = engine();
    type_str(&mut e, "su3");
    named(&mut e, NamedKey::Down);
    press(&mut e, KeyEvent::char('2'));
    assert_eq!(e.composition(CTX), "妳");
    type_str(&mut e, "cl3");
    assert_eq!(e.composition(CTX), "妳好");
}

#[test]
fn a_correction_reverted_twice_is_no_longer_applied() {
    let mut e = engine();
    for _ in 0..2 {
        auto_correct_ni(&mut e);
        named(&mut e, NamedKey::Backspace);
        named(&mut e, NamedKey::Escape);
    }
    type_str(&mut e, "su3");
    let job = last_job(&mut e);
    let best = job.candidates.iter().position(|c| c == "妳");
    assert!(
        e.apply_llm(LlmResult {
            best,
            ..LlmResult::empty(&job)
        })
        .is_none()
    );
    assert!(
        e.apply_llm(LlmResult {
            ghost: Some("好".into()),
            ..LlmResult::empty(&job)
        })
        .is_none()
    );
    assert_eq!(e.composition(CTX), "你");
}

#[test]
fn reverted_corrections_from_history_block_the_same_correction() {
    let mut e = engine();
    e.set_reverted_corrections(HashMap::from([(("你".into(), "妳".into()), 1)]));
    auto_correct_ni(&mut e);
    named(&mut e, NamedKey::Backspace);
    named(&mut e, NamedKey::Escape);
    type_str(&mut e, "su3");
    let job = last_job(&mut e);
    let best = job.candidates.iter().position(|c| c == "妳");
    assert!(
        e.apply_llm(LlmResult {
            best,
            ..LlmResult::empty(&job)
        })
        .is_none()
    );
}

#[test]
fn backspace_right_after_auto_correction_reverts_it() {
    let mut e = engine();
    auto_correct_ni(&mut e);
    e.take_effects();
    named(&mut e, NamedKey::Backspace);
    assert_eq!(e.composition(CTX), "你");
    assert!(e.take_effects().iter().any(|f| matches!(
        f,
        Effect::AutoCorrectionReverted { from, to, .. } if from == "妳" && to == "你"
    )));
}

#[test]
fn backspace_after_more_typing_deletes_instead_of_reverting() {
    let mut e = engine();
    auto_correct_ni(&mut e);
    type_str(&mut e, "c");
    named(&mut e, NamedKey::Backspace);
    assert_eq!(e.composition(CTX), "妳");
}

#[test]
fn stale_llm_result_is_dropped() {
    let mut e = engine();
    type_str(&mut e, "su3");
    let old = last_job(&mut e);
    type_str(&mut e, "c");
    let res = LlmResult {
        best: Some(1),
        ghost: Some("！".into()),
        ..LlmResult::empty(&old)
    };
    assert!(e.apply_llm(res).is_none());
}

#[test]
fn enter_commits_without_waiting_for_a_correction() {
    let mut e = engine();
    type_str(&mut e, "su3");
    let job = last_job(&mut e);
    let best = job.candidates.iter().position(|text| text == "妳").unwrap();
    assert_eq!(commits(&named(&mut e, NamedKey::Enter)), ["你"]);
    assert!(
        e.apply_llm(LlmResult {
            best: Some(best),
            ..LlmResult::empty(&job)
        })
        .is_none()
    );
}

#[test]
fn empty_ghost_is_ignored() {
    let mut e = engine();
    type_str(&mut e, "su3");
    let job = last_job(&mut e);
    let res = LlmResult {
        ghost: Some(String::new()),
        ..LlmResult::empty(&job)
    };
    assert!(e.apply_llm(res).is_none());
}

#[test]
fn surrounding_cursor_inside_a_char_does_not_panic() {
    let mut e = engine();
    for cursor in [1, 99] {
        e.handle(ShellMsg::Surrounding {
            ctx: CTX,
            text: "你".into(),
            cursor,
        });
    }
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

#[test]
fn reloading_preserves_the_preedit_until_the_next_edit() {
    let mut e = engine();
    type_str(&mut e, "su3");
    assert_eq!(e.composition(CTX), "你");
    e.set_lexicon(lex("妳\tㄋㄧˇ\t1\n"));
    assert_eq!(e.composition(CTX), "你");
    assert_eq!(commits(&named(&mut e, NamedKey::Enter)), ["你"]);
    type_str(&mut e, "su3");
    assert_eq!(e.composition(CTX), "妳");
}

#[test]
fn reloading_preserves_the_visible_candidate_order() {
    let mut e = engine();
    type_str(&mut e, "su3");
    let items = candidate_items(&named(&mut e, NamedKey::Down));
    assert_eq!(items[0], "你");
    e.set_lexicon(lex("妳\tㄋㄧˇ\t1\n"));
    press(&mut e, KeyEvent::char('1'));
    assert_eq!(commits(&named(&mut e, NamedKey::Enter)), ["你"]);
}

#[test]
fn reloading_rejects_earlier_predictions_without_an_intervening_key() {
    let mut e = engine();
    type_str(&mut e, "su3");
    let job = last_job(&mut e);
    e.set_lexicon(lex(LEX));
    let stale = LlmResult {
        ghost: Some("過期".into()),
        ..LlmResult::empty(&job)
    };
    assert!(e.apply_llm(stale).is_none());
    assert!(e.ghost(CTX).is_none());
    assert!(e.take_effects().is_empty());
}

#[test]
fn reloading_clears_history_suggestions_before_acceptance() {
    let mut e = engine();
    e.set_phrases(PhraseBook::new(&["你好嗎朋友"; 3]));
    type_str(&mut e, "su3cl3");
    assert_eq!(e.ghost(CTX).as_deref(), Some("嗎朋友"));
    e.set_phrases(PhraseBook::default());
    e.set_lexicon(lex(LEX));
    assert_eq!(e.ghost(CTX), None);
    let response = named(&mut e, NamedKey::Tab);
    assert!(commits(&response).is_empty());
    assert_eq!(preedit_cursor(&response) as usize, "你好".len());
    assert_eq!(commits(&named(&mut e, NamedKey::Enter)), ["你好"]);
}

#[test]
fn reloading_with_a_partial_ghost_clears_the_display_on_a_passed_key() {
    let mut e = engine();
    with_ghost(&mut e, "明天去", vec![2]);
    shift_right(&mut e);
    assert_eq!(e.ghost(CTX).as_deref(), Some("去"));
    e.set_lexicon(lex(LEX));
    let response = named(&mut e, NamedKey::Left);
    assert_eq!(preedit_cursor(&response), 0);
    assert!(commits(&response).is_empty());
    assert_eq!(e.ghost(CTX), None);
}

#[test]
fn left_moves_by_syllable_and_preedit_cursor_follows() {
    let mut e = engine();
    type_str(&mut e, "su3cl3");
    assert_eq!(
        preedit_cursor(&named(&mut e, NamedKey::Left)),
        "你".len() as u32
    );
    assert_eq!(preedit_cursor(&named(&mut e, NamedKey::Left)), 0);
    assert_eq!(preedit_cursor(&named(&mut e, NamedKey::Left)), 0);
    assert_eq!(
        preedit_cursor(&named(&mut e, NamedKey::End)),
        "你好".len() as u32
    );
}

#[test]
fn typing_after_home_inserts_at_front() {
    let mut e = engine();
    type_str(&mut e, "cl3");
    named(&mut e, NamedKey::Home);
    type_str(&mut e, "su3");
    assert_eq!(e.composition(CTX), "你好");
}

#[test]
fn preedit_cursor_counts_raw_keys_of_pending_syllable() {
    let mut e = engine();
    type_str(&mut e, "cl3");
    named(&mut e, NamedKey::Home);
    press(&mut e, KeyEvent::char('s'));
    let r = press(&mut e, KeyEvent::char('u'));
    assert_eq!(e.composition(CTX), "su好");
    assert_eq!(preedit_cursor(&r), 2);
}

#[test]
fn delete_removes_char_after_cursor() {
    let mut e = engine();
    type_str(&mut e, "su3cl3");
    named(&mut e, NamedKey::Home);
    named(&mut e, NamedKey::Delete);
    assert_eq!(e.composition(CTX), "好");
    named(&mut e, NamedKey::End);
    assert!(named(&mut e, NamedKey::Delete).handled);
    assert_eq!(e.composition(CTX), "好");
}

#[test]
fn backspace_removes_whole_converted_char() {
    let mut e = engine();
    type_str(&mut e, "su3cl3");
    named(&mut e, NamedKey::Backspace);
    assert_eq!(e.composition(CTX), "你");
    named(&mut e, NamedKey::Backspace);
    assert_eq!(e.composition(CTX), "");
}

#[test]
fn backspace_removes_single_key_of_pending_syllable() {
    let mut e = engine();
    type_str(&mut e, "su3cl");
    named(&mut e, NamedKey::Backspace);
    assert_eq!(e.composition(CTX), "你c");
    named(&mut e, NamedKey::Backspace);
    assert_eq!(e.composition(CTX), "你");
    named(&mut e, NamedKey::Backspace);
    assert_eq!(e.composition(CTX), "");
}

#[test]
fn backspace_removes_single_char_of_english_word() {
    let mut e = engine();
    type_str(&mut e, "Hello");
    named(&mut e, NamedKey::Backspace);
    assert_eq!(e.composition(CTX), "Hell");
}

#[test]
fn backspace_in_middle_removes_char_before_cursor() {
    let mut e = engine();
    type_str(&mut e, "su3cl3");
    named(&mut e, NamedKey::Left);
    named(&mut e, NamedKey::Backspace);
    assert_eq!(e.composition(CTX), "好");
    assert_eq!(e.ctxs[&CTX].cursor, 0);
}

#[test]
fn backspace_after_chosen_candidate_removes_it() {
    let mut e = engine();
    type_str(&mut e, "su3");
    named(&mut e, NamedKey::Down);
    press(&mut e, KeyEvent::char('2'));
    type_str(&mut e, "cl3");
    assert_eq!(e.composition(CTX), "妳好");
    named(&mut e, NamedKey::Backspace);
    assert_eq!(e.composition(CTX), "妳");
    named(&mut e, NamedKey::Backspace);
    assert_eq!(e.composition(CTX), "");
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
fn ctrl_punctuation_on_empty_composition_commits_fullwidth() {
    let mut e = engine();
    let r = ctrl(&mut e, ',');
    assert!(r.handled);
    assert!(r.actions.contains(&Action::Commit("，".into())));
    assert_eq!(e.composition(CTX), "");
    let r = ctrl(&mut e, '?');
    assert!(r.actions.contains(&Action::Commit("？".into())));
}

#[test]
fn ctrl_punctuation_joins_composition_and_commits_with_it() {
    let mut e = engine();
    type_str(&mut e, "su3");
    ctrl(&mut e, '!');
    type_str(&mut e, "cl3");
    ctrl(&mut e, '.');
    assert_eq!(e.composition(CTX), "你！好。");
    let r = named(&mut e, NamedKey::Enter);
    assert!(r.actions.contains(&Action::Commit("你！好。".into())));
}

#[test]
fn plain_symbol_keys_stay_halfwidth() {
    let mut e = engine();
    assert!(!press(&mut e, KeyEvent::char('?')).handled);
    type_str(&mut e, "su3cl3?");
    assert_eq!(e.composition(CTX), "你好?");
}

#[test]
fn comma_and_period_keys_stay_zhuyin() {
    let mut e = engine();
    type_str(&mut e, "su3,.");
    assert_eq!(e.composition(CTX), "你,.");
}

#[test]
fn other_ctrl_shortcuts_commit_and_pass_through() {
    let mut e = engine();
    type_str(&mut e, "su3");
    let r = ctrl(&mut e, 'c');
    assert!(!r.handled);
    assert!(r.actions.contains(&Action::Commit("你".into())));
}

#[test]
fn ctrl_bracket_is_left_to_terminals() {
    let mut e = engine();
    focus(&mut e, caps::TERMINAL);
    assert!(!ctrl(&mut e, '[').handled);
    let r = ctrl(&mut e, ',');
    assert!(r.actions.contains(&Action::Commit("，".into())));
    focus(&mut e, 0);
    let r = ctrl(&mut e, '[');
    assert!(r.actions.contains(&Action::Commit("「".into())));
}

#[test]
fn ctrl_punctuation_closes_the_candidate_window() {
    let mut e = engine();
    type_str(&mut e, "su3");
    named(&mut e, NamedKey::Down);
    ctrl(&mut e, ',');
    assert!(e.ctxs[&CTX].cand.is_none());
    assert_eq!(e.composition(CTX), "你，");
}

#[test]
fn backspace_removes_punctuation() {
    let mut e = engine();
    type_str(&mut e, "su3");
    ctrl(&mut e, '.');
    named(&mut e, NamedKey::Backspace);
    assert_eq!(e.composition(CTX), "你");
}

#[test]
fn tab_toggles_punctuation_width() {
    let mut e = engine();
    type_str(&mut e, "su3");
    ctrl(&mut e, '?');
    named(&mut e, NamedKey::Tab);
    assert_eq!(e.composition(CTX), "你?");
    named(&mut e, NamedKey::Tab);
    assert_eq!(e.composition(CTX), "你？");
}

#[test]
fn punctuation_is_not_recorded_as_a_word() {
    let mut e = engine();
    type_str(&mut e, "su3cl3");
    ctrl(&mut e, '.');
    e.take_effects();
    named(&mut e, NamedKey::Enter);
    assert!(e.take_effects().iter().any(|f| matches!(
        f,
        Effect::Committed { words, .. } if words == &["你好".to_string()]
    )));
}

#[test]
fn backspace_at_start_does_nothing() {
    let mut e = engine();
    type_str(&mut e, "su3");
    named(&mut e, NamedKey::Home);
    assert!(named(&mut e, NamedKey::Backspace).handled);
    assert_eq!(e.composition(CTX), "你");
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
fn ghost_only_requested_and_shown_at_end() {
    let mut e = engine();
    type_str(&mut e, "cl3");
    named(&mut e, NamedKey::Home);
    type_str(&mut e, "su3");
    let job = last_job(&mut e);
    assert!(!job.want_prediction);
    let res = LlmResult {
        ghost: Some("！".into()),
        ..LlmResult::empty(&job)
    };
    assert!(e.apply_llm(res).is_none());

    named(&mut e, NamedKey::End);
    type_str(&mut e, "cl3");
    assert!(last_job(&mut e).want_prediction);
}

#[test]
fn correction_and_ghost_can_arrive_separately() {
    let mut e = engine();
    type_str(&mut e, "su3");
    let job = last_job(&mut e);
    assert!(job.want_prediction);
    let best = job.candidates.iter().position(|c| c == "妳");
    let fix = LlmResult {
        best,
        ..LlmResult::empty(&job)
    };
    assert!(e.apply_llm(fix).is_some());
    let ghost = LlmResult {
        ghost: Some("好".into()),
        ..LlmResult::empty(&job)
    };
    assert!(e.apply_llm(ghost).is_some());
    assert_eq!(e.composition(CTX), "妳");
    assert_eq!(e.ctxs[&CTX].ghost.as_deref(), Some("好"));
}

#[test]
fn deferred_candidates_are_only_installed_for_the_current_composition() {
    let mut e = engine();
    type_str(&mut e, "su3");
    let latest = |engine: &mut Engine| {
        engine
            .take_deferred_effects()
            .into_iter()
            .rev()
            .find_map(|effect| match effect {
                Effect::PrepareLlm(request) => Some(request),
                _ => None,
            })
            .unwrap()
    };
    let stale = latest(&mut e);
    let old = e.snapshot_llm(stale).unwrap();
    let prepared = e.snapshot_llm(stale).unwrap().prepare_if_current().unwrap();
    type_str(&mut e, "cl3");
    assert!(e.snapshot_llm(stale).is_none());
    assert!(old.prepare_if_current().is_none());
    assert!(e.install_llm(prepared).is_none());

    let request = latest(&mut e);
    let job = e.snapshot_llm(request).unwrap().prepare();
    assert_eq!(
        e.install_llm(job).unwrap().candidates[0],
        e.composition(CTX)
    );

    let prepared = e.snapshot_llm(request).unwrap().prepare();
    e.handle(ShellMsg::FocusIn {
        ctx: CTX,
        program: "password".into(),
        caps: caps::SENSITIVE,
    });
    assert!(e.snapshot_llm(request).is_none());
    assert!(e.install_llm(prepared).is_none());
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

#[test]
fn candidate_windows_stop_when_preparation_is_cancelled() {
    let mut e = engine_with(LEX_SPLIT, EngineConfig::default());
    type_str(&mut e, "su3cl3su3cl3");
    let s = &e.ctxs[&CTX];
    let parts: Vec<String> = s.segments.iter().map(|g| s.seg_text(g)).collect();
    let text = parts.concat();
    assert!(s.segments.len() > 1);
    assert!(window_edits(s, &*e.lex, &text, &parts, &|| false).is_some());

    let checks = std::cell::Cell::new(0);
    let stale = || {
        checks.set(checks.get() + 1);
        checks.get() >= 3
    };
    assert!(window_edits(s, &*e.lex, &text, &parts, &stale).is_none());
    assert_eq!(checks.get(), 3);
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
fn shift_right_accepts_the_ghost_one_word_at_a_time() {
    let mut e = engine();
    with_ghost(&mut e, "明天去吃飯", vec![2, 3]);
    assert_eq!(commits(&shift_right(&mut e)), ["你明天"]);
    assert_eq!(e.ghost(CTX).as_deref(), Some("去吃飯"));
    assert_eq!(commits(&shift_right(&mut e)), ["去"]);
    assert_eq!(e.ghost(CTX).as_deref(), Some("吃飯"));
    assert_eq!(commits(&named(&mut e, NamedKey::Right)), ["吃飯"]);
    assert_eq!(e.ghost(CTX), None);
}

#[test]
fn shift_right_without_breaks_accepts_the_whole_ghost() {
    let mut e = engine();
    with_ghost(&mut e, "明天", vec![]);
    assert_eq!(commits(&shift_right(&mut e)), ["你明天"]);
    assert_eq!(e.ghost(CTX), None);
}

#[test]
fn tab_accepts_the_whole_ghost() {
    let mut e = engine();
    with_ghost(&mut e, "明天去", vec![2]);
    assert_eq!(commits(&named(&mut e, NamedKey::Tab)), ["你明天去"]);
    assert_eq!(e.ghost(CTX), None);
}

#[test]
fn ctrl_arrow_and_tab_pass_through_when_only_a_ghost_remains() {
    for key in [NamedKey::Right, NamedKey::Tab] {
        let mut e = engine();
        with_ghost(&mut e, "明天去", vec![2]);
        assert_eq!(commits(&shift_right(&mut e)), ["你明天"]);
        let shortcut = KeyEvent {
            mods: mods::CTRL,
            ..KeyEvent::named(key)
        };
        let response = press(&mut e, shortcut);
        assert!(!response.handled);
        assert!(commits(&response).is_empty());
        assert_eq!(e.ghost(CTX), None);
    }
}

#[test]
fn shift_tab_accepts_one_word_and_tab_takes_the_rest() {
    let mut e = engine();
    with_ghost(&mut e, "明天去吃飯", vec![2]);
    let r = press(
        &mut e,
        KeyEvent {
            mods: mods::SHIFT,
            ..KeyEvent::named(NamedKey::Tab)
        },
    );
    assert_eq!(commits(&r), ["你明天"]);
    let r = named(&mut e, NamedKey::Tab);
    assert!(r.handled);
    assert_eq!(commits(&r), ["去吃飯"]);
    assert_eq!(e.ghost(CTX), None);
}

#[test]
fn tab_accepts_a_phrase_the_user_types_often() {
    let mut e = engine();
    e.set_phrases(PhraseBook::new(&["你好嗎朋友"; 3]));
    type_str(&mut e, "su3cl3");
    assert_eq!(commits(&named(&mut e, NamedKey::Tab)), ["你好嗎朋友"]);
}

#[test]
fn tab_without_a_ghost_still_reaches_the_app() {
    let mut e = engine();
    assert!(!named(&mut e, NamedKey::Tab).handled);
}

#[test]
fn typing_after_a_partial_accept_drops_the_rest_of_the_ghost() {
    let mut e = engine();
    with_ghost(&mut e, "明天去", vec![2]);
    shift_right(&mut e);
    let r = press(&mut e, KeyEvent::char('s'));
    assert!(r.handled);
    assert_eq!(e.ghost(CTX), None);
    assert!(
        r.actions
            .iter()
            .any(|a| matches!(a, Action::Preedit { .. }))
    );
    assert_eq!(e.composition(CTX), "s");
}

#[test]
fn other_keys_after_a_partial_accept_still_reach_the_app() {
    let mut e = engine();
    with_ghost(&mut e, "明天去", vec![2]);
    shift_right(&mut e);
    assert!(!named(&mut e, NamedKey::Enter).handled);
    assert_eq!(e.ghost(CTX), None);
}

#[test]
fn a_phrase_the_user_types_often_is_shown_without_asking_the_model() {
    let mut e = engine();
    e.set_phrases(PhraseBook::new(&["你好嗎朋友"; 3]));
    type_str(&mut e, "su3cl3");
    assert_eq!(e.ghost(CTX).as_deref(), Some("嗎朋友"));
    assert!(!last_job(&mut e).want_prediction);
    assert_eq!(commits(&named(&mut e, NamedKey::Right)), ["你好嗎朋友"]);
}

#[test]
fn one_plugin_phrase_can_be_accepted_with_the_model_disabled() {
    let mut e = engine();
    e.set_llm(false);
    e.set_plugin_phrases(PhraseBook::new(&["你好嗎"]));
    type_str(&mut e, "su3cl3");
    assert_eq!(e.ghost(CTX).as_deref(), Some("嗎"));
    assert!(e.take_effects().is_empty());
    assert_eq!(commits(&named(&mut e, NamedKey::Tab)), ["你好嗎"]);
}

#[test]
fn a_model_correction_updates_the_plugin_phrase() {
    let mut e = engine_with(LEX_SPLIT, EngineConfig::default());
    e.set_plugin_phrases(PhraseBook::new(&["你好世界", "妳好朋友"]));
    type_str(&mut e, "su3cl3");
    assert_eq!(e.ghost(CTX).as_deref(), Some("世界"));
    let job = last_job(&mut e);
    assert!(!job.want_prediction);
    let best = job.candidates.iter().position(|c| c == "妳好").unwrap();
    assert!(
        e.apply_llm(LlmResult {
            best: Some(best),
            ..LlmResult::empty(&job)
        })
        .is_some()
    );
    assert_eq!(e.ghost(CTX).as_deref(), Some("朋友"));
    assert_eq!(commits(&named(&mut e, NamedKey::Tab)), ["妳好朋友"]);
}

#[test]
fn ghost_not_requested_after_latin_text() {
    let mut e = engine();
    type_str(&mut e, "su3");
    type_str(&mut e, "Ab");
    assert!(!last_job(&mut e).want_prediction);
}

#[test]
fn ghost_not_requested_while_last_syllable_is_pending() {
    let mut e = engine();
    type_str(&mut e, "su3cl");
    assert!(!last_job(&mut e).want_prediction);
    type_str(&mut e, "3");
    assert!(last_job(&mut e).want_prediction);
}

#[test]
fn llm_candidates_include_single_and_joint_word_changes() {
    let mut e = engine_with(LEX_SPLIT, EngineConfig::default());
    type_str(&mut e, "su3cl3");
    assert_eq!(
        last_job(&mut e).candidates,
        ["你好", "妳好", "你郝", "妳郝"]
    );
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
fn llm_candidates_include_animal_and_object_pronouns_without_context() {
    for (keys, predicate) in [("w8 1j6ru04xk7", "不見了"), ("w8 cp3dk394", "很可愛")] {
        let mut e = engine_with(LEX_PRONOUNS, EngineConfig::default());
        type_str(&mut e, keys);
        let job = last_job(&mut e);
        assert_eq!(job.candidates[0], format!("他{predicate}"));
        for pronoun in ["她", "它", "牠"] {
            let text = format!("{pronoun}{predicate}");
            let i = job
                .candidates
                .iter()
                .position(|s| s == &text)
                .unwrap_or_else(|| panic!("missing candidate {text}"));
            assert!(job.costs[i].unwrap() > 0.0);
        }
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
fn llm_jobs_carry_rising_decoder_costs() {
    let mut e = engine_with(LEX_SPLIT, EngineConfig::default());
    type_str(&mut e, "su3cl3");
    let job = last_job(&mut e);
    let costs: Vec<f32> = job.costs.iter().map(|c| c.unwrap()).collect();
    assert_eq!(costs.len(), job.candidates.len());
    assert!(costs.windows(2).all(|w| w[0] <= w[1]));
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

#[test]
fn llm_costs_count_the_sentence_pattern() {
    let words =
        "我\tㄨㄛˇ\t900\n幫\tㄅㄤ\t500\n撥\tㄅㄛ\t90\n剝\tㄅㄛ\t60\n蒜頭\tㄙㄨㄢˋ ㄊㄡˊ\t50\n";
    let cost = |grammar: bool| {
        let base = EngineConfig::default();
        let decode = DecodeConfig {
            grammar,
            ..base.decode.clone()
        };
        let mut e = engine_with(words, EngineConfig { decode, ..base });
        type_str(&mut e, "1; ji31i nj04w.6");
        let job = last_job(&mut e);
        let of = |text: &str| {
            let i = job.candidates.iter().position(|c| c == text);
            job.costs[i.unwrap_or_else(|| panic!("{text}: {:?}", job.candidates))].unwrap()
        };
        of("幫我撥蒜頭") - of("幫我剝蒜頭")
    };
    assert!(cost(false) < 0.0);
    assert!(cost(true) > 5.0);
}

const LEX_CROWD: &str = "舊址\tㄐㄧㄡˋ ㄓˇ\t50\n就\tㄐㄧㄡˋ\t10\n舊\tㄐㄧㄡˋ\t5\n只\tㄓˇ\t10\n址\tㄓˇ\t1\n計\tㄐㄧˋ\t10\n技\tㄐㄧˋ\t10\n際\tㄐㄧˋ\t10\n記\tㄐㄧˋ\t10\n紀\tㄐㄧˋ\t10\n季\tㄐㄧˋ\t10\n寄\tㄐㄧˋ\t10\n劑\tㄐㄧˋ\t10\n";

#[test]
fn a_word_split_into_characters_reaches_the_model_past_tied_endings() {
    let mut e = engine_with(LEX_CROWD, EngineConfig::default());
    type_str(&mut e, "ru.453ru4");
    let job = last_job(&mut e);
    let ending = job.candidates[0].chars().last().unwrap();
    assert!(job.candidates[0].starts_with("舊址"));
    assert!(
        job.candidates.iter().any(|c| *c == format!("就只{ending}")),
        "{:?}",
        job.candidates
    );
}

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

#[test]
fn llm_budget_keeps_a_cheaper_intact_homophone() {
    let words = concat!(
        "履行\tㄌㄩˇ ㄒㄧㄥˊ\t20\n",
        "旅\tㄌㄩˇ\t100\n",
        "履\tㄌㄩˇ\t100\n",
        "型\tㄒㄧㄥˊ\t100\n",
        "行\tㄒㄧㄥˊ\t100\n",
    );
    for freq in [8.0, 5.0] {
        let mut e = engine_with(
            &format!("{words}旅型\tㄌㄩˇ ㄒㄧㄥˊ\t{freq}\n"),
            EngineConfig {
                preedit_chars: 0,
                ..Default::default()
            },
        );
        type_str(&mut e, &"xm3vu/6".repeat(6));
        let job = last_job(&mut e);
        assert_eq!(job.candidates[0], "履行".repeat(6));
        assert_eq!(job.candidates[1], format!("旅型{}", "履行".repeat(5)));
        assert!((job.costs[1].unwrap() - (20.0_f32 / freq).ln()).abs() < 1e-5);
    }
}

#[test]
fn an_accepted_edit_is_refined_a_bounded_number_of_times() {
    let mut e = engine_with(LEX_CROWD, EngineConfig::default());
    type_str(&mut e, "ru.453ru4");
    let mut job = last_job(&mut e);
    for _ in 0..REFINE_ROUNDS {
        let best = job.candidates.iter().position(|c| c != &job.candidates[0]);
        assert!(
            e.apply_llm(LlmResult {
                best,
                ..LlmResult::empty(&job)
            })
            .is_some()
        );
        job = last_job(&mut e);
        assert_eq!(job.candidates[0], e.composition(CTX));
    }
    let best = job.candidates.iter().position(|c| c != &job.candidates[0]);
    assert!(
        e.apply_llm(LlmResult {
            best,
            ..LlmResult::empty(&job)
        })
        .is_some()
    );
    assert!(
        !e.take_effects().iter().any(|f| matches!(f, Effect::Llm(_))),
        "修正輪數應有上限"
    );
}

#[test]
fn a_new_key_resets_the_refinement_rounds() {
    let mut e = engine_with(LEX_CROWD, EngineConfig::default());
    type_str(&mut e, "ru.453");
    for _ in 0..REFINE_ROUNDS {
        let job = last_job(&mut e);
        let best = job.candidates.iter().position(|c| c != &job.candidates[0]);
        e.apply_llm(LlmResult {
            best,
            ..LlmResult::empty(&job)
        });
    }
    type_str(&mut e, "ru4");
    let job = last_job(&mut e);
    let best = job.candidates.iter().position(|c| c != &job.candidates[0]);
    assert!(
        e.apply_llm(LlmResult {
            best,
            ..LlmResult::empty(&job)
        })
        .is_some()
    );
    assert!(e.take_effects().iter().any(|f| matches!(f, Effect::Llm(_))));
}

#[test]
fn llm_candidates_respect_limit() {
    let mut e = engine_with(
        LEX_SPLIT,
        EngineConfig {
            max_llm_candidates: 2,
            ..EngineConfig::default()
        },
    );
    type_str(&mut e, "su3cl3");
    assert_eq!(last_job(&mut e).candidates, ["你好", "妳好"]);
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
fn down_on_an_english_word_lists_corrections_and_completions() {
    let mut e = engine_en();
    type_str(&mut e, "teh");
    let r = named(&mut e, NamedKey::Down);
    assert_eq!(candidate_items(&r), ["teh", "the", "tea"]);
}

#[test]
fn down_on_a_pending_syllable_also_offers_english_completions() {
    let mut e = engine_en();
    type_str(&mut e, "hel");
    let r = named(&mut e, NamedKey::Down);
    let items = candidate_items(&r);
    assert_eq!(items[..2], ["help", "hello"]);
    assert!(items.len() > 2, "中文候選應排在英文後面：{items:?}");
    press(&mut e, KeyEvent::char('2'));
    assert_eq!(e.composition(CTX), "hello");
    assert_eq!(segment_texts(&e), ["hello"]);
}

#[test]
fn choosing_an_english_candidate_replaces_the_word_without_recording_it() {
    let mut e = engine_en();
    type_str(&mut e, "teh");
    named(&mut e, NamedKey::Down);
    e.take_effects();
    press(&mut e, KeyEvent::char('2'));
    assert_eq!(e.composition(CTX), "the");
    assert!(
        !e.take_effects()
            .iter()
            .any(|f| matches!(f, Effect::CandidateChosen { .. }))
    );
    type_str(&mut e, " go");
    assert_eq!(e.composition(CTX), "the go");
}

#[test]
fn english_candidates_include_completions_forms_and_keep_case() {
    let mut e = engine_en();
    type_str(&mut e, "Teh");
    let r = named(&mut e, NamedKey::Down);
    assert_eq!(candidate_items(&r), ["Teh", "The", "Tea"]);
    named(&mut e, NamedKey::Escape);
    named(&mut e, NamedKey::Escape);
    type_str(&mut e, "went");
    let r = named(&mut e, NamedKey::Down);
    assert_eq!(candidate_items(&r), ["went", "go"]);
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
fn known_context_primes_the_model_when_nothing_is_being_typed() {
    let mut e = engine();
    e.take_effects();
    surrounding(&mut e, "你好");
    let job = last_job(&mut e);
    assert!(job.is_priming());
    assert_eq!(job.context, "你好");

    surrounding(&mut e, "你好");
    assert!(e.take_effects().is_empty());

    type_str(&mut e, "su3");
    let old = last_job(&mut e);
    surrounding(&mut e, "你好嗎");
    assert!(
        e.apply_llm(LlmResult {
            ghost: Some("！".into()),
            ..LlmResult::empty(&old)
        })
        .is_none()
    );
    let new = last_job(&mut e);
    assert!(!new.is_priming());
    assert_eq!(new.context, "你好嗎");
    surrounding(&mut e, "你好嗎");
    assert!(e.take_effects().is_empty());
}

#[test]
fn first_surrounding_after_commit_primes_once_even_when_context_matches() {
    let mut e = engine();
    surrounding(&mut e, "前文");
    type_str(&mut e, "su3");
    named(&mut e, NamedKey::Enter);
    e.take_effects();

    surrounding(&mut e, "前文你");
    let job = last_job(&mut e);
    assert!(job.is_priming());
    assert_eq!(job.context, "前文你");

    surrounding(&mut e, "前文你");
    assert!(e.take_effects().is_empty());
}

#[test]
fn invalidating_surrounding_discards_inflight_predictions_and_keeps_input() {
    let mut e = engine();
    surrounding(&mut e, "前一段");
    type_str(&mut e, "su3");
    let old = last_job(&mut e);
    assert_eq!(old.context, "前一段");
    surrounding(&mut e, "");
    let fresh = last_job(&mut e);
    assert!(fresh.context.is_empty());
    assert_eq!(e.composition(CTX), "你");
    assert!(
        e.apply_llm(LlmResult {
            ghost: Some("舊預測".into()),
            ..LlmResult::empty(&old)
        })
        .is_none()
    );
}

#[test]
fn priming_is_skipped_without_context_a_model_or_for_private_fields() {
    let mut e = engine();
    e.take_effects();
    focus(&mut e, 0);
    assert!(e.take_effects().is_empty());

    let off = EngineConfig {
        enable_llm: false,
        ..EngineConfig::default()
    };
    let mut e = engine_with(LEX, off);
    e.take_effects();
    surrounding(&mut e, "你好");
    assert!(e.take_effects().is_empty());

    let mut e = engine();
    focus(&mut e, caps::PASSWORD);
    e.take_effects();
    surrounding(&mut e, "你好");
    assert!(e.take_effects().is_empty());
}

#[test]
fn committed_context_starts_a_sentence() {
    let mut e = engine_en();
    e.handle(ShellMsg::Surrounding {
        ctx: CTX,
        text: "Done. ".into(),
        cursor: 6,
    });
    type_str(&mut e, "the");
    assert_eq!(e.composition(CTX), "The");
}

#[test]
fn llm_can_switch_a_finished_english_word_and_backspace_reverts_it() {
    let mut e = engine_en();
    type_str(&mut e, "went the");
    let job = last_job(&mut e);
    let best = job.candidates.iter().position(|c| c == "go the");
    assert!(best.is_some(), "應有 go 的候選：{:?}", job.candidates);
    let res = LlmResult {
        best,
        ..LlmResult::empty(&job)
    };
    assert!(e.apply_llm(res).is_some());
    assert_eq!(e.composition(CTX), "go the");
    assert!(e.ctxs[&CTX].segments[0].auto_corrected);
    named(&mut e, NamedKey::Backspace);
    assert_eq!(e.composition(CTX), "went the");
}

#[test]
fn the_word_being_typed_is_not_sent_for_english_variants() {
    let mut e = engine_en();
    type_str(&mut e, "the went");
    let job = last_job(&mut e);
    assert!(
        !job.candidates.iter().any(|c| c.ends_with("go")),
        "{:?}",
        job.candidates
    );
}

#[test]
fn down_in_the_middle_picks_the_english_word_after_the_cursor() {
    let mut e = engine_en();
    type_str(&mut e, "teh su3");
    named(&mut e, NamedKey::Home);
    let r = named(&mut e, NamedKey::Down);
    assert_eq!(candidate_items(&r), ["teh", "the", "tea"]);
}

#[test]
fn down_before_a_space_falls_back_to_the_word_before_the_cursor() {
    let mut e = engine_en();
    type_str(&mut e, "teh su3");
    named(&mut e, NamedKey::Home);
    for _ in 0..3 {
        named(&mut e, NamedKey::Right);
    }
    let r = named(&mut e, NamedKey::Down);
    assert_eq!(candidate_items(&r), ["teh", "the", "tea"]);
}

#[test]
fn down_in_the_middle_picks_the_chinese_after_the_cursor() {
    let mut e = engine_en();
    type_str(&mut e, "teh su3");
    named(&mut e, NamedKey::Home);
    for _ in 0..4 {
        named(&mut e, NamedKey::Right);
    }
    let r = named(&mut e, NamedKey::Down);
    assert_eq!(candidate_items(&r)[0], "你");
}

#[test]
fn chinese_candidates_win_when_the_cursor_ends_a_syllable() {
    let mut e = engine_en();
    type_str(&mut e, "su3");
    let r = named(&mut e, NamedKey::Down);
    assert_eq!(candidate_items(&r)[0], "你");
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

#[test]
fn candidate_window_lists_chars_and_words_ending_or_starting_at_the_cursor() {
    let mut e = engine_with(LEX_WORD, EngineConfig::default());
    type_str(&mut e, "wu0 fu4");
    assert_eq!(segment_texts(&e), ["天氣"]);
    let r = named(&mut e, NamedKey::Down);
    assert_eq!(candidate_items(&r), ["天氣", "氣", "器", "ㄑㄧˋ"]);
    named(&mut e, NamedKey::Escape);
    named(&mut e, NamedKey::Left);
    let r = named(&mut e, NamedKey::Down);
    assert_eq!(candidate_items(&r), ["天氣", "氣", "器", "ㄑㄧˋ"]);
    named(&mut e, NamedKey::Escape);
    named(&mut e, NamedKey::Home);
    let r = named(&mut e, NamedKey::Down);
    assert_eq!(candidate_items(&r), ["天氣", "天", "添", "ㄊㄧㄢ"]);
}

#[test]
fn raw_architecture_name_is_selectable_without_replacing_normal_zhuyin() {
    let mut e = engine_with("啦\tㄌㄚˊ\t100\n", EngineConfig::default());
    type_str(&mut e, "x86");
    assert_eq!(e.composition(CTX), "啦");
    choose(&mut e, "x86");
    assert_eq!(commits(&named(&mut e, NamedKey::Enter)), ["x86"]);
}

#[test]
fn a_whole_word_can_be_replaced_from_an_internal_cursor() {
    let mut e = engine_with(LEX_JIA_PICK, EngineConfig::default());
    type_str(&mut e, "ru8 rm4");
    assert_eq!(e.composition(CTX), "家具");
    named(&mut e, NamedKey::Left);
    let opened = named(&mut e, NamedKey::Down);
    assert_eq!(&candidate_items(&opened)[..3], ["家具", "加具", "加劇"]);
    press(&mut e, KeyEvent::char('3'));
    assert_eq!(e.composition(CTX), "加劇");
}

#[test]
fn candidate_highlight_covers_only_the_text_it_replaces() {
    let mut e = engine_with(LEX_WORD, EngineConfig::default());
    type_str(&mut e, "wu0 fu4");
    let check = |r: &Response, expected_cursor, expected: &[(&str, u32)]| {
        let (segments, cursor) = r
            .actions
            .iter()
            .find_map(|a| match a {
                Action::Preedit { segments, cursor } => Some((segments, *cursor)),
                _ => None,
            })
            .expect("沒有預編輯");
        assert_eq!(cursor, expected_cursor);
        let actual: Vec<_> = segments
            .iter()
            .map(|s| (s.text.as_str(), s.style))
            .collect();
        assert_eq!(actual, expected);
    };
    let plain = style::UNDERLINE;
    let highlight = plain | style::HIGHLIGHT;
    check(&named(&mut e, NamedKey::Down), 6, &[("天氣", highlight)]);
    check(
        &named(&mut e, NamedKey::Down),
        6,
        &[("天", plain), ("氣", highlight)],
    );
    named(&mut e, NamedKey::Escape);
    named(&mut e, NamedKey::Home);
    check(&named(&mut e, NamedKey::Down), 0, &[("天氣", highlight)]);
    check(
        &named(&mut e, NamedKey::Down),
        0,
        &[("天", highlight), ("氣", plain)],
    );
}

#[test]
fn down_can_select_a_whole_word_at_the_end() {
    let mut e = engine_with(LEX_JIA_PICK, EngineConfig::default());
    type_str(&mut e, "ru8 rm4");
    let menu = named(&mut e, NamedKey::Down);
    assert_eq!(
        candidate_items(&menu),
        ["家具", "加具", "加劇", "具", "劇", "ㄐㄩˋ"]
    );
    press(&mut e, KeyEvent::char('3'));
    assert_eq!(e.composition(CTX), "加劇");
    assert!(e.ctxs[&CTX].at_end());
    let effects = e.take_effects();
    assert!(effects.iter().any(|f| matches!(
        f,
        Effect::CandidateChosen { zhuyin, chosen, .. } if zhuyin == "ㄐㄧㄚ ㄐㄩˋ" && chosen == "加劇"
    )));

    named(&mut e, NamedKey::Down);
    press(&mut e, KeyEvent::char('2'));
    assert_eq!(e.composition(CTX), "加具");
}

#[test]
fn a_long_list_of_homophones_keeps_words_on_the_first_page() {
    let mut lexicon = LEX_JIA_PICK.to_string();
    for c in "局菊桔拘居駒舉矩咀巨句聚距鉅鋸".chars() {
        lexicon.push_str(&format!("{c}\tㄐㄩˋ\t1\n"));
    }
    let cfg = EngineConfig::default();
    let page_size = cfg.page_size;
    let mut e = engine_with(&lexicon, cfg);
    type_str(&mut e, "ru8 rm4");
    let items = candidate_items(&named(&mut e, NamedKey::Down));
    assert!(items.len() > page_size);
    let first_page = &items[..page_size];
    assert!(first_page.iter().any(|c| c == "加劇"));
    assert!(first_page.iter().any(|c| c == "劇"));
    assert_eq!(items.last().map(String::as_str), Some("ㄐㄩˋ"));
}

#[test]
fn a_three_character_pick_in_the_middle_leaves_the_suffix_editable() {
    let lexicon =
        format!("{LEX_JIA_PICK}{LEX_SPLIT}化\tㄏㄨㄚˋ\t100\n加劇化\tㄐㄧㄚ ㄐㄩˋ ㄏㄨㄚˋ\t400\n");
    let mut e = engine_with(&lexicon, EngineConfig::default());
    type_str(&mut e, "ru8 rm4cj84su3");
    named(&mut e, NamedKey::Home);
    let menu = named(&mut e, NamedKey::Down);
    assert_eq!(
        candidate_items(&menu),
        ["加劇化", "家具", "加具", "加劇", "家", "加", "ㄐㄧㄚ"]
    );
    press(&mut e, KeyEvent::char('1'));

    assert_eq!(e.composition(CTX), "加劇化你");
    assert_eq!(e.ctxs[&CTX].cursor, e.ctxs[&CTX].stops[3]);
    let job = last_job(&mut e);
    assert!(job.candidates.iter().all(|c| c.starts_with("加劇化")));
    let best = job.candidates.iter().position(|c| c == "加劇化妳").unwrap();
    assert!(
        e.apply_llm(LlmResult {
            best: Some(best),
            ..LlmResult::empty(&job)
        })
        .is_some()
    );
    assert_eq!(e.composition(CTX), "加劇化妳");
}

#[test]
fn the_zhuyin_itself_can_be_picked_and_is_kept_out_of_history() {
    let mut e = engine_with(LEX_WORD, EngineConfig::default());
    type_str(&mut e, "wu0 fu4");
    named(&mut e, NamedKey::Down);
    type_str(&mut e, "4");
    assert_eq!(e.composition(CTX), "天ㄑㄧˋ");
    let r = named(&mut e, NamedKey::Enter);
    assert_eq!(commits(&r), ["天ㄑㄧˋ"]);
    let effects = e.take_effects();
    assert!(
        !effects
            .iter()
            .any(|f| matches!(f, Effect::CandidateChosen { .. }))
    );
    let words = effects.iter().find_map(|f| match f {
        Effect::Committed { words, .. } => Some(words.clone()),
        _ => None,
    });
    assert_eq!(words, Some(vec!["天".to_string()]));
    assert!(e.ctxs[&CTX].learned_words(&*lex(LEX_WORD)).is_empty());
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

#[test]
fn candidates_follow_the_word_before_them() {
    let mut e = bigram_engine(&[("他", "在")]);
    type_str(&mut e, "w8 y94");
    let r = named(&mut e, NamedKey::Down);
    assert_eq!(candidate_items(&r)[..2], ["在", "再"]);

    let mut plain = bigram_engine(&[]);
    type_str(&mut plain, "w8 y94");
    let r = named(&mut plain, NamedKey::Down);
    assert_eq!(candidate_items(&r)[..2], ["再", "在"]);
}

#[test]
fn candidates_follow_the_word_after_them() {
    let mut e = bigram_engine(&[("建", "他")]);
    type_str(&mut e, "ru04w8 ");
    named(&mut e, NamedKey::Home);
    let r = named(&mut e, NamedKey::Down);
    assert_eq!(candidate_items(&r)[..2], ["建", "見"]);
}

#[test]
fn candidates_keep_context_inside_the_current_word() {
    let tsv = concat!(
        "再\tㄗㄞˋ\t500\n在\tㄗㄞˋ\t90\n他\tㄊㄚ\t100\n",
        "見\tㄐㄧㄢˋ\t500\n建\tㄐㄧㄢˋ\t90\n",
        "建他\tㄐㄧㄢˋ ㄊㄚ\t10000\n他在\tㄊㄚ ㄗㄞˋ\t10000\n",
    );
    let mut e = bigram_engine_with(tsv, &[("建", "他")]);
    type_str(&mut e, "ru04w8 ");
    assert_eq!(segment_texts(&e), ["建他"]);
    named(&mut e, NamedKey::Home);
    assert_eq!(
        candidate_items(&named(&mut e, NamedKey::Down))[1..3],
        ["建", "見"]
    );

    let mut e = bigram_engine_with(tsv, &[("他", "在")]);
    type_str(&mut e, "w8 y94");
    assert_eq!(segment_texts(&e), ["他在"]);
    assert_eq!(
        candidate_items(&named(&mut e, NamedKey::Down))[1..3],
        ["在", "再"]
    );
}

const LEX_NAMES: &str = "揚\tㄧㄤˊ\t90\n楊\tㄧㄤˊ\t60\n洋\tㄧㄤˊ\t50\n他\tㄊㄚ\t90\n她\tㄊㄚ\t30\n";

#[test]
fn candidates_use_the_same_grammar_context_as_the_preedit() {
    let tsv = concat!(
        "差\tㄔㄞ\t500\n拆\tㄔㄞ\t90\n更\tㄍㄥˋ\t100\n",
        "細\tㄒㄧˋ\t100\n一點\tㄧ ㄉㄧㄢˇ\t100\n",
    );
    let mut e = engine_with(tsv, EngineConfig::default());
    type_str(&mut e, "t9 e/4vu4u 2u03");
    assert_eq!(e.composition(CTX), "拆更細一點");
    named(&mut e, NamedKey::Home);
    assert_eq!(
        candidate_items(&named(&mut e, NamedKey::Down))[..2],
        ["拆", "差"]
    );
}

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

#[test]
fn dismissing_candidates_applies_a_surrounding_change_and_keeps_prior_picks() {
    let mut e = bigram_engine(&[("他", "在")]);
    surrounding(&mut e, "他");
    type_str(&mut e, "y94ru04");
    assert_eq!(e.composition(CTX), "在見");
    choose(&mut e, "建");
    named(&mut e, NamedKey::Home);
    named(&mut e, NamedKey::Down);
    let highlighted = named(&mut e, NamedKey::Down);
    let update = e.handle(ShellMsg::Surrounding {
        ctx: CTX,
        text: String::new(),
        cursor: 0,
    });
    let candidate_action = |response: Response| {
        response
            .actions
            .into_iter()
            .find(|a| matches!(a, Action::Candidates { .. }))
            .unwrap()
    };
    assert_eq!(candidate_action(update), candidate_action(highlighted));
    assert_eq!(e.composition(CTX), "在建");
    named(&mut e, NamedKey::Escape);
    assert_eq!(commits(&named(&mut e, NamedKey::Enter)), ["再建"]);
}

#[test]
fn editing_one_char_only_locks_the_selected_syllable() {
    let mut e = engine_with(LEX_WORD, EngineConfig::default());
    type_str(&mut e, "wu0 fu4");
    named(&mut e, NamedKey::Home);
    named(&mut e, NamedKey::Down);
    press(&mut e, KeyEvent::char('3'));
    assert_eq!(segment_texts(&e), ["添", "氣"]);
    assert!(e.ctxs[&CTX].segments[0].locked);
    assert!(!e.ctxs[&CTX].segments[1].locked);
    assert_eq!(e.ctxs[&CTX].cursor, e.ctxs[&CTX].stops[1]);

    named(&mut e, NamedKey::End);
    named(&mut e, NamedKey::Down);
    press(&mut e, KeyEvent::char('3'));
    assert_eq!(segment_texts(&e), ["添", "器"]);
    assert!(e.take_effects().iter().any(|f| matches!(
        f,
        Effect::CandidateChosen { zhuyin, chosen, .. } if zhuyin == "ㄑㄧˋ" && chosen == "器"
    )));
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

#[test]
fn choosing_characters_that_form_a_new_word_learns_it() {
    let mut e = engine_with(LEX_WORD, EngineConfig::default());
    type_str(&mut e, "wu0 fu4");
    named(&mut e, NamedKey::Home);
    named(&mut e, NamedKey::Down);
    press(&mut e, KeyEvent::char('3'));
    named(&mut e, NamedKey::Down);
    press(&mut e, KeyEvent::char('1'));
    e.take_effects();
    named(&mut e, NamedKey::Enter);
    assert_eq!(
        learned(&mut e),
        [("ㄊㄧㄢ ㄑㄧˋ".to_string(), "添氣".to_string())]
    );
}

#[test]
fn known_words_and_untouched_text_are_not_learned() {
    let mut e = engine_with(LEX_WORD, EngineConfig::default());
    type_str(&mut e, "wu0 fu4");
    named(&mut e, NamedKey::Enter);
    assert!(learned(&mut e).is_empty());
    type_str(&mut e, "wu0 fu4");
    named(&mut e, NamedKey::Down);
    press(&mut e, KeyEvent::char('1'));
    named(&mut e, NamedKey::Enter);
    assert!(learned(&mut e).is_empty());
}

#[test]
fn a_committed_correction_remembers_the_phrase_and_its_exact_reading() {
    let base = MemLexicon::from_tsv(LEX_JIA_PICK).unwrap();
    let mut e = engine_with(LEX_JIA_PICK, EngineConfig::default());
    type_str(&mut e, "ru8 rm4");
    named(&mut e, NamedKey::Home);
    choose(&mut e, "加");
    assert_eq!(e.composition(CTX), "加具");
    assert!(learned(&mut e).is_empty());
    assert_eq!(commits(&named(&mut e, NamedKey::Enter)), ["加具"]);
    let remembered = learned(&mut e);
    assert_eq!(remembered, [("ㄐㄧㄚ ㄐㄩˋ".into(), "加具".into())]);
    let words: Vec<_> = remembered.into_iter().map(|(y, t)| (y, t, 1)).collect();
    e.set_lexicon(Arc::new(
        base.with_user_words(&words).with_exact_tones(true),
    ));
    type_str(&mut e, "ru8 rm4");
    assert_eq!(e.composition(CTX), "加具");
    assert_eq!(last_job(&mut e).candidates, ["加具"]);
    assert_eq!(commits(&named(&mut e, NamedKey::Enter)), ["加具"]);
    assert!(learned(&mut e).is_empty());
    surrounding(&mut e, "");
    type_str(&mut e, "ru8 ");
    assert_eq!(e.composition(CTX), "家");
}

#[test]
fn a_cancelled_correction_does_not_teach_a_phrase() {
    let mut e = engine_with(LEX_JIA_PICK, EngineConfig::default());
    type_str(&mut e, "ru8 rm4");
    named(&mut e, NamedKey::Home);
    choose(&mut e, "加");
    named(&mut e, NamedKey::Escape);
    type_str(&mut e, "ru8 rm4");
    assert_eq!(commits(&named(&mut e, NamedKey::Enter)), ["家具"]);
    assert!(learned(&mut e).is_empty());
}

#[test]
fn choosing_a_candidate_moves_cursor_past_the_word() {
    let mut e = engine_with(LEX_SPLIT, EngineConfig::default());
    type_str(&mut e, "su3cl3");
    named(&mut e, NamedKey::Left);
    named(&mut e, NamedKey::Down);
    press(&mut e, KeyEvent::char('2'));
    assert_eq!(e.composition(CTX), "你郝");
    assert_eq!(e.ctxs[&CTX].cursor, e.ctxs[&CTX].raw.len());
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

#[test]
fn large_word_candidate_lists_cross_the_protocol_window() {
    let cfg = EngineConfig {
        page_size: 7,
        ..EngineConfig::default()
    };
    let window = ime_protocol::MAX_ITEMS / cfg.page_size * cfg.page_size;
    let mut e = engine_with(LEX_WORD, cfg);
    type_str(&mut e, "wu0 ");
    e.ctxs.get_mut(&CTX).unwrap().cand = Some(CandMode {
        palette: None,
        items: (0..window + 2)
            .map(|i| Candidate {
                text: format!("字{i}"),
                raw: 0..4,
                syllables: 1,
                cost: 0.0,
            })
            .collect(),
        selected: window - 2,
    });
    let before = named(&mut e, NamedKey::Down);
    assert_eq!(candidate_items(&before).len(), window);
    assert_eq!(candidate_selected(&before) as usize, window - 1);
    assert!(
        ime_protocol::Frame::Response {
            id: 0,
            resp: before
        }
        .encode()
        .is_ok()
    );

    let after = named(&mut e, NamedKey::PageDown);
    assert_eq!(
        candidate_items(&after),
        [format!("字{window}"), format!("字{}", window + 1)]
    );
    assert_eq!(candidate_selected(&after), 0);
    press(&mut e, KeyEvent::char('2'));
    assert_eq!(e.composition(CTX), format!("字{}", window + 1));
}

#[test]
fn candidate_navigation_stays_on_the_last_partial_page() {
    let mut e = engine_with(LEX_WORD, EngineConfig::default());
    type_str(&mut e, "wu0 fu4");
    named(&mut e, NamedKey::Down);
    let items: Vec<Candidate> = (0..20)
        .map(|i| Candidate {
            text: format!("字{i}"),
            raw: 0..2,
            syllables: 1,
            cost: 0.0,
        })
        .collect();
    e.ctxs.get_mut(&CTX).unwrap().cand = Some(CandMode {
        palette: None,
        items,
        selected: 4,
    });
    let r = named(&mut e, NamedKey::Right);
    assert_eq!(candidate_selected(&r), 9);
    let r = named(&mut e, NamedKey::Right);
    assert_eq!(candidate_selected(&r), 18);
    let r = named(&mut e, NamedKey::Right);
    assert_eq!(candidate_selected(&r), 18);
    let r = named(&mut e, NamedKey::PageDown);
    assert_eq!(candidate_selected(&r), 18);
    let r = named(&mut e, NamedKey::PageUp);
    assert_eq!(candidate_selected(&r), 9);
    let r = named(&mut e, NamedKey::PageDown);
    assert_eq!(candidate_selected(&r), 18);
    let r = named(&mut e, NamedKey::Left);
    assert_eq!(candidate_selected(&r), 9);
    let r = named(&mut e, NamedKey::Left);
    assert_eq!(candidate_selected(&r), 0);
    let r = named(&mut e, NamedKey::Left);
    assert_eq!(candidate_selected(&r), 0);
    assert_eq!(e.ctxs[&CTX].cursor, e.ctxs[&CTX].raw.len());
}

#[test]
fn candidate_number_keys_only_select_visible_items() {
    let mut e = engine_with(
        LEX_WORD,
        EngineConfig {
            page_size: 2,
            ..EngineConfig::default()
        },
    );
    type_str(&mut e, "wu0 ");
    named(&mut e, NamedKey::Down);
    e.ctxs.get_mut(&CTX).unwrap().cand = Some(CandMode {
        palette: None,
        items: ["天", "添", "吞"]
            .into_iter()
            .map(|text| Candidate {
                text: text.into(),
                raw: 0..4,
                syllables: 1,
                cost: 0.0,
            })
            .collect(),
        selected: 0,
    });
    press(&mut e, KeyEvent::char('3'));
    assert!(e.ctxs[&CTX].cand.is_some());
    named(&mut e, NamedKey::PageDown);
    press(&mut e, KeyEvent::char('2'));
    assert!(e.ctxs[&CTX].cand.is_some());
    press(&mut e, KeyEvent::char('1'));
    assert!(e.ctxs[&CTX].cand.is_none());
    assert_eq!(commits(&named(&mut e, NamedKey::Enter)), ["吞"]);
}

#[test]
fn candidate_page_size_changes_on_focus() {
    let mut e = engine_with(LEX_JIA_PICK, EngineConfig::default());
    type_str(&mut e, "ru8 rm4");
    let menu = named(&mut e, NamedKey::Down);
    let candidates = candidate_items(&menu);
    assert_eq!(candidate_selected(&menu), 0);

    e.set_page_size(1);
    e.handle(ShellMsg::FocusIn {
        ctx: CTX + 1,
        program: "another-editor".into(),
        caps: 0,
    });
    assert_eq!(candidate_selected(&named(&mut e, NamedKey::PageDown)), 0);

    focus(&mut e, 0);
    assert_eq!(candidate_selected(&named(&mut e, NamedKey::PageDown)), 1);
    press(&mut e, KeyEvent::char('1'));
    assert_eq!(e.composition(CTX), candidates[1]);
}

#[test]
fn candidate_page_size_stays_within_the_number_keys() {
    let mut e = engine_with(
        LEX_WORD,
        EngineConfig {
            page_size: 0,
            ..EngineConfig::default()
        },
    );
    assert_eq!(e.ctxs[&CTX].page_size, 1);
    e.set_page_size(usize::MAX);
    focus(&mut e, 0);
    assert_eq!(e.ctxs[&CTX].page_size, 9);
}

#[test]
fn llm_can_change_several_words_and_backspace_reverts_all() {
    let mut e = engine_with(LEX_SPLIT, EngineConfig::default());
    type_str(&mut e, "su3cl3");
    for want in ["妳好", "妳郝"] {
        let job = last_job(&mut e);
        let best = job.candidates.iter().position(|c| c == want);
        assert!(best.is_some(), "候選應包含 {want}：{:?}", job.candidates);
        assert!(
            e.apply_llm(LlmResult {
                best,
                ..LlmResult::empty(&job)
            })
            .is_some()
        );
    }
    assert_eq!(e.composition(CTX), "妳郝");

    named(&mut e, NamedKey::Backspace);
    assert_eq!(e.composition(CTX), "你好");
    assert!(e.take_effects().iter().any(|f| matches!(
        f,
        Effect::AutoCorrectionReverted { from, to, .. } if from == "妳郝" && to == "你好"
    )));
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

#[test]
fn llm_edit_on_a_lone_syllable_does_not_pin_a_longer_word() {
    let mut e = engine_with(LEX_CHONG, EngineConfig::default());
    type_str(&mut e, "tj/6");
    pick_auto(&mut e, "崇");
    type_str(&mut e, "vup ");
    assert_eq!(e.composition(CTX), "重新");
}

#[test]
fn llm_edit_survives_when_the_word_is_not_absorbed() {
    let lex = LEX_CHONG.replace("重新\tㄔㄨㄥˊ ㄒㄧㄣ\t3000\n", "");
    let mut e = engine_with(&lex, EngineConfig::default());
    type_str(&mut e, "tj/6");
    pick_auto(&mut e, "崇");
    type_str(&mut e, "vup ");
    assert!(
        e.composition(CTX).starts_with('崇'),
        "{}",
        e.composition(CTX)
    );
}

const LEX_JIA: &str = "家\tㄐㄧㄚ\t20\n加\tㄐㄧㄚ\t10\n劇\tㄐㄩˋ\t10\n具\tㄐㄩˋ\t10\n\
                       家具\tㄐㄧㄚ ㄐㄩˋ\t50\n加劇\tㄐㄧㄚ ㄐㄩˋ\t40\n";

#[test]
fn llm_edit_survives_when_the_longer_word_is_about_as_likely() {
    let mut e = engine_with(LEX_JIA, EngineConfig::default());
    type_str(&mut e, "ru8 ");
    pick_auto(&mut e, "加");
    type_str(&mut e, "rm4");
    assert_eq!(e.composition(CTX), "加劇");
}

#[test]
fn picking_a_suffix_keeps_the_model_corrected_prefix() {
    let mut e = engine_with(LEX_JIA, EngineConfig::default());
    type_str(&mut e, "ru8 rm4");
    pick_auto(&mut e, "加劇");

    choose(&mut e, "具");
    assert_eq!(e.composition(CTX), "加具");

    pick_auto(&mut e, "家具");
    named(&mut e, NamedKey::Backspace);
    assert_eq!(e.composition(CTX), "加具");
}

#[test]
fn llm_edit_survives_when_many_homophones_crowd_the_alternatives() {
    let ji: String = "計技際記紀季繼寄祭濟劑既忌覬冀驥績跡寂薊"
        .chars()
        .map(|c| format!("{c}\tㄐㄧˋ\t50\n"))
        .collect();
    let lex = format!(
        "都\tㄉㄡ\t200\n兜\tㄉㄡ\t10\n懶\tㄌㄢˇ\t100\n攬\tㄌㄢˇ\t120\n兜攬\tㄉㄡ ㄌㄢˇ\t150\n{ji}"
    );
    let mut e = engine_with(&lex, EngineConfig::default());
    type_str(&mut e, "2. x03ru");
    pick_while_typing(&mut e, "都懶", "都懶ru");
    type_str(&mut e, "4");
    assert!(
        e.composition(CTX).starts_with("都懶"),
        "{}",
        e.composition(CTX)
    );
}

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
fn llm_candidates_keep_locked_words() {
    let mut e = engine_with(LEX_SPLIT, EngineConfig::default());
    type_str(&mut e, "su3");
    named(&mut e, NamedKey::Down);
    press(&mut e, KeyEvent::char('2'));
    type_str(&mut e, "cl3");
    assert_eq!(last_job(&mut e).candidates, ["妳好", "妳郝"]);
}

#[test]
fn inserting_between_picks_keeps_both_picks() {
    let mut e = engine_with(LEX_WORD, EngineConfig::default());
    type_str(&mut e, "wu0 fu4");
    named(&mut e, NamedKey::Home);
    named(&mut e, NamedKey::Down);
    press(&mut e, KeyEvent::char('3'));
    named(&mut e, NamedKey::Down);
    press(&mut e, KeyEvent::char('1'));
    assert_eq!(segment_texts(&e), ["添", "氣"]);
    named(&mut e, NamedKey::Home);
    named(&mut e, NamedKey::Right);
    type_str(&mut e, "wu0 ");
    assert_eq!(e.composition(CTX), "添天氣");
    assert!(e.ctxs[&CTX].segments[0].locked);
    assert_eq!(e.ctxs[&CTX].picks[1].raw(), 8..11);
}

#[test]
fn deleting_an_unselected_character_keeps_the_pick() {
    let mut e = engine_with(LEX_WORD, EngineConfig::default());
    type_str(&mut e, "wu0 fu4");
    named(&mut e, NamedKey::Home);
    named(&mut e, NamedKey::Down);
    press(&mut e, KeyEvent::char('3'));
    named(&mut e, NamedKey::End);
    named(&mut e, NamedKey::Backspace);
    assert_eq!(e.composition(CTX), "添");
    assert!(e.ctxs[&CTX].segments[0].locked);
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

#[test]
fn commit_reports_chinese_words_without_raw_keys() {
    let mut e = engine_with(LEX_WORD, EngineConfig::default());
    type_str(&mut e, "wu0 fu4");
    press(&mut e, KeyEvent::char('A'));
    e.take_effects();
    named(&mut e, NamedKey::Enter);
    assert_eq!(committed(&mut e), [(vec!["天氣".to_string()], true)]);
}

#[test]
fn pending_and_ascii_segments_are_not_words() {
    let mut e = engine_with(LEX_SPLIT, EngineConfig::default());
    type_str(&mut e, "su3cl");
    e.take_effects();
    named(&mut e, NamedKey::Enter);
    assert_eq!(committed(&mut e), [(vec!["你".to_string()], true)]);
}

#[test]
fn terminals_are_not_recorded_or_sent_to_the_llm() {
    let mut e = engine();
    focus(&mut e, caps::TERMINAL);
    type_str(&mut e, "su3");
    assert!(!e.take_effects().iter().any(|f| matches!(f, Effect::Llm(_))));
    named(&mut e, NamedKey::Enter);
    assert_eq!(committed(&mut e), [(vec!["你".to_string()], false)]);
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

#[test]
fn password_managers_are_recognised_by_program_name() {
    let mut e = engine();
    focus_program(&mut e, "org.keepassxc.KeePassXC");
    type_str(&mut e, "su3");
    assert!(!e.take_effects().iter().any(|f| matches!(f, Effect::Llm(_))));
    named(&mut e, NamedKey::Enter);
    assert_eq!(committed(&mut e), [(vec!["你".to_string()], false)]);
}

#[test]
fn ordinary_programs_are_still_recorded() {
    let mut e = engine();
    focus_program(&mut e, "kate");
    type_str(&mut e, "su3");
    named(&mut e, NamedKey::Enter);
    assert_eq!(committed(&mut e), [(vec!["你".to_string()], true)]);
}

#[test]
fn ghost_text_is_stripped_of_control_characters() {
    let mut e = engine();
    type_str(&mut e, "su3");
    let job = last_job(&mut e);
    let res = LlmResult {
        ghost: Some("天\0氣\n\t".into()),
        ..LlmResult::empty(&job)
    };
    assert!(e.apply_llm(res).is_some());
    let r = named(&mut e, NamedKey::Right);
    assert!(r.actions.contains(&Action::Commit("你天氣".into())));

    type_str(&mut e, "su3");
    let job = last_job(&mut e);
    let res = LlmResult {
        ghost: Some("\0\n".into()),
        ..LlmResult::empty(&job)
    };
    assert!(e.apply_llm(res).is_none());
}

#[test]
fn the_model_can_be_switched_on_after_start() {
    let off = EngineConfig {
        enable_llm: false,
        ..EngineConfig::default()
    };
    let mut e = engine_with(LEX, off);
    assert!(!e.llm_enabled());
    type_str(&mut e, "su3");
    assert!(!e.take_effects().iter().any(|f| matches!(f, Effect::Llm(_))));

    e.set_llm(true);
    assert!(e.llm_enabled());
    type_str(&mut e, "su3");
    assert!(e.take_effects().iter().any(|f| matches!(f, Effect::Llm(_))));
}

#[test]
fn a_joint_model_edit_is_not_undone_piece_by_piece() {
    let src = "上\tㄕㄤˋ\t100\n上千\tㄕㄤˋ ㄑㄧㄢ\t20\n千\tㄑㄧㄢ\t10\n簽名\tㄑㄧㄢ ㄇㄧㄥˊ\t30\n名\tㄇㄧㄥˊ\t30\n";
    let base = MemLexicon::from_tsv(src)
        .unwrap()
        .with_bigrams(HashMap::from([(("上千".into(), "名".into()), 3.0)]));
    let mut e = Engine::new(
        Box::new(Dachen),
        Arc::new(base),
        Arc::new(EnglishLexicon::default()),
        EngineConfig::default(),
    );
    focus(&mut e, 0);
    type_str(&mut e, "g;4fu0 au/6");
    assert_eq!(e.composition(CTX), "上千名");
    let job = last_job(&mut e);
    let best = job.candidates.iter().position(|c| c == "上簽名");
    assert!(best.is_some(), "{:?}", job.candidates);
    assert!(
        e.apply_llm(LlmResult {
            best,
            ..LlmResult::empty(&job)
        })
        .is_some()
    );
    assert_eq!(e.composition(CTX), "上簽名");
}

const LEX_TONES: &str = "可\tㄎㄜˇ\t1000\n殼\tㄎㄜˊ\t20\n咳\tㄎㄜˊ\t10\n了\tㄌㄜ˙\t100\n";

#[test]
fn llm_candidates_keep_the_typed_tone_of_single_characters() {
    let mut e = engine_with(LEX_TONES, EngineConfig::default());
    type_str(&mut e, "dk6xk7");
    let job = last_job(&mut e);
    assert_eq!(job.candidates[0], "殼了");
    assert!(
        job.candidates.iter().any(|c| c == "咳了"),
        "{:?}",
        job.candidates
    );
    assert!(
        !job.candidates.iter().any(|c| c.starts_with('可')),
        "{:?}",
        job.candidates
    );
}

#[test]
fn llm_candidates_keep_an_exact_dictionary_word_and_its_preferred_spelling() {
    let lex = concat!(
        "鉋刀\tㄅㄠˋ ㄉㄠ\t350\n",
        "刨刀\tㄅㄠˋ ㄉㄠ\t30\n",
        "報導\tㄅㄠˋ ㄉㄠˇ\t9186\n",
        "抱刀\tㄅㄠˋ ㄉㄠ\t40\n",
        "刨\tㄅㄠˋ\t10\n",
        "#! prefer-spelling 刨刀 鉋刀\n",
    );
    let mut e = engine_with(lex, EngineConfig::default());
    type_str(&mut e, "1l42l ");
    let job = last_job(&mut e);
    assert_eq!(job.candidates[0], "鉋刀");
    assert!(
        !job.candidates
            .iter()
            .any(|c| matches!(c.as_str(), "報導" | "刨刀" | "抱刀"))
    );
    named(&mut e, NamedKey::Home);
    assert!(
        named(&mut e, NamedKey::Down).actions.iter().any(
            |a| matches!(a, Action::Candidates { items, .. } if items.iter().any(|c| c == "刨"))
        )
    );
}

const LEX_RETONED_WORD: &str =
    "企管科\tㄑㄧˋ ㄍㄨㄢˇ ㄎㄜ\t20000\n氣管\tㄑㄧˋ ㄍㄨㄢˇ\t50\n咳\tㄎㄜˊ\t50\n科\tㄎㄜ\t10\n";

#[test]
fn a_word_matched_with_a_wrong_tone_leaves_the_typed_tones_tied_for_the_model() {
    let mut e = engine_with(LEX_RETONED_WORD, EngineConfig::default());
    type_str(&mut e, "fu4ej03dk6");
    let job = last_job(&mut e);
    assert_eq!(job.candidates[0], "企管科");
    let i = job
        .candidates
        .iter()
        .position(|c| c == "氣管咳")
        .unwrap_or_else(|| panic!("{:?}", job.candidates));
    assert_eq!(job.costs[i], Some(0.0));
}

#[test]
fn llm_candidates_leave_out_the_syllable_being_typed() {
    let mut e = engine_with(LEX_TONES, EngineConfig::default());
    type_str(&mut e, "dk6xk");
    let job = last_job(&mut e);
    assert_eq!(e.composition(CTX), "殼xk");
    assert!(
        job.candidates.iter().all(|c| !c.contains("xk")),
        "{:?}",
        job.candidates
    );
    assert_eq!(job.candidates[0], "殼");
    assert!(
        job.candidates.iter().any(|c| c == "咳"),
        "{:?}",
        job.candidates
    );
}

fn type_collect(e: &mut Engine, keys: &str) -> Vec<String> {
    let mut out = Vec::new();
    for c in keys.chars() {
        let r = press(e, KeyEvent::char(c));
        out.extend(commits(&r).into_iter().map(String::from));
    }
    out
}

#[test]
fn preedit_slides_by_whole_leading_words_once_it_passes_the_limit() {
    let mut e = engine();
    e.set_preedit_chars(8);
    let sent = type_collect(&mut e, "su3cl3su3cl3su3cl3su3cl3");
    assert!(sent.is_empty());
    assert_eq!(e.composition(CTX), "你好你好你好你好");
    let r = press(&mut e, KeyEvent::char('s'));
    assert_eq!(commits(&r), ["你好"]);
    assert_eq!(e.composition(CTX), "你好你好你好s");
    let rest = type_collect(&mut e, "u3cl3su3cl3");
    assert_eq!(rest, ["你好"]);
    assert_eq!(e.composition(CTX), "你好你好你好你好");
    assert!(e.ctxs[&CTX].context.text().ends_with("你好你好"));
}

#[test]
fn sliding_commits_a_whole_word_rather_than_its_first_character() {
    let lex_src = "謝謝你\tㄒㄧㄝˋ ㄒㄧㄝˋ ㄋㄧˇ\t500\n謝\tㄒㄧㄝˋ\t10\n你\tㄋㄧˇ\t10\n好\tㄏㄠˇ\t10\n你好\tㄋㄧˇ ㄏㄠˇ\t50\n";
    let mut e = engine_with(
        lex_src,
        EngineConfig {
            word_completion: None,
            ..EngineConfig::default()
        },
    );
    e.set_preedit_chars(8);
    let sent = type_collect(&mut e, "vu,4vu,4su3cl3su3cl3su3cl3s");
    assert_eq!(sent, ["謝謝你"]);
    assert_eq!(e.composition(CTX), "好你好你好s");
}

#[test]
fn characters_picked_together_go_out_together() {
    let mut e = engine_with(
        LEX_SPLIT,
        EngineConfig {
            word_completion: None,
            ..EngineConfig::default()
        },
    );
    e.set_preedit_chars(8);
    type_str(&mut e, "su3cl3");
    named(&mut e, NamedKey::Home);
    named(&mut e, NamedKey::Down);
    press(&mut e, KeyEvent::char('1'));
    named(&mut e, NamedKey::Down);
    press(&mut e, KeyEvent::char('1'));
    assert!(e.ctxs[&CTX].segments.iter().take(2).all(|g| g.locked));
    named(&mut e, NamedKey::End);
    let sent = type_collect(&mut e, "su3cl3su3cl3su3cl3s");
    assert_eq!(sent, ["你好"]);
}

#[test]
fn typing_inside_the_preedit_does_not_slide() {
    let mut e = engine();
    e.set_preedit_chars(8);
    type_str(&mut e, "su3cl3su3cl3su3cl3su3cl3");
    named(&mut e, NamedKey::Left);
    let sent = type_collect(&mut e, "su3");
    assert!(sent.is_empty());
    assert_eq!(e.composition(CTX).chars().count(), 9);
}

#[test]
fn zero_preedit_chars_keeps_the_whole_sentence_composing() {
    let mut e = engine_with(
        LEX,
        EngineConfig {
            preedit_chars: 0,
            word_completion: None,
            ..EngineConfig::default()
        },
    );
    let sent = type_collect(&mut e, &"su3cl3".repeat(8));
    assert!(sent.is_empty());
    assert_eq!(e.composition(CTX), "你好".repeat(8));
}

#[test]
fn english_counts_half_and_a_space_goes_out_with_the_word_before_it() {
    let mut e = engine_en();
    e.set_preedit_chars(8);
    let sent = type_collect(&mut e, "su3cl3 Hello World");
    assert!(sent.is_empty(), "{sent:?}");
    let sent = type_collect(&mut e, "su3");
    assert_eq!(sent, ["你好 "]);
    assert!(e.composition(CTX).starts_with("Hello World"));
}

#[test]
fn the_key_cap_commits_only_the_words_needed() {
    let mut e = engine_with(
        LEX,
        EngineConfig {
            max_raw_keys: 12,
            preedit_chars: 0,
            word_completion: None,
            ..EngineConfig::default()
        },
    );
    type_str(&mut e, "su3cl3su3cl3");
    let sent = type_collect(&mut e, "s");
    assert_eq!(sent, ["你好"]);
    assert_eq!(e.composition(CTX), "你好s");
}

#[test]
fn a_new_preedit_limit_applies_from_the_next_key() {
    let mut e = engine();
    type_str(&mut e, &"su3cl3".repeat(5));
    assert_eq!(e.composition(CTX), "你好".repeat(5));
    e.set_preedit_chars(4);
    let sent = type_collect(&mut e, "s");
    assert_eq!(sent, ["你好你好你好你好"]);
    assert_eq!(e.composition(CTX), "你好s");
}

#[test]
fn model_candidates_include_alternatives_for_long_dictionary_entries() {
    let lex = concat!(
        "這是我的權利\tㄓㄜˋ ㄕˋ ㄨㄛˇ ㄉㄜ˙ ㄑㄩㄢˊ ㄌㄧˋ\t200\n",
        "這是我的權力\tㄓㄜˋ ㄕˋ ㄨㄛˇ ㄉㄜ˙ ㄑㄩㄢˊ ㄌㄧˋ\t100\n",
    );
    let mut e = engine_with(lex, EngineConfig::default());
    type_str(&mut e, "5k4g4ji32k7fm06xu4");
    let job = last_job(&mut e);
    assert_eq!(job.candidates[0], "這是我的權利");
    assert!(job.candidates.iter().any(|c| c == "這是我的權力"));
}

#[test]
fn model_can_fix_adjacent_homophones_without_changing_word_boundaries() {
    let lex = concat!(
        "達\tㄉㄚˊ\t200\n",
        "答\tㄉㄚˊ\t100\n",
        "的\tㄉㄜ˙\t200\n",
        "得\tㄉㄜ˙\t100\n",
        "比\tㄅㄧˇ\t100\n",
    );
    let mut e = engine_with(lex, EngineConfig::default());
    type_str(&mut e, "2862k71u3");
    let job = last_job(&mut e);
    assert_eq!(job.candidates[0], "達的比");
    let best = job
        .candidates
        .iter()
        .position(|c| c == "答得比")
        .unwrap_or_else(|| panic!("missing joint correction in {:?}", job.candidates));
    assert_eq!(job.split(best), ["達得比", "答的比"]);
    assert!(
        e.apply_llm(LlmResult {
            best: Some(best),
            ..LlmResult::empty(&job)
        })
        .is_some()
    );
    assert_eq!(e.composition(CTX), "答得比");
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

#[test]
fn choosing_an_earlier_word_lets_the_model_decide_the_later_words_again() {
    let mut e = engine_with(
        LEX_SPLIT,
        EngineConfig {
            word_completion: None,
            ..EngineConfig::default()
        },
    );
    type_str(&mut e, "su3cl3");
    assert_eq!(e.composition(CTX), "你好");
    let job = last_job(&mut e);
    let best = job.candidates.iter().position(|c| c == "你郝");
    assert!(best.is_some(), "候選應包含 你郝：{:?}", job.candidates);
    assert!(
        e.apply_llm(LlmResult {
            best,
            ..LlmResult::empty(&job)
        })
        .is_some()
    );
    assert_eq!(e.composition(CTX), "你郝");
    named(&mut e, NamedKey::Home);
    named(&mut e, NamedKey::Down);
    press(&mut e, KeyEvent::char('2'));
    assert_eq!(e.composition(CTX), "妳好");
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
fn typing_after_a_pick_can_form_and_correct_a_longer_word() {
    let mut e = engine_with(LEX_JIA_PICK, EngineConfig::default());
    type_str(&mut e, "ru8 ");
    choose(&mut e, "加");
    type_str(&mut e, "rm");
    assert_eq!(e.composition(CTX), "加rm");
    assert_eq!(last_job(&mut e).candidates, ["加"]);
    type_str(&mut e, "4");
    assert_eq!(segment_texts(&e), ["加具"]);
    pick_auto(&mut e, "加劇");
    assert_eq!(segment_texts(&e), ["加劇"]);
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
fn the_model_can_fix_text_between_two_explicit_picks() {
    let lexicon = format!("{LEX_JIA_PICK}{LEX_SPLIT}");
    let mut e = engine_with(&lexicon, EngineConfig::default());
    type_str(&mut e, "ru8 rm4su3");
    choose(&mut e, "妳");
    named(&mut e, NamedKey::Home);
    choose(&mut e, "加");

    let job = last_job(&mut e);
    assert!(
        job.candidates
            .iter()
            .all(|c| c.starts_with('加') && c.ends_with('妳'))
    );
    let best = job.candidates.iter().position(|c| c == "加劇妳").unwrap();
    e.apply_llm(LlmResult {
        best: Some(best),
        ..LlmResult::empty(&job)
    })
    .unwrap();
    assert_eq!(e.composition(CTX), "加劇妳");
}

#[test]
fn the_open_candidate_list_stays_stable_and_escape_resumes_correction() {
    let mut e = engine_with(LEX_SPLIT, EngineConfig::default());
    type_str(&mut e, "su3cl3");
    let job = last_job(&mut e);
    let best = job.candidates.iter().position(|c| c == "你郝").unwrap();
    let res = LlmResult {
        best: Some(best),
        ..LlmResult::empty(&job)
    };
    named(&mut e, NamedKey::Down);
    assert!(e.apply_llm(res.clone()).is_none());
    assert_eq!(e.composition(CTX), "你好");
    named(&mut e, NamedKey::Escape);
    assert!(e.apply_llm(res).is_none());
    pick_auto(&mut e, "你郝");
}

#[test]
fn typing_after_escape_ignores_the_correction_scheduled_on_close() {
    let mut e = engine_with(LEX_SPLIT, EngineConfig::default());
    type_str(&mut e, "su3cl3");
    e.take_effects();
    named(&mut e, NamedKey::Down);
    named(&mut e, NamedKey::Escape);
    let closing_job = last_job(&mut e);
    let best = closing_job
        .candidates
        .iter()
        .position(|text| text == "你郝")
        .unwrap();

    type_str(&mut e, "c");
    let composition = e.composition(CTX);
    assert!(
        e.apply_llm(LlmResult {
            best: Some(best),
            ..LlmResult::empty(&closing_job)
        })
        .is_none()
    );
    assert_eq!(e.composition(CTX), composition);
}

#[test]
fn a_typed_abbrev_trigger_tops_the_candidate_list_and_commits_its_expansion() {
    let mut e = engine();
    e.set_abbrevs(crate::abbrev::AbbrevTable::new([(
        "omw".to_string(),
        "on my way".to_string(),
    )]));
    type_str(&mut e, "omw");
    let items = candidate_items(&named(&mut e, NamedKey::Down));
    assert_eq!(items.first().map(String::as_str), Some("on my way"));

    named(&mut e, NamedKey::Enter);
    assert_eq!(e.composition(CTX), "on my way");
    let r = named(&mut e, NamedKey::Enter);
    assert!(r.actions.contains(&Action::Commit("on my way".into())));
}

#[test]
fn a_partial_or_unknown_trigger_adds_no_abbrev_candidate() {
    let mut e = engine();
    e.set_abbrevs(crate::abbrev::AbbrevTable::new([(
        "omw".to_string(),
        "on my way".to_string(),
    )]));
    type_str(&mut e, "om");
    assert!(
        !candidate_items(&named(&mut e, NamedKey::Down))
            .iter()
            .any(|c| c == "on my way"),
        "只在整串完全相符時才出現"
    );
}

#[test]
fn symbol_palettes_open_without_typing_and_commit_from_any_page() {
    let mut e = engine();
    let mut palettes = SymbolPalettes::default();
    palettes.extend(
        'e',
        include_str!("../../../../data/plugins/emoji/entries.tsv")
            .lines()
            .map(|line| {
                let (symbol, keywords) = line.split_once('\t').unwrap();
                (symbol.into(), keywords.into())
            }),
    );
    palettes.extend('k', [("(＾▽＾)".into(), "smile".into())]);
    palettes.extend('x', [("★".into(), "star".into())]);
    e.set_symbol_palettes(palettes);
    for (key, expected) in [('e', "😀"), ('k', "(＾▽＾)"), ('x', "★")] {
        let response = press(
            &mut e,
            KeyEvent {
                mods: mods::CTRL | mods::ALT,
                ..KeyEvent::char(key)
            },
        );
        assert_eq!(
            candidate_items(&response).first().map(String::as_str),
            Some(expected)
        );
        assert_eq!(commits(&press(&mut e, KeyEvent::char('1'))), [expected]);
    }
    type_str(&mut e, "su3cl3");
    press(
        &mut e,
        KeyEvent {
            mods: mods::CTRL | mods::ALT,
            ..KeyEvent::char('e')
        },
    );
    named(&mut e, NamedKey::PageDown);
    assert_eq!(commits(&named(&mut e, NamedKey::Enter)), ["你好👍"]);

    press(
        &mut e,
        KeyEvent {
            mods: mods::CTRL | mods::ALT,
            ..KeyEvent::char('e')
        },
    );
    let response = named(&mut e, NamedKey::End);
    let last = include_str!("../../../../data/plugins/emoji/entries.tsv")
        .lines()
        .last()
        .unwrap()
        .split('\t')
        .next()
        .unwrap();
    assert_eq!(candidate_items(&response).last().unwrap(), last);
    assert!(
        ime_protocol::Frame::Response {
            id: 0,
            resp: response,
        }
        .encode()
        .is_ok()
    );
    assert_eq!(commits(&named(&mut e, NamedKey::Enter)), [last]);

    press(
        &mut e,
        KeyEvent {
            mods: mods::CTRL | mods::ALT,
            ..KeyEvent::char('e')
        },
    );
    type_str(&mut e, "astronaut");
    assert!(commits(&named(&mut e, NamedKey::Enter))[0].contains('🚀'));

    e.set_page_size(1);
    focus(&mut e, 0);
    let opened = press(
        &mut e,
        KeyEvent {
            mods: mods::CTRL | mods::ALT | mods::SYMBOL_GRID,
            ..KeyEvent::char('e')
        },
    );
    let first_page = candidate_items(&opened);
    named(&mut e, NamedKey::Right);
    let down = named(&mut e, NamedKey::Down);
    assert!(
        down.actions
            .iter()
            .any(|action| matches!(action, Action::Candidates { selected: 7, .. }))
    );
    let left = named(&mut e, NamedKey::Left);
    assert!(
        left.actions
            .iter()
            .any(|action| matches!(action, Action::Candidates { selected: 6, .. }))
    );
    let up = named(&mut e, NamedKey::Up);
    assert!(
        up.actions
            .iter()
            .any(|action| matches!(action, Action::Candidates { selected: 0, .. }))
    );
    let second_page_start = first_page[GRID_PAGE_SIZE].clone();
    named(&mut e, NamedKey::PageDown);
    assert_eq!(
        commits(&press(&mut e, KeyEvent::char('\u{e000}'))),
        [second_page_start]
    );
}

#[test]
fn review_sensitive_context_must_not_prime_on_refocus() {
    let mut e = engine();
    focus(&mut e, caps::SENSITIVE);
    type_str(&mut e, "su3");
    named(&mut e, NamedKey::Enter);
    assert_eq!(committed(&mut e), [(vec!["你".to_string()], false)]);
    e.handle(ShellMsg::FocusOut { ctx: CTX });
    focus(&mut e, 0);
    assert!(
        !e.take_effects()
            .iter()
            .any(|f| matches!(f, Effect::Llm(j) if j.context.contains('你')))
    );
}

#[test]
fn review_eviction_must_not_enable_learning() {
    let mut e = engine_with(
        LEX,
        EngineConfig {
            max_contexts: 1,
            ..Default::default()
        },
    );
    focus(&mut e, caps::SENSITIVE);
    e.handle(ShellMsg::FocusIn {
        ctx: 2,
        program: "test".into(),
        caps: 0,
    });
    type_str(&mut e, "su3");
    named(&mut e, NamedKey::Enter);
    assert!(!committed(&mut e).iter().any(|(_, record)| *record));
}

#[test]
fn review_focus_out_discards_partial_ghost() {
    let mut e = engine();
    with_ghost(&mut e, "明天去吃飯", vec![2, 3]);
    assert_eq!(commits(&shift_right(&mut e)), ["你明天"]);
    e.handle(ShellMsg::FocusOut { ctx: CTX });
    focus(&mut e, caps::SENSITIVE);
    assert!(commits(&named(&mut e, NamedKey::Tab)).is_empty());
}

#[test]
fn review_pending_english_does_not_learn_zhuyin() {
    let mut e = engine_en();
    type_str(&mut e, "hel");
    named(&mut e, NamedKey::Down);
    press(&mut e, KeyEvent::char('2'));
    assert_eq!(e.composition(CTX), "hello");
    assert!(
        !e.take_effects()
            .iter()
            .any(|f| matches!(f, Effect::CandidateChosen { record: true, .. }))
    );
}

#[test]
fn review_macro_does_not_learn_zhuyin() {
    let mut e = engine();
    e.set_abbrevs(crate::abbrev::AbbrevTable::new([(
        "su".into(),
        "example".into(),
    )]));
    type_str(&mut e, "su");
    named(&mut e, NamedKey::Down);
    press(&mut e, KeyEvent::char('1'));
    assert_eq!(e.composition(CTX), "example");
    assert!(
        !e.take_effects()
            .iter()
            .any(|f| matches!(f, Effect::CandidateChosen { record: true, .. }))
    );
}

#[test]
fn review_home_edit_never_commits_pending_key() {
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
    let r = press(&mut e, KeyEvent::char('c'));
    assert!(!commits(&r).contains(&"c"));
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
fn review_split_and_merged_predictions_agree() {
    fn accept(split: bool) -> String {
        let mut e = engine_with(LEX_SPLIT, EngineConfig::default());
        e.set_plugin_phrases(PhraseBook::new(&["妳好朋友"]));
        type_str(&mut e, "su3cl3");
        let job = last_job(&mut e);
        assert!(job.want_prediction);
        let best = job.candidates.iter().position(|c| c == "妳好").unwrap();
        let mut result = LlmResult {
            best: Some(best),
            ..LlmResult::empty(&job)
        };
        if split {
            e.apply_llm(result);
            result = LlmResult::empty(&job);
        }
        result.ghost = Some("同學".into());
        e.apply_llm(result);
        commits(&named(&mut e, NamedKey::Tab))[0].to_owned()
    }
    assert_eq!(accept(true), accept(false));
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
fn focus_out_commits_once_and_drops_cached_text() {
    let mut e = engine();
    type_str(&mut e, "su3");
    let out = ShellMsg::FocusOut { ctx: CTX };
    assert_eq!(commits(&e.handle(out.clone())), ["你"]);
    assert!(commits(&e.handle(out)).is_empty());
    assert!(!e.ctxs.contains_key(&CTX));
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
fn expanded_paragraph_skips_spelling_corrections() {
    let mut e = engine_en();
    let paragraph = "one two ".repeat(720);
    e.set_abbrevs(crate::abbrev::AbbrevTable::new([(
        "omw".into(),
        paragraph.clone(),
    )]));
    type_str(&mut e, "omw");
    named(&mut e, NamedKey::Down);
    named(&mut e, NamedKey::Enter);
    assert_eq!(e.composition(CTX), paragraph);
    assert!(e.ctxs[&CTX].en_word(|_| true).is_none());
    named(&mut e, NamedKey::Down);
    assert_eq!(e.composition(CTX), paragraph);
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
fn changing_only_the_right_context_invalidates_an_inflight_pick() {
    let mut e = engine_with(LEX_SPLIT, EngineConfig::default());
    let set = |e: &mut Engine, text: &str| {
        e.handle(ShellMsg::Surrounding {
            ctx: CTX,
            text: text.into(),
            cursor: 0,
        });
    };
    set(&mut e, "一二三四五六七八九");
    type_str(&mut e, "su3cl3");
    let old = last_job(&mut e);
    assert_eq!(old.right_context, "一二三四五六七八");
    assert!(old.context.is_empty());
    set(&mut e, "新");
    let new = last_job(&mut e);
    assert_eq!(new.right_context, "新");
    assert_ne!(new.generation, old.generation);
    assert!(
        e.apply_llm(LlmResult {
            best: Some(1),
            ..LlmResult::empty(&old)
        })
        .is_none()
    );
    set(&mut e, "");
    assert!(last_job(&mut e).right_context.is_empty());
}

#[test]
fn paused_history_keeps_reranking_and_commit_but_emits_no_learning_events() {
    let mut e = engine();
    e.set_record_history(false);
    type_str(&mut e, "su3cl3");
    assert_eq!(last_job(&mut e).candidates[0], "你好");
    assert_eq!(commits(&named(&mut e, NamedKey::Enter)), ["你好"]);
    assert!(e.take_effects().iter().all(|f| matches!(f, Effect::Llm(_))));
    e.set_record_history(true);
    type_str(&mut e, "su3cl3");
    named(&mut e, NamedKey::Enter);
    assert!(
        e.take_effects()
            .iter()
            .any(|f| matches!(f, Effect::Committed { record: true, .. }))
    );
}

#[test]
fn ghost_limit_bounds_local_suggestions_and_rejects_old_results() {
    let mut e = engine();
    e.set_ghost_chars(1);
    e.set_plugin_phrases(PhraseBook::new(&["你好嗎朋友"]));
    type_str(&mut e, "su3cl3");
    let old = last_job(&mut e);
    assert_eq!(e.ghost(CTX).as_deref(), Some("嗎"));
    e.set_ghost_chars(0);
    assert!(e.ghost(CTX).is_none());
    assert!(
        e.apply_llm(LlmResult {
            ghost: Some("過期".into()),
            ..LlmResult::empty(&old)
        })
        .is_none()
    );
    named(&mut e, NamedKey::Escape);
    type_str(&mut e, "su3cl3");
    assert!(matches!(
        e.effects.last(),
        Some(Effect::PrepareLlm(request)) if request.is_completed_input()
    ));
    let job = last_job(&mut e);
    assert!(!job.want_prediction && job.completion.is_none());
    assert!(e.ghost(CTX).is_none());
}
