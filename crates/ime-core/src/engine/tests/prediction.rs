use super::*;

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
        assert!(!e.would_handle_key(CTX, &shortcut));
        let response = press(&mut e, shortcut);
        assert!(!response.handled);
        assert!(commits(&response).is_empty());
        assert_eq!(e.ghost(CTX), None);
    }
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
fn llm_jobs_carry_rising_decoder_costs() {
    let mut e = engine_with(LEX_SPLIT, EngineConfig::default());
    type_str(&mut e, "su3cl3");
    let job = last_job(&mut e);
    let costs: Vec<f32> = job.costs.iter().map(|c| c.unwrap()).collect();
    assert_eq!(costs.len(), job.candidates.len());
    assert!(costs.windows(2).all(|w| w[0] <= w[1]));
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

#[test]
fn applying_a_model_edit_preserves_the_unedited_characters_it_scored() {
    let lex = MemLexicon::from_tsv(LEX_SPLIT)
        .unwrap()
        .with_bigrams(HashMap::from([(("妳".into(), "郝".into()), 1.5)]));
    let mut e = Engine::new(
        Box::new(Dachen),
        Arc::new(lex),
        Arc::new(EnglishLexicon::default()),
        EngineConfig::default(),
    );
    focus(&mut e, 0);
    type_str(&mut e, "su3cl3");
    assert_eq!(e.composition(CTX), "你好");
    pick_auto(&mut e, "你郝");

    named(&mut e, NamedKey::Backspace);
    assert_eq!(e.composition(CTX), "你好");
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
fn llm_can_split_a_frequent_word_after_both_syllables_are_typed() {
    let lex = LEX_CHONG.replace("\t3000\n", "\t500\n");
    let mut e = engine_with(&lex, EngineConfig::default());
    type_str(&mut e, "tj/6vup ");
    assert_eq!(e.composition(CTX), "重新");
    pick_auto(&mut e, "崇新");
    type_str(&mut e, "vup ");
    assert!(e.composition(CTX).starts_with("崇新"));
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
fn llm_candidates_keep_locked_words() {
    let mut e = engine_with(LEX_SPLIT, EngineConfig::default());
    type_str(&mut e, "su3");
    named(&mut e, NamedKey::Down);
    press(&mut e, KeyEvent::char('2'));
    type_str(&mut e, "cl3");
    assert_eq!(last_job(&mut e).candidates, ["妳好", "妳郝"]);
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
fn review_focus_out_discards_partial_ghost() {
    let mut e = engine();
    with_ghost(&mut e, "明天去吃飯", vec![2, 3]);
    assert_eq!(commits(&shift_right(&mut e)), ["你明天"]);
    e.handle(ShellMsg::FocusOut { ctx: CTX });
    focus(&mut e, caps::SENSITIVE);
    assert!(commits(&named(&mut e, NamedKey::Tab)).is_empty());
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

#[test]
fn model_keep_flags_select_whole_edit_groups() {
    for (keep, expected) in [
        (vec![false, true], "你郝"),
        (vec![true, false], "妳好"),
        (vec![false, false], "你好"),
        (vec![false], "妳郝"), // Ignore incomplete flags.
    ] {
        let mut e = engine_with(LEX_SPLIT, EngineConfig::default());
        type_str(&mut e, "su3cl3");
        let job = last_job(&mut e);
        let state = e.ctxs.get_mut(&CTX).unwrap();
        let best = state.job_alts.len();
        state
            .job_alts
            .push(Some(vec![(0..3, "妳".into()), (3..6, "郝".into())]));
        e.apply_llm(LlmResult {
            best: Some(best),
            keep,
            ..LlmResult::empty(&job)
        });
        assert_eq!(e.composition(CTX), expected);
    }
}

#[test]
fn invalid_word_breaks_commit_the_whole_ghost() {
    for cut in [0, 2, 3] {
        let mut e = engine();
        with_ghost(&mut e, "明天", vec![cut]);
        assert_eq!(commits(&shift_right(&mut e)), ["你明天"]);
        assert_eq!(e.ghost(CTX), None);
    }
}

#[test]
fn moving_to_another_context_discards_the_unaccepted_ghost_suffix() {
    let mut e = engine();
    with_ghost(&mut e, "明天去", vec![2]);
    assert_eq!(commits(&shift_right(&mut e)), ["你明天"]);
    surrounding(&mut e, "你明天");
    assert_eq!(e.ghost(CTX).as_deref(), Some("去"));
    surrounding(&mut e, "別處");
    assert_eq!(e.ghost(CTX), None);
    assert!(commits(&named(&mut e, NamedKey::Right)).is_empty());
}

#[test]
fn surrounding_changes_do_not_reopen_suggestions_over_candidates() {
    let mut e = engine();
    e.set_plugin_phrases(PhraseBook::new(&["你好朋友"]));
    type_str(&mut e, "su3cl3");
    named(&mut e, NamedKey::Down);
    assert!(e.ctxs[&CTX].cand.is_some());
    e.handle(ShellMsg::Surrounding {
        ctx: CTX,
        text: "後文".into(),
        cursor: 0,
    });
    assert_eq!(e.ghost(CTX), None);
}

#[test]
fn toggling_the_model_cannot_revive_an_old_result() {
    let mut e = engine();
    type_str(&mut e, "su3");
    let job = last_job(&mut e);
    e.set_llm(false);
    e.set_llm(true);
    let late = LlmResult {
        ghost: Some("過期".into()),
        ..LlmResult::empty(&job)
    };
    assert!(e.apply_llm(late).is_none());
    assert_eq!(e.ghost(CTX), None);
}

#[test]
fn disabling_the_model_withdraws_its_visible_suggestion() {
    let mut e = engine();
    with_ghost(&mut e, "好", vec![]);
    e.set_llm(false);
    let r = named(&mut e, NamedKey::Tab);
    assert!(commits(&r).is_empty());
    assert_eq!(e.composition(CTX), "你");
    assert_eq!(e.ghost(CTX), None);
}

#[test]
fn disabling_the_model_preserves_a_visible_plugin_phrase() {
    let mut e = engine();
    e.set_plugin_phrases(PhraseBook::new(&["你好嗎"]));
    type_str(&mut e, "su3cl3");
    assert_eq!(e.ghost(CTX).as_deref(), Some("嗎"));
    e.set_llm(false);
    assert_eq!(commits(&named(&mut e, NamedKey::Tab)), ["你好嗎"]);
}

#[test]
fn common_homophone_does_not_erase_the_following_character_association() {
    // The decoder prefers the less frequent spelling because of the pair.
    // Its rival's unigram advantage must not count again during LM reranking.
    let mut e = bigram_engine(&[("在", "他")]);
    type_str(&mut e, "y94w8 ");
    let job = last_job(&mut e);
    assert_eq!(job.candidates[0], "在他");
    let i = job.candidates.iter().position(|s| s == "再他").unwrap();
    assert!((job.cost(i).unwrap() - 3.0).abs() < 1e-5);
}

#[test]
fn joint_search_can_reach_edits_beyond_the_shared_suffix_budget() {
    let mut e = engine_with(
        "履行\tㄌㄩˇ ㄒㄧㄥˊ\t20\n旅型\tㄌㄩˇ ㄒㄧㄥˊ\t10\n",
        EngineConfig {
            preedit_chars: 0,
            ..Default::default()
        },
    );
    type_str(&mut e, &"xm3vu/6".repeat(9));
    let job = last_job(&mut e);
    for i in 0..9 {
        let text = format!("{}旅型{}", "履行".repeat(i), "履行".repeat(8 - i));
        assert!(
            job.candidates.contains(&text),
            "{text}: {:?}",
            job.candidates
        );
    }
    assert_eq!(job.candidates.len(), job.costs.len());
    assert_eq!(job.candidates.len(), job.splits.len());
}

fn snapshot_for_walk(e: &mut Engine) -> LlmPreparation {
    let request = e
        .take_deferred_effects()
        .into_iter()
        .rev()
        .find_map(|effect| match effect {
            Effect::PrepareLlm(req) => Some(req),
            _ => None,
        })
        .unwrap();
    e.snapshot_llm(request).unwrap()
}

fn crowded_walk_dictionary() -> String {
    let mut dict = String::from("好\tㄏㄠˇ\t10\n郝\tㄏㄠˇ\t5\n");
    for (i, c) in "甲乙丙丁戊己庚辛壬癸子丑寅卯辰巳午未申酉戌亥"
        .chars()
        .enumerate()
    {
        dict.push_str(&format!("{c}\tㄋㄧˇ\t{}\n", 1000 / (i + 1)));
    }
    dict
}

#[test]
fn model_expands_a_dictionary_edge_outside_the_span_limit_before_the_next_fork() {
    let dict = crowded_walk_dictionary();
    let mut e = engine_with(&dict, EngineConfig::default());
    type_str(&mut e, "su3cl3");
    let request = e
        .take_deferred_effects()
        .into_iter()
        .rev()
        .find_map(|effect| match effect {
            Effect::PrepareLlm(req) => Some(req),
            _ => None,
        })
        .unwrap();
    let snap = e.snapshot_llm(request).unwrap();
    let ordinary = e.snapshot_llm(request).unwrap().prepare();
    let ordinary = e.install_llm(ordinary).unwrap();
    assert!(!ordinary.candidates.iter().any(|s| s.starts_with('亥')));
    let mut prefixes = Vec::new();
    let guided = snap
        .prepare_guided(&mut |_, prefix, edges| {
            prefixes.push(prefix.to_owned());
            edges
                .iter()
                .position(|s| s == if prefix.is_empty() { "亥" } else { "好" })
        })
        .unwrap();
    assert_eq!(prefixes, ["", "亥"]);
    let job = e.install_llm(guided).unwrap();
    assert_eq!(job.ordinary_len(), ordinary.candidates.len());
    assert!(job.candidates.starts_with(&ordinary.candidates));
    assert!(job.costs.starts_with(&ordinary.costs));
    let i = job.candidates.iter().position(|s| s == "亥好").unwrap();
    assert!(job.cost(i).unwrap().is_finite());
    assert!(
        e.apply_llm(LlmResult {
            best: Some(i),
            ..LlmResult::empty(&job)
        })
        .is_some()
    );
    assert_eq!(e.composition(CTX), "亥好");
}

#[test]
fn guided_walk_advances_by_word_and_stops_on_invalidated_snapshot() {
    let mut e = engine_with(&format!("{LEX}郝\tㄏㄠˇ\t5\n"), EngineConfig::default());
    type_str(&mut e, "su3cl3cl3");
    let snap = snapshot_for_walk(&mut e);
    let mut prefixes = Vec::new();
    let prepared = snap.prepare_guided(&mut |_, prefix, edges| {
        prefixes.push(prefix.to_owned());
        if !prefix.is_empty() {
            named(&mut e, NamedKey::Escape);
        }
        edges.iter().position(|s| s == "你好")
    });
    assert_eq!(prefixes, ["", "你好"]);
    assert!(prepared.is_none());
}

#[test]
fn edge_selector_sees_locked_text_as_context_and_cannot_replace_it() {
    let mut e = engine_with(LEX_SPLIT, EngineConfig::default());
    type_str(&mut e, "su3");
    named(&mut e, NamedKey::Down);
    press(&mut e, KeyEvent::char('2'));
    type_str(&mut e, "cl3");
    let snapshot = snapshot_for_walk(&mut e);
    let mut seen = false;
    let prepared = snapshot
        .prepare_guided(&mut |_, prefix, edges| {
            seen = true;
            assert_eq!(prefix, "妳");
            assert!(edges.iter().all(|s| s == "好" || s == "郝"));
            edges.iter().position(|s| s == "郝")
        })
        .unwrap();
    assert!(seen);
    assert_eq!(
        e.install_llm(prepared).unwrap().candidates,
        ["妳好", "妳郝"]
    );
}

#[test]
fn unavailable_edge_selector_falls_back_to_normal_candidates() {
    let mut e = engine_with(LEX_SPLIT, EngineConfig::default());
    type_str(&mut e, "su3cl3");
    let snapshot = snapshot_for_walk(&mut e);
    let job = e
        .install_llm(snapshot.prepare_guided(&mut |_, _, _| None).unwrap())
        .unwrap();
    let mut ordinary = engine_with(LEX_SPLIT, EngineConfig::default());
    type_str(&mut ordinary, "su3cl3");
    assert_eq!(job, last_job(&mut ordinary));
}

#[test]
fn ranked_walk_expands_siblings_with_independent_prefixes_and_preserves_ordinary_slots() {
    let dict = crowded_walk_dictionary();
    let mut e = engine_with(
        &dict,
        EngineConfig {
            max_llm_candidates: 64,
            ..Default::default()
        },
    );
    type_str(&mut e, "su3cl3");
    let snapshot = snapshot_for_walk(&mut e);
    let mut prefixes = Vec::new();
    let prepared = snapshot
        .prepare_ranked(&mut |_, prefix, edges| {
            prefixes.push(prefix.to_owned());
            let index = |word| edges.iter().position(|s| s == word).unwrap();
            match prefix {
                "" => vec![
                    usize::MAX,
                    index("亥"),
                    index("亥"),
                    index("戌"),
                    index("酉"),
                    index("申"),
                ],
                "戌" => vec![index("郝")],
                _ => vec![index("好")],
            }
        })
        .unwrap();
    assert_eq!(prefixes, ["", "亥", "戌", "酉"]);
    let job = e.install_llm(prepared).unwrap();
    let mut ordinary = engine_with(
        &dict,
        EngineConfig {
            max_llm_candidates: 64,
            ..Default::default()
        },
    );
    type_str(&mut ordinary, "su3cl3");
    let baseline = last_job(&mut ordinary);
    assert!(job.candidates.starts_with(&baseline.candidates));
    assert!(job.costs.starts_with(&baseline.costs));
    for word in ["亥好", "戌郝", "酉好"] {
        assert!(
            job.candidates[job.ordinary_len()..]
                .iter()
                .any(|s| s == word),
            "{:?}",
            job.candidates
        );
    }
}

#[test]
fn ranked_walk_caps_extra_calls_and_cancels_during_a_branch() {
    for cancel in [false, true] {
        let mut e = engine_with(LEX_SPLIT, EngineConfig::default());
        type_str(&mut e, "su3cl3su3cl3");
        let snap = snapshot_for_walk(&mut e);
        let mut calls = 0;
        let result = snap.prepare_ranked(&mut |_, _, edges| {
            calls += 1;
            if cancel && calls == 5 {
                named(&mut e, NamedKey::Escape);
            }
            (0..edges.len()).collect()
        });
        assert_eq!(calls, if cancel { 5 } else { 6 });
        assert_eq!(result.is_none(), cancel);
    }
}

#[test]
fn shorter_sibling_visits_the_vertex_skipped_by_the_long_word() {
    let mut e = engine_with(&format!("{LEX}郝\tㄏㄠˇ\t5\n"), EngineConfig::default());
    type_str(&mut e, "su3cl3cl3");
    let snapshot = snapshot_for_walk(&mut e);
    let mut prefixes = Vec::new();
    let prepared = snapshot
        .prepare_ranked(&mut |_, prefix, edges| {
            prefixes.push(prefix.to_owned());
            let index = |word| edges.iter().position(|s| s == word).unwrap();
            match prefix {
                "" => vec![index("你好"), index("妳")],
                "妳" => vec![index("郝")],
                _ => vec![index("好")],
            }
        })
        .unwrap();
    assert_eq!(prefixes, ["", "你好", "妳", "妳郝"]);
    let job = e.install_llm(prepared).unwrap();
    assert!(job.candidates.iter().any(|s| s == "妳郝好"));
}

#[test]
fn batched_walk_groups_independent_forks_and_keeps_the_side_budget() {
    let mut e = engine_with(
        &format!("{LEX_SPLIT}擬\tㄋㄧˇ\t3\n"),
        EngineConfig::default(),
    );
    type_str(&mut e, "su3cl3su3");
    let snapshot = snapshot_for_walk(&mut e);
    let mut rounds = Vec::new();
    let prepared = snapshot
        .prepare_batched(&mut |_, batch, _| {
            rounds.push(batch.iter().map(|&(p, _)| p.to_owned()).collect::<Vec<_>>());
            batch
                .iter()
                .map(|&(path, edges)| {
                    let index = |s| edges.iter().position(|e| e == s).unwrap();
                    match path {
                        "" => vec![index("你"), index("妳"), index("擬")],
                        "你" => vec![index("好")],
                        "妳" => vec![index("郝")],
                        "擬" => vec![],
                        _ => vec![index("你")],
                    }
                })
                .collect()
        })
        .unwrap();
    assert_eq!(rounds, [vec![""], vec!["你", "妳", "擬"], vec!["你好"]]);
    assert!(e.install_llm(prepared).is_some());
}

#[test]
fn preferred_spelling_allows_a_word_across_the_old_boundary() {
    let lex = concat!(
        "只是\tㄓˇ ㄕˋ\t2000\n祇是\tㄓˇ ㄕˋ\t20\n指示\tㄓˇ ㄕˋ\t1000\n",
        "只\tㄓˇ\t500\n是\tㄕˋ\t900\n用\tㄩㄥˋ\t1000\n適用\tㄕˋ ㄩㄥˋ\t500\n",
        "來\tㄌㄞˊ\t200\n#! prefer-spelling 祇是 只是\n",
    );
    let mut e = engine_with(lex, EngineConfig::default());
    type_str(&mut e, "53g4m/4x96");
    let job = last_job(&mut e);
    assert_eq!(job.candidates[0], "只是用來");
    let idx = job.candidates.iter().position(|c| c == "只適用來").unwrap();
    assert!(job.resegmented.contains(&idx));
    assert!(
        !job.candidates
            .iter()
            .any(|c| c.starts_with("祇是") || c.starts_with("指示"))
    );
}
