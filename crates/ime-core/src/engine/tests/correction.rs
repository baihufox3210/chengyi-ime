use super::*;
use crate::llm::ShownCandidate;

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

const LEX_ZHI: &str = "指\tㄓˇ\t300\n只\tㄓˇ\t100\n是\tㄕˋ\t900\n適\tㄕˋ\t5\n\
                       和\tㄏㄜˊ\t300\n合\tㄏㄜˊ\t50\n只是\tㄓˇ ㄕˋ\t400\n\
                       適合\tㄕˋ ㄏㄜˊ\t1500\n到\tㄉㄠˋ\t300\n\
                       指導\tㄓˇ ㄉㄠˋ\t500\n你\tㄋㄧˇ\t100\n妳\tㄋㄧˇ\t50\n";

fn answer(e: &mut Engine, job: &LlmJob, want: &str) -> Option<Vec<Action>> {
    let best = job.candidates.iter().position(|c| c == want);
    assert!(best.is_some(), "候選應包含 {want}：{:?}", job.candidates);
    e.apply_llm(LlmResult {
        best,
        ..LlmResult::empty(job)
    })
}

#[test]
fn correcting_one_syllable_leaves_the_next_word_boundary_open() {
    let mut e = engine_with(LEX_ZHI, EngineConfig::default());
    type_str(&mut e, "53");
    pick_auto(&mut e, "只");
    type_str(&mut e, "g4");
    assert_eq!(segment_texts(&e), ["只是"]);
    // No further help from the model: 只 must not have turned into 只是.
    type_str(&mut e, "ck6");
    assert_eq!(segment_texts(&e), ["只", "適合"]);
    assert!(e.ctxs[&CTX].segments[0].auto_corrected);
    assert!(!e.ctxs[&CTX].segments[1].auto_corrected);
}

#[test]
fn an_earlier_correction_competes_again_once_more_is_typed() {
    let mut e = engine_with(LEX_ZHI, EngineConfig::default());
    type_str(&mut e, "53");
    pick_auto(&mut e, "只");
    type_str(&mut e, "2l4");
    assert_eq!(e.composition(CTX), "指導", "詞庫強烈偏好長詞時讓步");
    let job = last_job(&mut e);
    answer(&mut e, &job, "只到");
    assert_eq!(e.composition(CTX), "只到");

    type_str(&mut e, "su3");
    assert_eq!(e.composition(CTX), "只到你", "模型回應前維持畫面");
    let job = last_job(&mut e);
    assert_eq!(job.candidates[0], "指導你", "基準是解碼器對目前按鍵的判讀");
    let shown = job.shown.index().unwrap();
    assert_eq!(job.candidates[shown], "只到你");
    assert!(job.cost(shown).unwrap() > 0.0);

    // The baseline wins this time, which takes the correction back.
    assert!(
        e.apply_llm(LlmResult {
            best: Some(0),
            ..LlmResult::empty(&job)
        })
        .is_some()
    );
    assert_eq!(e.composition(CTX), "指導你");
    assert!(e.ctxs[&CTX].overrides.is_empty());
    named(&mut e, NamedKey::Backspace);
    assert_eq!(e.composition(CTX), "只到你", "退格還原成原本的畫面");
}

#[test]
fn a_correction_that_holds_up_changes_nothing_on_screen() {
    let mut e = engine_with(LEX_ZHI, EngineConfig::default());
    type_str(&mut e, "532l4");
    let job = last_job(&mut e);
    assert_eq!(job.shown, ShownCandidate::Unreviewed);
    answer(&mut e, &job, "只到");
    type_str(&mut e, "su3");
    let job = last_job(&mut e);
    assert!(answer(&mut e, &job, "只到你").is_none());
    assert_eq!(e.composition(CTX), "只到你");
    assert!(e.ctxs[&CTX].last_auto.is_none(), "沒有可還原的新修正");

    // It can still unlock a correction next to it, now as the baseline.
    let job = last_job(&mut e);
    assert_eq!(
        (job.shown, job.candidates[0].as_str()),
        (ShownCandidate::Unreviewed, "只到你")
    );
    assert!(!job.want_prediction);
    assert!(answer(&mut e, &job, "只到妳").is_some());
    assert_eq!(e.composition(CTX), "只到妳");

    // Both corrections are offered together, which no single window covers.
    type_str(&mut e, "su3");
    let job = last_job(&mut e);
    assert_eq!(job.candidates[0], "指導你你");
    assert_eq!(job.candidates[job.shown.index().unwrap()], "只到妳你");
}

#[test]
fn a_correction_the_decoder_now_agrees_with_is_dropped_quietly() {
    let mut e = engine_with(LEX_ZHI, EngineConfig::default());
    type_str(&mut e, "53");
    pick_auto(&mut e, "只");
    type_str(&mut e, "g4");
    let job = last_job(&mut e);
    assert_eq!(
        (job.shown, job.candidates[0].as_str()),
        (ShownCandidate::Ranked(0), "只是")
    );
    e.apply_llm(LlmResult {
        best: Some(0),
        ..LlmResult::empty(&job)
    });
    assert_eq!(e.composition(CTX), "只是");
    assert!(e.ctxs[&CTX].overrides.is_empty());
    assert!(e.ctxs[&CTX].last_auto.is_none());
}

#[test]
fn an_unanswered_review_keeps_the_correction() {
    let mut e = engine_with(LEX_ZHI, EngineConfig::default());
    type_str(&mut e, "532l4");
    pick_auto(&mut e, "只到");
    type_str(&mut e, "su3");
    let job = last_job(&mut e);
    assert!(e.apply_llm(LlmResult::empty(&job)).is_none());
    assert_eq!(e.composition(CTX), "只到你");
}

#[test]
fn the_screen_adds_no_candidate_of_its_own() {
    // With room for one alternative, the correction on screen may miss out.
    let cfg = EngineConfig {
        max_llm_candidates: 2,
        ..EngineConfig::default()
    };
    let mut typed_fast = engine_with(LEX_ZHI, cfg.clone());
    type_str(&mut typed_fast, "532l4su3");
    let fresh = last_job(&mut typed_fast);

    let mut e = engine_with(LEX_ZHI, cfg);
    type_str(&mut e, "532l4");
    let job = last_job(&mut e);
    let other = job.candidates[1].clone();
    answer(&mut e, &job, &other);
    type_str(&mut e, "su3");
    let job = last_job(&mut e);
    assert_eq!(job.candidates, fresh.candidates);
    assert_eq!(job.shown, ShownCandidate::Missing);
    answer(&mut e, &job, &job.candidates[0]);
    assert_eq!(e.composition(CTX), typed_fast.composition(CTX));
}

#[test]
fn retyping_the_same_keys_rejects_the_answer_from_before_backspace() {
    let mut e = engine_with(LEX_ZHI, EngineConfig::default());
    type_str(&mut e, "532l4");
    let old = last_job(&mut e);
    type_str(&mut e, "s");
    named(&mut e, NamedKey::Backspace);
    let current = last_job(&mut e);
    assert_eq!(current.candidates, old.candidates);
    let before = e.composition(CTX);
    assert!(answer(&mut e, &old, &old.candidates[1]).is_none());
    assert_eq!(e.composition(CTX), before);
    answer(&mut e, &current, &current.candidates[1]);
    assert_eq!(e.composition(CTX), current.candidates[1]);
}

#[test]
fn unfinished_keys_keep_the_reviewed_text_until_the_next_tone() {
    let mut e = engine_with(LEX_ZHI, EngineConfig::default());
    type_str(&mut e, "53");
    pick_auto(&mut e, "只");
    let stale = last_job(&mut e);
    type_str(&mut e, "g");
    assert_eq!(e.composition(CTX), "只g");
    assert!(!e.take_effects().iter().any(|f| matches!(f, Effect::Llm(_))));
    assert!(e.apply_llm(LlmResult::empty(&stale)).is_none());
    type_str(&mut e, "4");
    let job = last_job(&mut e);
    let mut fast = engine_with(LEX_ZHI, EngineConfig::default());
    type_str(&mut fast, "53g4");
    assert_eq!(job.candidates, last_job(&mut fast).candidates);
    answer(&mut e, &job, "只是");
    for (key, shown) in [("c", "只是c"), ("k", "只是ck")] {
        type_str(&mut e, key);
        assert_eq!(e.composition(CTX), shown);
        assert!(!e.take_effects().iter().any(|f| matches!(f, Effect::Llm(_))));
    }
    type_str(&mut e, "6");
    type_str(&mut fast, "ck6");
    assert_eq!(last_job(&mut e).candidates, last_job(&mut fast).candidates);
    assert!(e.ctxs[&CTX].picks.is_empty());
}

#[test]
fn pause_during_the_next_syllable_can_still_correct_the_unreviewed_prefix() {
    let mut e = engine_with(LEX_SPLIT, EngineConfig::default());
    type_str(&mut e, "su3c");
    pick_while_typing(&mut e, "妳", "妳c");
    e.take_effects();
    type_str(&mut e, "l");
    assert_eq!(e.composition(CTX), "妳cl");
    assert!(!e.take_effects().iter().any(|f| matches!(f, Effect::Llm(_))));
    type_str(&mut e, "3");
    let job = last_job(&mut e);
    answer(&mut e, &job, "你好");
    assert_eq!(e.composition(CTX), "你好");
}

#[test]
fn a_review_with_no_edit_is_reused_only_while_the_context_is_unchanged() {
    let mut e = engine_with(LEX_SPLIT, EngineConfig::default());
    type_str(&mut e, "su3");
    let job = last_job(&mut e);
    e.apply_llm(LlmResult::empty(&job));
    type_str(&mut e, "cl");
    assert_eq!(e.composition(CTX), "你cl");
    assert!(!e.take_effects().iter().any(|f| matches!(f, Effect::Llm(_))));
    e.handle(ShellMsg::Surrounding {
        ctx: CTX,
        text: "謝謝".into(),
        cursor: 6,
    });
    assert_eq!(last_job(&mut e).context, "謝謝");
}

#[test]
fn an_explicit_english_letter_is_new_context() {
    let mut e = engine_with(LEX_SPLIT, EngineConfig::default());
    type_str(&mut e, "su3");
    let job = last_job(&mut e);
    e.apply_llm(LlmResult::empty(&job));
    type_str(&mut e, "C");
    assert!(last_job(&mut e).candidates[0].ends_with('C'));
}

#[test]
fn an_english_word_that_is_also_a_pending_syllable_keeps_the_prefix() {
    let mut e = Engine::new(
        Box::new(Dachen),
        lex("注\tㄓㄨˋ\t100\n住\tㄓㄨˋ\t90\n音\tㄧㄣ\t100\n注音\tㄓㄨˋ ㄧㄣ\t500\n"),
        Arc::new(EnglishLexicon::from_list("the\t100000\nup\t10\n").unwrap()),
        EngineConfig::default(),
    );
    focus(&mut e, 0);
    type_str(&mut e, "5j4");
    let job = last_job(&mut e);
    answer(&mut e, &job, "注");
    e.take_effects();
    type_str(&mut e, "up");
    assert_eq!(e.composition(CTX), "注up");
    assert_eq!(e.ctxs[&CTX].segments.last().unwrap().kind, SegKind::En);
    assert!(!e.take_effects().iter().any(|f| matches!(f, Effect::Llm(_))));
    type_str(&mut e, " ");
    assert_eq!(last_job(&mut e).candidates[0], "注音");
    named(&mut e, NamedKey::Escape);
    type_str(&mut e, "5j4up");
    let burst = last_job(&mut e);
    assert_eq!(burst.candidates, job.candidates);
    assert_eq!(e.composition(CTX), "注up");
}

#[test]
fn sliding_keeps_review_until_next_tone() {
    let mut e = engine_with(LEX_ZHI, EngineConfig::default());
    e.set_preedit_chars(8);
    type_str(&mut e, &"su3".repeat(8));
    let job = last_job(&mut e);
    e.apply_llm(LlmResult::empty(&job));
    assert!(e.ctxs[&CTX].reviewed_end.is_some());
    e.take_effects();
    assert!(!type_collect(&mut e, "c").is_empty());
    for key in ["", "k"] {
        type_str(&mut e, key);
        assert!(e.ctxs[&CTX].reviewed_end.is_some());
        assert!(!e.take_effects().iter().any(|f| matches!(f, Effect::Llm(_))));
    }
    type_str(&mut e, "6");
    last_job(&mut e);
}

const DATABASE: &str = "資\tㄗ\t100\n料\tㄌㄧㄠˋ\t100\n戶\tㄏㄨˋ\t100\n庫\tㄎㄨˋ\t100\n資料庫\tㄗ ㄌㄧㄠˋ ㄎㄨˋ\t1000\n";

#[test]
fn legal_typo_is_optional_and_backspace_restores_the_keys() {
    let keys = "y xul4cj4";
    let mut e = engine_with(DATABASE, EngineConfig::default());
    type_str(&mut e, keys);
    assert_eq!(e.composition(CTX), "資料戶");
    named(&mut e, NamedKey::Escape);
    e.cfg.costs.typo_fix = true;
    type_str(&mut e, keys);
    assert_eq!(e.composition(CTX), "資料庫");
    named(&mut e, NamedKey::Backspace);
    assert_eq!(e.composition(CTX), "資料戶");
    named(&mut e, NamedKey::Backspace);
    assert!(e.ctxs[&CTX].raw.len() < keys.len());
}

#[test]
fn legal_typo_defers_to_exact_ambiguous_and_cross_boundary_words() {
    for extra in [
        "料戶\tㄌㄧㄠˋ ㄏㄨˋ\t500\n",
        "慈料戶\tㄘ ㄌㄧㄠˋ ㄏㄨˋ\t500\n",
        "戶口\tㄏㄨˋ ㄎㄡˇ\t500\n口\tㄎㄡˇ\t50\n",
    ] {
        let mut e = engine_with(&format!("{DATABASE}{extra}"), EngineConfig::default());
        e.cfg.costs.typo_fix = true;
        type_str(&mut e, "y xul4cj4");
        if extra.starts_with("戶口") {
            type_str(&mut e, "d.3");
        }
        assert!(e.ctxs[&CTX].repairs.is_empty(), "{extra}");
    }
}

#[test]
fn legal_typo_survives_append_and_slide_but_never_changes_a_number() {
    let mut e = engine_with(DATABASE, EngineConfig::default());
    e.cfg.costs.typo_fix = true;
    e.set_preedit_chars(8);
    type_str(&mut e, &"y ".repeat(5));
    type_str(&mut e, "y xul4cj4y ");
    assert!(e.composition(CTX).ends_with("資料庫資"));
    named(&mut e, NamedKey::Escape);
    let mut e = engine_with(
        "五\tㄨˇ\t10\n十\tㄕˊ\t10\n趴\tㄆㄚ\t10\n八\tㄅㄚ\t10\n五十八\tㄨˇ ㄕˊ ㄅㄚ\t1000\n",
        EngineConfig::default(),
    );
    e.cfg.costs.typo_fix = true;
    type_str(&mut e, "j3g6q8 ");
    assert_eq!(e.composition(CTX), "五十趴");
}

#[test]
fn independent_repairs_undo_from_the_cursor() {
    let mut e = engine_with(DATABASE, EngineConfig::default());
    e.set_typo_fix(true);
    type_str(&mut e, "y xul4cj4y xul4cj4");
    assert_eq!(e.composition(CTX), "資料庫資料庫");
    named(&mut e, NamedKey::Backspace);
    assert_eq!(e.composition(CTX), "資料庫資料戶");
    type_str(&mut e, "y ");
    assert_eq!(e.composition(CTX), "資料庫資料戶資");
}

#[test]
fn whole_word_fallback_does_not_compete_with_strict_repair() {
    let rare = "詞料戶\tㄘ ㄌㄧㄠˋ ㄏㄨˋ\t8\n";
    let weak = DATABASE.replace("1000", "8");
    for (lex, expected) in [
        (weak.clone(), "資料庫"),
        (format!("{weak}{rare}"), "資料戶"),
        (format!("{DATABASE}{rare}"), "資料庫"),
    ] {
        let mut e = engine_with(&lex, EngineConfig::default());
        e.set_typo_fix(true);
        type_str(&mut e, "y xul4cj4");
        assert_eq!(e.composition(CTX), expected);
    }
}

#[test]
fn rejecting_one_word_keeps_later_typo_repair_available() {
    let mut e = engine_with(DATABASE, EngineConfig::default());
    e.set_typo_fix(true);
    let typo = "y xul4cj4";
    type_str(&mut e, typo);
    named(&mut e, NamedKey::Backspace);
    assert_eq!(e.composition(CTX), "資料戶");
    type_str(&mut e, typo);
    assert_eq!(e.composition(CTX), "資料戶資料庫");
    named(&mut e, NamedKey::Backspace);
    assert_eq!(e.composition(CTX), "資料戶資料戶");
    named(&mut e, NamedKey::Escape);
    type_str(&mut e, typo);
    assert_eq!(e.composition(CTX), "資料庫");
}

#[test]
fn undo_boundary_moves_with_sliding_input() {
    let mut e = engine_with(DATABASE, EngineConfig::default());
    e.set_typo_fix(true);
    e.set_preedit_chars(8);
    type_str(&mut e, "y xul4cj4");
    named(&mut e, NamedKey::Backspace);
    assert!(!type_collect(&mut e, &"y ".repeat(9)).is_empty());
    assert_eq!(e.ctxs[&CTX].repair_floor, 0);
    type_str(&mut e, "y xul4cj4");
    assert!(e.composition(CTX).ends_with("資料庫"));
}
