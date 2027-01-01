use super::*;

fn push_payload(body: &[u8]) -> Vec<u8> {
    let mut v = vec![3u8];
    v.extend_from_slice(&0u64.to_le_bytes());
    v.extend_from_slice(body);
    v
}

#[test]
fn roundtrip() {
    let frames = vec![
        Frame::Request {
            id: 7,
            msg: ShellMsg::Key {
                ctx: 42,
                key: KeyEvent::char('感'),
            },
        },
        Frame::Request {
            id: 8,
            msg: ShellMsg::FocusIn {
                ctx: 1,
                program: "firefox".into(),
                caps: caps::PREEDIT,
            },
        },
        Frame::Response {
            id: 7,
            resp: Response {
                handled: true,
                actions: vec![
                    Action::Preedit {
                        segments: vec![PreeditSeg {
                            text: "你好".into(),
                            style: style::UNDERLINE,
                        }],
                        cursor: 6,
                    },
                    Action::Candidates {
                        items: vec!["感".into(), "敢".into()],
                        selected: 0,
                    },
                    Action::Commit("x".into()),
                    Action::Notice("詞庫".into()),
                ],
            },
        },
        Frame::Push {
            ctx: 3,
            actions: vec![],
        },
    ];
    let mut fb = FrameBuf::default();
    for f in &frames {
        let bytes = f.encode().unwrap();
        let (a, b) = bytes.split_at(bytes.len() / 2);
        fb.push(a).unwrap();
        fb.push(b).unwrap();
    }
    for f in &frames {
        assert_eq!(&fb.pop().unwrap().unwrap(), f);
    }
    assert!(fb.pop().is_none());
}

#[test]
fn huge_count_rejected() {
    let p = push_payload(&u32::MAX.to_le_bytes());
    assert!(matches!(
        Frame::decode(&p),
        Err(ProtoError::TooManyItems { .. })
    ));
}

#[test]
fn count_larger_than_payload_is_truncated() {
    let p = push_payload(&500u32.to_le_bytes());
    assert!(matches!(
        Frame::decode(&p),
        Err(ProtoError::Truncated { .. })
    ));
}

#[test]
fn huge_string_len_rejected() {
    let mut body = 1u32.to_le_bytes().to_vec();
    body.push(1);
    body.extend_from_slice(&0x7FFF_FFFFu32.to_le_bytes());
    assert!(matches!(
        Frame::decode(&push_payload(&body)),
        Err(ProtoError::TooLarge { .. })
    ));
}

#[test]
fn trailing_bytes_rejected() {
    let mut bytes = Frame::Push {
        ctx: 1,
        actions: vec![],
    }
    .encode()
    .unwrap();
    bytes.push(0);
    assert_eq!(
        Frame::decode(&bytes[4..]),
        Err(ProtoError::TrailingBytes(1))
    );
}

#[test]
fn bad_utf8_rejected() {
    let mut body = 1u32.to_le_bytes().to_vec();
    body.push(1);
    body.extend_from_slice(&1u32.to_le_bytes());
    body.push(0xFF);
    assert_eq!(
        Frame::decode(&push_payload(&body)),
        Err(ProtoError::BadUtf8)
    );
}

#[test]
fn surrogate_char_rejected() {
    let mut p = vec![1u8];
    p.extend_from_slice(&0u32.to_le_bytes());
    p.push(3);
    p.extend_from_slice(&0u64.to_le_bytes());
    p.extend_from_slice(&0xD800u32.to_le_bytes());
    p.extend_from_slice(&0u32.to_le_bytes());
    p.extend_from_slice(&0u32.to_le_bytes());
    assert_eq!(Frame::decode(&p), Err(ProtoError::BadChar(0xD800)));
}

#[test]
fn admin_frames_roundtrip() {
    let frames = vec![
        Frame::Admin {
            id: 99,
            req: AdminReq::ListWordsFrom { offset: 4096 },
        },
        Frame::Admin {
            id: 1,
            req: AdminReq::ListWords,
        },
        Frame::Admin {
            id: 2,
            req: AdminReq::ForgetWord {
                text: "王小名".into(),
            },
        },
        Frame::Admin {
            id: 3,
            req: AdminReq::AddWord {
                zhuyin: "ㄨㄤˊ ㄒㄧㄠˇ ㄇㄧㄥˊ".into(),
                text: "王小明".into(),
            },
        },
        Frame::Admin {
            id: 4,
            req: AdminReq::ForgetLearned,
        },
        Frame::Admin {
            id: 5,
            req: AdminReq::ClearHistory,
        },
        Frame::Admin {
            id: 10,
            req: AdminReq::ClearActivity,
        },
        Frame::Admin {
            id: 6,
            req: AdminReq::ModelStatus,
        },
        Frame::Admin {
            id: 7,
            req: AdminReq::SetModel {
                path: "/tmp/模型.gguf".into(),
            },
        },
        Frame::Admin {
            id: 8,
            req: AdminReq::ListPlugins,
        },
        Frame::Admin {
            id: 11,
            req: AdminReq::Version,
        },
        Frame::AdminReply {
            id: 11,
            reply: AdminReply::Version("1.2.3".into()),
        },
        Frame::AdminReply {
            id: 1,
            reply: AdminReply::Words {
                total: 9,
                words: vec![WordInfo {
                    zhuyin: "ㄌㄧˇ ㄏㄨㄚˋ".into(),
                    text: "李華".into(),
                    count: 3,
                    manual: true,
                }],
            },
        },
        Frame::AdminReply {
            id: 2,
            reply: AdminReply::Done,
        },
        Frame::AdminReply {
            id: 3,
            reply: AdminReply::Error("注音無效".into()),
        },
        Frame::AdminReply {
            id: 4,
            reply: AdminReply::Model(ModelInfo {
                path: "/usr/share/chengyi-ime/models/model.gguf".into(),
                state: ModelState::Failed,
                device: "CPU".into(),
                error: "檔案損壞".into(),
                locked: true,
            }),
        },
        Frame::AdminReply {
            id: 8,
            reply: AdminReply::Plugins(vec![PluginInfo {
                name: "常用符號".into(),
                description: "符號與片語".into(),
                words: 1,
                phrases: 2,
                abbrevs: 3,
            }]),
        },
    ];
    for f in frames {
        let bytes = f.encode().unwrap();
        assert_eq!(Frame::decode(&bytes[4..]).unwrap(), f);
    }
}

#[test]
fn admin_frames_reject_bad_input() {
    assert!(matches!(
        Frame::decode(&[4, 0, 0, 0, 0, 255]),
        Err(ProtoError::UnknownTag { .. })
    ));
    assert!(matches!(
        Frame::decode(&[5, 0, 0, 0, 0, 9]),
        Err(ProtoError::UnknownTag { .. })
    ));
    let mut huge = vec![5, 0, 0, 0, 0, 1, 0, 0, 0, 0];
    huge.extend_from_slice(&u32::MAX.to_le_bytes());
    assert!(Frame::decode(&huge).is_err());
    let mut lying = vec![5, 0, 0, 0, 0, 1, 0, 0, 0, 0];
    lying.extend_from_slice(&5000u32.to_le_bytes());
    assert!(matches!(
        Frame::decode(&lying),
        Err(ProtoError::Truncated { .. })
    ));
    let mut trailing = Frame::Admin {
        id: 1,
        req: AdminReq::ListWords,
    }
    .encode()
    .unwrap();
    trailing.push(0);
    assert!(matches!(
        Frame::decode(&trailing[4..]),
        Err(ProtoError::TrailingBytes(1))
    ));
}

#[test]
fn oversized_word_list_is_refused_when_encoding() {
    let words = vec![
        WordInfo {
            zhuyin: String::new(),
            text: String::new(),
            count: 0,
            manual: false,
        };
        MAX_WORDS + 1
    ];
    let f = Frame::AdminReply {
        id: 1,
        reply: AdminReply::Words { total: 0, words },
    };
    assert!(f.encode().is_err());
}

#[test]
fn unknown_named_key_rejected() {
    let mut p = vec![1u8];
    p.extend_from_slice(&0u32.to_le_bytes());
    p.push(3);
    p.extend_from_slice(&0u64.to_le_bytes());
    p.extend_from_slice(&0u32.to_le_bytes());
    p.extend_from_slice(&99u32.to_le_bytes());
    p.extend_from_slice(&0u32.to_le_bytes());
    assert_eq!(Frame::decode(&p), Err(ProtoError::UnknownNamedKey(99)));
}

#[test]
fn encode_rejects_nul_char() {
    let f = Frame::Request {
        id: 1,
        msg: ShellMsg::Key {
            ctx: 1,
            key: KeyEvent::char('\0'),
        },
    };
    assert_eq!(f.encode(), Err(ProtoError::BadChar(0)));
}

#[test]
fn encode_rejects_oversize_string() {
    let f = Frame::Push {
        ctx: 1,
        actions: vec![Action::Commit("a".repeat(MAX_STR_LEN + 1))],
    };
    assert!(matches!(f.encode(), Err(ProtoError::TooLarge { .. })));
}

#[test]
fn read_frame_rejects_oversize_before_alloc() {
    let prefix = ((MAX_FRAME_LEN + 1) as u32).to_le_bytes();
    let mut src: &[u8] = &prefix;
    let err = read_frame(&mut src).unwrap_err();
    assert_eq!(err.kind(), io::ErrorKind::InvalidData);
}

#[test]
fn framebuf_poisons_on_oversize_prefix() {
    let mut fb = FrameBuf::default();
    fb.push(&((MAX_FRAME_LEN + 1) as u32).to_le_bytes())
        .unwrap();
    assert!(matches!(fb.pop(), Some(Err(ProtoError::TooLarge { .. }))));
    assert!(matches!(fb.pop(), Some(Err(ProtoError::Poisoned))));
    assert_eq!(fb.push(&[0]), Err(ProtoError::Poisoned));
}

#[test]
fn framebuf_recovers_after_bad_content() {
    let mut fb = FrameBuf::default();
    fb.push(&[1, 0, 0, 0, 9]).unwrap();
    let good = Frame::Push {
        ctx: 5,
        actions: vec![],
    }
    .encode()
    .unwrap();
    fb.push(&good).unwrap();
    assert!(matches!(fb.pop(), Some(Err(ProtoError::UnknownTag { .. }))));
    assert_eq!(
        fb.pop().unwrap().unwrap(),
        Frame::Push {
            ctx: 5,
            actions: vec![]
        }
    );
}

#[test]
fn framebuf_rejects_unbounded_input() {
    let mut fb = FrameBuf::default();
    let chunk = vec![0u8; MAX_BUFFERED + 1];
    assert!(matches!(
        fb.push(&chunk),
        Err(ProtoError::BufferOverflow { .. })
    ));
}

#[test]
fn shell_msg_ctx_can_be_read_and_rewritten() {
    let mut m = ShellMsg::Key {
        ctx: 3,
        key: KeyEvent::char('a'),
    };
    assert_eq!(m.ctx(), 3);
    *m.ctx_mut() = 9;
    assert_eq!(m.ctx(), 9);
}

#[test]
fn model_reply_rejects_unknown_state() {
    let mut bytes = Frame::AdminReply {
        id: 1,
        reply: AdminReply::Model(ModelInfo {
            path: String::new(),
            state: ModelState::Ready,
            device: String::new(),
            error: String::new(),
            locked: false,
        }),
    }
    .encode()
    .unwrap();
    bytes[4 + 1 + 4 + 1 + 4] = 9;
    assert_eq!(
        Frame::decode(&bytes[4..]),
        Err(ProtoError::UnknownTag {
            field: "模型狀態",
            tag: 9
        })
    );
}

#[test]
fn word_pages_fit_the_wire_limit_for_learned_sentences() {
    let item = WordInfo {
        zhuyin: "ㄒㄧㄤˇ ".repeat(20),
        text: "想".repeat(20),
        count: 1,
        manual: false,
    };
    let words = word_page(std::iter::repeat_n(item, MAX_WORDS));
    assert!(!words.is_empty() && words.len() < MAX_WORDS);
    let frame = Frame::AdminReply {
        id: 1,
        reply: AdminReply::Words {
            total: MAX_WORDS as u32,
            words,
        },
    };
    assert!(frame.encode().unwrap().len() <= MAX_FRAME_LEN + 4);
}
