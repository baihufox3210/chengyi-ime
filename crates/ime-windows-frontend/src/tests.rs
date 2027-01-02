use super::*;
use ime_platform::transport;
use ime_protocol::{Frame, FrameBuf, PreeditSeg};
use std::io::{Read, Write};
use std::thread::{self, JoinHandle};

fn frontend() -> Frontend {
    Frontend::new(Arc::new(Dictionaries {
        dirs: vec![],
        words: OnceLock::new(),
    }))
}

fn dispatch(frontend: &mut Frontend, key: KeyEvent) -> bool {
    let predicted = frontend.test_key(&key);
    assert_eq!(predicted, frontend.engine().would_handle_key(CTX, &key));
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
fn keypad_digits_reach_the_program_or_join_the_composition() {
    let mut frontend = frontend();
    let keypad = |ch| KeyEvent {
        mods: mods::KEYPAD,
        ..KeyEvent::char(ch)
    };
    assert!(!dispatch(&mut frontend, keypad('1')));
    for ch in "su3".chars() {
        assert!(dispatch(&mut frontend, KeyEvent::char(ch)));
    }
    assert!(dispatch(&mut frontend, keypad('1')));
    assert!(dispatch(&mut frontend, KeyEvent::named(NamedKey::Enter)));
    assert_eq!(String::from_utf16(&frontend.update.commit).unwrap(), "你1");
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

#[test]
fn settings_follow_the_daemon_config_and_fail_closed() {
    assert_eq!(Settings::parse(""), Settings::default());
    assert_eq!(
        Settings::parse("page_size = 5 # comment\r\nright_context = full\r\n"),
        Settings {
            page_size: 5,
            right_chars: RIGHT_CONTEXT_CHARS,
        }
    );
    assert_eq!(Settings::default().right_chars, RIGHT_CONTEXT_CHARS);
    assert_eq!(Settings::parse("right_context = fast").right_chars, 2);
    let invalid = Settings::parse("page_size = 12\nright_context = maybe");
    assert_eq!(invalid.page_size, DEFAULT_PAGE_SIZE);
    assert_eq!(invalid.right_chars, 0);
    let path = std::env::temp_dir().join(format!("chengyi-tsf-config-{}", std::process::id()));
    fs::write(&path, b"right_context = full\n\xff").unwrap();
    assert_eq!(Settings::load(&path).right_chars, 0);
    fs::remove_file(&path).unwrap();
    assert_eq!(Settings::load(&path), Settings::default());
}

#[test]
fn an_empty_palette_search_keeps_the_keyboard() {
    let update = Update::from(Response {
        handled: true,
        actions: vec![
            Action::Preedit {
                segments: vec![PreeditSeg {
                    text: "搜尋 zz".into(),
                    style: style::GHOST | style::SYMBOL_PICKER,
                }],
                cursor: "搜尋 zz".len() as u32,
            },
            Action::Candidates {
                items: vec![],
                selected: 0,
            },
        ],
    });
    assert!(update.picker);
    assert_eq!(update.hint, "搜尋 zz".encode_utf16().collect::<Vec<_>>());
    assert!(update.ghost.is_empty());
    assert_eq!(update.cursor, 0);
    assert_eq!(update.preedit, Some(vec![]));
}

#[test]
fn only_installed_palettes_claim_ctrl_alt_letters() {
    let root = std::env::temp_dir().join(format!("chengyi-tsf-palette-{}", std::process::id()));
    let plugin = root.join("plugins/emoji");
    fs::create_dir_all(&plugin).unwrap();
    fs::write(plugin.join("plugin.conf"), "palette.e = entries.tsv\n").unwrap();
    let mut frontend = frontend();
    frontend.plugin_roots = vec![root.clone()];
    let chord = |ch| KeyEvent {
        mods: mods::CTRL | mods::ALT,
        ..KeyEvent::char(ch)
    };
    assert!(frontend.test_key(&chord('e')));
    assert!(!frontend.test_key(&chord('l')));
    fs::write(plugin.join("plugin.conf"), "enabled = off\npalette.e = x\n").unwrap();
    assert!(!frontend.test_key(&chord('e')));
    fs::remove_dir_all(root).unwrap();
}

fn endpoint(name: &str) -> String {
    let id = format!("tsf-{name}-{}", std::process::id());
    if cfg!(windows) {
        return format!("{}-{id}", paths::ipc_endpoint());
    }
    let dir = std::env::temp_dir().join(id);
    dir.join("sock").to_string_lossy().into_owned()
}

/// Serves one connection with a real engine and hangs up after `requests` replies.
fn daemon(endpoint: &str, requests: usize, notice: Option<&str>) -> JoinHandle<()> {
    let listener = transport::bind(endpoint).unwrap();
    let mut notice = notice.map(str::to_owned);
    thread::spawn(move || {
        let mut stream = listener.incoming().next().unwrap().unwrap();
        let mut frontend = frontend();
        let engine = frontend.engine();
        let mut buf = FrameBuf::default();
        let mut served = 0;
        let mut chunk = [0; 4096];
        while served < requests {
            let n = stream.read(&mut chunk).unwrap();
            assert_ne!(n, 0, "the frontend hung up early");
            buf.push(&chunk[..n]).unwrap();
            while let Some(frame) = buf.pop() {
                let Frame::Request { id, msg } = frame.unwrap() else {
                    panic!("unexpected frame");
                };
                let mut resp = engine.handle(msg);
                drop(engine.take_effects());
                resp.actions.extend(notice.take().map(Action::Notice));
                let reply = Frame::Response { id, resp }.encode().unwrap();
                stream.write_all(&reply).unwrap();
                served += 1;
            }
        }
    })
}

fn connected(endpoint: &str) -> Frontend {
    let mut frontend = frontend();
    frontend.config = std::env::temp_dir().join("chengyi-tsf-no-config");
    frontend.focus_at("notepad.exe".into(), Some(endpoint.to_owned()));
    assert!(frontend.remote.is_some());
    frontend
}

fn text(units: &[u16]) -> String {
    String::from_utf16(units).unwrap()
}

#[test]
fn a_lost_daemon_does_not_interrupt_the_composition() {
    let endpoint = endpoint("replay");
    // The focus and five of the six keys.
    let daemon = daemon(&endpoint, 6, Some("提示"));
    let mut frontend = connected(&endpoint);
    let mut keys = "su3cl3".chars();
    assert!(frontend.key(KeyEvent::char(keys.next().unwrap())));
    assert_eq!(text(&frontend.update.notice), "提示");
    for ch in keys.by_ref().take(4) {
        assert!(frontend.key(KeyEvent::char(ch)));
        assert!(frontend.update.notice.is_empty());
    }
    daemon.join().unwrap();
    assert!(
        frontend.dicts.words.get().is_none(),
        "loaded words too early"
    );
    assert!(frontend.key(KeyEvent::char(keys.next().unwrap())));
    assert!(frontend.remote.is_none());
    assert!(frontend.update.commit.is_empty());
    assert_eq!(text(frontend.update.preedit.as_ref().unwrap()), "你好");
    assert!(frontend.key(KeyEvent::named(NamedKey::Enter)));
    assert_eq!(text(&frontend.update.commit), "你好");
}

#[test]
fn polling_notices_a_lost_daemon_and_redraws_the_composition() {
    let endpoint = endpoint("poll");
    let daemon = daemon(&endpoint, 4, None);
    let mut frontend = connected(&endpoint);
    for ch in "su3".chars() {
        assert!(frontend.key(KeyEvent::char(ch)));
    }
    daemon.join().unwrap();
    assert!(frontend.poll());
    assert_eq!(text(frontend.update.preedit.as_ref().unwrap()), "你");
    assert!(!frontend.poll());
    assert!(frontend.key(KeyEvent::named(NamedKey::Enter)));
    assert_eq!(text(&frontend.update.commit), "你");
}

#[test]
fn a_lost_daemon_keeps_words_that_were_chosen_from_its_candidates() {
    let endpoint = endpoint("chosen");
    let daemon = daemon(&endpoint, 5, None);
    let mut frontend = connected(&endpoint);
    for ch in "su3".chars() {
        assert!(frontend.key(KeyEvent::char(ch)));
    }
    assert!(frontend.key(KeyEvent::named(NamedKey::Down)));
    let shown = text(frontend.update.preedit.as_ref().unwrap());
    daemon.join().unwrap();
    // The digit was meant for the candidate list and must not start another syllable.
    assert!(frontend.key(KeyEvent::char('1')));
    assert_eq!(text(&frontend.update.commit), shown);
    assert_eq!(frontend.update.preedit, Some(vec![]));
}

#[test]
fn settings_saved_in_a_focused_field_apply_before_the_next_composition() {
    let endpoint = endpoint("settings");
    let daemon = daemon(&endpoint, 5, None);
    let config = std::env::temp_dir().join(format!("chengyi-tsf-live-{}", std::process::id()));
    let mut frontend = connected(&endpoint);
    frontend.config = config.clone();
    assert!(frontend.key(KeyEvent::char('s')));
    fs::write(&config, "page_size = 5\n").unwrap();
    frontend.refresh();
    assert_eq!(frontend.page_size(), DEFAULT_PAGE_SIZE);
    assert!(frontend.key(KeyEvent::named(NamedKey::Escape)));
    frontend.refresh();
    assert_eq!(frontend.page_size(), 5);
    frontend.refresh();
    assert!(frontend.key(KeyEvent::char('s')));
    daemon.join().unwrap();
    fs::remove_file(config).unwrap();
}

#[test]
fn symbol_palettes_work_offline() {
    let mut frontend = frontend();
    frontend.plugin_roots = vec![Path::new(env!("CARGO_MANIFEST_DIR")).join("../../data")];
    let chord = KeyEvent {
        mods: mods::CTRL | mods::ALT,
        ..KeyEvent::char('e')
    };
    assert!(frontend.test_key(&chord));
    assert!(frontend.key(chord));
    assert!(frontend.update.picker);
    let first = frontend.update.candidates[0].clone();
    assert!(frontend.test_key(&KeyEvent::char('1')));
    assert!(frontend.key(KeyEvent::char('1')));
    assert_eq!(frontend.update.commit, first);
}

#[test]
fn segments_keep_their_styles_in_utf16_units() {
    let seg = |text: &str, style| PreeditSeg {
        text: text.into(),
        style,
    };
    let update = Update::from(Response {
        handled: true,
        actions: vec![Action::Preedit {
            segments: vec![
                seg("甲𠮷", style::UNDERLINE),
                seg("乙", style::UNDERLINE | style::HIGHLIGHT),
                seg("丙", style::GHOST),
            ],
            cursor: 0,
        }],
    });
    let expected = [
        (3, style::UNDERLINE),
        (1, style::UNDERLINE | style::HIGHLIGHT),
    ];
    assert_eq!(
        update.segments,
        expected.map(|(len, style)| Segment { len, style })
    );
}
