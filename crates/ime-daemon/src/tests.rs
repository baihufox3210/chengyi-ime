use super::*;
use ime_core::Lexicon;
use ime_core::llm::LlmJob;
use ime_platform::transport::Stream;
use ime_protocol::{Action, KeyEvent, NamedKey, Response};

#[cfg(unix)]
fn stream_pair() -> (Stream, Stream) {
    Stream::pair().unwrap()
}

#[cfg(windows)]
fn stream_pair() -> (Stream, Stream) {
    static NEXT: AtomicU64 = AtomicU64::new(0);
    let endpoint = format!(
        "{}-test-{}-{}",
        paths::ipc_endpoint(),
        std::process::id(),
        NEXT.fetch_add(1, Ordering::Relaxed)
    );
    let listener = transport::bind(&endpoint).unwrap();
    let client = transport::connect(&endpoint).unwrap();
    let server = listener.incoming().next().unwrap().unwrap();
    (client, server)
}

fn args(v: &[&str]) -> Result<Option<Args>, String> {
    parse_args(v.iter().map(|s| s.to_string()))
}

fn english() -> Arc<EnglishLexicon> {
    Arc::new(EnglishLexicon::from_list(SAMPLE_EN).unwrap())
}

#[test]
fn parses_flags_and_values() {
    let a = args(&[
        "--lexicon",
        "a.tsv",
        "--model",
        "m.gguf",
        "--llm-threads",
        "4",
        "--gpu-layers",
        "0",
        "--llm-idle",
        "60",
        "--check",
        "--endpoint",
        "test.sock",
        "--no-history",
    ])
    .unwrap()
    .unwrap();
    assert_eq!(a.lexicon, Some("a.tsv".into()));
    assert_eq!(a.model, Some("m.gguf".into()));
    assert_eq!(a.llm_threads, Some(4));
    assert_eq!(a.gpu_layers, Some(0));
    assert_eq!(a.llm_idle, Some(60));
    assert_eq!(a.endpoint.as_deref(), Some("test.sock"));
    assert!(a.check);
    assert!(a.no_history && !a.no_llm);
    assert_eq!(args(&["--help"]), Ok(None));
}

#[test]
fn rejects_bad_arguments() {
    assert!(args(&["--endpoint"]).unwrap_err().contains("需要參數"));
    assert!(args(&["--llm-threads", "0"]).is_err());
    assert!(args(&["--llm-threads", "x"]).is_err());
    assert!(args(&["--gpu-layers", "-1"]).is_err());
    assert!(args(&["--llm-idle", "x"]).is_err());
    assert!(args(&["--bogus"]).unwrap_err().contains("未知參數"));
    assert!(args(&["--key-store", "file"]).is_err());
}

#[test]
fn explicit_model_flags_override_the_config_independently() {
    let (mut settings, errors) =
        config::parse("llm_idle = 60\nllm_threads = 12\ngpu_layers = 20\n");
    assert!(errors.is_empty());
    let from_file = settings;
    Args::default().apply_model_overrides(&mut settings);
    assert_eq!(settings, from_file);

    args(&["--llm-idle", "0", "--gpu-layers", "0"])
        .unwrap()
        .unwrap()
        .apply_model_overrides(&mut settings);
    assert_eq!(settings.llm_idle, 0);
    assert_eq!(settings.llm_threads, 12);
    assert_eq!(settings.gpu_layers, 0);

    args(&["--llm-threads", "8"])
        .unwrap()
        .unwrap()
        .apply_model_overrides(&mut settings);
    assert_eq!(settings.llm_threads, 8);
}

#[test]
fn effects_map_to_history_events() {
    let (ev, record) = to_event(Effect::CandidateChosen {
        ctx: 1,
        program: "kate".into(),
        zhuyin: "ㄍㄢˇ".into(),
        chosen: "敢".into(),
        record: false,
    })
    .unwrap();
    assert!(!record);
    assert_eq!(
        ev,
        HistoryEvent::CandidateChosen {
            program: "kate".into(),
            zhuyin: "ㄍㄢˇ".into(),
            chosen: "敢".into(),
        }
    );
    let job = LlmJob {
        ctx: 1,
        generation: 0,
        context: String::new(),
        right_context: String::new(),
        candidates: vec![],
        costs: vec![],
        shown: Default::default(),
        resegmented: Vec::new(),
        guided_start: None,
        splits: vec![],
        want_prediction: false,
        completion: None,
        reading: None,
    };
    assert!(to_event(Effect::Llm(job)).is_none());
}

#[test]
fn refuses_to_steal_a_live_endpoint() {
    let dir = std::env::temp_dir().join(format!("chengyi-daemon-test-{}", std::process::id()));
    #[cfg(windows)]
    let ep = format!("{}-bind-test-{}", paths::ipc_endpoint(), std::process::id());
    #[cfg(unix)]
    let ep = dir
        .join("run")
        .join("d.sock")
        .to_string_lossy()
        .into_owned();
    let _live = transport::bind_exclusive(&ep).unwrap();
    assert_eq!(
        transport::bind_exclusive(&ep).unwrap_err().kind(),
        io::ErrorKind::AddrInUse
    );
    std::fs::remove_dir_all(&dir).ok();
}

#[test]
fn service_check_requires_a_live_protocol_reply() {
    #[cfg(unix)]
    let dir = TempDir::new();
    #[cfg(windows)]
    let endpoint = format!(
        "{}-check-test-{}",
        paths::ipc_endpoint(),
        std::process::id()
    );
    #[cfg(unix)]
    let endpoint = dir.0.join("daemon.sock").to_string_lossy().into_owned();
    let (listener, _instance_lock) = transport::bind_exclusive(&endpoint).unwrap();
    let (shared, _worker) = shared();
    let server = thread::spawn(move || {
        let stream = listener.incoming().next().unwrap().unwrap();
        assert_eq!(
            serve(&shared, stream).unwrap_err().kind(),
            io::ErrorKind::UnexpectedEof
        );
    });

    check_service(Some(endpoint.clone())).unwrap();
    server.join().unwrap();
    assert!(check_service(Some(endpoint)).is_err());
}

fn shared() -> (Arc<Shared>, PredictorWorker) {
    let engine = Engine::new(
        Box::new(Dachen),
        Arc::new(MemLexicon::from_tsv(SAMPLE_LEX).unwrap()),
        english(),
        EngineConfig {
            enable_llm: false,
            ..EngineConfig::default()
        },
    );
    let worker = PredictorWorker::spawn(Predictor::new(
        Box::new(NullModel),
        PredictorConfig::default(),
    ));
    let shared = Arc::new(Shared {
        page_idle: None,
        engine: Mutex::new(engine),
        routes: Mutex::new(HashMap::new()),
        next_ctx: AtomicU64::new(1),
        predictor: worker.handle(),
        history: None,
        notices: Mutex::new(Vec::new()),
        config: None,
        model: None,
        plugin_catalog: Mutex::new(AdminReply::Plugins(vec![])),
    });
    (shared, worker)
}

fn request(stream: &mut Stream, id: u32, msg: ShellMsg) -> Response {
    write_frame(stream, &Frame::Request { id, msg }).unwrap();
    match read_frame(stream).unwrap() {
        Frame::Response { id: got, resp } => {
            assert_eq!(got, id);
            resp
        }
        other => panic!("預期 Response，收到 {other:?}"),
    }
}

#[test]
fn a_model_result_cannot_reopen_preedit_after_reset() {
    let (shared, worker) = shared();
    lock(&shared.engine).set_llm(true);
    let (mut client, handle) = spawn_client(&shared);
    client
        .set_read_timeout(Some(Duration::from_secs(5)))
        .unwrap();
    let ctx = 10;
    request(
        &mut client,
        1,
        ShellMsg::FocusIn {
            ctx,
            program: "kate".into(),
            caps: 0,
        },
    );
    for (i, ch) in "su3".chars().enumerate() {
        request(
            &mut client,
            2 + i as u32,
            ShellMsg::Key {
                ctx,
                key: KeyEvent::char(ch),
            },
        );
    }
    let mut result = worker
        .results()
        .recv_timeout(Duration::from_secs(2))
        .unwrap();
    while let Ok(next) = worker.results().recv_timeout(Duration::from_millis(100)) {
        result = next;
    }
    result.ghost = Some("好".into());
    apply_result(&shared, result.clone());
    assert!(matches!(
        read_frame(&mut client).unwrap(),
        Frame::Push { ctx: 10, .. }
    ));

    request(&mut client, 5, ShellMsg::Reset { ctx });
    apply_result(&shared, result);
    request(&mut client, 6, ShellMsg::Reset { ctx });
    drop(client);
    handle.join().unwrap().unwrap_err();
}

#[test]
fn serves_a_typing_session_end_to_end() {
    let (shared, _worker) = shared();
    let (mut client, server) = stream_pair();
    client
        .set_read_timeout(Some(Duration::from_secs(5)))
        .unwrap();
    let s = Arc::clone(&shared);
    let handle = thread::spawn(move || serve(&s, server));

    request(
        &mut client,
        1,
        ShellMsg::FocusIn {
            ctx: 7,
            program: "kate".into(),
            caps: 0,
        },
    );
    assert_eq!(lock(&shared.routes).len(), 1);
    for (i, c) in "su3cl3".chars().enumerate() {
        let r = request(
            &mut client,
            10 + i as u32,
            ShellMsg::Key {
                ctx: 7,
                key: KeyEvent::char(c),
            },
        );
        assert!(r.handled);
    }
    let r = request(
        &mut client,
        99,
        ShellMsg::Key {
            ctx: 7,
            key: KeyEvent::named(NamedKey::Enter),
        },
    );
    assert!(r.actions.contains(&Action::Commit("你好".into())));

    drop(client);
    let err = handle.join().unwrap().unwrap_err();
    assert_eq!(err.kind(), io::ErrorKind::UnexpectedEof);
    assert!(lock(&shared.routes).is_empty());
}

fn spawn_client(shared: &Arc<Shared>) -> (Stream, thread::JoinHandle<io::Result<()>>) {
    let (client, server) = stream_pair();
    client
        .set_read_timeout(Some(Duration::from_secs(5)))
        .unwrap();
    let s = Arc::clone(shared);
    (client, thread::spawn(move || serve(&s, server)))
}

fn focus(stream: &mut Stream, id: u32, ctx: CtxId, program: &str, caps: u32) -> Response {
    request(
        stream,
        id,
        ShellMsg::FocusIn {
            ctx,
            program: program.into(),
            caps,
        },
    )
}

fn notices_in(r: &Response) -> Vec<&str> {
    r.actions
        .iter()
        .filter_map(|a| match a {
            Action::Notice(t) => Some(t.as_str()),
            _ => None,
        })
        .collect()
}

#[test]
fn notices_are_announced_once_per_connection_on_a_visible_field() {
    let (shared, _worker) = shared();
    lock(&shared.notices).push("甲".into());
    let (mut client, _handle) = spawn_client(&shared);

    assert!(notices_in(&focus(&mut client, 1, 1, "konsole", 0)).is_empty());
    assert!(notices_in(&focus(&mut client, 2, 2, "kate", caps::PASSWORD)).is_empty());
    assert_eq!(notices_in(&focus(&mut client, 3, 3, "kate", 0)), ["甲"]);
    assert!(notices_in(&focus(&mut client, 4, 3, "kate", 0)).is_empty());

    lock(&shared.notices).push("乙".into());
    assert_eq!(notices_in(&focus(&mut client, 5, 3, "kate", 0)), ["乙"]);

    let (mut other, _handle) = spawn_client(&shared);
    assert_eq!(
        notices_in(&focus(&mut other, 1, 1, "kate", 0)),
        ["甲", "乙"]
    );
}

#[test]
fn a_history_that_cannot_open_leaves_a_notice() {
    let (shared, _worker) = shared();
    let (_tx, rx) = mpsc::channel();
    let h = spawn_history(&shared, || None, rx);
    h.join().unwrap();
    assert_eq!(*lock(&shared.notices), [HISTORY_OFF_NOTICE]);
}

#[test]
fn the_first_run_tip_is_given_once() {
    let dir = TempDir::new();
    assert_eq!(take_first_run_tip(&dir.0).as_deref(), Some(FIRST_RUN_TIP));
    assert_eq!(take_first_run_tip(&dir.0), None);
}

fn type_keys(stream: &mut Stream, ctx: CtxId, keys: &str) -> Response {
    let mut last = Response::default();
    for (i, c) in keys.chars().enumerate() {
        last = request(
            stream,
            i as u32,
            ShellMsg::Key {
                ctx,
                key: KeyEvent::char(c),
            },
        );
    }
    last
}

fn preedit(r: &Response) -> String {
    r.actions
        .iter()
        .find_map(|a| match a {
            Action::Preedit { segments, .. } => {
                Some(segments.iter().map(|s| s.text.as_str()).collect())
            }
            _ => None,
        })
        .unwrap_or_default()
}

#[test]
fn same_ctx_from_two_connections_stays_separate() {
    let (shared, _worker) = shared();
    let (mut a, _ha) = spawn_client(&shared);
    let (mut b, _hb) = spawn_client(&shared);
    assert_eq!(preedit(&type_keys(&mut a, 1, "su3")), "你");
    assert_eq!(preedit(&type_keys(&mut b, 1, "e03")), "感");
    assert_eq!(preedit(&type_keys(&mut a, 1, "cl3")), "你好");
    let externals: Vec<CtxId> = lock(&shared.routes).values().map(|r| r.external).collect();
    assert_eq!(externals, [1, 1]);
}

#[test]
fn disconnect_drops_engine_state_of_that_connection() {
    let (shared, _worker) = shared();
    let (mut a, ha) = spawn_client(&shared);
    let (mut b, _hb) = spawn_client(&shared);
    type_keys(&mut a, 1, "su3");
    type_keys(&mut b, 1, "e03");
    let ids: Vec<CtxId> = lock(&shared.routes).keys().copied().collect();
    drop(a);
    ha.join().unwrap().ok();
    let left: Vec<String> = ids
        .iter()
        .map(|&c| lock(&shared.engine).composition(c))
        .collect();
    assert!(left.contains(&"感".to_string()));
    assert!(left.contains(&String::new()));
    assert_eq!(lock(&shared.routes).len(), 1);
}

#[test]
fn stalled_client_cannot_block_writes_forever() {
    let (shared, _worker) = shared();
    let (client, server) = stream_pair();
    let probe = server.try_clone().unwrap();
    let s = Arc::clone(&shared);
    let h = thread::spawn(move || serve(&s, server));
    drop(client);
    h.join().unwrap().ok();
    assert_eq!(probe.write_timeout().unwrap(), Some(WRITE_TIMEOUT));
}

struct TempDir(std::path::PathBuf);

impl TempDir {
    fn new() -> Self {
        static N: AtomicUsize = AtomicUsize::new(0);
        TempDir(std::env::temp_dir().join(format!(
            "chengyi-daemon-hist-{}-{}",
            std::process::id(),
            N.fetch_add(1, Ordering::Relaxed)
        )))
    }
}

impl Drop for TempDir {
    fn drop(&mut self) {
        std::fs::remove_dir_all(&self.0).ok();
    }
}

const HIST_KEY: [u8; 32] = [1; 32];

fn chosen_ev(word: &str) -> HistoryEvent {
    HistoryEvent::CandidateChosen {
        program: "kate".into(),
        zhuyin: "ㄍㄢˇ".into(),
        chosen: word.into(),
    }
}

fn type_and_clear(shared: &Shared, ctx: CtxId, keys: &str) -> String {
    let mut e = lock(&shared.engine);
    for c in keys.chars() {
        e.handle(ShellMsg::Key {
            ctx,
            key: KeyEvent::char(c),
        });
    }
    let text = e.composition(ctx);
    e.handle(ShellMsg::Key {
        ctx,
        key: KeyEvent::named(NamedKey::Escape),
    });
    text
}

fn wait_for(shared: &Shared, keys: &str, want: &str) {
    let deadline = Instant::now() + Duration::from_secs(5);
    while type_and_clear(shared, 1, keys) != want {
        assert!(Instant::now() < deadline, "等不到 {want}");
        thread::sleep(Duration::from_millis(20));
    }
}

fn spawn_history(
    shared: &Arc<Shared>,
    open: impl FnOnce() -> Option<Recorder> + Send + 'static,
    rx: Receiver<HistoryMsg>,
) -> thread::JoinHandle<()> {
    let s = Arc::clone(shared);
    let base = MemLexicon::from_tsv(SAMPLE_LEX).unwrap();
    thread::spawn(move || history_worker(&s, open, base, rx))
}

fn recorder_at(path: std::path::PathBuf) -> Option<Recorder> {
    let store = ime_history::FileStore::open(path, &HIST_KEY).ok()?;
    Some(Recorder::new(PrivacyPolicy::default(), Box::new(store)))
}

#[test]
fn tai_style_uses_explicit_choices_and_resets_with_activity() {
    use ime_core::lexicon::Lexicon;
    let base = MemLexicon::from_tsv(
        "#! prefer-spelling 台灣 臺灣\n台灣\tㄊㄞˊ ㄨㄢ\t10\n臺灣\tㄊㄞˊ ㄨㄢ\t90\n",
    )
    .unwrap();
    let dir = TempDir::new();
    let path = dir.0.join("h.log");
    let mut rec = recorder_at(path.clone()).unwrap();
    let choice = HistoryEvent::CandidateChosen {
        program: "kate".into(),
        zhuyin: "ㄊㄞˊ ㄨㄢ".into(),
        chosen: "台灣".into(),
    };
    for _ in 0..4 {
        rec.record(
            &HistoryEvent::Committed {
                program: "kate".into(),
                words: vec!["台灣".into()],
            },
            true,
        )
        .unwrap();
        rec.record(&choice, false).unwrap();
    }
    assert!(!boosted(&base, &mut rec).spelling_style().short_tai);
    for _ in 0..3 {
        rec.record(&choice, true).unwrap();
    }
    drop(rec);
    let mut rec = recorder_at(path).unwrap();
    assert!(boosted(&base, &mut rec).spelling_style().short_tai);
    rec.clear_activity().unwrap();
    assert!(!boosted(&base, &mut rec).spelling_style().short_tai);
}

#[test]
fn history_loads_in_the_background_and_boosts_the_engine() {
    use ime_history::HistoryStore;
    let (shared, _worker) = shared();
    let dir = TempDir::new();
    let path = dir.0.join("h.log");
    let mut store = ime_history::FileStore::open(path.clone(), &HIST_KEY).unwrap();
    for _ in 0..5 {
        store.append(&chosen_ev("敢")).unwrap();
    }
    drop(store);

    let (gate_tx, gate_rx) = mpsc::channel::<()>();
    let (tx, rx) = mpsc::channel();
    let h = spawn_history(
        &shared,
        move || {
            gate_rx.recv().ok();
            recorder_at(path)
        },
        rx,
    );
    assert_eq!(type_and_clear(&shared, 1, "e03"), "感");
    gate_tx.send(()).unwrap();
    wait_for(&shared, "e03", "敢");
    drop(tx);
    h.join().unwrap();
}

#[test]
fn committed_word_pairs_become_bigrams() {
    let dir = TempDir::new();
    let mut rec = recorder_at(dir.0.join("h.log")).unwrap();
    let ev = HistoryEvent::Committed {
        program: "kate".into(),
        words: vec!["你好".into(), "世界".into()],
    };
    rec.record(&ev, true).unwrap();
    let base = MemLexicon::from_tsv(SAMPLE_LEX).unwrap();
    let lex = boosted(&base, &mut rec);
    assert!(lex.bigram("你好", "世界") > 0.0);
    assert_eq!(lex.bigram("世界", "你好"), 0.0);
}

#[test]
fn learned_words_are_usable_right_after_learning() {
    let (shared, _worker) = shared();
    let dir = TempDir::new();
    let path = dir.0.join("h.log");
    let (tx, rx) = mpsc::channel();
    let reopened = path.clone();
    let h = spawn_history(&shared, move || recorder_at(path), rx);
    wait_for(&shared, "su3cl3", "你好");
    let effects = {
        let mut e = lock(&shared.engine);
        e.handle(ShellMsg::FocusIn {
            ctx: 1,
            program: "kate".into(),
            caps: 0,
        });
        for c in "su3cl3".chars() {
            e.handle(ShellMsg::Key {
                ctx: 1,
                key: KeyEvent::char(c),
            });
        }
        let named = |e: &mut Engine, key| {
            e.handle(ShellMsg::Key {
                ctx: 1,
                key: KeyEvent::named(key),
            })
        };
        named(&mut e, NamedKey::Home);
        let choices = named(&mut e, NamedKey::Down);
        let index = choices.actions.iter().find_map(|a| match a {
            Action::Candidates { items, .. } => items.iter().position(|c| c == "妳"),
            _ => None,
        });
        for _ in 0..index.unwrap() {
            named(&mut e, NamedKey::Down);
        }
        named(&mut e, NamedKey::Enter);
        assert_eq!(e.composition(1), "妳好");
        assert!(
            named(&mut e, NamedKey::Enter)
                .actions
                .contains(&Action::Commit("妳好".into()))
        );
        e.take_effects()
    };
    for effect in effects {
        tx.send(HistoryMsg::Effect(Box::new(effect))).unwrap();
    }
    wait_for(&shared, "su3cl3", "妳好");
    drop(tx);
    h.join().unwrap();

    let base = MemLexicon::from_tsv(SAMPLE_LEX).unwrap();
    let mut recorder = recorder_at(reopened).unwrap();
    assert_eq!(
        recorder.learned_words().unwrap(),
        [("ㄋㄧˇ ㄏㄠˇ".into(), "妳好".into(), 1)]
    );
    lock(&shared.engine).set_lexicon(Arc::new(boosted(&base, &mut recorder)));
    assert_eq!(type_and_clear(&shared, 1, "su3cl3"), "妳好");
}

#[test]
fn choosing_and_committing_a_learned_word_confirms_it() {
    let (shared, _worker) = shared();
    let dir = TempDir::new();
    let mut rec = recorder_at(dir.0.join("h.log")).unwrap();
    let base = MemLexicon::from_tsv(&format!("{SAMPLE_LEX}\n你好\tㄋㄧˇ ㄏㄠˇ\t10000\n")).unwrap();
    rec.record(
        &HistoryEvent::WordLearned {
            program: "kate".into(),
            zhuyin: "ㄋㄧˇ ㄏㄠˇ".into(),
            text: "妳好".into(),
        },
        true,
    )
    .unwrap();
    lock(&shared.engine).set_lexicon(Arc::new(boosted(&base, &mut rec)));
    assert_eq!(type_and_clear(&shared, 1, "su3cl3"), "你好");

    let mut e = lock(&shared.engine);
    e.handle(ShellMsg::FocusIn {
        ctx: 1,
        program: "kate".into(),
        caps: 0,
    });
    for c in "su3cl3".chars() {
        e.handle(ShellMsg::Key {
            ctx: 1,
            key: KeyEvent::char(c),
        });
    }
    let named = |e: &mut Engine, key| {
        e.handle(ShellMsg::Key {
            ctx: 1,
            key: KeyEvent::named(key),
        })
    };
    let choices = named(&mut e, NamedKey::Down);
    let index = choices.actions.iter().find_map(|a| match a {
        Action::Candidates { items, .. } => items.iter().position(|c| c == "妳好"),
        _ => None,
    });
    for _ in 0..index.unwrap() {
        named(&mut e, NamedKey::Down);
    }
    named(&mut e, NamedKey::Enter);
    assert!(
        named(&mut e, NamedKey::Enter)
            .actions
            .contains(&Action::Commit("妳好".into()))
    );
    for (ev, record) in e.take_effects().into_iter().filter_map(to_event) {
        rec.record(&ev, record).unwrap();
    }
    assert_eq!(
        rec.learned_words().unwrap(),
        [("ㄋㄧˇ ㄏㄠˇ".into(), "妳好".into(), 2)]
    );
    e.set_lexicon(Arc::new(boosted(&base, &mut rec)));
    drop(e);
    assert_eq!(type_and_clear(&shared, 1, "su3cl3"), "妳好");
}

#[test]
fn lexicon_refreshes_after_enough_recorded_events() {
    let (shared, _worker) = shared();
    let dir = TempDir::new();
    let path = dir.0.join("h.log");
    let (tx, rx) = mpsc::channel();
    let h = spawn_history(&shared, move || recorder_at(path), rx);
    wait_for(&shared, "e03", "感");
    for _ in 0..REFRESH_EVERY {
        tx.send(HistoryMsg::Effect(Box::new(Effect::CandidateChosen {
            ctx: 1,
            program: "kate".into(),
            zhuyin: "ㄍㄢˇ".into(),
            chosen: "敢".into(),
            record: true,
        })))
        .unwrap();
    }
    wait_for(&shared, "e03", "敢");
    drop(tx);
    h.join().unwrap();
}

#[test]
fn a_chosen_candidate_applies_once_the_sentence_is_committed() {
    let (shared, _worker) = shared();
    let dir = TempDir::new();
    let path = dir.0.join("h.log");
    let (tx, rx) = mpsc::channel();
    let h = spawn_history(&shared, move || recorder_at(path), rx);
    wait_for(&shared, "e03", "感");
    tx.send(HistoryMsg::Effect(Box::new(Effect::CandidateChosen {
        ctx: 1,
        program: "kate".into(),
        zhuyin: "ㄍㄢˇ".into(),
        chosen: "敢".into(),
        record: true,
    })))
    .unwrap();
    tx.send(HistoryMsg::Effect(Box::new(Effect::Committed {
        ctx: 1,
        program: "kate".into(),
        text: "敢".into(),
        words: vec!["敢".into()],
        record: true,
    })))
    .unwrap();
    wait_for(&shared, "e03", "敢");
    drop(tx);
    h.join().unwrap();
}

#[test]
fn unrecorded_effects_never_reach_the_boost() {
    let (shared, _worker) = shared();
    let dir = TempDir::new();
    let path = dir.0.join("h.log");
    let (tx, rx) = mpsc::channel();
    let h = spawn_history(&shared, move || recorder_at(path), rx);
    for _ in 0..REFRESH_EVERY * 2 {
        tx.send(HistoryMsg::Effect(Box::new(Effect::CandidateChosen {
            ctx: 1,
            program: "kate".into(),
            zhuyin: "ㄍㄢˇ".into(),
            chosen: "敢".into(),
            record: false,
        })))
        .unwrap();
    }
    drop(tx);
    h.join().unwrap();
    assert_eq!(type_and_clear(&shared, 1, "e03"), "感");
}

fn ask(tx: &Sender<HistoryMsg>, req: AdminReq) -> AdminReply {
    let (rtx, rrx) = mpsc::channel();
    tx.send(HistoryMsg::Admin(req, rtx)).unwrap();
    rrx.recv_timeout(Duration::from_secs(5)).unwrap()
}

fn add(tx: &Sender<HistoryMsg>, zhuyin: &str, text: &str) -> AdminReply {
    ask(
        tx,
        AdminReq::AddWord {
            zhuyin: zhuyin.into(),
            text: text.into(),
        },
    )
}

fn listed(tx: &Sender<HistoryMsg>) -> Vec<WordInfo> {
    match ask(tx, AdminReq::ListWords) {
        AdminReply::Words { words, .. } => words,
        other => panic!("預期詞表，收到 {other:?}"),
    }
}

#[test]
fn added_words_work_immediately_and_can_be_forgotten() {
    let (shared, _worker) = shared();
    let dir = TempDir::new();
    let path = dir.0.join("h.log");
    let (tx, rx) = mpsc::channel();
    let h = spawn_history(&shared, move || recorder_at(path), rx);
    wait_for(&shared, "su3cl3", "你好");

    assert_eq!(add(&tx, "ㄋㄧˇ ㄏㄠˇ", "妳好"), AdminReply::Done);
    assert_eq!(type_and_clear(&shared, 1, "su3cl3"), "妳好");
    let words = listed(&tx);
    assert_eq!(words.len(), 1);
    assert!(words[0].manual && words[0].text == "妳好");

    assert_eq!(
        ask(
            &tx,
            AdminReq::ForgetWord {
                text: "妳好".into()
            }
        ),
        AdminReply::Done
    );
    assert_eq!(type_and_clear(&shared, 1, "su3cl3"), "你好");
    assert!(listed(&tx).is_empty());
    drop(tx);
    h.join().unwrap();
}

#[test]
fn adding_without_zhuyin_uses_the_lexicon_readings() {
    let (shared, _worker) = shared();
    let dir = TempDir::new();
    let path = dir.0.join("h.log");
    let (tx, rx) = mpsc::channel();
    let h = spawn_history(&shared, move || recorder_at(path), rx);
    assert_eq!(add(&tx, "", "妳好"), AdminReply::Done);
    let words = listed(&tx);
    assert_eq!(words[0].zhuyin, "ㄋㄧˇ ㄏㄠˇ");
    drop(tx);
    h.join().unwrap();
}

#[test]
fn invalid_words_are_rejected_with_a_reason() {
    let (shared, _worker) = shared();
    let dir = TempDir::new();
    let path = dir.0.join("h.log");
    let (tx, rx) = mpsc::channel();
    let h = spawn_history(&shared, move || recorder_at(path), rx);
    for (zhuyin, text) in [
        ("ㄋㄧˇ", "妳好"),
        ("ㄋㄧˇ ㄏㄠˇ ㄏㄠˇ", "妳好"),
        ("abc def", "妳好"),
        ("ㄋㄧˇ ㄏㄠˇ", ""),
        ("ㄋㄧˇ ㄏㄠˇ", "hi"),
        ("ㄋㄧˇ ㄏㄠˇ", "妳 好"),
        ("ㄋㄧˇ ㄏㄠˇ", "一二三四五六七"),
        ("", "妳?"),
    ] {
        assert!(
            matches!(add(&tx, zhuyin, text), AdminReply::Error(_)),
            "{zhuyin:?} {text:?}"
        );
    }
    assert!(listed(&tx).is_empty());
    drop(tx);
    h.join().unwrap();
}

#[test]
fn toneless_first_tone_zhuyin_is_normalized() {
    let base = MemLexicon::from_tsv(SAMPLE_LEX).unwrap();
    let (zhuyin, text) = normalize_word(&base, " ㄋㄧˇ   ㄏㄠˇ ", " 妳好 ").unwrap();
    assert_eq!((zhuyin.as_str(), text.as_str()), ("ㄋㄧˇ ㄏㄠˇ", "妳好"));
    let (zhuyin, _) = normalize_word(&base, "ㄅㄚ", "爸").unwrap();
    assert_eq!(zhuyin, "ㄅㄚ");
}

#[test]
fn forgetting_all_learned_words_and_clearing_history() {
    let (shared, _worker) = shared();
    let dir = TempDir::new();
    let path = dir.0.join("h.log");
    let (tx, rx) = mpsc::channel();
    let h = spawn_history(&shared, move || recorder_at(path), rx);
    add(&tx, "ㄋㄧˇ ㄏㄠˇ", "妳好");
    tx.send(HistoryMsg::Effect(Box::new(Effect::CandidateChosen {
        ctx: 1,
        program: "kate".into(),
        zhuyin: "ㄍㄢˇ".into(),
        chosen: "敢".into(),
        record: true,
    })))
    .unwrap();
    assert_eq!(ask(&tx, AdminReq::ClearActivity), AdminReply::Done);
    assert_eq!(listed(&tx)[0].text, "妳好");
    assert_eq!(ask(&tx, AdminReq::ForgetLearned), AdminReply::Done);
    assert!(listed(&tx).is_empty());
    assert_eq!(ask(&tx, AdminReq::ClearHistory), AdminReply::Done);
    assert_eq!(type_and_clear(&shared, 1, "su3cl3"), "你好");
    drop(tx);
    h.join().unwrap();
}

#[test]
fn admin_requests_fail_cleanly_without_history() {
    let (shared, _worker) = shared();
    assert!(matches!(
        ask_history(&shared, AdminReq::ListWords),
        AdminReply::Error(_)
    ));
    let (client, handle) = spawn_client(&shared);
    let mut client = client;
    write_frame(
        &mut client,
        &Frame::Admin {
            id: 9,
            req: AdminReq::ClearHistory,
        },
    )
    .unwrap();
    match read_frame(&mut client).unwrap() {
        Frame::AdminReply {
            id: 9,
            reply: AdminReply::Error(_),
        } => {}
        other => panic!("預期錯誤回應，收到 {other:?}"),
    }
    let r = type_keys(&mut client, 3, "su3cl3");
    assert_eq!(preedit(&r), "你好");
    drop(client);
    handle.join().unwrap().unwrap_err();
}

#[test]
fn plugin_catalog_is_available_without_input_history() {
    let (shared, _worker) = shared();
    *lock(&shared.plugin_catalog) = plugin_catalog(vec![ime_plugin::LoadedPlugin {
        name: "常用符號".into(),
        description: Some("輸入測試用".into()),
        words: 1,
        sentences: 2,
        abbrevs: 3,
    }]);
    let (mut client, handle) = spawn_client(&shared);
    write_frame(
        &mut client,
        &Frame::Admin {
            id: 1,
            req: AdminReq::ListPlugins,
        },
    )
    .unwrap();
    assert_eq!(
        read_frame(&mut client).unwrap(),
        Frame::AdminReply {
            id: 1,
            reply: AdminReply::Plugins(vec![PluginInfo {
                name: "常用符號".into(),
                description: "輸入測試用".into(),
                words: 1,
                phrases: 2,
                abbrevs: 3,
            }]),
        }
    );
    drop(client);
    handle.join().unwrap().unwrap_err();
}

#[test]
fn settings_are_reapplied_when_the_config_file_changes() {
    let dir = TempDir::new();
    std::fs::create_dir_all(&dir.0).unwrap();
    let path = dir.0.join("config");
    let lexicon = MemLexicon::from_tsv(SAMPLE_LEX)
        .unwrap()
        .with_plugin_words(&[("ㄍㄢˇ".into(), "敢".into(), 900)]);
    let (watch, settings, _) =
        ConfigWatch::new(path.clone(), lexicon.clone(), lexicon, Vec::new(), None);
    assert!(!settings.typo_fixing);
    let (worker_shared, _worker) = shared();
    let shared = Shared {
        page_idle: None,
        engine: Mutex::new(Engine::new(
            Box::new(Dachen),
            Arc::new(watch.tuned()),
            english(),
            EngineConfig::default(),
        )),
        routes: Mutex::new(HashMap::new()),
        next_ctx: AtomicU64::new(1),
        predictor: worker_shared.predictor.clone(),
        history: None,
        notices: Mutex::new(Vec::new()),
        config: Some(watch),
        model: None,
        plugin_catalog: Mutex::new(AdminReply::Plugins(vec![])),
    };
    lock(&shared.engine).handle(ShellMsg::FocusIn {
        ctx: 1,
        program: "kate".into(),
        caps: 0,
    });
    assert_eq!(type_and_clear(&shared, 1, "s3"), "s3");
    assert_eq!(type_and_clear(&shared, 1, "e03"), "敢");

    let write = |text: &str, secs: u64| {
        std::fs::write(&path, text).unwrap();
        std::fs::File::options()
            .write(true)
            .open(&path)
            .unwrap()
            .set_modified(SystemTime::UNIX_EPOCH + Duration::from_secs(secs))
            .unwrap();
    };
    write("typo_fixing = on\n", 1);
    reload_settings(&shared);
    assert_eq!(type_and_clear(&shared, 1, "s3"), "你");

    write("typo_fixing = off\nwrong_tones = off\n", 2);
    reload_settings(&shared);
    assert_eq!(type_and_clear(&shared, 1, "s3"), "s3");
    assert!(!lock(&shared.config.as_ref().unwrap().state).0.wrong_tones);
    assert_eq!(type_and_clear(&shared, 1, "e03"), "敢");

    write(
        "typo_fixing = off\nwrong_tones = off\npreedit_chars = 1\nhistory = off\n",
        4,
    );
    reload_settings(&shared);
    let committed = {
        let mut e = lock(&shared.engine);
        e.take_deferred_effects();
        let mut out = Vec::new();
        for c in "su3su3su3".chars() {
            let r = e.handle(ShellMsg::Key {
                ctx: 1,
                key: KeyEvent::char(c),
            });
            out.extend(r.actions.into_iter().filter_map(|a| match a {
                Action::Commit(t) => Some(t),
                _ => None,
            }));
        }
        e.handle(ShellMsg::Key {
            ctx: 1,
            key: KeyEvent::named(NamedKey::Escape),
        });
        assert!(
            e.take_deferred_effects()
                .iter()
                .all(|effect| matches!(effect, Effect::PrepareLlm(_) | Effect::Llm(_)))
        );
        out
    };
    assert!(!committed.is_empty(), "{committed:?}");
    write("typo_fixing = off\nwrong_tones = off\n", 5);
    reload_settings(&shared);

    let weights = dir.0.join(WEIGHTS_FILE);
    std::fs::write(&weights, "擬 100\n").unwrap();
    std::fs::File::options()
        .write(true)
        .open(&weights)
        .unwrap()
        .set_modified(SystemTime::UNIX_EPOCH + Duration::from_secs(3))
        .unwrap();
    let before = lock(&shared.engine).composition(1);
    reload_settings(&shared);
    let mut e = lock(&shared.engine);
    for c in "su3".chars() {
        e.handle(ShellMsg::Key {
            ctx: 1,
            key: KeyEvent::char(c),
        });
    }
    let top = e.composition(1);
    drop(e);
    assert_eq!(before, "");
    assert_eq!(top, "擬");
}

#[test]
fn admin_requests_reach_the_worker_over_a_connection() {
    let (shared, _worker) = shared();
    let dir = TempDir::new();
    let path = dir.0.join("h.log");
    let (tx, rx) = mpsc::channel();
    let h = spawn_history(&shared, move || recorder_at(path), rx);
    let shared = Arc::new(Shared {
        page_idle: None,
        engine: Mutex::new(Engine::new(
            Box::new(Dachen),
            Arc::new(MemLexicon::from_tsv(SAMPLE_LEX).unwrap()),
            english(),
            EngineConfig::default(),
        )),
        routes: Mutex::new(HashMap::new()),
        next_ctx: AtomicU64::new(1),
        predictor: shared.predictor.clone(),
        history: Some(tx.clone()),
        notices: Mutex::new(Vec::new()),
        config: None,
        model: None,
        plugin_catalog: Mutex::new(AdminReply::Plugins(vec![])),
    });
    let (mut client, handle) = spawn_client(&shared);
    write_frame(
        &mut client,
        &Frame::Admin {
            id: 4,
            req: AdminReq::AddWord {
                zhuyin: String::new(),
                text: "妳好".into(),
            },
        },
    )
    .unwrap();
    assert_eq!(
        read_frame(&mut client).unwrap(),
        Frame::AdminReply {
            id: 4,
            reply: AdminReply::Done
        }
    );
    drop(client);
    handle.join().unwrap().unwrap_err();
    drop(tx);
    drop(shared);
    h.join().unwrap();
}

#[test]
fn worker_exits_quietly_when_history_cannot_open() {
    let (shared, _worker) = shared();
    let (tx, rx) = mpsc::channel();
    let h = spawn_history(&shared, || None, rx);
    drop(tx);
    h.join().unwrap();
}

#[test]
fn connection_guard_releases_its_slot() {
    let n = Arc::new(AtomicUsize::new(1));
    drop(ConnGuard(Arc::clone(&n)));
    assert_eq!(n.load(Ordering::SeqCst), 0);
}

#[test]
fn plugin_words_reload_when_a_plugin_is_added_on_disk() {
    let dir = TempDir::new();
    std::fs::create_dir_all(&dir.0).unwrap();
    let roots = vec![dir.0.clone()];
    let pristine = MemLexicon::from_tsv(SAMPLE_LEX).unwrap();
    let stamp = ime_plugin::Plugins::stamp(&roots);
    let loaded = ime_plugin::Plugins::load(&roots);
    let base = pristine.with_plugin_words(&loaded.words);
    let (watch, _settings, _) =
        ConfigWatch::new(dir.0.join("config"), pristine, base, roots, stamp);
    let (worker_shared, _worker) = shared();
    let shared = Shared {
        page_idle: None,
        engine: Mutex::new(Engine::new(
            Box::new(Dachen),
            Arc::new(watch.tuned()),
            english(),
            EngineConfig::default(),
        )),
        routes: Mutex::new(HashMap::new()),
        next_ctx: AtomicU64::new(1),
        predictor: worker_shared.predictor.clone(),
        history: None,
        notices: Mutex::new(Vec::new()),
        config: Some(watch),
        model: None,
        plugin_catalog: Mutex::new(AdminReply::Plugins(vec![])),
    };
    lock(&shared.engine).handle(ShellMsg::FocusIn {
        ctx: 1,
        program: "kate".into(),
        caps: 0,
    });
    assert_ne!(type_and_clear(&shared, 1, "e03"), "敢");

    let pdir = dir.0.join("plugins").join("gan");
    std::fs::create_dir_all(&pdir).unwrap();
    std::fs::write(pdir.join("plugin.conf"), "name = 甘\ndictionary = w.tsv\n").unwrap();
    std::fs::write(pdir.join("w.tsv"), "敢\tㄍㄢˇ\t900\n").unwrap();

    reload_plugins(&shared);
    assert_eq!(type_and_clear(&shared, 1, "e03"), "敢");
    assert_eq!(
        *lock(&shared.plugin_catalog),
        plugin_catalog(vec![ime_plugin::LoadedPlugin {
            name: "甘".into(),
            description: None,
            words: 1,
            sentences: 0,
            abbrevs: 0,
        }])
    );
}

#[test]
fn evicted_terminal_stays_out_of_persistent_history_until_focus_returns() {
    let (shared, _worker) = shared();
    let dir = TempDir::new();
    let path = dir.0.join("h.log");
    let mut rec = recorder_at(path.clone()).unwrap();
    let mut engine = lock(&shared.engine);
    let focus = |engine: &mut Engine, ctx, program: &str| {
        engine.handle(ShellMsg::FocusIn {
            ctx,
            program: program.into(),
            caps: 0,
        });
    };
    focus(&mut engine, 1, "kitty");
    for ctx in 2..=EngineConfig::default().max_contexts as u64 + 1 {
        focus(&mut engine, ctx, "editor");
    }
    let mut commit = |engine: &mut Engine| {
        for ch in "su3cl3".chars() {
            engine.handle(ShellMsg::Key {
                ctx: 1,
                key: KeyEvent::char(ch),
            });
        }
        let r = engine.handle(ShellMsg::Key {
            ctx: 1,
            key: KeyEvent::named(NamedKey::Enter),
        });
        assert!(r.actions.contains(&Action::Commit("你好".into())));
        for (event, record) in engine.take_effects().into_iter().filter_map(to_event) {
            rec.record(&event, record).unwrap();
        }
    };
    commit(&mut engine);
    assert!(
        recorder_at(path.clone())
            .unwrap()
            .sentences()
            .unwrap()
            .is_empty()
    );
    focus(&mut engine, 1, "editor");
    commit(&mut engine);
    assert_eq!(recorder_at(path).unwrap().sentences().unwrap(), ["你好"]);
}

#[test]
fn private_events_are_discarded_before_queueing() {
    let (mut shared, _worker) = shared();
    let (tx, rx) = mpsc::channel();
    Arc::get_mut(&mut shared).unwrap().history = Some(tx);
    let events = [false, true].map(|record| Effect::Committed {
        ctx: 1,
        program: "test".into(),
        text: "測試".into(),
        words: vec!["測試".into()],
        record,
    });
    dispatch(&shared, Vec::from(events));
    assert!(matches!(
        rx.try_recv(),
        Ok(HistoryMsg::Effect(effect)) if matches!(*effect, Effect::Committed { record: true, .. })
    ));
    assert!(rx.try_recv().is_err());
}

#[test]
fn transient_config_read_errors_keep_settings_and_watermark() {
    let dir = TempDir::new();
    std::fs::create_dir_all(&dir.0).unwrap();
    // A directory exists but cannot be read as a file: not NotFound.
    let path = dir.0.join("config");
    std::fs::create_dir_all(&path).unwrap();
    let lexicon = MemLexicon::from_tsv(SAMPLE_LEX).unwrap();
    let (watch, _, _) = ConfigWatch::new(path, lexicon.clone(), lexicon, Vec::new(), None);
    let (worker_shared, _worker) = shared();
    let shared = Shared {
        page_idle: None,
        engine: Mutex::new(Engine::new(
            Box::new(Dachen),
            Arc::new(watch.tuned()),
            english(),
            EngineConfig::default(),
        )),
        routes: Mutex::new(HashMap::new()),
        next_ctx: AtomicU64::new(1),
        predictor: worker_shared.predictor.clone(),
        history: None,
        notices: Mutex::new(Vec::new()),
        config: Some(watch),
        model: None,
        plugin_catalog: Mutex::new(AdminReply::Plugins(vec![])),
    };
    let (before_settings, before_stamp) = *lock(&shared.config.as_ref().unwrap().state);
    {
        let mut st = lock(&shared.config.as_ref().unwrap().state);
        st.0.typo_fixing = true;
    }
    reload_settings(&shared);
    let st = lock(&shared.config.as_ref().unwrap().state);
    assert!(st.0.typo_fixing, "previous settings must be kept");
    assert_eq!(st.1, before_stamp, "watermark must not advance");
    assert!(!before_settings.typo_fixing);
}

#[test]
fn reload_check_is_throttled_across_callers() {
    let (watch, _, _) = ConfigWatch::new(
        PathBuf::from("/nonexistent/config"),
        MemLexicon::default(),
        MemLexicon::default(),
        Vec::new(),
        None,
    );
    let min = Duration::from_secs(1);
    let t0 = Instant::now();
    assert!(watch.check_due(t0, min));
    assert!(!watch.check_due(t0 + Duration::from_millis(999), min));
    assert!(watch.check_due(t0 + min, min));
    assert!(!watch.check_due(t0 + min + Duration::from_millis(1), min));
}

#[test]
fn page_release_tracks_latest_key_and_disarms_until_next_key() {
    let delay = Duration::from_secs(5);
    let now = Instant::now();
    let idle = PageIdle {
        delay,
        last_key: Mutex::new(None),
        files: vec![],
    };
    assert!(!idle.release_if_due(now));
    *lock(&idle.last_key) = Some(now);
    assert_eq!(
        idle.wait(now + Duration::from_secs(3)),
        Duration::from_secs(2)
    );
    // A second connection handles a key while the timer waits for the engine.
    *lock(&idle.last_key) = Some(now + Duration::from_secs(4));
    assert!(!idle.release_if_due(now + delay));
    assert_eq!(idle.wait(now + Duration::from_secs(9)), Duration::ZERO);
    assert!(idle.release_if_due(now + Duration::from_secs(9)));
    assert!(!idle.release_if_due(now + Duration::from_secs(20)));
    assert_eq!(idle.wait(now + Duration::from_secs(20)), delay);
    *lock(&idle.last_key) = Some(now + Duration::from_secs(21));
    assert!(idle.release_if_due(now + Duration::from_secs(26)));
}

#[test]
fn page_timer_skips_disabled_and_unused_mappings() {
    let path = Path::new(env!("CARGO_MANIFEST_DIR")).join("Cargo.toml");
    let file = Arc::new(MappedFile::open(&path).unwrap());
    let weak = Arc::downgrade(&file);
    assert!(PageIdle::new(Duration::ZERO, vec![weak.clone()]).is_none());
    assert_eq!(
        PageIdle::new(Duration::from_secs(1), vec![weak.clone()]).is_some(),
        cfg!(any(target_os = "linux", windows))
    );
    drop(file);
    assert!(PageIdle::new(Duration::from_secs(1), vec![weak]).is_none());
}

#[test]
fn automatic_threads_allow_fixed_override() {
    let (mut settings, errors) = config::parse("llm_threads = auto");
    assert!(errors.is_empty());
    assert_eq!(settings.llm_threads, 0);
    assert_eq!(
        args(&["--llm-threads", "auto"])
            .unwrap()
            .unwrap()
            .llm_threads,
        Some(0)
    );
    args(&["--llm-threads", "2"])
        .unwrap()
        .unwrap()
        .apply_model_overrides(&mut settings);
    assert_eq!(settings.llm_threads, 2);
}

#[test]
fn corrections_generalize_to_new_sentences_after_reopening_history() {
    let dir = TempDir::new();
    let path = dir.0.join("corrections.log");
    let (shared, _worker) = shared();
    let base =
        MemLexicon::from_tsv("感\tㄍㄢˇ\t200\n敢\tㄍㄢˇ\t100\n說\tㄕㄨㄛ\t100\n他\tㄊㄚ\t100\n")
            .unwrap();
    let mut rec = recorder_at(path.clone()).unwrap();
    rec.record(&chosen_ev("敢"), true).unwrap();
    let input = || type_and_clear(&shared, 1, "w8 e03gji ");
    lock(&shared.engine).set_lexicon(Arc::new(boosted(&base, &mut rec)));
    assert_eq!(input(), "他感說");
    for (text, zhuyin) in [
        ("敢說嗎", "ㄍㄢˇ ㄕㄨㄛ ㄇㄚ˙"),
        ("敢說話", "ㄍㄢˇ ㄕㄨㄛ ㄏㄨㄚˋ"),
    ] {
        rec.record(
            &HistoryEvent::WordLearned {
                program: "kate".into(),
                zhuyin: zhuyin.into(),
                text: text.into(),
            },
            true,
        )
        .unwrap();
    }
    drop(rec);
    let mut rec = recorder_at(path).unwrap();
    lock(&shared.engine).set_lexicon(Arc::new(boosted(&base, &mut rec)));
    assert_eq!(input(), "他敢說");
    assert_eq!(type_and_clear(&shared, 1, "e03"), "感");
    rec.forget_learned().unwrap();
    lock(&shared.engine).set_lexicon(Arc::new(boosted(&base, &mut rec)));
    assert_eq!(input(), "他感說");
}

#[test]
fn corrected_two_character_word_prefers_the_learned_context_only() {
    let dir = TempDir::new();
    let path = dir.0.join("context.log");
    let (shared, _worker) = shared();
    let base = MemLexicon::from_tsv(
        "看\tㄎㄢˋ\t100\n城市\tㄔㄥˊ ㄕˋ\t200\n程式\tㄔㄥˊ ㄕˋ\t100\n他\tㄊㄚ\t100\n",
    )
    .unwrap();
    let mut rec = recorder_at(path.clone()).unwrap();
    rec.record(
        &HistoryEvent::CandidateChosen {
            program: "kate".into(),
            zhuyin: "ㄔㄥˊ ㄕˋ".into(),
            chosen: "程式".into(),
        },
        true,
    )
    .unwrap();
    let input = || type_and_clear(&shared, 1, "w8 d04t/6g4");
    lock(&shared.engine).set_lexicon(Arc::new(boosted(&base, &mut rec)));
    assert_eq!(input(), "他看城市");
    for (text, zhuyin) in [
        ("看程式碼", "ㄎㄢˋ ㄔㄥˊ ㄕˋ ㄇㄚˇ"),
        ("看程式吧", "ㄎㄢˋ ㄔㄥˊ ㄕˋ ㄅㄚ˙"),
    ] {
        rec.record(
            &HistoryEvent::WordLearned {
                program: "kate".into(),
                zhuyin: zhuyin.into(),
                text: text.into(),
            },
            true,
        )
        .unwrap();
    }
    drop(rec);
    let mut rec = recorder_at(path).unwrap();
    lock(&shared.engine).set_lexicon(Arc::new(boosted(&base, &mut rec)));
    assert_eq!(input(), "他看程式");
    assert_eq!(type_and_clear(&shared, 1, "t/6g4"), "城市");
    rec.forget_learned().unwrap();
    lock(&shared.engine).set_lexicon(Arc::new(boosted(&base, &mut rec)));
    assert_eq!(input(), "他看城市");
}
