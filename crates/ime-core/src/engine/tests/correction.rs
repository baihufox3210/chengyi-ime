use super::*;

#[test]
fn tone_key_converts_syllable_and_pending_shows_raw_keys() {
    let mut e = engine();
    type_str(&mut e, "su3cl");
    assert_eq!(e.composition(CTX), "你cl");
    type_str(&mut e, "3");
    assert_eq!(e.composition(CTX), "你好");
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
