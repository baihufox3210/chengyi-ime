use super::*;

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
fn candidate_windows_stop_when_preparation_is_cancelled() {
    let mut e = engine_with(LEX_SPLIT, EngineConfig::default());
    type_str(&mut e, "su3cl3su3cl3");
    let s = &e.ctxs[&CTX];
    let parts: Vec<_> = s.segments.iter().map(|g| s.seg_text(g)).collect();
    let text = parts.concat();
    assert!(s.segments.len() > 1);
    assert!(window_edits(s, &*e.lex, &text, &parts, &[], &|| false).is_some());

    let checks = std::cell::Cell::new(0);
    let stale = || {
        checks.set(checks.get() + 1);
        checks.get() >= 3
    };
    assert!(window_edits(s, &*e.lex, &text, &parts, &[], &stale).is_none());
    assert_eq!(checks.get(), 3);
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
fn down_in_the_middle_picks_the_english_word_after_the_cursor() {
    let mut e = engine_en();
    type_str(&mut e, "teh su3");
    named(&mut e, NamedKey::Home);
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
    let state = &e.ctxs[&CTX];
    assert!(
        state
            .learned_words_in(&state.segments, &*lex(LEX_WORD))
            .is_empty()
    );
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
        include_str!("../../../../../data/plugins/emoji/entries.tsv")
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
    let last = include_str!("../../../../../data/plugins/emoji/entries.tsv")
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
fn external_suffix_ranks_alternatives_without_displacing_the_local_first_choice() {
    let tsv = "再\tㄗㄞˋ\t100\n在\tㄗㄞˋ\t90\n載\tㄗㄞˋ\t80\n";
    let mut e = bigram_engine_with(tsv, &[("載", "客")]);
    e.handle(ShellMsg::Surrounding {
        ctx: CTX,
        text: "客".into(),
        cursor: 0,
    });
    type_str(&mut e, "y94");
    let r = named(&mut e, NamedKey::Down);
    assert_eq!(candidate_items(&r)[..3], ["再", "載", "在"]);
}
