use super::*;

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
fn password_field_disables_engine() {
    let mut e = engine();
    focus(&mut e, caps::PASSWORD);
    assert!(!press(&mut e, KeyEvent::char('s')).handled);
    assert_eq!(e.composition(CTX), "");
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
