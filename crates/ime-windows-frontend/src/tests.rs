use super::*;
use ime_protocol::{PreeditSeg, mods};

fn frontend() -> Frontend {
    Frontend::new(&Dictionaries {
        zh: Arc::new(MemLexicon::from_tsv(SAMPLE_ZH).unwrap()),
        en: Arc::new(EnglishLexicon::from_list(SAMPLE_EN).unwrap()),
    })
}

fn dispatch(frontend: &mut Frontend, key: KeyEvent) -> bool {
    let predicted = frontend.engine.would_handle_key(CTX, &key);
    assert_eq!(predicted, frontend.engine.would_handle_key(CTX, &key));
    assert_eq!(predicted, frontend.key(key.clone()), "{key:?}");
    predicted
}

#[test]
fn preflight_does_not_type_and_candidate_selection_commits_mixed_text() {
    let mut frontend = frontend();
    assert!(!dispatch(&mut frontend, KeyEvent::char(' ')));
    assert!(!dispatch(&mut frontend, KeyEvent::named(NamedKey::Enter)));
    for ch in "su3cl3".chars() {
        assert!(dispatch(&mut frontend, KeyEvent::char(ch)));
    }
    assert_eq!(
        String::from_utf16(frontend.update.preedit.as_deref().unwrap()).unwrap(),
        "你好"
    );
    assert!(dispatch(&mut frontend, KeyEvent::named(NamedKey::Down)));
    assert!(!frontend.update.candidates.is_empty());
    assert!(dispatch(&mut frontend, KeyEvent::char('1')));
    assert!(frontend.update.candidates.is_empty());
    for ch in " OK".chars() {
        assert!(dispatch(&mut frontend, KeyEvent::char(ch)));
    }
    assert!(dispatch(&mut frontend, KeyEvent::named(NamedKey::Enter)));
    let committed = String::from_utf16(&frontend.update.commit).unwrap();
    assert!(committed.starts_with("你好"), "{committed}");
    assert!(committed.ends_with("OK"), "{committed}");
    assert_eq!(frontend.update.preedit, Some(vec![]));
}

#[test]
fn escape_and_focus_reset_clear_composition_and_shortcuts_pass() {
    let mut frontend = frontend();
    let ctrl_c = KeyEvent {
        mods: mods::CTRL,
        ..KeyEvent::char('c')
    };
    assert!(!dispatch(&mut frontend, ctrl_c));
    assert!(dispatch(&mut frontend, KeyEvent::char('s')));
    assert!(dispatch(&mut frontend, KeyEvent::named(NamedKey::Escape)));
    assert_eq!(frontend.update.preedit, Some(vec![]));
    assert!(dispatch(&mut frontend, KeyEvent::char('s')));
    frontend.reset();
    assert!(!dispatch(&mut frontend, KeyEvent::named(NamedKey::Enter)));
}

#[test]
fn update_converts_utf8_offsets_to_utf16_and_keeps_commit_order() {
    let update = Update::from(Response {
        handled: true,
        actions: vec![
            Action::Commit("你好".into()),
            Action::Commit("OK".into()),
            Action::Preedit {
                segments: vec![PreeditSeg {
                    text: "甲𠮷B".into(),
                    style: 0,
                }],
                cursor: "甲𠮷".len() as u32,
            },
        ],
    });
    assert_eq!(update.commit, "你好OK".encode_utf16().collect::<Vec<_>>());
    assert_eq!(update.preedit, Some("甲𠮷B".encode_utf16().collect()));
    assert_eq!(update.cursor, 3);
}
