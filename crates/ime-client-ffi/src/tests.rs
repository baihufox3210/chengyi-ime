use super::*;
use ime_protocol::{PreeditSeg, Response, caps, read_frame, write_frame};
use std::path::PathBuf;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::mpsc;
use std::thread;

#[test]
fn guard_turns_panic_into_default() {
    assert_eq!(guard(7, || -> i32 { panic!("boom") }), 7);
    assert_eq!(guard(7, || 3), 3);
}

struct Dir(PathBuf);

impl Dir {
    fn new() -> Self {
        static N: AtomicUsize = AtomicUsize::new(0);
        Dir(std::env::temp_dir().join(format!(
            "ime-ffi-test-{}-{}",
            std::process::id(),
            N.fetch_add(1, Ordering::Relaxed)
        )))
    }

    fn endpoint(&self) -> String {
        self.0
            .join("run")
            .join("d.sock")
            .to_string_lossy()
            .into_owned()
    }
}

impl Drop for Dir {
    fn drop(&mut self) {
        std::fs::remove_dir_all(&self.0).ok();
    }
}

type Handler = Box<dyn FnMut(&mut transport::Stream, u32, &ShellMsg) + Send>;

fn server(
    endpoint: &str,
    connections: usize,
    mut handler: Handler,
) -> mpsc::Receiver<(usize, ShellMsg)> {
    let listener = transport::bind(endpoint).unwrap();
    let (tx, rx) = mpsc::channel();
    thread::spawn(move || {
        for conn in 0..connections {
            let Ok((mut s, _)) = listener.accept() else {
                return;
            };
            while let Ok(Frame::Request { id, msg }) = read_frame(&mut s) {
                handler(&mut s, id, &msg);
                if tx.send((conn, msg)).is_err() {
                    return;
                }
            }
        }
    });
    rx
}

fn reply(s: &mut transport::Stream, id: u32, handled: bool, actions: Vec<Action>) {
    write_frame(
        s,
        &Frame::Response {
            id,
            resp: Response { handled, actions },
        },
    )
    .ok();
}

fn client_for(endpoint: &str) -> ImeClient {
    let mut c = ImeClient::new(endpoint);
    c.timeout = Duration::from_secs(2);
    c.reconnect_interval = Duration::ZERO;
    c
}

fn key(ctx: CtxId, ch: char) -> ShellMsg {
    ShellMsg::Key {
        ctx,
        key: KeyEvent::char(ch),
    }
}

#[test]
fn response_actions_are_tagged_with_the_request_ctx() {
    let d = Dir::new();
    let ep = d.endpoint();
    let _rx = server(
        &ep,
        1,
        Box::new(|s, id, _| reply(s, id, true, vec![Action::Commit("你".into())])),
    );
    let mut c = client_for(&ep);
    assert!(c.request(key(7, 'a'), 7));
    assert_eq!(c.take_actions(), [(7, Action::Commit("你".into()))]);
}

#[test]
fn pushes_arrive_through_read_ready() {
    let d = Dir::new();
    let ep = d.endpoint();
    let _rx = server(
        &ep,
        1,
        Box::new(|s, id, _| {
            reply(s, id, true, vec![]);
            write_frame(
                s,
                &Frame::Push {
                    ctx: 3,
                    actions: vec![Action::Commit("推".into())],
                },
            )
            .ok();
        }),
    );
    let mut c = client_for(&ep);
    c.request(key(3, 'a'), 3);
    let deadline = Instant::now() + Duration::from_secs(2);
    while c.queue.is_empty() && Instant::now() < deadline {
        c.read_ready();
        thread::sleep(Duration::from_millis(10));
    }
    assert_eq!(c.take_actions(), [(3, Action::Commit("推".into()))]);
    assert!(c.is_connected());
}

#[test]
fn timed_out_key_clears_the_session_and_never_applies_its_late_commit() {
    let d = Dir::new();
    let ep = d.endpoint();
    let rx = server(
        &ep,
        2,
        Box::new(|s, id, msg| match msg {
            ShellMsg::Key { key, .. } if key.ch == Some('a') => {
                thread::sleep(Duration::from_millis(150));
                reply(s, id, true, vec![Action::Commit("晚".into())]);
            }
            ShellMsg::Key { .. } => reply(s, id, true, vec![Action::Commit("新".into())]),
            _ => reply(s, id, false, vec![]),
        }),
    );
    let mut c = client_for(&ep);
    let focus = ShellMsg::FocusIn {
        ctx: 5,
        program: "kate".into(),
        caps: 0,
    };
    c.request(focus.clone(), 5);
    assert_eq!(
        rx.recv_timeout(Duration::from_secs(2)).unwrap(),
        (0, focus.clone())
    );
    c.timeout = Duration::from_millis(30);
    let start = Instant::now();
    assert!(!c.request(key(5, 'a'), 5));
    assert!(start.elapsed() < Duration::from_millis(140));
    assert!(!c.is_connected());
    assert_eq!(
        c.take_actions(),
        [
            (
                5,
                Action::Preedit {
                    segments: Vec::new(),
                    cursor: 0
                }
            ),
            (
                5,
                Action::Candidates {
                    items: Vec::new(),
                    selected: 0
                }
            ),
        ]
    );
    assert_eq!(
        rx.recv_timeout(Duration::from_secs(2)).unwrap(),
        (0, key(5, 'a'))
    );
    c.timeout = Duration::from_secs(2);
    assert!(c.request(key(5, 'b'), 5));
    assert_eq!(rx.recv_timeout(Duration::from_secs(2)).unwrap(), (1, focus));
    assert_eq!(
        rx.recv_timeout(Duration::from_secs(2)).unwrap(),
        (1, key(5, 'b'))
    );
    assert_eq!(c.take_actions(), [(5, Action::Commit("新".into()))]);
}

#[test]
fn missing_daemon_passes_keys_and_limits_reconnects() {
    let d = Dir::new();
    let mut c = ImeClient::new(d.endpoint());
    assert!(!c.request(key(1, 'a'), 1));
    let first = c.last_attempt;
    assert!(!c.request(key(1, 'b'), 1));
    assert_eq!(c.last_attempt, first);
    assert!(!c.is_connected());
}

#[test]
fn reconnect_replays_focus_so_password_fields_stay_protected() {
    let d = Dir::new();
    let ep = d.endpoint();
    let rx = server(
        &ep,
        2,
        Box::new(|s, id, msg| {
            if matches!(msg, ShellMsg::Key { .. }) && id == 2 {
                s.shutdown(std::net::Shutdown::Both).ok();
                return;
            }
            reply(s, id, false, vec![]);
        }),
    );
    let mut c = client_for(&ep);
    c.request(
        ShellMsg::FocusIn {
            ctx: 9,
            program: "keepassxc".into(),
            caps: caps::PASSWORD,
        },
        9,
    );
    assert!(!c.request(key(9, 'a'), 9));
    assert!(!c.is_connected());
    c.request(key(9, 'b'), 9);

    let got: Vec<(usize, ShellMsg)> = rx.iter().take(4).collect();
    assert_eq!(got[2].0, 1);
    assert_eq!(
        got[2].1,
        ShellMsg::FocusIn {
            ctx: 9,
            program: "keepassxc".into(),
            caps: caps::PASSWORD,
        }
    );
    assert_eq!(got[3], (1, key(9, 'b')));
}

#[test]
fn destroyed_contexts_are_not_replayed() {
    let mut c = ImeClient::new("/nonexistent/x.sock");
    c.request(
        ShellMsg::FocusIn {
            ctx: 1,
            program: "a".into(),
            caps: 0,
        },
        1,
    );
    c.request(ShellMsg::Destroy { ctx: 1 }, 1);
    assert!(c.contexts.is_empty());
}

extern "C" fn collect(user: *mut c_void, a: *const ImeAction) {
    let out = unsafe { &mut *(user as *mut Vec<(u32, u64, String, u32)>) };
    let a = unsafe { &*a };
    let text = unsafe { CStr::from_ptr(a.text) }
        .to_string_lossy()
        .into_owned();
    out.push((a.kind, a.ctx, text, a.value));
}

#[test]
fn drain_emits_flat_action_sequences() {
    let mut c = ImeClient::new("/nonexistent/x.sock");
    c.queue.extend([
        (
            2,
            Action::Preedit {
                segments: vec![PreeditSeg {
                    text: "你\0好".into(),
                    style: 1,
                }],
                cursor: 6,
            },
        ),
        (
            2,
            Action::Candidates {
                items: vec!["你".into()],
                selected: 0,
            },
        ),
        (2, Action::Notice("提示".into())),
    ]);
    let mut out: Vec<(u32, u64, String, u32)> = Vec::new();
    let n = unsafe { ime_client_drain(&mut c, Some(collect), (&raw mut out).cast()) };
    assert_eq!(n, 3);
    let kinds: Vec<u32> = out.iter().map(|a| a.0).collect();
    assert_eq!(
        kinds,
        [
            IME_ACT_PREEDIT_BEGIN,
            IME_ACT_PREEDIT_SEG,
            IME_ACT_PREEDIT_END,
            IME_ACT_CANDS_BEGIN,
            IME_ACT_CAND,
            IME_ACT_CANDS_END,
            IME_ACT_NOTICE
        ]
    );
    assert_eq!(out[0].3, 6);
    assert_eq!(out[1].2, "你好");
    assert!(c.queue.is_empty());
}

#[test]
fn c_api_tolerates_null_and_invalid_input() {
    unsafe {
        ime_client_free(std::ptr::null_mut());
        assert_eq!(ime_client_fd(std::ptr::null_mut()), -1);
        assert_eq!(ime_client_current_fd(std::ptr::null_mut()), -1);
        ime_client_read_ready(std::ptr::null_mut());
        assert_eq!(ime_key(std::ptr::null_mut(), 1, 'a' as u32, 0, 0), 0);
        assert_eq!(
            ime_focus_in(std::ptr::null_mut(), 1, std::ptr::null(), 0),
            0
        );

        let c = ime_client_new(c"/nonexistent/x.sock".as_ptr());
        assert_eq!(ime_key(c, 1, 0, 9999, 0), 0);
        assert_eq!(ime_client_current_fd(c), -1);
        assert_eq!(ime_surrounding(c, 1, std::ptr::null(), 0), 0);
        ime_client_free(c);
    }
}

#[test]
fn first_focus_is_sent_once() {
    let d = Dir::new();
    let ep = d.endpoint();
    let rx = server(&ep, 1, Box::new(|s, id, _| reply(s, id, false, vec![])));
    let mut c = client_for(&ep);
    c.request(
        ShellMsg::FocusIn {
            ctx: 4,
            program: "kate".into(),
            caps: 0,
        },
        4,
    );
    c.request(key(4, 'a'), 4);
    let got: Vec<ShellMsg> = rx.iter().take(2).map(|(_, m)| m).collect();
    assert!(matches!(got[0], ShellMsg::FocusIn { ctx: 4, .. }));
    assert_eq!(got[1], key(4, 'a'));
}

fn admin_server(
    endpoint: &str,
    mut answer: impl FnMut(AdminReq) -> Vec<Frame> + Send + 'static,
) -> mpsc::Receiver<AdminReq> {
    let listener = transport::bind(endpoint).unwrap();
    let (tx, rx) = mpsc::channel();
    thread::spawn(move || {
        let Ok((mut s, _)) = listener.accept() else {
            return;
        };
        while let Ok(Frame::Admin { id, req }) = read_frame(&mut s) {
            tx.send(req.clone()).ok();
            for f in answer(req) {
                let f = match f {
                    Frame::AdminReply { id: 0, reply } => Frame::AdminReply { id, reply },
                    other => other,
                };
                write_frame(&mut s, &f).ok();
            }
        }
    });
    rx
}

fn done() -> Frame {
    Frame::AdminReply {
        id: 0,
        reply: AdminReply::Done,
    }
}

#[test]
fn admin_requests_round_trip_and_report_errors() {
    let d = Dir::new();
    let ep = d.endpoint();
    let seen = admin_server(&ep, |req| match req {
        AdminReq::AddWord { .. } => vec![Frame::AdminReply {
            id: 0,
            reply: AdminReply::Error("注音無效".into()),
        }],
        AdminReq::ListWords => vec![Frame::AdminReply {
            id: 0,
            reply: AdminReply::Words {
                total: 1,
                words: vec![WordInfo {
                    zhuyin: "ㄋㄧˇ ㄏㄠˇ".into(),
                    text: "妳好".into(),
                    count: 5,
                    manual: true,
                }],
            },
        }],
        _ => vec![done()],
    });
    let mut c = client_for(&ep);
    assert_eq!(
        c.admin(AdminReq::ForgetWord { text: "甲".into() }),
        Ok(AdminReply::Done)
    );
    assert_eq!(
        seen.recv().unwrap(),
        AdminReq::ForgetWord { text: "甲".into() }
    );
    assert_eq!(
        c.admin(AdminReq::AddWord {
            zhuyin: "x".into(),
            text: "y".into()
        }),
        Ok(AdminReply::Error("注音無效".into()))
    );
    let Ok(AdminReply::Words { total, words }) = c.admin(AdminReq::ListWords) else {
        panic!("預期詞表");
    };
    assert_eq!((total, words.len()), (1, 1));
}

#[test]
fn admin_ignores_pushes_that_arrive_before_the_reply() {
    let d = Dir::new();
    let ep = d.endpoint();
    admin_server(&ep, |_| {
        vec![
            Frame::Push {
                ctx: 3,
                actions: vec![Action::Commit("x".into())],
            },
            done(),
        ]
    });
    let mut c = client_for(&ep);
    assert_eq!(c.admin(AdminReq::ClearHistory), Ok(AdminReply::Done));
    assert_eq!(c.take_actions(), vec![(3, Action::Commit("x".into()))]);
}

#[test]
fn admin_reports_a_missing_daemon() {
    let d = Dir::new();
    let mut c = client_for(&d.endpoint());
    assert!(c.admin(AdminReq::ListWords).is_err());
}

#[test]
fn admin_times_out_when_the_daemon_stays_silent() {
    let d = Dir::new();
    let ep = d.endpoint();
    admin_server(&ep, |_| Vec::new());
    let mut c = client_for(&ep);
    c.admin_timeout = Duration::from_millis(100);
    let started = Instant::now();
    assert!(c.admin(AdminReq::ListWords).is_err());
    assert!(started.elapsed() < Duration::from_secs(2));
    assert!(!c.is_connected());
}

extern "C" fn collect_word(
    user: *mut c_void,
    zhuyin: *const c_char,
    text: *const c_char,
    count: u32,
    manual: c_int,
) {
    let out = unsafe { &mut *(user as *mut Vec<(String, String, u32, bool)>) };
    out.push((
        unsafe { self::text(zhuyin) },
        unsafe { self::text(text) },
        count,
        manual != 0,
    ));
}

#[test]
fn c_api_lists_words_and_exposes_the_last_error() {
    let d = Dir::new();
    let ep = d.endpoint();
    admin_server(&ep, |req| match req {
        AdminReq::ListWords => vec![Frame::AdminReply {
            id: 0,
            reply: AdminReply::Words {
                total: 2,
                words: vec![WordInfo {
                    zhuyin: "ㄌㄧˇ".into(),
                    text: "李".into(),
                    count: 2,
                    manual: false,
                }],
            },
        }],
        AdminReq::ListWordsFrom { offset: 1 } => vec![Frame::AdminReply {
            id: 0,
            reply: AdminReply::Words {
                total: 2,
                words: vec![WordInfo {
                    zhuyin: "ㄨㄤˊ".into(),
                    text: "王".into(),
                    count: 1,
                    manual: true,
                }],
            },
        }],
        AdminReq::ClearHistory => vec![Frame::AdminReply {
            id: 0,
            reply: AdminReply::Error("輸入紀錄已停用".into()),
        }],
        _ => vec![done()],
    });
    let ep_c = CString::new(ep).unwrap();
    unsafe {
        let c = ime_client_new(ep_c.as_ptr());
        let mut got: Vec<(String, String, u32, bool)> = Vec::new();
        let mut total = 0u32;
        assert_eq!(
            ime_admin_list(
                c,
                Some(collect_word),
                (&mut got as *mut Vec<_>).cast(),
                &mut total
            ),
            1
        );
        assert_eq!(total, 2);
        assert_eq!(
            got,
            vec![
                ("ㄌㄧˇ".to_string(), "李".to_string(), 2, false),
                ("ㄨㄤˊ".to_string(), "王".to_string(), 1, true)
            ]
        );
        assert_eq!(ime_admin_clear_history(c), 0);
        assert_eq!(
            CStr::from_ptr(ime_admin_error(c)).to_str().unwrap(),
            "輸入紀錄已停用"
        );
        let text = CString::new("李").unwrap();
        assert_eq!(ime_admin_forget(c, text.as_ptr()), 1);
        assert_eq!(ime_admin_forget_learned(c), 1);
        assert_eq!(ime_admin_clear_activity(c), 1);
        ime_client_free(c);
    }
    assert_eq!(unsafe { ime_admin_forget_learned(std::ptr::null_mut()) }, 0);
}

type ModelSeen = Vec<(String, u32, String, String, bool)>;

extern "C" fn collect_model(
    user: *mut c_void,
    path: *const c_char,
    state: u32,
    device: *const c_char,
    error: *const c_char,
    locked: c_int,
) {
    let out = unsafe { &mut *(user as *mut ModelSeen) };
    out.push((
        unsafe { text(path) },
        state,
        unsafe { text(device) },
        unsafe { text(error) },
        locked != 0,
    ));
}

#[test]
fn c_api_reports_and_switches_the_model() {
    let d = Dir::new();
    let ep = d.endpoint();
    let seen = admin_server(&ep, |req| match req {
        AdminReq::ModelStatus => vec![Frame::AdminReply {
            id: 0,
            reply: AdminReply::Model(ModelInfo {
                path: "/m/模型.gguf".into(),
                state: ModelState::Idle,
                device: "CPU".into(),
                error: String::new(),
                locked: false,
            }),
        }],
        AdminReq::SetModel { path } if path.is_empty() => vec![Frame::AdminReply {
            id: 0,
            reply: AdminReply::Error("已用 --no-llm 停用語言模型".into()),
        }],
        _ => vec![done()],
    });
    let ep_c = CString::new(ep).unwrap();
    unsafe {
        let c = ime_client_new(ep_c.as_ptr());
        let mut got = ModelSeen::new();
        assert_eq!(
            ime_admin_model_status(c, Some(collect_model), (&mut got as *mut ModelSeen).cast()),
            1
        );
        assert_eq!(
            got,
            vec![(
                "/m/模型.gguf".to_string(),
                IME_MODEL_IDLE,
                "CPU".to_string(),
                String::new(),
                false
            )]
        );
        let path = CString::new("/m/other.gguf").unwrap();
        assert_eq!(ime_admin_set_model(c, path.as_ptr()), 1);
        assert_eq!(ime_admin_set_model(c, c"".as_ptr()), 0);
        assert_eq!(
            CStr::from_ptr(ime_admin_error(c)).to_str().unwrap(),
            "已用 --no-llm 停用語言模型"
        );
        ime_client_free(c);
    }
    assert_eq!(seen.recv().unwrap(), AdminReq::ModelStatus);
    assert_eq!(
        seen.recv().unwrap(),
        AdminReq::SetModel {
            path: "/m/other.gguf".into()
        }
    );
}

#[test]
fn inactive_contexts_are_not_replayed() {
    let mut c = ImeClient::new("/nonexistent/x.sock");
    c.request(
        ShellMsg::FocusIn {
            ctx: 1,
            program: "test".into(),
            caps: 0,
        },
        1,
    );
    c.request(ShellMsg::FocusOut { ctx: 1 }, 1);
    assert!(c.contexts.is_empty());
}

#[test]
fn incomplete_word_pages_stop_without_a_retry_loop() {
    let d = Dir::new();
    let ep = d.endpoint();
    let seen = admin_server(&ep, |_| {
        vec![Frame::AdminReply {
            id: 0,
            reply: AdminReply::Words {
                total: 1,
                words: Vec::new(),
            },
        }]
    });
    let mut c = client_for(&ep);
    assert!(c.list_words().is_err());
    assert_eq!(seen.try_iter().count(), 1);
}

#[test]
fn changing_fields_drops_in_flight_preedit_for_that_context_only() {
    let d = Dir::new();
    let ep = d.endpoint();
    let _rx = server(
        &ep,
        1,
        Box::new(|s, id, _| {
            for ctx in [2, 3] {
                write_frame(
                    s,
                    &Frame::Push {
                        ctx,
                        actions: vec![Action::Candidates {
                            items: vec!["舊文字".into()],
                            selected: 0,
                        }],
                    },
                )
                .unwrap();
            }
            reply(
                s,
                id,
                false,
                vec![Action::Candidates {
                    items: vec![],
                    selected: 0,
                }],
            );
        }),
    );
    let mut c = client_for(&ep);
    c.request(
        ShellMsg::FocusIn {
            ctx: 3,
            program: "editor".into(),
            caps: ime_protocol::caps::SENSITIVE,
        },
        3,
    );
    let actions = c.take_actions();
    assert_eq!(actions.len(), 2);
    assert_eq!(actions[0].0, 2);
    assert!(matches!(&actions[1], (3, Action::Candidates {items, ..}) if items.is_empty()));
}

#[test]
fn null_callbacks_are_rejected_without_ub() {
    unsafe {
        let c = ime_client_new(c"/nonexistent/x.sock".as_ptr());
        let u = std::ptr::null_mut();
        assert_eq!(ime_client_drain(c, None, u), 0);
        assert_eq!(ime_admin_list(c, None, u, std::ptr::null_mut()), 0);
        assert_eq!(ime_admin_list_plugins(c, None, u), 0);
        assert_eq!(ime_admin_model_status(c, None, u), 0);
        ime_client_free(c);
    }
}

#[test]
fn stale_admin_replies_do_not_overwrite_the_current_one() {
    let d = Dir::new();
    let ep = d.endpoint();
    admin_server(&ep, |_| {
        vec![
            Frame::AdminReply {
                id: 9999,
                reply: AdminReply::Error("stale".into()),
            },
            done(),
        ]
    });
    let mut c = client_for(&ep);
    assert!(matches!(
        c.admin(AdminReq::ClearHistory),
        Ok(AdminReply::Done)
    ));
}

#[test]
fn surrounding_sends_only_bounded_utf8_before_cursor() {
    let d = Dir::new();
    let ep = d.endpoint();
    let rx = server(&ep, 1, Box::new(|s, id, _| reply(s, id, true, vec![])));
    let mut c = client_for(&ep);
    let tail = "😀".repeat(ime_protocol::SURROUNDING_CHARS);
    let prefix = "字".repeat(90_000) + &tail;
    let doc = CString::new(format!("{prefix}右邊")).unwrap();
    for (cursor, expected) in [(prefix.len() + 1, tail.as_str()), (0, ""), (3, "字")] {
        assert_eq!(
            unsafe { ime_surrounding(&mut c, 2, doc.as_ptr(), cursor as u32) },
            1
        );
        assert_eq!(
            rx.recv().unwrap().1,
            ShellMsg::Surrounding {
                ctx: 2,
                text: expected.to_owned(),
                cursor: expected.len() as u32,
            }
        );
    }
}

#[test]
fn sized_surrounding_handles_nonterminated_utf8_and_embedded_nuls() {
    let d = Dir::new();
    let ep = d.endpoint();
    let rx = server(&ep, 1, Box::new(|s, id, _| reply(s, id, true, vec![])));
    let mut c = client_for(&ep);
    let text = "左\0😀右";
    let tail = "😀".repeat(ime_protocol::SURROUNDING_CHARS);
    let prefix = "字".repeat(90_000) + &tail;
    let doc = format!("{prefix}{}", "右".repeat(90_000));
    for (input, cursor, expected) in [
        (text, 0, ""),
        (text, "左\0".len() + 1, "左\0"),
        (text, usize::MAX, text),
        (doc.as_str(), prefix.len(), tail.as_str()),
    ] {
        assert_eq!(
            unsafe { ime_surrounding_n(&mut c, 2, input.as_ptr().cast(), input.len(), cursor) },
            1
        );
        assert_eq!(
            rx.recv().unwrap().1,
            ShellMsg::Surrounding {
                ctx: 2,
                text: expected.to_owned(),
                cursor: expected.len() as u32,
            }
        );
    }
}

#[test]
fn opt_in_surrounding_bounds_both_sides_and_preserves_the_byte_cursor() {
    let d = Dir::new();
    let ep = d.endpoint();
    let rx = server(&ep, 1, Box::new(|s, id, _| reply(s, id, true, vec![])));
    let mut c = client_for(&ep);
    assert_eq!(unsafe { ime_focus_in(&mut c, 2, c"kate".as_ptr(), 0) }, 1);
    assert!(matches!(rx.recv().unwrap().1, ShellMsg::FocusIn { .. }));
    let left = "字".repeat(ime_protocol::SURROUNDING_CHARS);
    let right = "右😀\0右😀123";
    assert_eq!(right.chars().count(), ime_protocol::RIGHT_CONTEXT_CHARS);
    let prefix = "a".repeat(90_000) + &left;
    let right_doc = format!("{right}{}", "無".repeat(90_000));
    let doc = format!("{prefix}{right_doc}");
    for (input, cursor, expected_left, expected_right) in [
        (doc.as_str(), prefix.len(), left.as_str(), right),
        (right_doc.as_str(), 0, "", right),
        ("左😀右", "左".len() + 1, "左", ""),
        ("左😀右", usize::MAX, "左😀右", ""),
        ("", 0, "", ""),
    ] {
        assert_eq!(
            unsafe {
                ime_surrounding_with_right_n(&mut c, 2, input.as_ptr().cast(), input.len(), cursor)
            },
            1
        );
        assert_eq!(
            rx.recv().unwrap().1,
            ShellMsg::Surrounding {
                ctx: 2,
                text: format!("{expected_left}{expected_right}"),
                cursor: expected_left.len() as u32,
            }
        );
    }
}

#[test]
fn opt_in_surrounding_does_not_send_text_for_private_or_inactive_contexts() {
    let d = Dir::new();
    let ep = d.endpoint();
    let rx = server(&ep, 1, Box::new(|s, id, _| reply(s, id, true, vec![])));
    let mut c = client_for(&ep);
    let snapshot = |c: &mut ImeClient| unsafe {
        ime_surrounding_with_right_n(c, 2, c"秘密".as_ptr(), "秘密".len(), 0)
    };
    assert_eq!(snapshot(&mut c), 0);
    for (program, flags) in [
        (c"org.keepassxc.KeePassXC", 0),
        (c"org.kde.konsole", 0),
        (c"kate", caps::PASSWORD),
        (c"kate", caps::SENSITIVE),
        (c"kate", caps::TERMINAL),
    ] {
        assert_eq!(
            unsafe { ime_focus_in(&mut c, 2, program.as_ptr(), flags) },
            1
        );
        assert!(matches!(rx.recv().unwrap().1, ShellMsg::FocusIn { .. }));
        assert_eq!(snapshot(&mut c), 0);
    }
    assert_eq!(unsafe { ime_focus_out(&mut c, 2) }, 1);
    assert!(matches!(rx.recv().unwrap().1, ShellMsg::FocusOut { .. }));
    assert_eq!(snapshot(&mut c), 0);
}
