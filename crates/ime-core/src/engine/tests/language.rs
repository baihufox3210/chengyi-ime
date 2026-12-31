use super::*;

#[test]
fn plain_symbol_keys_stay_halfwidth() {
    let mut e = engine();
    assert!(!press(&mut e, KeyEvent::char('?')).handled);
    type_str(&mut e, "su3cl3?");
    assert_eq!(e.composition(CTX), "你好?");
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
fn pending_and_ascii_segments_are_not_words() {
    let mut e = engine_with(LEX_SPLIT, EngineConfig::default());
    type_str(&mut e, "su3cl");
    e.take_effects();
    named(&mut e, NamedKey::Enter);
    assert_eq!(committed(&mut e), [(vec!["你".to_string()], true)]);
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

fn keypad(e: &mut Engine, ch: char) -> Response {
    let key = KeyEvent {
        mods: mods::KEYPAD,
        ..KeyEvent::char(ch)
    };
    let predicted = e.would_handle_key(CTX, &key);
    let response = press(e, key);
    assert_eq!(predicted, response.handled, "{ch}");
    response
}

#[test]
fn keypad_characters_stand_for_themselves() {
    let mut e = engine();
    for ch in "0123456789.+-*/".chars() {
        // The application types it, as without an input method.
        assert!(!keypad(&mut e, ch).handled);
        assert_eq!(e.composition(CTX), "");
    }
    type_str(&mut e, "su3");
    for ch in "12.5-".chars() {
        assert!(keypad(&mut e, ch).handled);
    }
    type_str(&mut e, "cl3");
    assert_eq!(e.composition(CTX), "你12.5-好");
    named(&mut e, NamedKey::Backspace);
    named(&mut e, NamedKey::Backspace);
    named(&mut e, NamedKey::Backspace);
    assert_eq!(e.composition(CTX), "你12.");
}

#[test]
fn keypad_digits_follow_letters_and_toggle_their_width() {
    let mut e = engine();
    type_str(&mut e, "mp");
    keypad(&mut e, '3');
    assert_eq!(e.composition(CTX), "mp3");
    named(&mut e, NamedKey::Tab);
    assert_eq!(e.composition(CTX), "mp３");
    named(&mut e, NamedKey::Tab);
    assert_eq!(commits(&named(&mut e, NamedKey::Enter)), ["mp3"]);
}

#[test]
fn keypad_digits_choose_candidates() {
    let mut e = engine();
    type_str(&mut e, "su3");
    named(&mut e, NamedKey::Down);
    assert!(keypad(&mut e, '2').handled);
    assert_eq!(e.composition(CTX), "妳");
}
