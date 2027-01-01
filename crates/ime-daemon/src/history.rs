use super::*;

pub(super) enum HistoryMsg {
    Effect(Box<Effect>),
    Admin(AdminReq, Sender<AdminReply>),
    Refresh,
}

pub(super) fn normalize_word(
    base: &MemLexicon,
    zhuyin: &str,
    text: &str,
) -> Result<(String, String), String> {
    let text = text.trim();
    let n = text.chars().count();
    if n == 0 || n > WORD_MAX_CHARS {
        return Err(format!("詞必須是 1 到 {WORD_MAX_CHARS} 個字"));
    }
    if text.chars().any(|c| c.is_ascii() || c.is_whitespace()) {
        return Err("詞只能包含中文字".to_string());
    }
    let syls: Vec<Syllable> = if zhuyin.trim().is_empty() {
        base.readings(text)
            .ok_or_else(|| "詞庫裡找不到其中某個字的讀音，請自行填寫注音".to_string())?
    } else {
        zhuyin
            .split_whitespace()
            .map(|s| {
                Syllable::parse(s)
                    .filter(Syllable::is_valid)
                    .map(|y| {
                        if y.is_pending() {
                            y.with_tone(Tone::T1)
                        } else {
                            y
                        }
                    })
                    .ok_or_else(|| format!("注音「{s}」無效"))
            })
            .collect::<Result<_, _>>()?
    };
    if syls.len() != n {
        return Err(format!("注音有 {} 個音節，但詞有 {n} 個字", syls.len()));
    }
    let zhuyin: Vec<String> = syls.iter().map(ToString::to_string).collect();
    Ok((zhuyin.join(" "), text.to_string()))
}

fn admin(base: &MemLexicon, rec: &mut Recorder, req: AdminReq) -> (AdminReply, bool) {
    let done = |r: io::Result<()>| match r {
        Ok(()) => (AdminReply::Done, true),
        Err(e) => (AdminReply::Error(e.to_string()), false),
    };
    match req {
        AdminReq::ListWords | AdminReq::ListWordsFrom { .. } => match rec.user_words() {
            Ok(mut words) => {
                let offset = match req {
                    AdminReq::ListWordsFrom { offset } => offset as usize,
                    _ => 0,
                };
                // Stable tie breaks also matter when page requests are separate.
                words.sort_unstable_by(|a, b| {
                    b.manual
                        .cmp(&a.manual)
                        .then(b.count.cmp(&a.count))
                        .then_with(|| a.text.cmp(&b.text))
                        .then_with(|| a.zhuyin.cmp(&b.zhuyin))
                });
                let total = words.len() as u32;
                let words =
                    ime_protocol::word_page(words.into_iter().skip(offset).map(|w| WordInfo {
                        zhuyin: w.zhuyin,
                        text: w.text,
                        count: w.count,
                        manual: w.manual,
                    }));
                (AdminReply::Words { total, words }, false)
            }
            Err(e) => (AdminReply::Error(e.to_string()), false),
        },
        AdminReq::ForgetWord { text } => done(rec.forget_word(text.trim())),
        AdminReq::AddWord { zhuyin, text } => match normalize_word(base, &zhuyin, &text) {
            Ok((zhuyin, text)) => done(rec.add_word(&zhuyin, &text)),
            Err(msg) => (AdminReply::Error(msg), false),
        },
        AdminReq::ForgetLearned => done(rec.forget_learned()),
        AdminReq::ClearHistory => done(rec.wipe()),
        AdminReq::ClearActivity => done(rec.clear_activity()),
        AdminReq::ModelStatus
        | AdminReq::SetModel { .. }
        | AdminReq::ListPlugins
        | AdminReq::Version => (AdminReply::Error("輸入紀錄不處理此指令".to_string()), false),
    }
}

pub(super) fn ask_history(shared: &Shared, req: AdminReq) -> AdminReply {
    let Some(tx) = &shared.history else {
        return AdminReply::Error("輸入紀錄已停用".to_string());
    };
    let (reply_tx, reply_rx) = mpsc::channel();
    if tx.send(HistoryMsg::Admin(req, reply_tx)).is_err() {
        return AdminReply::Error("輸入紀錄無法使用".to_string());
    }
    reply_rx
        .recv_timeout(ADMIN_TIMEOUT)
        .unwrap_or_else(|_| AdminReply::Error("輸入紀錄沒有回應".to_string()))
}

pub(super) fn to_event(eff: Effect) -> Option<(HistoryEvent, bool)> {
    Some(match eff {
        Effect::Llm(_) | Effect::PrepareLlm(_) => return None,
        Effect::Committed {
            program,
            words,
            record,
            ..
        } => (HistoryEvent::Committed { program, words }, record),
        Effect::CandidateChosen {
            program,
            zhuyin,
            chosen,
            record,
            ..
        } => (
            HistoryEvent::CandidateChosen {
                program,
                zhuyin,
                chosen,
            },
            record,
        ),
        Effect::LangToggled {
            program,
            to_english,
            record,
            ..
        } => (
            HistoryEvent::LangToggled {
                program,
                to_english,
            },
            record,
        ),
        Effect::AutoCorrectionReverted {
            program,
            from,
            to,
            record,
            ..
        } => (
            HistoryEvent::AutoCorrectionReverted { program, from, to },
            record,
        ),
        Effect::WordLearned {
            program,
            zhuyin,
            text,
            record,
            ..
        } => (
            HistoryEvent::WordLearned {
                program,
                zhuyin,
                text,
            },
            record,
        ),
    })
}

fn refresh(shared: &Shared, base: &MemLexicon, rec: &mut Recorder) {
    let lex = match &shared.config {
        Some(watch) => boosted(&watch.tuned(), rec),
        None => boosted(base, rec),
    };
    let reverted = rec.reverted_corrections().unwrap_or_else(|e| {
        log!("讀取被退回的自動更正失敗，暫不套用：{e}");
        HashMap::new()
    });
    let phrases = match rec.committed_sentences() {
        Ok(sentences) => PhraseBook::from_sentences(sentences),
        Err(e) => {
            log!("讀取常用片語失敗，暫不套用：{e}");
            PhraseBook::default()
        }
    };
    let mut engine = lock(&shared.engine);
    engine.set_reverted_corrections(reverted);
    engine.set_phrases(phrases);
    // Publish the lexicon last so active contexts see matching history data.
    engine.set_lexicon(Arc::new(lex));
}

pub(super) fn history_worker(
    shared: &Shared,
    open: impl FnOnce() -> Option<Recorder>,
    base: MemLexicon,
    rx: Receiver<HistoryMsg>,
) {
    let Some(mut rec) = open() else {
        lock(&shared.notices).push(HISTORY_OFF_NOTICE.to_string());
        return;
    };
    refresh(shared, &base, &mut rec);
    let mut since_refresh = 0;
    let mut corrected = false;
    let mut last_prune = Instant::now();
    loop {
        match rx.recv_timeout(PRUNE_CHECK) {
            Ok(HistoryMsg::Admin(req, reply)) => {
                let (resp, changed) = admin(&base, &mut rec, req);
                if changed {
                    since_refresh = 0;
                    refresh(shared, &base, &mut rec);
                }
                reply.send(resp).ok();
            }
            Ok(HistoryMsg::Refresh) => {
                since_refresh = 0;
                refresh(shared, &base, &mut rec);
            }
            Ok(HistoryMsg::Effect(eff)) => {
                let eff = *eff;
                let Some((ev, record)) = to_event(eff) else {
                    continue;
                };
                let learned = matches!(ev, HistoryEvent::WordLearned { .. });
                let correction = matches!(
                    ev,
                    HistoryEvent::CandidateChosen { .. }
                        | HistoryEvent::AutoCorrectionReverted { .. }
                );
                let committed = matches!(ev, HistoryEvent::Committed { .. });
                match rec.record(&ev, record) {
                    Ok(true) if learned || (committed && corrected) => {
                        corrected = false;
                        since_refresh = REFRESH_EVERY;
                    }
                    Ok(true) => {
                        corrected |= correction;
                        since_refresh += 1;
                    }
                    Ok(false) => {}
                    Err(e) => log!("寫入輸入紀錄失敗：{e}"),
                }
            }
            Err(RecvTimeoutError::Timeout) => {}
            Err(RecvTimeoutError::Disconnected) => return,
        }
        if last_prune.elapsed() >= PRUNE_INTERVAL {
            last_prune = Instant::now();
            if let Err(e) = rec.prune() {
                log!("清理過期紀錄失敗：{e}");
            }
            since_refresh = REFRESH_EVERY;
        }
        if since_refresh >= REFRESH_EVERY {
            since_refresh = 0;
            refresh(shared, &base, &mut rec);
        }
    }
}
