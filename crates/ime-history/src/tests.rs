use super::*;
use crate::store::*;
use std::sync::atomic::{AtomicUsize, Ordering};

struct TempDir(PathBuf);

impl TempDir {
    fn new() -> Self {
        static N: AtomicUsize = AtomicUsize::new(0);
        TempDir(std::env::temp_dir().join(format!(
            "ime-history-test-{}-{}",
            std::process::id(),
            N.fetch_add(1, Ordering::Relaxed)
        )))
    }

    fn file(&self) -> PathBuf {
        self.0.join("history").join("h.log")
    }

    fn lines(&self) -> Vec<String> {
        fs::read_to_string(self.file())
            .unwrap()
            .lines()
            .map(String::from)
            .collect()
    }

    fn write_lines(&self, lines: &[String]) {
        fs::write(self.file(), lines.join("\n") + "\n").unwrap();
    }
}

impl Drop for TempDir {
    fn drop(&mut self) {
        fs::remove_dir_all(&self.0).ok();
    }
}

const KEY: Key = [7; KEY_LEN];

fn chosen(program: &str, word: &str) -> HistoryEvent {
    HistoryEvent::CandidateChosen {
        program: program.into(),
        zhuyin: "ㄍㄢˇ".into(),
        chosen: word.into(),
    }
}

fn committed(words: &[&str]) -> HistoryEvent {
    HistoryEvent::Committed {
        program: "kate".into(),
        words: words.iter().map(|w| w.to_string()).collect(),
    }
}

fn open(dir: &TempDir) -> FileStore {
    FileStore::open(dir.file(), &KEY).unwrap()
}

fn recorder(dir: &TempDir) -> Recorder {
    Recorder::new(PrivacyPolicy::default(), Box::new(open(dir)))
}

fn kinds(store: &FileStore) -> Vec<HistoryEvent> {
    store
        .events()
        .unwrap()
        .into_iter()
        .map(|(_, e)| e)
        .collect()
}

fn filled(dir: &TempDir, words: &[&str]) -> FileStore {
    let mut store = open(dir);
    for w in words {
        store.append(&chosen("kate", w)).unwrap();
    }
    store
}

#[test]
fn append_reloads_the_cipher_after_a_same_size_rewrite() {
    let dir = TempDir::new();
    let mut writer = open(&dir);
    let mut other = open(&dir);
    let len = fs::metadata(dir.file()).unwrap().len();
    other.wipe().unwrap();
    assert_eq!(fs::metadata(dir.file()).unwrap().len(), len);

    let event = chosen("kate", "敢");
    writer.append(&event).unwrap();
    assert_eq!(kinds(&other), [event]);
    assert!(other.verify().unwrap().is_intact());
}

#[test]
fn records_only_when_allowed() {
    let dir = TempDir::new();
    let mut r = recorder(&dir);
    assert!(r.record(&chosen("kate", "敢"), true).unwrap());
    assert!(!r.record(&chosen("keepassxc", "敢"), true).unwrap());
    assert!(!r.record(&chosen("KeePassXC", "敢"), true).unwrap());
    assert!(!r.record(&chosen("kate", "敢"), false).unwrap());
    r.paused = true;
    assert!(!r.record(&chosen("kate", "敢"), true).unwrap());
    r.paused = false;
    r.policy.enabled = false;
    assert!(!r.record(&chosen("kate", "敢"), true).unwrap());
}

#[test]
fn blocklist_matches_app_ids_by_substring() {
    let p = PrivacyPolicy::default();
    for name in [
        "org.keepassxc.KeePassXC",
        "KeePassXC",
        "com.bitwarden.desktop",
        "org.gnome.seahorse.Application",
        "1Password",
    ] {
        assert!(!p.allows(&chosen(name, "敢")), "{name} 應被擋下");
    }
    assert!(p.allows(&chosen("kate", "敢")));
    assert!(p.allows(&chosen("", "敢")));
    let blank = PrivacyPolicy {
        blocked_programs: vec!["".into(), "  ".into()],
        ..PrivacyPolicy::default()
    };
    assert!(blank.allows(&chosen("kate", "敢")));
}

#[test]
fn boost_grows_with_choices_and_wipe_clears_it() {
    let dir = TempDir::new();
    let mut r = recorder(&dir);
    r.record(&chosen("kate", "敢"), true).unwrap();
    let once = r.lexicon_boost(1.0).unwrap()["敢"];
    r.record(&chosen("kate", "敢"), true).unwrap();
    let twice = r.lexicon_boost(1.0).unwrap()["敢"];
    assert!(once > 0.0 && twice > once);

    r.wipe().unwrap();
    assert!(r.lexicon_boost(1.0).unwrap().is_empty());
    assert!(r.record(&chosen("kate", "感"), true).unwrap());
    assert_eq!(r.lexicon_boost(1.0).unwrap().len(), 1);
    assert!(r.verify().unwrap().is_intact());
}

#[test]
fn committed_words_count_with_lower_weight() {
    let dir = TempDir::new();
    let mut r = recorder(&dir);
    r.record(&committed(&["天氣", "很好"]), true).unwrap();
    r.record(&committed(&["天氣"]), true).unwrap();
    r.record(&chosen("kate", "敢"), true).unwrap();

    let w = r.word_weights().unwrap();
    assert!((w["天氣"] - 2.0 * r.weights.committed).abs() < 1e-6);
    assert!((w["很好"] - r.weights.committed).abs() < 1e-6);
    assert!((w["敢"] - r.weights.chosen).abs() < 1e-6);

    r.weights.committed = 0.0;
    assert!(!r.word_weights().unwrap().contains_key("天氣"));
}

#[test]
fn recent_choices_weigh_more_than_old_ones() {
    let dir = TempDir::new();
    let mut store = open(&dir);
    store
        .rewrite(vec![
            (now() - 120 * SECS_PER_DAY, chosen("kate", "舊")),
            (now() - SECS_PER_DAY, chosen("kate", "新")),
        ])
        .unwrap();
    let mut r = Recorder::new(PrivacyPolicy::default(), Box::new(store));
    let w = r.word_weights().unwrap();
    assert!(w["新"] > 0.9 * r.weights.chosen);
    assert!((w["舊"] - 0.25 * r.weights.chosen).abs() < 0.01);
}

#[test]
fn many_old_choices_can_still_outweigh_one_recent_choice() {
    let dir = TempDir::new();
    let mut store = open(&dir);
    let old = now() - 60 * SECS_PER_DAY;
    let mut events = vec![(now(), chosen("kate", "新"))];
    events.extend((0..8).map(|_| (old, chosen("kate", "舊"))));
    store.rewrite(events).unwrap();
    let mut r = Recorder::new(PrivacyPolicy::default(), Box::new(store));
    let w = r.word_weights().unwrap();
    assert!(w["舊"] > w["新"]);
}

#[test]
fn commits_without_words_are_not_recorded() {
    let dir = TempDir::new();
    let mut r = recorder(&dir);
    assert!(!r.record(&committed(&[]), true).unwrap());
    assert!(r.verify().unwrap().records == 0);
}

#[test]
fn cached_counts_match_a_fresh_reload() {
    let dir = TempDir::new();
    let mut r = recorder(&dir);
    r.record(&committed(&["天氣"]), true).unwrap();
    let before = r.word_weights().unwrap();
    r.record(&committed(&["天氣", "很好"]), true).unwrap();
    r.record(&chosen("kate", "敢"), true).unwrap();
    let cached = r.word_weights().unwrap();
    assert_ne!(before, cached);
    let fresh = recorder(&dir).word_weights().unwrap();
    assert_weights_close(&cached, &fresh);
    r.prune().unwrap();
    assert_weights_close(&r.word_weights().unwrap(), &fresh);
}

fn assert_weights_close<K: Ord + std::hash::Hash + std::fmt::Debug>(
    a: &HashMap<K, f32>,
    b: &HashMap<K, f32>,
) {
    let mut keys: Vec<_> = a.keys().collect();
    keys.sort();
    let mut other: Vec<_> = b.keys().collect();
    other.sort();
    assert_eq!(keys, other);
    for k in keys {
        assert!((a[k] - b[k]).abs() < 1e-4, "{k:?}: {} != {}", a[k], b[k]);
    }
}

#[test]
fn every_event_kind_round_trips_with_special_characters() {
    let dir = TempDir::new();
    let mut store = open(&dir);
    let events = [
        HistoryEvent::Committed {
            program: "a\tb".into(),
            words: vec!["x\\y".into(), "一\r".into(), "天\t氣".into()],
        },
        chosen("kate", "敢"),
        HistoryEvent::LangToggled {
            program: "kate".into(),
            to_english: true,
        },
        HistoryEvent::AutoCorrectionReverted {
            program: "kate".into(),
            from: "妳".into(),
            to: "你".into(),
        },
    ];
    for ev in &events {
        store.append(ev).unwrap();
    }
    assert_eq!(kinds(&store), events);
    assert_eq!(kinds(&open(&dir)), events);
}

#[test]
fn file_contains_no_plaintext() {
    let dir = TempDir::new();
    let mut store = open(&dir);
    store
        .append(&HistoryEvent::Committed {
            program: "secret-app".into(),
            words: vec!["你好".into()],
        })
        .unwrap();
    let raw = fs::read_to_string(dir.file()).unwrap();
    for needle in ["secret-app", "你好", "words"] {
        assert!(!raw.contains(needle), "{needle} 出現在紀錄檔中");
    }
}

#[test]
fn record_length_does_not_reveal_text_length() {
    let dir = TempDir::new();
    filled(&dir, &["一", "一二三四五六七八九十"]);
    let lines = dir.lines();
    assert_eq!(lines[1].len(), lines[2].len());
}

#[test]
fn same_event_encrypts_differently_each_time() {
    let dir = TempDir::new();
    filled(&dir, &["敢", "敢"]);
    let lines = dir.lines();
    assert_eq!(lines.len(), 3);
    let body = |l: &str| l.split_once('\t').unwrap().1.to_string();
    assert_ne!(body(&lines[1]), body(&lines[2]));
}

#[test]
fn wrong_key_is_rejected_without_touching_the_file() {
    let dir = TempDir::new();
    filled(&dir, &["敢"]);
    let before = fs::read(dir.file()).unwrap();
    let err = FileStore::open(dir.file(), &[8; KEY_LEN]).err().unwrap();
    assert_eq!(err.kind(), io::ErrorKind::InvalidData);
    assert_eq!(fs::read(dir.file()).unwrap(), before);
}

#[test]
fn tampered_record_is_skipped_and_reported() {
    let dir = TempDir::new();
    let store = filled(&dir, &["敢", "感"]);
    let mut lines = dir.lines();
    let (seq, body) = lines[1].split_once('\t').unwrap();
    let mut bytes = B64.decode(body).unwrap();
    *bytes.last_mut().unwrap() ^= 1;
    lines[1] = format!("{seq}\t{}", B64.encode(bytes));
    dir.write_lines(&lines);
    assert_eq!(kinds(&store), [chosen("kate", "感")]);
    assert_eq!(store.verify().unwrap().corrupted, 1);
}

#[test]
fn deleted_and_reordered_records_are_detected() {
    let dir = TempDir::new();
    let store = filled(&dir, &["一", "二", "三", "四"]);
    let lines = dir.lines();
    dir.write_lines(&[
        lines[0].clone(),
        lines[1].clone(),
        lines[3].clone(),
        lines[4].clone(),
    ]);
    let i = store.verify().unwrap();
    assert_eq!((i.records, i.missing, i.out_of_order), (3, 1, 0));

    dir.write_lines(&[lines[0].clone(), lines[2].clone(), lines[1].clone()]);
    let i = store.verify().unwrap();
    assert_eq!(i.out_of_order, 1);
    assert!(!i.is_intact());
}

#[test]
fn replayed_record_counts_once() {
    let dir = TempDir::new();
    let store = filled(&dir, &["敢"]);
    let lines = dir.lines();
    dir.write_lines(&[lines[0].clone(), lines[1].clone(), lines[1].clone()]);
    assert_eq!(kinds(&store), [chosen("kate", "敢")]);
    assert_eq!(store.verify().unwrap().out_of_order, 1);
}

#[test]
fn changed_sequence_number_fails_authentication() {
    let dir = TempDir::new();
    let store = filled(&dir, &["敢", "感"]);
    let mut lines = dir.lines();
    let body = lines[2].split_once('\t').unwrap().1.to_string();
    lines[2] = format!("0\t{body}");
    dir.write_lines(&lines);
    assert_eq!(store.verify().unwrap().corrupted, 1);
}

#[test]
fn records_from_another_file_are_rejected() {
    let a = TempDir::new();
    let b = TempDir::new();
    filled(&a, &["甲"]);
    let store_b = filled(&b, &["乙"]);
    let mut lines = b.lines();
    lines.push(a.lines()[1].clone());
    b.write_lines(&lines);
    assert_eq!(kinds(&store_b), [chosen("kate", "乙")]);
}

#[test]
fn prune_and_wipe_rotate_the_file_key() {
    let dir = TempDir::new();
    let mut store = filled(&dir, &["敢"]);
    let old = dir.lines();
    store.wipe().unwrap();
    let mut lines = dir.lines();
    assert_ne!(lines[0], old[0]);
    lines.push(old[1].clone());
    dir.write_lines(&lines);
    assert!(kinds(&store).is_empty());
}

#[test]
fn prune_drops_only_expired_events() {
    let dir = TempDir::new();
    let mut store = open(&dir);
    store
        .rewrite(vec![
            (now() - 10 * SECS_PER_DAY, chosen("kate", "舊")),
            (now(), chosen("kate", "新")),
        ])
        .unwrap();
    store.prune(5).unwrap();
    assert_eq!(kinds(&store), [chosen("kate", "新")]);
    assert_eq!(dir.lines().len(), 2);
    assert!(store.verify().unwrap().is_intact());
}

#[test]
fn appends_continue_after_reopen() {
    let dir = TempDir::new();
    filled(&dir, &["一", "二"]);
    let mut store = open(&dir);
    store.append(&chosen("kate", "三")).unwrap();
    assert!(store.verify().unwrap().is_intact());
    assert_eq!(kinds(&store).len(), 3);
}

#[test]
fn concurrent_writers_keep_the_sequence_intact() {
    let dir = TempDir::new();
    open(&dir);
    std::thread::scope(|s| {
        for _ in 0..4 {
            s.spawn(|| {
                let mut store = open(&dir);
                for _ in 0..10 {
                    store.append(&chosen("kate", "敢")).unwrap();
                }
            });
        }
    });
    let store = open(&dir);
    let i = store.verify().unwrap();
    assert_eq!(i.records, 40);
    assert!(i.is_intact(), "{i:?}");
}

#[test]
fn unrecognized_file_is_left_untouched() {
    let dir = TempDir::new();
    create_private_dir(dir.file().parent().unwrap()).unwrap();
    fs::write(dir.file(), "not a history file\n").unwrap();
    let err = FileStore::open(dir.file(), &KEY).err().unwrap();
    assert_eq!(err.kind(), io::ErrorKind::InvalidData);
    assert_eq!(
        fs::read_to_string(dir.file()).unwrap(),
        "not a history file\n"
    );
}

#[test]
fn append_after_external_truncation_starts_a_new_file() {
    let dir = TempDir::new();
    let mut store = filled(&dir, &["一"]);
    fs::write(dir.file(), "").unwrap();
    store.append(&chosen("kate", "敢")).unwrap();
    let reopened = open(&dir);
    assert_eq!(kinds(&reopened), [chosen("kate", "敢")]);
    assert!(reopened.verify().unwrap().is_intact());
}

#[test]
fn missing_file_reads_as_empty() {
    let dir = TempDir::new();
    let store = open(&dir);
    fs::remove_file(dir.file()).unwrap();
    assert!(store.events().unwrap().is_empty());
}

#[test]
fn oversized_file_is_refused() {
    let dir = TempDir::new();
    let store = open(&dir);
    let f = OpenOptions::new().append(true).open(dir.file()).unwrap();
    f.set_len(MAX_FILE_BYTES + 1).unwrap();
    assert_eq!(
        store.events().unwrap_err().kind(),
        io::ErrorKind::InvalidData
    );
}

#[test]
fn padding_round_trips_and_rejects_garbage() {
    for msg in [&b""[..], b"a", &[0x80; 63], &[0u8; 64], "一".as_bytes()] {
        let p = pad(msg);
        assert_eq!(p.len() % PAD_BLOCK, 0);
        assert_eq!(unpad(&p), Some(msg));
    }
    assert_eq!(unpad(&[0u8; 64]), None);
    assert_eq!(unpad(b"abc"), None);
}

#[cfg(unix)]
#[test]
fn history_file_and_directory_stay_private() {
    use std::os::unix::fs::PermissionsExt;
    let dir = TempDir::new();
    let mode = |p: &Path| fs::metadata(p).unwrap().permissions().mode() & 0o777;
    let mut store = open(&dir);
    assert_eq!(mode(dir.file().parent().unwrap()), 0o700);
    fs::set_permissions(dir.file(), fs::Permissions::from_mode(0o644)).unwrap();
    drop(store);
    store = open(&dir);
    assert_eq!(mode(&dir.file()), 0o600);
    store.wipe().unwrap();
    assert_eq!(mode(&dir.file()), 0o600);
    fs::remove_file(dir.file()).unwrap();
    store.append(&chosen("kate", "敢")).unwrap();
    assert_eq!(mode(&dir.file()), 0o600);
}

#[cfg(unix)]
#[test]
fn symlinked_history_file_is_refused() {
    let dir = TempDir::new();
    create_private_dir(dir.file().parent().unwrap()).unwrap();
    let target = dir.0.join("target");
    fs::write(&target, "keep").unwrap();
    std::os::unix::fs::symlink(&target, dir.file()).unwrap();
    assert!(FileStore::open(dir.file(), &KEY).is_err());
    assert_eq!(fs::read_to_string(&target).unwrap(), "keep");
}

#[test]
fn growing_history_is_compacted_and_keeps_the_newest_records() {
    let dir = TempDir::new();
    let mut store = open(&dir);
    store.set_size_limit(MIN_FILE_BYTES);
    for i in 0..200 {
        store.append(&chosen("kate", &format!("詞{i}"))).unwrap();
        assert!(fs::metadata(dir.file()).unwrap().len() <= MIN_FILE_BYTES);
    }
    let words = kinds(&store);
    assert!(words.len() < 200);
    assert_eq!(words.last(), Some(&chosen("kate", "詞199")));
    assert!(!words.contains(&chosen("kate", "詞0")));
    assert!(store.verify().unwrap().is_intact());
    assert_eq!(kinds(&open(&dir)), words);
}

#[test]
fn size_limit_is_clamped() {
    let dir = TempDir::new();
    let mut store = open(&dir);
    store.set_size_limit(1);
    assert_eq!(store.limit, MIN_FILE_BYTES);
    store.set_size_limit(u64::MAX);
    assert_eq!(store.limit, MAX_FILE_BYTES);
}

#[test]
fn bigram_boost_counts_adjacent_committed_words() {
    let dir = TempDir::new();
    let mut r = recorder(&dir);
    r.record(&committed(&["他", "在家"]), true).unwrap();
    r.record(&committed(&["他", "在家", "看書"]), true).unwrap();
    let b = r.bigram_boost(1.0).unwrap();
    assert!((b[&("他".into(), "在家".into())] - 2f32.ln_1p()).abs() < 1e-6);
    assert!((b[&("在家".into(), "看書".into())] - 1f32.ln_1p()).abs() < 1e-6);
    assert!(!b.contains_key(&("他".into(), "看書".into())));
    let mut reopened = recorder(&dir);
    assert_weights_close(&reopened.bigram_boost(1.0).unwrap(), &b);
}

#[test]
fn learned_words_round_trip_and_are_counted() {
    let dir = TempDir::new();
    let mut r = recorder(&dir);
    let learn = |text: &str| HistoryEvent::WordLearned {
        program: "kate".into(),
        zhuyin: "ㄨㄤˊ ㄒㄧㄠˇ ㄇㄧㄥˊ".into(),
        text: text.into(),
    };
    r.record(&learn("王小明"), true).unwrap();
    r.record(&learn("王小明"), true).unwrap();
    r.record(&learn("王曉明"), false).unwrap();
    let want = vec![("ㄨㄤˊ ㄒㄧㄠˇ ㄇㄧㄥˊ".to_string(), "王小明".to_string(), 2)];
    assert_eq!(r.learned_words().unwrap(), want);
    assert_eq!(recorder(&dir).learned_words().unwrap(), want);
    assert_eq!(
        HistoryEvent::decode(&learn("王小明").encode(7)),
        Some((7, learn("王小明")))
    );
}

#[test]
fn committed_sentences_are_listed_in_order() {
    let dir = TempDir::new();
    let mut r = recorder(&dir);
    for words in [vec!["你好"], vec!["明天", "見"]] {
        let ev = HistoryEvent::Committed {
            program: "kate".into(),
            words: words.into_iter().map(String::from).collect(),
        };
        r.record(&ev, true).unwrap();
    }
    let want = vec!["你好".to_string(), "明天見".to_string()];
    assert_eq!(r.sentences().unwrap(), want);
    assert_eq!(recorder(&dir).sentences().unwrap(), want);
}

#[test]
fn repeated_commits_share_text_without_losing_order_or_word_boundaries() {
    let dir = TempDir::new();
    let mut r = recorder(&dir);
    let events = [
        committed(&["明天", "見面"]),
        committed(&["再說"]),
        committed(&["明天見面"]),
    ];
    r.committed_sentences().unwrap().for_each(drop);
    for ev in &events {
        r.record(ev, true).unwrap();
    }
    for mut recorder in [r, recorder(&dir)] {
        let sentences: Vec<_> = recorder.committed_sentences().unwrap().collect();
        assert_eq!(sentences, ["明天見面", "再說", "明天見面"]);
        assert_eq!(sentences[0].as_ptr(), sentences[2].as_ptr());
        let weights = recorder.word_weights().unwrap();
        assert_eq!(weights["明天"], weights["明天見面"]);
    }
}

#[test]
fn reverted_corrections_are_counted_by_original_and_correction() {
    let dir = TempDir::new();
    let mut r = recorder(&dir);
    let revert = HistoryEvent::AutoCorrectionReverted {
        program: "kate".into(),
        from: "妳".into(),
        to: "你".into(),
    };
    r.record(&revert, true).unwrap();
    r.record(&revert, true).unwrap();
    let want = HashMap::from([(("你".to_string(), "妳".to_string()), 2)]);
    assert_eq!(r.reverted_corrections().unwrap(), want);
    assert_eq!(recorder(&dir).reverted_corrections().unwrap(), want);
}

const ZY: &str = "ㄨㄤˊ ㄒㄧㄠˇ ㄇㄧㄥˊ";

#[test]
fn the_manager_test_box_is_never_recorded() {
    let dir = TempDir::new();
    let mut r = recorder(&dir);
    assert!(
        !r.record(&chosen("chengyi-ime-manager", "敢"), true)
            .unwrap()
    );
    assert!(r.record(&chosen("kate", "敢"), true).unwrap());
}

fn learn(text: &str) -> HistoryEvent {
    HistoryEvent::WordLearned {
        program: "kate".into(),
        zhuyin: ZY.into(),
        text: text.into(),
    }
}

#[test]
fn forgetting_a_word_removes_every_trace_of_it() {
    let dir = TempDir::new();
    let mut r = recorder(&dir);
    r.record(&learn("王小名"), true).unwrap();
    r.record(&learn("王小明"), true).unwrap();
    r.record(&chosen("kate", "王小名"), true).unwrap();
    r.forget_word("王小名").unwrap();
    let words = r.user_words().unwrap();
    assert_eq!(words.len(), 1);
    assert_eq!(words[0].text, "王小明");
    assert!(!r.word_weights().unwrap().contains_key("王小名"));
    let again = recorder(&dir).user_words().unwrap();
    assert_eq!(again, words);
}

#[test]
fn forgetting_a_word_splits_commits_without_inventing_pairs() {
    let dir = TempDir::new();
    let mut r = recorder(&dir);
    r.record(&committed(&["甲", "壞", "乙", "丙"]), true)
        .unwrap();
    r.forget_word("壞").unwrap();
    let pairs = r.bigram_boost(1.0).unwrap();
    assert!(pairs.contains_key(&("乙".to_string(), "丙".to_string())));
    assert!(!pairs.contains_key(&("甲".to_string(), "乙".to_string())));
    assert!(!pairs.keys().any(|(a, b)| a == "壞" || b == "壞"));
    let weights = r.word_weights().unwrap();
    assert!(weights.contains_key("甲") && !weights.contains_key("壞"));
}

#[test]
fn forgetting_unknown_text_changes_nothing() {
    let dir = TempDir::new();
    let mut r = recorder(&dir);
    r.record(&learn("王小明"), true).unwrap();
    r.record(&committed(&["甲", "乙"]), true).unwrap();
    let before = kinds(&open(&dir));
    r.forget_word("沒有").unwrap();
    assert_eq!(kinds(&open(&dir)), before);
}

#[test]
fn added_words_are_listed_and_marked_manual() {
    let dir = TempDir::new();
    let mut r = recorder(&dir);
    r.add_word(ZY, "王小明").unwrap();
    r.add_word("ㄌㄧˇ ㄏㄨㄚˋ", "李華").unwrap();
    let words = r.user_words().unwrap();
    assert!(words.iter().all(|w| w.manual && w.count >= MANUAL_WEIGHT));
    assert_eq!(words.len(), 2);
    assert!(r.learned_words().unwrap().iter().any(|w| w.1 == "李華"));
    assert_eq!(recorder(&dir).user_words().unwrap(), words);
}

#[test]
fn added_words_survive_pruning_but_old_learned_words_do_not() {
    let dir = TempDir::new();
    let mut store = open(&dir);
    let old = now() - 400 * SECS_PER_DAY;
    store
        .rewrite(vec![
            (old, learn("王小名")),
            (
                old,
                HistoryEvent::WordAdded {
                    zhuyin: ZY.into(),
                    text: "王小明".into(),
                },
            ),
        ])
        .unwrap();
    store.prune(180).unwrap();
    let words = recorder(&dir).user_words().unwrap();
    assert_eq!(words.len(), 1);
    assert_eq!(words[0].text, "王小明");
}

#[test]
fn adding_a_learned_word_marks_it_manual_and_keeps_the_count() {
    let dir = TempDir::new();
    let mut r = recorder(&dir);
    r.record(&learn("王小明"), true).unwrap();
    r.add_word(ZY, "王小明").unwrap();
    let words = r.user_words().unwrap();
    assert_eq!(words.len(), 1);
    assert!(words[0].manual);
    assert!(r.add_word("", "x").is_err());
    assert!(r.add_word(ZY, "").is_err());
}

#[test]
fn forgetting_a_manual_word_removes_it_for_good() {
    let dir = TempDir::new();
    let mut r = recorder(&dir);
    r.add_word(ZY, "王小明").unwrap();
    r.forget_word("王小明").unwrap();
    assert!(r.user_words().unwrap().is_empty());
    assert!(recorder(&dir).user_words().unwrap().is_empty());
}

#[test]
fn clearing_activity_preserves_only_manual_entries_across_reopen() {
    let dir = TempDir::new();
    let mut r = recorder(&dir);
    r.record(&learn("王小明"), true).unwrap();
    r.add_word("ㄌㄧˇ ㄏㄨㄚˋ", "李華").unwrap();
    r.record(&chosen("kate", "甘"), true).unwrap();
    r.record(&committed(&["甲", "乙"]), true).unwrap();
    assert_eq!(r.user_words().unwrap().len(), 2);
    r.clear_activity().unwrap();
    assert!(r.bigram_boost(1.0).unwrap().is_empty());
    assert!(!r.word_weights().unwrap().contains_key("甘"));
    let words = recorder(&dir).user_words().unwrap();
    assert_eq!(words.len(), 1);
    assert!(words[0].manual);
    assert_eq!(words[0].text, "李華");
}

#[test]
fn forgetting_all_learned_words_keeps_the_rest_of_the_history() {
    let dir = TempDir::new();
    let mut r = recorder(&dir);
    r.record(&learn("王小明"), true).unwrap();
    r.add_word("ㄌㄧˇ ㄏㄨㄚˋ", "李華").unwrap();
    r.record(&chosen("kate", "甘"), true).unwrap();
    r.record(&committed(&["甲", "乙"]), true).unwrap();
    r.forget_learned().unwrap();
    assert!(r.user_words().unwrap().is_empty());
    assert!(r.word_weights().unwrap().contains_key("甘"));
    assert_eq!(r.bigram_boost(1.0).unwrap().len(), 1);
}

#[test]
fn manual_words_are_kept_when_the_file_is_compacted() {
    let dir = TempDir::new();
    let mut store = open(&dir);
    store.set_size_limit(MIN_FILE_BYTES);
    store
        .append(&HistoryEvent::WordAdded {
            zhuyin: ZY.into(),
            text: "王小明".into(),
        })
        .unwrap();
    for i in 0..200 {
        store.append(&chosen("kate", &format!("字{i}"))).unwrap();
    }
    let manual = store
        .events()
        .unwrap()
        .into_iter()
        .filter(|(_, e)| e.is_manual())
        .count();
    assert_eq!(manual, 1);
    assert!(store.events().unwrap().len() < 200);
}

#[test]
fn word_added_events_round_trip() {
    let ev = HistoryEvent::WordAdded {
        zhuyin: ZY.into(),
        text: "王小明".into(),
    };
    assert_eq!(HistoryEvent::decode(&ev.encode(9)), Some((9, ev)));
}

#[test]
fn review_forget_phrase_across_segments() {
    let dir = TempDir::new();
    let mut r = recorder(&dir);
    r.record(&learn("明天見面"), true).unwrap();
    r.record(&committed(&["明天", "見面"]), true).unwrap();
    r.forget_word("明天見面").unwrap();
    assert!(
        !recorder(&dir)
            .sentences()
            .unwrap()
            .contains(&"明天見面".to_owned())
    );
}

#[test]
fn review_compaction_keeps_counts_consistent() {
    let dir = TempDir::new();
    let mut store = open(&dir);
    store.set_size_limit(MIN_FILE_BYTES);
    let mut r = Recorder::new(PrivacyPolicy::default(), Box::new(store));
    assert!(r.sentences().unwrap().is_empty());
    for _ in 0..50 {
        r.record(&committed(&["明天", "見面"]), true).unwrap();
    }
    assert_eq!(
        r.sentences().unwrap().len(),
        recorder(&dir).sentences().unwrap().len()
    );
}

#[test]
fn review_append_preserves_complete_final_record_without_newline() {
    let dir = TempDir::new();
    let store = filled(&dir, &["甲"]);
    drop(store);
    let mut bytes = fs::read(dir.file()).unwrap();
    assert_eq!(bytes.pop(), Some(b'\n'));
    fs::write(dir.file(), bytes).unwrap();
    let mut store = open(&dir);
    store.prune(180).unwrap();
    assert_eq!(store.verify().unwrap().records, 1);
    store.append(&chosen("kate", "乙")).unwrap();
    assert_eq!(kinds(&store), [chosen("kate", "甲"), chosen("kate", "乙")]);
}

#[test]
fn startup_reports_damage_before_pruning_and_counts_only_current_events() {
    let dir = TempDir::new();
    open(&dir)
        .rewrite(vec![
            (0, committed(&["過期"])),
            (now(), committed(&["保留"])),
        ])
        .unwrap();
    let mut lines = dir.lines();
    lines.push("incomplete".into());
    dir.write_lines(&lines);
    let (mut r, original) =
        FileStore::open_recorder(dir.file(), &KEY, PrivacyPolicy::default()).unwrap();
    assert_eq!(original.corrupted, 1);
    assert_eq!(r.sentences().unwrap(), ["保留"]);
    assert_eq!(r.sentences().unwrap(), recorder(&dir).sentences().unwrap());
    assert!(r.verify().unwrap().is_intact());
}

#[test]
fn forgetting_overlapping_phrases_also_removes_reverted_corrections() {
    let dir = TempDir::new();
    let mut r = recorder(&dir);
    r.record(&committed(&["甲", "哈", "哈", "哈", "乙"]), true)
        .unwrap();
    for (from, to) in [("哈哈", "呵呵"), ("嘻嘻", "哈哈")] {
        r.record(
            &HistoryEvent::AutoCorrectionReverted {
                program: "test".into(),
                from: from.into(),
                to: to.into(),
            },
            true,
        )
        .unwrap();
    }
    r.forget_word("哈哈").unwrap();
    let mut reopened = recorder(&dir);
    assert_eq!(reopened.sentences().unwrap(), ["甲", "乙"]);
    assert!(reopened.reverted_corrections().unwrap().is_empty());
}

#[test]
fn replay_identity_tracks_rewrites_but_not_appends() {
    let dir = TempDir::new();
    let mut store = open(&dir);
    let (id, events) = store.events_with_id().unwrap();
    assert_eq!(id.len(), 64);
    assert!(id.bytes().all(|b| b.is_ascii_hexdigit()));
    assert!(events.is_empty());
    store.append(&chosen("kate", "敢")).unwrap();
    let (after_append, events) = store.events_with_id().unwrap();
    assert_eq!(id, after_append);
    assert_eq!(events, store.events().unwrap());
    store.rewrite(events).unwrap();
    assert_ne!(id, store.events_with_id().unwrap().0);
}

#[test]
fn oversized_forget_keeps_the_original_records_readable() {
    let dir = TempDir::new();
    let mut store = open(&dir);
    store.set_size_limit(MIN_FILE_BYTES);
    let mut rec = Recorder::new(PrivacyPolicy::default(), Box::new(store));
    for _ in 0..18 {
        rec.record(&committed(&["甲", "乙", "丙"]), true).unwrap();
    }
    let before = dir.lines();
    assert_eq!(
        rec.forget_word("乙").unwrap_err().kind(),
        io::ErrorKind::FileTooLarge
    );
    assert_eq!(dir.lines(), before);
    assert_eq!(rec.verify().unwrap().records, 18);
}

#[test]
fn oversized_append_does_not_break_future_appends() {
    let dir = TempDir::new();
    let mut store = open(&dir);
    store.set_size_limit(MIN_FILE_BYTES);
    store.append(&chosen("kate", "甲")).unwrap();
    let before = dir.lines();
    assert_eq!(
        store
            .append(&chosen("kate", &"乙".repeat(2000)))
            .unwrap_err()
            .kind(),
        io::ErrorKind::FileTooLarge
    );
    assert_eq!(dir.lines(), before);
    store.append(&chosen("kate", "丙")).unwrap();
    assert_eq!(store.verify().unwrap().records, 2);
}

#[test]
fn repeated_corrections_transfer_only_with_an_explicit_choice() {
    let dir = TempDir::new();
    let mut r = recorder(&dir);
    let pair = ("再".into(), "試".into());
    r.record(&learn("再試再試"), true).unwrap();
    r.record(&learn("再試一次"), false).unwrap();
    assert!(r.bigram_boost(1.0).unwrap().is_empty());
    r.record(&learn("再試看看"), true).unwrap();
    assert!(r.bigram_boost(1.0).unwrap().is_empty());
    r.record(&chosen("kate", "再"), true).unwrap();
    let b = r.bigram_boost(1.0).unwrap();
    assert_eq!(b.len(), 1);
    assert!((b[&pair] - 2f32.ln()).abs() < 1e-6);
    r.weights.chosen = 0.0;
    assert!(r.bigram_boost(1.0).unwrap().is_empty());
    let mut reopened = recorder(&dir);
    assert_weights_close(&reopened.bigram_boost(1.0).unwrap(), &b);
    reopened.forget_learned().unwrap();
    assert!(reopened.bigram_boost(1.0).unwrap().is_empty());
}

#[test]
fn correction_pair_bonus_decays_and_cannot_grow_without_bound() {
    let dir = TempDir::new();
    let mut r = recorder(&dir);
    let pair = ("敢".into(), "說".into());
    let score = |weight, repetitions| {
        let mut counts = Counts::default();
        for _ in 0..repetitions {
            counts.add(&chosen("kate", "敢"), weight);
            counts.add(&learn("敢說"), weight);
        }
        counts
    };
    r.counts = Some(score(0.5, 2));
    assert!(r.bigram_boost(1.).unwrap().is_empty());
    r.counts = Some(score(1., 100));
    assert_eq!(r.bigram_boost(1.).unwrap()[&pair], 1.5);
}

#[test]
fn selected_words_learn_neighbours_on_either_side_once_per_correction() {
    let dir = TempDir::new();
    let mut r = recorder(&dir);
    r.record(&chosen("kate", "程式"), true).unwrap();
    r.record(&learn("寫程式碼寫程式碼"), true).unwrap();
    r.record(&learn("寫程式碼"), false).unwrap();
    r.record(&learn("寫，程式，碼"), true).unwrap();
    assert!(r.bigram_boost(1.).unwrap().is_empty());
    r.record(&learn("寫程式碼吧"), true).unwrap();
    let pairs = r.bigram_boost(1.).unwrap();
    assert_eq!(pairs.len(), 2);
    for (a, b) in [("寫", "程式"), ("程式", "碼")] {
        assert!((pairs[&(a.into(), b.into())] - 2f32.ln()).abs() < 1e-6);
    }
    r.weights.chosen = 0.;
    assert!(r.bigram_boost(1.).unwrap().is_empty());
    let mut reopened = recorder(&dir);
    assert_weights_close(&reopened.bigram_boost(1.).unwrap(), &pairs);
    reopened.forget_learned().unwrap();
    assert!(reopened.bigram_boost(1.).unwrap().is_empty());
}
