use super::*;

#[test]
fn sentences_turn_back_into_dachen_keys() {
    let lex = MemLexicon::from_tsv(
        "你\tㄋㄧˇ\t10\n他\tㄊㄚ\t10\n吃\tㄔ\t10\n飯\tㄈㄢˋ\t10\n了\tㄌㄜ˙\t10\n銀行\tㄧㄣˊ ㄏㄤˊ\t5\n",
    )
    .unwrap();
    let readings = lex.word_readings();
    let words = |w: &[&str]| -> Vec<String> { w.iter().map(|s| s.to_string()).collect() };
    assert_eq!(
        sentence_keys(&words(&["你", "吃飯了"]), &readings).as_deref(),
        Some("su3t z04xk7")
    );
    assert_eq!(
        sentence_keys(&words(&["他", "銀行"]), &readings).as_deref(),
        Some("w8 up6c;6")
    );
    assert_eq!(sentence_keys(&words(&["她"]), &readings), None);
}

fn ghost(text: &str, breaks: &[usize], phrase: bool) -> Option<Ghost> {
    Some(Ghost {
        text: text.into(),
        breaks: breaks.to_vec(),
        kind: if phrase {
            GhostKind::Phrase
        } else {
            GhostKind::Model
        },
    })
}

fn keyed(text: &str) -> Vec<(char, usize)> {
    text.chars().map(|c| (c, 3)).collect()
}

#[test]
fn ghost_tally_accepts_exact_ghosts_whole_and_others_word_by_word() {
    let mut t = GhostTally::default();
    let saved = t.sentence(&keyed("今天天氣很好喔"), |typed| match typed {
        "今" => ghost("天天", &[1], true),
        "今天天" => ghost("氣真不錯", &[1, 2], false),
        "今天天氣" => ghost("很好吧", &[2], false),
        "今天天氣很好" => ghost("嗎", &[], false),
        _ => None,
    });
    assert_eq!(saved, 5 + 2 + 5);
    assert_eq!(
        t,
        GhostTally {
            sentences: 1,
            chars: 7,
            keys: 21,
            asked: 4,
            presses: 3,
            phrase: GhostSource {
                shown: 1,
                exact: 1,
                partial: 0,
                first: 1,
                saved_chars: 2,
                saved_keys: 5,
            },
            word: GhostSource::default(),
            model: GhostSource {
                shown: 3,
                exact: 0,
                partial: 2,
                first: 2,
                saved_chars: 3,
                saved_keys: 7,
            },
        }
    );
}

#[test]
fn char_keys_count_the_dachen_keys_of_each_character() {
    let lex = MemLexicon::from_tsv("你\tㄋㄧˇ\t10\n吃飯\tㄔ ㄈㄢˋ\t10\n").unwrap();
    let readings = lex.word_readings();
    let words = vec!["你".to_string(), "吃飯".to_string()];
    assert_eq!(char_keys(&words, &readings), Some(vec![3, 2, 3]));
}

#[test]
fn ngram_trainer_writes_unigram_corrections_and_boundary_bigrams() {
    use crate::ngram::*;
    let vocab = Vocab::from_tsv(
        "我\tㄨㄛˇ\t100\n在\tㄗㄞˋ\t50\n再\tㄗㄞˋ\t50\n家\tㄐㄧㄚ\t100\n在家\tㄗㄞˋ ㄐㄧㄚ\t50\n見\tㄐㄧㄢˋ\t50\n",
    )
    .unwrap();
    let mut ids = Vec::new();
    vocab.segment(&"我在家".chars().collect::<Vec<_>>(), &mut ids);
    let words: Vec<&str> = ids.iter().map(|&i| vocab.word(i)).collect();
    assert_eq!(words, ["我", "在家"]);

    let corpus = "我在家，我在家。\n".repeat(10) + &"再見！\n".repeat(4);
    let counts = count(&vocab, corpus.as_bytes()).unwrap();
    let dir = std::env::temp_dir().join(format!("ngram-test-{}", std::process::id()));
    let dir_s = dir.to_string_lossy().into_owned();
    let opts = NgramOpts {
        out: Some(dir_s.clone()),
        counts: Some(dir_s.clone()),
        min_count: 3,
        weight: 1.0,
        unigram_weight: 1.0,
        unigram_cap: 4.0,
        min_bonus: 0.0,
    };
    let mut model = estimate(&vocab, &counts);
    let (nu, nb) = write_tables(&vocab, &mut model, &opts, &dir_s).unwrap();
    assert!(nu > 0 && nb > 0);
    write_counts(&vocab, &counts, &dir_s, opts.min_count).unwrap();
    let uc = std::fs::read_to_string(dir.join("unigram-counts.tsv")).unwrap();
    let bc = std::fs::read_to_string(dir.join("bigram-counts.tsv")).unwrap();
    assert!(uc.lines().any(|l| l == "在家\t20"));
    assert!(uc.lines().any(|l| l == "。\t24"));
    assert!(bc.lines().any(|l| l == "我\t在家\t20"));
    assert!(bc.lines().any(|l| l == "。\t再\t4"));
    assert!(bc.lines().any(|l| l == "見\t。\t4"));
    let uni = std::fs::read_to_string(dir.join("unigram.tsv")).unwrap();
    let bi = std::fs::read_to_string(dir.join("bigram.tsv")).unwrap();
    assert!(uni.lines().any(|l| l.starts_with("在家\t")));
    assert!(!uni.lines().any(|l| l.starts_with("在\t")));
    assert!(bi.lines().any(|l| l.starts_with("。\t再\t")));
    assert!(bi.lines().any(|l| l.starts_with("在家\t。\t")));
    let lex = MemLexicon::from_tsv("再\tㄗㄞˋ\t1\n")
        .unwrap()
        .with_corpus_unigrams_tsv(&uni)
        .unwrap()
        .with_corpus_bigrams_tsv(&bi)
        .unwrap();
    assert!(ime_core::Lexicon::bigram(&lex, "。", "再") > 0.0);
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn a_long_sentence_comes_back_whole_though_its_start_was_committed_early() {
    let ime = Ime {
        lex: Arc::new(
            MemLexicon::from_tsv("你\tㄋㄧˇ\t10\n好\tㄏㄠˇ\t10\n你好\tㄋㄧˇ ㄏㄠˇ\t50\n").unwrap(),
        ),
        en: Arc::new(EnglishLexicon::default()),
        cfg: EngineConfig::default(),
    };
    let mut typist = Typist::new(&ime, false).unwrap();
    assert_eq!(
        typist.convert(&"su3cl3".repeat(12), "", ""),
        "你好".repeat(12)
    );
}

#[test]
fn compiled_bigrams_load_back_through_a_mapped_file() {
    let dir = std::env::temp_dir().join(format!("compile-bigram-test-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let tsv = dir.join("bigram.tsv");
    let bin = dir.join("bigram.bin");
    let text = "# t\n。\t\t0.4\n。\t再\t1.2345\n好\t再\t0.05\n";
    std::fs::write(&tsv, text).unwrap();
    assert_eq!(compile_bigram(&tsv, &bin).unwrap(), ExitCode::SUCCESS);
    let mapped = PairTable::load(Arc::new(MappedFile::open(&bin).unwrap())).unwrap();
    let plain = PairTable::from_tsv(text).unwrap();
    for (a, b) in [("。", "再"), ("好", "再"), ("再", "好")] {
        assert_eq!(mapped.get(a, b).to_bits(), plain.get(a, b).to_bits());
    }
    assert_eq!(mapped.backoff("。"), 0.4);
    std::fs::write(&tsv, "。\t\t0.7\n。\t再\t0.8\n").unwrap();
    assert_eq!(compile_bigram(&tsv, &bin).unwrap(), ExitCode::SUCCESS);
    let updated = PairTable::load(Arc::new(MappedFile::open(&bin).unwrap())).unwrap();
    assert_eq!(updated.backoff("。"), 0.7);
    assert_eq!(mapped.backoff("。"), 0.4);
    let valid = std::fs::read(&bin).unwrap();
    std::fs::write(&tsv, "他\t在\t0.12345\n").unwrap();
    assert!(compile_bigram(&tsv, &bin).is_err());
    assert_eq!(std::fs::read(&bin).unwrap(), valid);
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn schedules_are_reproducible_and_use_one_based_key_numbers() {
    let answers = |schedule: Schedule| {
        "su3cl3"
            .chars()
            .enumerate()
            .filter_map(|(i, c)| schedule.answers(i + 1, c).then_some(i + 1))
            .collect::<Vec<_>>()
    };
    assert_eq!(answers(Schedule::Every(2)), [2, 4, 6]);
    assert_eq!(answers(Schedule::Every(5)), [5]);
    assert_eq!(answers(Schedule::Tone), [3, 6]);
    assert!(answers(Schedule::Burst).is_empty());
    assert_eq!(answers(Schedule::Random), [4, 6]);
}

#[test]
#[ignore = "Set MENU_CASES to the absolute path of insert.tsv and load packaged dictionaries"]
fn insertion_menu_coverage() {
    let mut engine = Typist::without_model(&Ime::load().unwrap(), false).engine;
    let path = std::env::var("MENU_CASES").unwrap();
    let mut counts = [[0usize; 4]; 2];
    for (i, line) in std::fs::read_to_string(&path).unwrap().lines().enumerate() {
        let Some(case) = commands::eval_case(line, &path, i + 1, true).unwrap() else {
            continue;
        };
        let ctx = (i + 1) as CtxId;
        engine.handle(ShellMsg::FocusIn {
            ctx,
            program: "ime-cli".into(),
            caps: 0,
        });
        engine.handle(ShellMsg::Surrounding {
            ctx,
            text: format!("{}{}", case.context, case.right),
            cursor: case.context.len() as u32,
        });
        for c in case.keys.chars() {
            engine.handle(ShellMsg::Key {
                ctx,
                key: KeyEvent::char(c),
            });
        }
        let matches = |s: &str| s == case.want || case.alternatives.contains(&s);
        let miss = !matches(&engine.composition(ctx));
        let response = engine.handle(ShellMsg::Key {
            ctx,
            key: KeyEvent::named(ime_protocol::NamedKey::Down),
        });
        let rank = response
            .actions
            .iter()
            .find_map(|a| match a {
                Action::Candidates { items, .. } => items.iter().position(|s| matches(s)),
                _ => None,
            })
            .unwrap_or(usize::MAX);
        for group in &mut counts[..=usize::from(miss)] {
            group[0] += 1;
            for (i, k) in [1, 3, 5].iter().enumerate() {
                group[i + 1] += usize::from(rank < *k);
            }
        }
        engine.handle(ShellMsg::Destroy { ctx });
        engine.take_effects();
    }
    assert!(counts[0][0] > 0);
    println!(
        "Rows, top 1, top 3, top 5 | all {:?} | decoder misses {:?}",
        counts[0], counts[1]
    );
}
