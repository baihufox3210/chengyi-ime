use super::*;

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
fn backspace_removes_punctuation() {
    let mut e = engine();
    type_str(&mut e, "su3");
    ctrl(&mut e, '.');
    named(&mut e, NamedKey::Backspace);
    assert_eq!(e.composition(CTX), "你");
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
fn commit_reports_chinese_words_without_raw_keys() {
    let mut e = engine_with(LEX_WORD, EngineConfig::default());
    type_str(&mut e, "wu0 fu4");
    press(&mut e, KeyEvent::char('A'));
    e.take_effects();
    named(&mut e, NamedKey::Enter);
    assert_eq!(committed(&mut e), [(vec!["天氣".to_string()], true)]);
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
fn focus_out_commits_once_and_drops_cached_text() {
    let mut e = engine();
    type_str(&mut e, "su3");
    let out = ShellMsg::FocusOut { ctx: CTX };
    assert_eq!(commits(&e.handle(out.clone())), ["你"]);
    assert!(commits(&e.handle(out)).is_empty());
    assert!(!e.ctxs.contains_key(&CTX));
}

#[test]
fn suffix_after_both_slide_limits_can_still_change_the_first_character() {
    let mut rows = String::from(
        "枝\tㄓˉ\t110\n芝\tㄓˉ\t100\n步\tㄅㄨˋ\t100\n基\tㄐㄧˉ\t100\n你好\tㄋㄧˇ ㄏㄠˇ\t500\n",
    );
    for c in "甲乙丙丁戊己庚辛壬癸".chars() {
        rows.push_str(&format!(
            "芝{c}枝\tㄓˉ ㄐㄧㄚˇ ㄓˉ\t1\n{c}飛基\tㄐㄧㄚˇ ㄈㄟ ㄐㄧˉ\t1\n"
        ));
    }
    let lex = MemLexicon::from_tsv(&rows)
        .unwrap()
        .with_bigrams(HashMap::from([
            (("枝".into(), "步".into()), 3.5),
            (("芝".into(), "步".into()), 3.0),
            (("步".into(), "步".into()), 3.0),
            (("步".into(), "基".into()), 3.0),
        ]));
    let mut e = engine_with(
        &rows,
        EngineConfig {
            enable_llm: false,
            word_completion: None,
            ..Default::default()
        },
    );
    e.set_lexicon(Arc::new(lex));
    let body = "步".repeat(36);
    let sent = type_collect(&mut e, &format!("su3cl35 {}", "1j4".repeat(36)));
    assert_eq!(sent, ["你好"]);
    assert_eq!(e.composition(CTX), format!("枝{body}"));
    assert!(type_collect(&mut e, "ru ").is_empty());
    assert_eq!(e.composition(CTX), format!("芝{body}基"));
    assert_eq!(
        commits(&named(&mut e, NamedKey::Enter)),
        [format!("芝{body}基")]
    );
}

#[test]
fn unfinished_dictionary_prefix_can_outgrow_the_window() {
    let mut e = engine_with(
        "枝\tㄓˉ\t100\n步\tㄅㄨˋ\t100\n基\tㄐㄧˉ\t100\n芝步步步基\tㄓˉ ㄅㄨˋ ㄅㄨˋ ㄅㄨˋ ㄐㄧˉ\t500\n",
        EngineConfig {
            preedit_chars: 2,
            enable_llm: false,
            word_completion: None,
            ..Default::default()
        },
    );
    assert!(type_collect(&mut e, "5 1j41j41j4ru ").is_empty());
    assert_eq!(e.composition(CTX), "芝步步步基");
    assert_eq!(type_collect(&mut e, "1j41j4"), ["芝步步步基"]);
}

fn boundary_engine(pair: f32, separate_words: bool) -> Engine {
    let mut rows =
        String::from("甲\tㄐㄧㄚˇ\t100\n乙\tㄧˇ\t100\n丙\tㄅㄧㄥˇ\t100\n丁\tㄉㄧㄥˉ\t100\n");
    if separate_words {
        // Give the middle two characters opposite positional preferences.
        for ch in "一二三四五六七八九十".chars() {
            rows.push_str(&format!("丙{ch}乙\tㄅㄧㄥˇ ㄧˉ ㄧˇ\t1\n"));
        }
    }
    let lex = MemLexicon::from_tsv(&rows)
        .unwrap()
        .with_corpus_bigrams_tsv(&format!("甲\t乙\t3\n乙\t\t1\n乙\t丙\t{pair}\n丙\t丁\t3\n"))
        .unwrap();
    let mut e = engine_with(
        &rows,
        EngineConfig {
            preedit_chars: 2,
            enable_llm: false,
            word_completion: None,
            ..Default::default()
        },
    );
    e.set_lexicon(Arc::new(lex));
    e
}

#[test]
fn marginal_join_waits_for_a_completed_syllable_before_sliding() {
    let mut e = boundary_engine(0.8, false);
    assert!(type_collect(&mut e, "ru83u31u/32u/").is_empty());
    assert!(type_collect(&mut e, " ").is_empty());
    assert_eq!(e.composition(CTX), "甲乙丙丁");
    assert_eq!(commits(&named(&mut e, NamedKey::Enter)), ["甲乙丙丁"]);
}

#[test]
fn productive_boundary_separates_two_stronger_pairs() {
    let mut e = boundary_engine(1.2, true);
    assert!(type_collect(&mut e, "ru83u31u/32u/").is_empty());
    assert_eq!(type_collect(&mut e, " "), ["甲乙"]);
    assert_eq!(e.composition(CTX), "丙丁");
}

#[test]
fn missing_join_still_allows_the_leading_word_to_slide() {
    let mut e = boundary_engine(0.0, false);
    assert_eq!(type_collect(&mut e, "ru83u31u/32u/ "), ["甲乙"]);
    assert_eq!(e.composition(CTX), "丙丁");
}

#[test]
fn forced_english_resolves_a_marginal_boundary() {
    let mut e = boundary_engine(0.8, false);
    assert_eq!(type_collect(&mut e, "ru83u31u/3A"), ["甲乙"]);
    assert_eq!(e.composition(CTX), "丙A");
}
