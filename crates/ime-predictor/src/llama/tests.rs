use super::*;

fn log_prob(logits: &[f32], token: LlamaToken) -> Option<f32> {
    log_prob_with(logits, log_sum_exp(logits), token)
}

#[test]
fn log_prob_is_a_normalized_log_softmax() {
    let logits = [1.0f32, 2.0, 3.0];
    let total: f32 = (0..3)
        .map(|i| log_prob(&logits, LlamaToken(i)).unwrap().exp())
        .sum();
    assert!((total - 1.0).abs() < 1e-5);
    assert!(log_prob(&logits, LlamaToken(2)).unwrap() > log_prob(&logits, LlamaToken(0)).unwrap());
    assert_eq!(log_prob(&logits, LlamaToken(3)), None);
    assert_eq!(log_prob(&logits, LlamaToken(-1)), None);
}

#[test]
fn prefix_set_covers_longer_tokens() {
    let mut pieces: Vec<Vec<u8>> = ["並", "並不", "並且", "病", "，並且", "", "and", "a", "an"]
        .map(|s| s.as_bytes().to_vec())
        .into();
    pieces.push("並".as_bytes()[..2].to_vec());
    pieces.push("並".as_bytes().to_vec());
    let index = TokenPieces::new(pieces);
    assert_eq!(
        &*index.matching(LlamaToken(0)),
        &[LlamaToken(0), LlamaToken(1), LlamaToken(2), LlamaToken(10)]
    );
    assert_eq!(
        &*index.matching(LlamaToken(7)),
        &[LlamaToken(6), LlamaToken(7), LlamaToken(8)]
    );
    for id in [5, 9, -1, 11] {
        assert_eq!(&*index.matching(LlamaToken(id)), &[LlamaToken(id)]);
    }
}

#[test]
fn log_prob_set_sums_probabilities() {
    let logits = [0.0f32, 0.0, 0.0, 0.0];
    let lse = log_sum_exp(&logits);
    let lp = log_prob_set(&logits, lse, &[LlamaToken(0), LlamaToken(1)]).unwrap();
    assert!((lp - 0.5f32.ln()).abs() < 1e-5);
    assert_eq!(log_prob_set(&logits, lse, &[]), None);
}

#[test]
fn top_skips_nan_logits() {
    let (tok, lp) = top(&[0.0, f32::NAN, 1.0]).unwrap();
    assert_eq!(tok, LlamaToken(2));
    assert!(lp < 0.0);
    assert_eq!(top(&[f32::NAN]), None);
    assert_eq!(top(&[]), None);
}

#[test]
fn partial_utf8_is_held_back() {
    let bytes = "你好".as_bytes();
    assert_eq!(valid_utf8(&bytes[..4]), "你");
    assert_eq!(valid_utf8(bytes), "你好");
}

#[test]
fn missing_model_file_is_an_error() {
    let err = LlamaModel::load(&LlamaConfig::new("/nonexistent/model.gguf"))
        .err()
        .unwrap();
    assert!(err.to_string().contains("找不到模型檔"));
}

fn real_model() -> LlamaModel {
    real_model_with_branches(None)
}

fn real_model_with_branches(branches: Option<usize>) -> LlamaModel {
    let path = std::env::var_os("IME_LLAMA_MODEL").expect("請設定 IME_LLAMA_MODEL");
    LlamaModel::load_with_branches(&LlamaConfig::new(path), branches).unwrap()
}

fn close(a: &[f32], b: &[f32]) -> bool {
    a.len() == b.len() && a.iter().zip(b).all(|(x, y)| (x - y).abs() < 0.05)
}

fn strings(v: &[&str]) -> Vec<String> {
    v.iter().map(|s| s.to_string()).collect()
}

#[test]
#[ignore = "需要 IME_LLAMA_MODEL 指向 GGUF 模型檔"]
fn real_model_prefers_natural_text() {
    let mut m = real_model();
    let cases = [
        ("", ["今天天氣很好", "今天天汽很好"]),
        ("我想要", ["喝一杯咖啡", "喝一杯咖非"]),
        ("這個問題", ["很難回答", "很男回答"]),
    ];
    for (ctx, cands) in cases {
        let s = m.score(ctx, &strings(&cands)).unwrap();
        assert!(s[0] > s[1], "{ctx}{:?} → {s:?}", cands);
    }
}

#[test]
#[ignore = "需要 IME_LLAMA_MODEL 指向 GGUF 模型檔"]
fn cached_scores_match_fresh_scores() {
    let ctx = "昨天下了一整天的雨，";
    let cands = strings(&["今天天氣很好", "今天天汽很好", "今天天氣"]);
    let mut fresh = real_model();
    let want = fresh.score(ctx, &cands).unwrap();

    let mut m = real_model();
    m.score("完全不同的前文", &cands).unwrap();
    assert!(close(&m.score(ctx, &cands).unwrap(), &want));
    m.predict(&format!("{ctx}今天天氣很好"), 6, 0.0, &|| false);
    assert!(close(&m.score(ctx, &cands).unwrap(), &want));
    m.score(&format!("{ctx}今天"), &cands).unwrap();
    assert!(close(&m.score(ctx, &cands).unwrap(), &want));
}

#[test]
#[ignore = "需要 IME_LLAMA_MODEL 指向 GGUF 模型檔"]
fn joint_word_checks_reuse_tokens_but_score_their_own_batch() {
    let mut m = real_model();
    let context = "昨天下了一整天的雨，";
    let right = "適合出去走走。";
    let initial = strings(&[
        "今天天汽很好",
        "今天天氣真好",
        "今天天氣很好",
        "今天添氣很好",
    ]);
    let checks = strings(&["今天天氣很好", "今天天汽真好", "今天天氣真好"]);
    m.score_candidates(context, &initial, right, &|| false)
        .unwrap();
    let winner = format!("{context}{}{right}", checks[0]);
    let winner_tokens = Arc::clone(&m.token_cache[&winner]);
    let before = m.token_cache.len();

    let got = m
        .score_candidates(context, &checks, right, &|| false)
        .unwrap();
    assert_eq!(m.token_cache.len(), before + 1);
    assert!(Arc::ptr_eq(&m.token_cache[&winner], &winner_tokens));
    assert!(
        m.score_candidates(context, &checks, right, &|| true)
            .is_none()
    );

    m.token_cache.clear();
    let uncached = m
        .score_candidates(context, &checks, right, &|| false)
        .unwrap();
    assert_eq!(got, uncached);
}

#[test]
#[ignore = "需要 IME_LLAMA_MODEL 指向 GGUF 模型檔"]
fn grouped_batches_keep_the_original_candidate_scores() {
    let cands = strings(&[
        "要準時出席活動",
        "請大家自備餐具",
        "會議在會議室舉行",
        "要準時參加會議",
        "會議改到下週三",
        "請大家提早出門",
        "要準時交作業",
        "請大家先吃飯",
        "會議進行得很順利",
        "要準時抵達機場",
        "請大家留意時間",
    ]);
    let context = "";
    let mut wide = real_model_with_branches(Some(MAX_BRANCHES));
    let expected = wide.score(context, &cands).unwrap();
    assert_eq!(expected.len(), cands.len());
    let best = |scores: &[f32]| {
        scores
            .iter()
            .enumerate()
            .max_by(|(_, a), (_, b)| a.total_cmp(b))
            .map(|(i, _)| i)
    };
    let mut rotated = cands.clone();
    rotated.rotate_left(5);
    for width in [3, 5] {
        let mut narrow = real_model_with_branches(Some(width));
        let grouped = narrow.score(context, &cands).unwrap();
        assert_eq!(grouped.len(), cands.len());
        assert_eq!(best(&grouped), best(&expected));
        for ((candidate, &got), &wide_score) in cands.iter().zip(&grouped).zip(&expected) {
            let alone = narrow
                .score(context, std::slice::from_ref(candidate))
                .unwrap()[0];
            assert!(
                (got - alone).abs() < 0.25 && (wide_score - alone).abs() < 0.25,
                "{candidate}: {width} branches {got}, seven {wide_score}, alone {alone}"
            );
        }
        let mut reordered = narrow.score(context, &rotated).unwrap();
        reordered.rotate_right(5);
        assert!(close(&grouped, &reordered), "{grouped:?} vs {reordered:?}");
    }
}

#[test]
#[ignore = "需要 IME_LLAMA_MODEL 指向 GGUF 模型檔"]
fn cancelled_scoring_keeps_the_next_score_intact() {
    let ctx = "昨天下了一整天的雨，";
    let cands = strings(&["今天天氣很好", "今天天汽很好", "今天天氣"]);
    let expected = real_model().score(ctx, &cands).unwrap();
    let mut model = real_model();
    let checks = std::cell::Cell::new(0);
    let cancelled = model.score_until(ctx, &cands, &|| {
        checks.set(checks.get() + 1);
        checks.get() >= 3
    });
    assert!(cancelled.is_none());
    assert!(close(&model.score(ctx, &cands).unwrap(), &expected));
}

#[test]
#[ignore = "需要 IME_LLAMA_MODEL 指向 GGUF 模型檔"]
fn predictions_after_a_diverging_prefix_match_fresh_ones() {
    let text = "昨天下了一整天的雨，今天天氣很好，我們一起去";
    let want = real_model().predict(text, 6, 0.0, &|| false);
    assert!(want.is_some());

    let mut m = real_model();
    m.score("昨天下了一整天的雨，今天天汽很差", &strings(&["a", "b"]))
        .unwrap();
    assert_eq!(m.predict(text, 6, 0.0, &|| false), want);
    assert_eq!(m.predict(text, 6, 0.0, &|| false), want);
}

#[test]
#[ignore = "需要 IME_LLAMA_MODEL 指向 GGUF 模型檔"]
fn cancelled_prediction_clears_its_scratch_sequence() {
    let mut m = real_model();
    let text = "祝你生日";
    let expected = m.predict(text, 6, 0.0, &|| false);
    assert!(expected.is_some());
    let checks = std::cell::Cell::new(0);
    assert_eq!(
        m.predict(text, 6, 0.0, &|| {
            checks.set(checks.get() + 1);
            checks.get() >= 2
        }),
        None
    );
    assert_eq!(m.predict(text, 6, 0.0, &|| false), expected);
}

#[test]
#[ignore = "需要 IME_LLAMA_MODEL 指向 GGUF 模型檔"]
fn shared_prefixes_score_like_separate_candidates() {
    let ctx = "我們晚上";
    let cands = strings(&[
        "你吃過犯了嗎",
        "你吃過飯了嗎",
        "你吃過飯了嘛",
        "妳吃過飯了嗎",
        "你吃過",
        "你吃過飯",
        "去",
    ]);
    let mut m = real_model();
    let together = m.score(ctx, &cands).unwrap();
    let alone: Vec<f32> = cands
        .iter()
        .map(|c| m.score(ctx, std::slice::from_ref(c)).unwrap()[0])
        .collect();
    let near = together
        .iter()
        .zip(&alone)
        .all(|(a, b)| (a - b).abs() < 0.25);
    assert!(near, "{together:?} vs {alone:?}");
}

#[test]
#[ignore = "需要 IME_LLAMA_MODEL 指向 GGUF 模型檔"]
fn batched_right_context_matches_tree_scores() {
    let path = std::env::var_os("IME_LLAMA_MODEL").expect("請設定 IME_LLAMA_MODEL");
    let mut cfg = LlamaConfig::new(path);
    cfg.n_gpu_layers = 0;
    let mut model = LlamaModel::load(&cfg).unwrap();
    let context = "我們晚上";
    for (right, candidates) in [
        (
            "延後的通知。",
            strings(&["會議", "會意", "會", "繪", "會議"]),
        ),
        (
            "再一起過來。",
            strings(&[
                "你吃過飯了嗎",
                "你吃過飯了嘛",
                "妳吃過飯了嗎",
                "你吃過飯",
                "去",
                "",
            ]),
        ),
        (
            " from school.",
            strings(&[
                " went home",
                " went homes",
                " want to go home",
                " walked",
                " went home",
            ]),
        ),
    ] {
        let joined: Vec<_> = candidates.iter().map(|c| format!("{c}{right}")).collect();
        let expected = model.score(context, &joined).unwrap();
        let got = model
            .score_with_right_until(context, &candidates, right, &|| false)
            .unwrap();
        // Larger decode batches can select different quantized kernels.
        // Apply the same tolerance used for grouped versus separate scores.
        assert!(
            got.iter().zip(&expected).all(|(a, b)| (a - b).abs() < 0.25),
            "{got:?} vs {expected:?}"
        );
        let ranks = |scores: &[f32]| {
            let mut order: Vec<_> = (0..scores.len()).collect();
            order.sort_by(|&a, &b| scores[b].total_cmp(&scores[a]));
            order
        };
        assert_eq!(ranks(&got), ranks(&expected), "{got:?} vs {expected:?}");

        let checks = std::cell::Cell::new(0);
        let cancelled = model.score_with_right_until(context, &candidates, right, &|| {
            checks.set(checks.get() + 1);
            checks.get() >= 3
        });
        assert!(cancelled.is_none());
        let recovered = model.score(context, &joined).unwrap();
        assert!(
            close(&recovered, &expected),
            "{recovered:?} vs {expected:?}"
        );
    }
}

#[test]
#[ignore = "需要 IME_LLAMA_MODEL 指向 GGUF 模型檔"]
fn right_context_batches_preserve_candidate_indices_across_splits() {
    let mut model = real_model();
    let candidates = strings(&[
        "會議", "會", "會意", "繪", "回憶", "匯", "會議", "惠", "匯入", "會合",
    ]);
    let right = "延後到下週三舉行";
    let scores = model
        .score_with_right_until("通知", &candidates, right, &|| false)
        .unwrap();
    assert_eq!(scores.len(), candidates.len());
    for (candidate, got) in candidates.iter().zip(scores) {
        let expected = model
            .score("通知", &[format!("{candidate}{right}")])
            .unwrap()[0];
        assert!(
            (got - expected).abs() < 0.25,
            "{candidate}: {got} vs {expected}"
        );
    }
}

#[test]
#[ignore = "需要 IME_LLAMA_MODEL 指向 GGUF 模型檔"]
fn real_model_predicts_short_continuations() {
    let mut m = real_model();
    let g = m.predict("今天天氣很好，我們一起去", 6, 0.0, &|| false);
    assert!(g.as_ref().is_some_and(|g| g.chars().count() <= 6), "{g:?}");
    println!("ghost = {g:?}");
}

#[test]
#[ignore = "需要 IME_LLAMA_MODEL 指向 GGUF 模型檔"]
fn real_model_breaks_text_into_words() {
    let mut m = real_model();
    assert_eq!(m.word_breaks("我們明天去吃飯"), vec![2, 4, 5]);
    assert!(m.word_breaks("好").is_empty());
}

#[test]
#[ignore = "需要 IME_LLAMA_MODEL 指向 GGUF 模型檔"]
fn real_model_drops_low_confidence_predictions() {
    let mut m = real_model();
    let loose = m.predict("這個", 8, 0.0, &|| false);
    assert!(loose.is_some());
    assert_eq!(m.predict("這個", 8, 0.3, &|| false), None);
    let strict = m.predict("祝你生日", 8, 0.5, &|| false);
    assert!(
        strict.as_deref().is_some_and(|g| g.starts_with("快樂")),
        "{strict:?}"
    );
}

#[test]
#[ignore = "需要 IME_LLAMA_MODEL 指向 GGUF 模型檔"]
fn real_model_changes_english_word_choice_only_with_confidence() {
    let mut p = crate::Predictor::new(Box::new(real_model()), crate::PredictorConfig::default());
    let cases: &[(&[&str], Option<usize>)] = &[
        (
            &[
                "I go to school yesterday",
                "I went to school yesterday",
                "I going to school yesterday",
            ],
            None,
        ),
        (
            &["their is a cat", "there is a cat", "they're is a cat"],
            Some(1),
        ),
        (&["He is taller then me", "He is taller than me"], Some(1)),
        (
            &[
                "I went to school yesterday",
                "I go to school yesterday",
                "I going to school yesterday",
            ],
            None,
        ),
        (&["I love you", "I loved you", "I loves you"], None),
    ];
    for (cands, want) in cases {
        let job = ime_core::llm::LlmJob {
            ctx: 1,
            generation: 1,
            context: String::new(),
            right_context: String::new(),
            candidates: strings(cands),
            costs: vec![],
            shown: Default::default(),
            resegmented: Vec::new(),
            guided_start: None,
            splits: vec![],
            want_prediction: false,
            completion: None,
            reading: None,
        };
        assert_eq!(p.run(&job).best, *want, "{cands:?}");
    }
}

#[test]
#[ignore = "需要 IME_LLAMA_MODEL 指向 GGUF 模型檔"]
fn real_model_latency() {
    use std::time::Instant;
    let mut m = real_model();
    let ctx = "我們明天下午要開會討論新產品的設計，";
    let cands = strings(&[
        "請大家準時參加",
        "請大家準時參家",
        "清大家準時參加",
        "請大家準時參",
    ]);
    let t = Instant::now();
    m.score(ctx, &cands).unwrap();
    let cold = t.elapsed();
    let t = Instant::now();
    m.score(ctx, &cands).unwrap();
    let warm = t.elapsed();
    let t = Instant::now();
    let g = m.predict(&format!("{ctx}請大家準時參加"), 8, 0.0, &|| false);
    let pred = t.elapsed();
    println!("score 冷 {cold:?}，熱 {warm:?}；predict {pred:?} → {g:?}");
}

#[test]
#[ignore = "需要 IME_LLAMA_MODEL 指向 GGUF 模型檔"]
fn long_shared_paths_cross_multiple_output_batches() {
    let mut model = real_model_with_branches(Some(3));
    let prefix = "請大家明天下午準時到會議室參加討論，".repeat(4);
    let candidates: Vec<_> = ["謝謝", "再見", "辛苦了", "請帶筆", "謝謝"]
        .iter()
        .map(|suffix| format!("{prefix}{suffix}"))
        .collect();
    let ctx = "各位同事，";
    let scores = model.score(ctx, &candidates).unwrap();
    assert_eq!(scores.len(), candidates.len());
    assert!((scores[0] - scores[4]).abs() < 0.001);
    for (word, score) in candidates.iter().zip(scores) {
        let single = model.score(ctx, std::slice::from_ref(word)).unwrap()[0];
        assert!((single - score).abs() < 0.25);
    }
}

#[test]
fn tree_batch_counts_leaves_and_reserves_fork_paths() {
    let a = [LlamaToken(1), LlamaToken(2), LlamaToken(3), LlamaToken(4)];
    let b = [LlamaToken(1), LlamaToken(5), LlamaToken(6)];
    let tails: &[&[LlamaToken]] = &[&a[..2], &a[..3], &a, &a, &b];
    let order = [0, 1, 2, 3, 4];
    assert_eq!(tree_batch_len(&order, tails, 1, 5), 4);
    assert_eq!(tree_batch_len(&order, tails, 2, 4), 4);
    assert_eq!(tree_batch_len(&order, tails, 2, 5), 5);
    assert_eq!(tree_batch_len(&order, tails, 2, 2), 2);
}

#[test]
#[ignore = "需要 IME_LLAMA_MODEL 指向 GGUF 模型檔"]
fn many_shared_endings_match_individual_scores() {
    let mut model = real_model_with_branches(Some(1));
    let candidates = strings(&[
        "開會時間改到星期三",
        "開會時間改到星期五",
        "開會時間改到星期三",
        "開會時間",
        "開會時間改到星期四",
    ]);
    let scores = model.score("通知大家，", &candidates).unwrap();
    let individual: Vec<_> = candidates
        .iter()
        .map(|c| model.score("通知大家，", std::slice::from_ref(c)).unwrap()[0])
        .collect();
    assert!(close(&scores, &individual), "{scores:?} {individual:?}");
}

#[test]
#[ignore = "需要 IME_LLAMA_MODEL 指向 GGUF 模型檔"]
fn selection_prunes_only_losing_paths_and_preserves_full_scores() {
    let mut model = real_model_with_branches(Some(1));
    let mut candidates = strings(&[
        "明天一起去公園",
        "後天一起去學校",
        "晚上一起吃火鍋",
        "早上記得帶雨傘",
    ]);
    let context = "請大家";
    for _ in 0..candidates.len() {
        candidates.rotate_left(1);
        let full = model.score(context, &candidates).unwrap();
        let selected = model
            .score_for_pick(
                context,
                &candidates,
                &|i, upper, base| {
                    assert_ne!(i, 0);
                    assert!((base - full[0]).abs() < 0.05);
                    upper - if i == 1 { 10000.0 } else { 0.0 } < base
                },
                &|| false,
            )
            .unwrap();
        assert_eq!(selected[1], f32::NEG_INFINITY);
        for (i, &score) in selected.iter().enumerate() {
            if score.is_finite() {
                assert!((score - full[i]).abs() < 0.05);
            } else {
                assert!(i == 1 || full[i] < full[0]);
            }
        }
        assert!(close(&full, &model.score(context, &candidates).unwrap()));
    }
}

#[test]
fn cross_batch_bound_keeps_ties_and_never_replaces_the_score() {
    let control = TreeControl {
        reuse_edges: false,
        offsets: None,
        stop: &|| false,
        bound: Some((-3.0, &|_, upper, base| upper < base)),
        preview: &mut [-3.25, -3.5, f32::INFINITY],
        later: &[],
    };
    let mut score = -1.0;
    assert!(control.keep(0, &mut score));
    assert_eq!(score, -1.0);
    assert!(!control.keep(1, &mut score));
    assert_eq!(score, f32::NEG_INFINITY);
    let mut ordinary = -4.0;
    assert!(!control.keep(2, &mut ordinary));
}

#[test]
#[ignore = "需要 IME_LLAMA_MODEL 指向 GGUF 模型檔"]
fn shared_prefix_tightens_the_first_check_of_the_next_batch() {
    let mut model = real_model_with_branches(Some(1));
    let context = "請通知大家，";
    let candidates = strings(&[
        "下次開會時間改到星期三上午九點",
        "下次開會時間改到星期五下午兩點",
    ]);
    let full = model.score(context, &candidates).unwrap();
    let joint = model
        .cached_tokens(&format!("{context}{}", candidates[1]))
        .unwrap();
    let first = log_prob(&model.last_logits, joint[model.cached.len()]).unwrap();
    let seen = std::cell::Cell::new(None);
    let selected = model
        .score_for_pick(
            context,
            &candidates,
            &|i, upper, _| {
                assert_eq!(i, 1);
                if seen.get().is_none() {
                    seen.set(Some(upper));
                }
                false
            },
            &|| false,
        )
        .unwrap();
    let upper = seen.get().unwrap();
    assert!(
        full[1] <= upper && upper < first,
        "{full:?} {upper} {first}"
    );
    assert!(close(&selected, &full));
}

#[test]
fn beam_keeps_baseline_and_best_fused_prefix_without_charging_siblings() {
    let mut groups = [vec![1], vec![2, 3], vec![0], vec![4]]
        .map(|members| Group {
            seq: MAIN,
            depth: 0,
            members,
        })
        .into_iter()
        .collect::<Vec<_>>();
    let mut scores = [-22., -1., -2., -2., -3.];
    narrow(&mut groups, &mut scores, Some(&[0., -3., -4., 0., 0.]), 2);
    assert_eq!(groups.len(), 2);
    assert_eq!(groups[0].members, [0]);
    assert_eq!(groups[1].members, [2, 3]);
    assert_eq!(
        scores,
        [-22., f32::NEG_INFINITY, -2., -2., f32::NEG_INFINITY]
    );
}

#[test]
#[ignore = "需要 IME_LLAMA_MODEL 指向 GGUF 模型檔"]
fn joint_paths_keep_exact_scores_for_survivors_and_release_scratch() {
    let mut model = real_model_with_branches(Some(3));
    let candidates = strings(&[
        "今天晚上吃什麼",
        "今天晚上吃甚麼",
        "今天中午吃什麼",
        "明天一起去公園",
        "昨天一起去公園",
        "後天一起去公園",
        "明天晚上吃什麼",
        "明天早上去哪裡",
    ]);
    let offsets = vec![0.; candidates.len()];
    let ctx = "我想知道";
    let full = model.score(ctx, &candidates).unwrap();
    let joint = model
        .search_paths(ctx, &candidates, &offsets, &|| false)
        .unwrap();
    assert!(joint[0].is_finite());
    assert!(joint.contains(&f32::NEG_INFINITY));
    for (i, &v) in joint.iter().enumerate() {
        if v.is_finite() {
            assert!((v - full[i]).abs() < 0.25, "{i} {joint:?} {full:?}");
        }
    }
    assert!(
        model
            .search_paths(ctx, &candidates, &offsets, &|| true)
            .is_none()
    );
    let polls = std::cell::Cell::new(0);
    assert_eq!(
        model
            .search_paths(ctx, &candidates, &offsets, &|| {
                polls.set(polls.get() + 1);
                polls.get() > 2
            })
            .unwrap(),
        joint
    );
    let mut offsets = offsets;
    offsets[1] = -2.0;
    let polls = std::cell::Cell::new(0);
    assert!(
        model
            .search_paths(ctx, &candidates, &offsets, &|| {
                polls.set(polls.get() + 1);
                polls.get() > 2
            })
            .is_none()
    );
    assert!(model.last_search.is_none());
    model
        .search_paths("另一段", &candidates, &offsets, &|| false)
        .unwrap();
    model
        .search_paths(ctx, &candidates, &offsets, &|| false)
        .unwrap();
    assert_eq!(model.last_search.as_ref().unwrap().context, ctx);
    let mut reversed = candidates.clone();
    reversed.reverse();
    model
        .search_paths(ctx, &reversed, &offsets, &|| false)
        .unwrap();
    assert_eq!(model.last_search.as_ref().unwrap().paths, reversed);
    model.reset();
    assert!(model.last_search.is_none());
    assert!(close(&full, &model.score(ctx, &candidates).unwrap()));
}

#[test]
#[ignore = "需要 IME_LLAMA_MODEL 指向 GGUF 模型檔"]
fn smaller_search_reuses_only_completed_scores_in_requested_order() {
    let mut model = real_model_with_branches(Some(3));
    let paths = strings(&["下週開會", "下週開慧", "下週開惠"]);
    let ctx = "請通知同事，";
    let scores = model
        .search_paths(ctx, &paths, &[0.; 3], &|| false)
        .unwrap();
    let subset = [paths[2].clone(), paths[0].clone()];
    let polls = std::cell::Cell::new(0);
    let reused = model
        .search_paths(ctx, &subset, &[0., -1.], &|| {
            polls.set(polls.get() + 1);
            polls.get() > 4
        })
        .unwrap();
    assert_eq!(reused, [scores[2], scores[0]]);
    model.last_search.as_mut().unwrap().scores[0] = f32::NEG_INFINITY;
    let refreshed = model
        .search_paths(ctx, &subset, &[0., -2.], &|| false)
        .unwrap();
    assert!(refreshed.iter().all(|v| v.is_finite()));
}

#[test]
fn token_choice_is_constrained_by_outgoing_words_and_prefers_longest_match() {
    let index =
        TokenPieces::new(["其他", "臺灣人", "台", "台灣", "灣"].map(|s| s.as_bytes().to_vec()));
    let edges = strings(&["臺", "台", "臺灣", "臺灣人民"]);
    assert_eq!(index.ranked_edges(&[9., 5., 3., 4., 2.], &edges), [2, 0, 1]);
    assert_eq!(
        index.ranked_edges(&[9., f32::NAN, 3., f32::INFINITY], &edges),
        [1]
    );
    assert_eq!(index.ranked_edges(&[9., 3., 4., 5., 2.], &edges), [1, 2, 0]);
    assert_eq!(
        index.ranked_edges(&[9.; 5], &strings(&["無"])),
        Vec::<usize>::new()
    );
}

#[test]
#[ignore = "需要 IME_LLAMA_MODEL 指向 GGUF 模型檔"]
fn repeated_fork_rechecks_new_edges_and_clears_cached_logits_on_reset() {
    let mut m = real_model();
    let prefix = "今天";
    assert_eq!(m.choose_edge(prefix, &strings(&["天"])), Some(0));
    let len = m.edge_rows.len();
    assert_eq!(m.choose_edge(prefix, &strings(&["", "氣"])), Some(1));
    assert_eq!(m.choose_edge(prefix, &strings(&["氣", ""])), Some(0));
    assert_eq!(m.edge_rows.len(), len);
    m.reset();
    assert!(m.edge_rows.is_empty());
    assert!(m.ranked_forks.is_empty());
}

#[test]
#[ignore = "需要 IME_LLAMA_MODEL 指向 GGUF 模型檔"]
fn repeated_ranked_forks() {
    let mut m = real_model();
    let edges = strings(&["好", "郝", "號", "浩", "豪"]);
    let mut first = Vec::new();
    for round in 0..4 {
        let t = std::time::Instant::now();
        let choices: Vec<_> = ["今天", "今天你", "今天妳", "今天尼"]
            .into_iter()
            .map(|prefix| m.rank_edges(prefix, &edges))
            .collect();
        eprintln!("forks {round} {:?}", t.elapsed());
        if round == 0 {
            assert!(choices.iter().all(|v| v.len() == 3));
            assert_eq!(m.ranked_forks.len(), 4);
            first = choices;
        } else {
            assert_eq!(choices, first);
            assert_eq!(m.ranked_forks.len(), 4);
        }
    }
}

#[test]
#[ignore = "需要 IME_LLAMA_MODEL 指向 GGUF 模型檔"]
fn edge_batch_shares_prefix_and_matches_serial_rankings() {
    let mut m = real_model_with_branches(Some(3));
    let edges = strings(&["好", "郝", "號", "浩", "豪", "號碼", "嗎", "是", "的", "我"]);
    let prefixes = [
        "今天早上去公園，大家都說你",
        "今天早上去公園，大家都說妳們",
        "今天早上去公園，大家都說擬定計畫",
    ];
    let requests = prefixes.map(|p| (p, edges.as_slice()));
    let tokens = prefixes.map(|p| m.prefix_tokens(p).unwrap());
    let keep = tokens
        .iter()
        .fold(tokens[0].len(), |n, t| common_prefix(&tokens[0][..n], t));
    assert!(keep > 0);
    m.ensure_pieces();
    let mut expected = Vec::new();
    for round in 0..3 {
        m.reset();
        m.sync_main(&tokens[0][..keep]).unwrap();
        let t = std::time::Instant::now();
        let serial: Vec<_> = requests.iter().map(|&(p, e)| m.rank_edges(p, e)).collect();
        let serial_time = t.elapsed();
        m.reset();
        m.sync_main(&tokens[0][..keep]).unwrap();
        let t = std::time::Instant::now();
        let batch = m.rank_edge_batch(&requests, &|| false);
        eprintln!(
            "edge batch {round}: serial {serial_time:?}, batch {:?}",
            t.elapsed()
        );
        assert_eq!(m.cached, tokens[0][..keep]);
        assert_eq!(batch, serial);
        assert!(batch.iter().all(|row| !row.is_empty()));
        for id in SCRATCH..SCRATCH + 3 {
            assert_eq!(m.ctx.kv_cache_seq_pos_max(id), -1);
        }
        expected = serial;
    }
    m.reset();
    assert_eq!(m.rank_edges(prefixes[1], &edges), expected[1]);
    assert_eq!(m.rank_edge_batch(&requests, &|| false), expected);
    assert_eq!(m.rank_edge_batch(&requests, &|| false), expected);
    assert_eq!(m.ranked_forks.len(), 3);
}

#[test]
#[ignore = "需要 IME_LLAMA_MODEL 指向 GGUF 模型檔"]
fn edge_batch_short_forks_cancel_and_fall_back_cleanly() {
    let mut m = real_model_with_branches(Some(3));
    let edges = strings(&["好", "郝", "號", "是", "嗎"]);
    let requests = ["今天，天", "今天，人", "今天，我"].map(|p| (p, edges.as_slice()));
    let tokens = requests.map(|(p, _)| m.prefix_tokens(p).unwrap());
    let keep = tokens
        .iter()
        .fold(tokens[0].len(), |n, t| common_prefix(&tokens[0][..n], t));
    assert!(keep > 0);
    m.ensure_pieces();
    for _ in 0..3 {
        m.reset();
        m.sync_main(&tokens[0][..keep]).unwrap();
        let t = std::time::Instant::now();
        let serial: Vec<_> = requests.iter().map(|&(p, e)| m.rank_edges(p, e)).collect();
        let elapsed = t.elapsed();
        m.reset();
        m.sync_main(&tokens[0][..keep]).unwrap();
        let t = std::time::Instant::now();
        let got = m.rank_edge_batch(&requests, &|| false);
        eprintln!("short forks serial {elapsed:?}, batch {:?}", t.elapsed());
        assert_eq!(got, serial);
    }
    let expected = m.rank_edge_batch(&requests, &|| false);
    m.reset();
    // Cancel just after the suffix decode, before publishing any rankings.
    let calls = std::cell::Cell::new(0);
    let cancelled = m.rank_edge_batch(&requests, &|| {
        calls.set(calls.get() + 1);
        calls.get() >= 8
    });
    assert!(cancelled.is_empty());
    assert!(m.ranked_forks.is_empty());
    for id in SCRATCH..SCRATCH + 3 {
        assert_eq!(m.ctx.kv_cache_seq_pos_max(id), -1);
    }
    assert_eq!(m.rank_edge_batch(&requests, &|| false), expected);
    m.reset();
    m.branches = 1;
    assert_eq!(m.rank_edge_batch(&requests, &|| false), expected);
}

#[test]
fn edge_batch_plan_counts_shared_tokens_once_and_maps_duplicate_rows() {
    let tokens =
        |ids: &[i32]| -> Arc<[LlamaToken]> { ids.iter().copied().map(LlamaToken).collect() };
    let paths = [
        (2, tokens(&[1, 2, 3])),
        (4, tokens(&[1, 2])),
        (6, tokens(&[1, 2, 4, 5])),
        (7, tokens(&[1, 2, 3])),
    ];
    let plan = EdgeBatchPlan::new(&paths, 5).unwrap();
    assert_eq!(plan.keep, 2);
    assert_eq!(plan.total, 3);
    assert_eq!(plan.slots, [Some(0), None, Some(1), Some(0)]);
    assert!(EdgeBatchPlan::new(&paths, 4).is_none());
    assert!(EdgeBatchPlan::new(&[(0, tokens(&[1])), (1, tokens(&[2]))], 8).is_none());
}

#[test]
#[ignore = "需要 IME_LLAMA_MODEL 指向 GGUF 模型檔"]
fn alternating_guided_and_ordinary_searches_reuse_only_exact_batches() {
    let mut m = real_model();
    let ctx = "明天，";
    let ordinary = strings(&["我們見面", "我們建面"]);
    let guided = strings(&["我們見面", "我們劍面"]);
    let weights = [0., -1.];
    let a = m.search_paths(ctx, &ordinary, &weights, &|| false).unwrap();
    let b = m.search_paths(ctx, &guided, &weights, &|| false).unwrap();
    for (batch, expected) in [(&ordinary, a), (&guided, b)] {
        let calls = std::cell::Cell::new(0);
        let hit = m.search_paths(ctx, batch, &weights, &|| {
            calls.set(calls.get() + 1);
            calls.get() > 2
        });
        assert_eq!(hit, Some(expected));
    }
    m.reset();
    assert!(m.previous_search.is_none());
}

#[test]
#[ignore = "需要 IME_LLAMA_MODEL 指向 GGUF 模型檔"]
fn cached_leaf_requires_full_prefix_and_no_continuing_child() {
    let mut m = real_model();
    let ctx = m.prefix_tokens("今天早上，").unwrap();
    m.sync_main(&ctx).unwrap();
    let tok = LlamaToken(1);
    let mut prefix = ctx.clone();
    prefix.push(tok);
    m.edge_rows.push_back(EdgeRow {
        prefix: prefix.into(),
        logits: vec![0., 0.].into(),
    });
    let mut groups = vec![Group {
        seq: MAIN,
        depth: 0,
        members: vec![0, 1],
    }];
    let sets = [Arc::from([tok]), Arc::from([tok])];
    let mut scores = [0., 0.];
    m.finish_cached_leaves(
        &mut groups,
        &[&[tok, tok], &[tok, tok, tok]],
        &sets,
        &mut scores,
    )
    .unwrap();
    assert_eq!(groups.len(), 1);
    let tails = [&[tok, tok][..], &[tok, tok][..]];
    m.sync_main(&ctx[..ctx.len() - 1]).unwrap();
    m.finish_cached_leaves(&mut groups, &tails, &sets, &mut scores)
        .unwrap();
    assert_eq!(groups.len(), 1);
    m.sync_main(&ctx).unwrap();
    m.finish_cached_leaves(&mut groups, &tails, &sets, &mut scores)
        .unwrap();
    assert!(groups.is_empty());
    assert!(close(&scores, &[-std::f32::consts::LN_2; 2]));
}
