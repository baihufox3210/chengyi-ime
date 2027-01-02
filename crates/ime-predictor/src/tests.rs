use super::*;

#[test]
fn worker_only_prepares_the_latest_debounced_job() {
    let worker = PredictorWorker::spawn(Predictor::new(
        Box::new(NullModel),
        PredictorConfig {
            debounce: Duration::from_millis(100),
            ..PredictorConfig::default()
        },
    ));
    let prepared = Arc::new(Mutex::new(Vec::new()));
    for generation in 1..=4 {
        let prepared = Arc::clone(&prepared);
        worker.handle().submit_deferred(1, generation, move || {
            prepared.lock().unwrap().push(generation);
            Some(LlmJob {
                ctx: 1,
                generation,
                ..job(&["你好"])
            })
        });
    }
    let result = worker
        .results()
        .recv_timeout(Duration::from_secs(2))
        .unwrap();
    assert_eq!(result.generation, 4);
    assert_eq!(*prepared.lock().unwrap(), [4]);
}

use std::time::Duration;

struct FakeModel {
    prefer: Vec<(String, f32)>,
    ghost: Option<String>,
}

impl LanguageModel for FakeModel {
    fn cpu_rerank(&self) -> bool {
        true
    }
    fn score(&mut self, _: &str, cands: &[String]) -> Option<Vec<f32>> {
        Some(
            cands
                .iter()
                .map(|c| {
                    self.prefer
                        .iter()
                        .filter(|(w, _)| c.contains(w.as_str()))
                        .map(|(_, s)| s)
                        .sum()
                })
                .collect(),
        )
    }

    fn predict(&mut self, _: &str, _: usize, _: f32, _: &dyn Fn() -> bool) -> Option<String> {
        self.ghost.clone()
    }

    fn name(&self) -> &str {
        "fake"
    }
}

pub(super) fn job(c: &[&str]) -> LlmJob {
    LlmJob {
        ctx: 1,
        generation: 3,
        context: String::new(),
        right_context: String::new(),
        candidates: c.iter().map(|s| s.to_string()).collect(),
        costs: vec![],
        shown: Default::default(),
        resegmented: Vec::new(),
        guided_start: None,
        splits: vec![],
        want_prediction: false,
        completion: None,
        reading: None,
    }
}

fn fake(prefer: &[(&str, f32)], ghost: Option<&str>) -> Predictor {
    Predictor::new(
        Box::new(FakeModel {
            prefer: prefer.iter().map(|(w, s)| (w.to_string(), *s)).collect(),
            ghost: ghost.map(String::from),
        }),
        PredictorConfig::default(),
    )
}

struct Scripted {
    scores: Option<Vec<f32>>,
    seen: Arc<Mutex<Vec<String>>>,
    ghost: Option<String>,
}

impl LanguageModel for Scripted {
    fn score(&mut self, context: &str, _: &[String]) -> Option<Vec<f32>> {
        self.seen.lock().unwrap().push(format!("score:{context}"));
        self.scores.clone()
    }

    fn predict(&mut self, text: &str, _: usize, _: f32, _: &dyn Fn() -> bool) -> Option<String> {
        self.seen.lock().unwrap().push(format!("predict:{text}"));
        self.ghost.clone()
    }

    fn word_breaks(&mut self, text: &str) -> Vec<usize> {
        self.seen.lock().unwrap().push(format!("breaks:{text}"));
        vec![2]
    }

    fn name(&self) -> &str {
        "scripted"
    }
}

fn scripted(scores: Option<Vec<f32>>, ghost: Option<&str>) -> (Predictor, Arc<Mutex<Vec<String>>>) {
    let seen = Arc::new(Mutex::new(Vec::new()));
    let model = Scripted {
        scores,
        seen: Arc::clone(&seen),
        ghost: ghost.map(String::from),
    };
    (
        Predictor::new(Box::new(model), PredictorConfig::default()),
        seen,
    )
}

fn completion_job(context: &str) -> LlmJob {
    LlmJob {
        context: context.into(),
        want_prediction: true,
        completion: Some(CompletionHint {
            rest: "謝".into(),
            conf: 0.5,
        }),
        ..job(&["謝"])
    }
}

#[test]
fn a_completion_the_model_finds_likely_becomes_the_ghost_without_generating() {
    let (mut p, seen) = scripted(Some(vec![-1.0]), Some("好"));
    let r = p.run(&completion_job("你好"));
    assert_eq!(r.ghost.as_deref(), Some("謝"));
    assert!(r.ghost_breaks.is_empty());
    assert_eq!(*seen.lock().unwrap(), vec!["score:你好謝".to_string()]);
}

#[test]
fn a_high_confidence_dictionary_completion_skips_model_confirmation() {
    let (mut p, seen) = scripted(None, None);
    let job = LlmJob {
        completion: Some(CompletionHint {
            rest: "圖書館".into(),
            conf: 0.9,
        }),
        want_prediction: true,
        ..job(&["市立"])
    };
    assert_eq!(p.run(&job).ghost.as_deref(), Some("圖書館"));
    assert!(seen.lock().unwrap().is_empty());
}

#[test]
fn a_completion_the_model_finds_unlikely_falls_back_to_generating() {
    let (mut p, seen) = scripted(Some(vec![-20.0]), Some("好"));
    let r = p.run(&completion_job("你好"));
    assert_eq!(r.ghost.as_deref(), Some("好"));
    assert!(
        seen.lock()
            .unwrap()
            .iter()
            .any(|l| l.starts_with("predict:"))
    );
}

#[test]
fn a_completion_is_not_confirmed_when_the_model_cannot_score() {
    let (mut p, _) = scripted(None, Some("好"));
    assert_eq!(p.run(&completion_job("")).ghost.as_deref(), Some("好"));
}

#[test]
fn switches_only_beyond_the_margin() {
    assert_eq!(
        fake(&[("敢", 1.0)], None).run(&job(&["感", "敢"])).best,
        None
    );
    assert_eq!(
        fake(&[("敢", 5.0)], None).run(&job(&["感", "敢"])).best,
        Some(1)
    );
}

#[test]
fn fuses_model_score_with_decoder_cost() {
    let scores = Some(vec![-28.5, -23.0, -22.0]);
    let mut j = job(&["片你的", "騙你的", "遍你的"]);
    let cases = [
        (vec![Some(10.0), Some(10.1), Some(16.0)], Some(1)),
        (vec![Some(10.0), Some(16.2), Some(17.5)], None),
        (vec![Some(10.0), Some(10.1), Some(11.0)], Some(2)),
    ];
    for (costs, want) in cases {
        j.costs = costs;
        let (mut p, _) = scripted(scores.clone(), None);
        assert_eq!(p.run(&j).best, want, "{:?}", j.costs);
    }

    j.costs = vec![Some(10.0), None, None];
    let (mut p, _) = scripted(Some(vec![-28.5, -26.0, -27.0]), None);
    assert_eq!(p.run(&j).best, None);
}

#[test]
fn tracing_reports_the_actual_scores_without_an_extra_model_call() {
    let mut j = job(&["你好", "你郝"]);
    j.costs = vec![Some(0.0), Some(1.0)];
    let scores = Some(vec![-20.0, -8.0]);
    let (mut normal, normal_calls) = scripted(scores.clone(), None);
    let (mut traced, traced_calls) = scripted(scores.clone(), None);
    let (result, trace) = traced.run_traced(&j);
    assert_eq!(result, normal.run(&j));
    assert_eq!(*traced_calls.lock().unwrap(), *normal_calls.lock().unwrap());
    assert_eq!(trace.scores, scores);
    assert_eq!(trace.first_pick, Some(1));
    assert!(!trace.skipped_rerank);

    j.costs[1] = Some(8.0);
    let (_, trace) = traced.run_traced(&j);
    assert!(trace.skipped_rerank);
    assert_eq!(trace.scores, None);
    assert_eq!(trace.first_pick, None);
}

#[test]
fn decisive_decoder_job_skips_reranking_but_still_predicts_ghost() {
    let (mut p, seen) = scripted(Some(vec![-20.0, -8.0]), Some("今天"));
    let mut j = job(&["你好", "擬好"]);
    j.costs = vec![Some(1.0), Some(8.0)];
    j.want_prediction = true;

    let result = p.run(&j);
    assert_eq!(result.best, None);
    assert_eq!(result.ghost.as_deref(), Some("今天"));
    assert_eq!(*seen.lock().unwrap(), ["predict:你好", "breaks:今天"]);
    assert_eq!(p.score_candidates(&j), Some(vec![-20.0, -8.0]));

    p.cfg.rerank_min_gap = 0.0;
    assert_eq!(p.run(&j).best, Some(1));
}

#[test]
fn combined_decoder_weight_keeps_competitive_jobs_in_model_reranking() {
    let (mut p, seen) = scripted(Some(vec![-20.0, -20.0, -8.0]), None);
    let mut j = job(&["你好", "擬好", "你郝"]);
    j.costs = vec![Some(10.0), Some(15.6), Some(15.1)];

    assert_eq!(p.run(&j).best, Some(2));
    assert_eq!(seen.lock().unwrap().len(), 1);
}

#[test]
fn decoder_gate_requires_in_domain_text_and_finite_costs() {
    let p = fake(&[], None);
    for (candidates, context, cost) in [
        (["你好", "擬好"], "回信說", Some(9.0)),
        (["there", "their"], "", Some(9.0)),
        (["用IME", "永IME"], "", Some(9.0)),
        (["你好", "安您好"], "", Some(9.0)),
        (["你好", "擬好"], "", None),
        (["你好", "擬好"], "", Some(f32::NAN)),
        (["你好", "擬好"], "", Some(f32::INFINITY)),
        (["你好", "擬好"], "", Some(-9.0)),
    ] {
        let mut j = job(&candidates);
        j.context = context.into();
        j.costs = vec![Some(0.0), cost];
        assert!(!p.skips_rerank(&j), "{j:?}");
    }
}

#[test]
fn calibrated_job_still_checks_independent_word_changes() {
    let profile = "0.5,-1,1,-0.1,0".parse().unwrap();
    let mut p = fake(&[("好", 3.0), ("人", 0.5)], None).with_calibration(profile);
    let mut j = job(&["壞字", "好人"]);
    j.costs = vec![Some(0.0), Some(10.0)];
    j.splits = vec![vec![], vec!["壞人".into(), "好字".into()]];

    let result = p.run(&j);
    assert_eq!(result.best, Some(1));
    assert_eq!(result.keep, vec![true, false]);
}

#[test]
fn calibration_preserves_fusion_when_costs_are_missing() {
    let profile = "1,0,0,0,0".parse().unwrap();
    let (p, _) = scripted(Some(vec![-30.0, -23.0, -20.0]), None);
    let mut p = p.with_calibration(profile);
    let mut j = job(&["were", "where", "we're"]);
    j.costs = vec![Some(0.0), Some(0.5), Some(1.0)];
    assert_eq!(p.run(&j).best, None);

    j.costs[2] = None;
    assert_eq!(p.run(&j).best, Some(2));
}

#[test]
fn calibration_requires_finite_weights_and_a_probability_threshold() {
    for bad in ["0.5,0,1,2", "0.5,0,NaN,2,3", "1.1,0,1,2,3"] {
        assert!(bad.parse::<RerankCalibration>().is_err(), "{bad}");
    }
}

#[test]
fn a_small_cost_gap_needs_little_more_than_the_bias() {
    let scores = Some(vec![-20.0, -16.5]);
    let mut j = job(&["資料級", "資料集"]);
    for (costs, want) in [
        (vec![Some(0.0), Some(0.01)], Some(1)),
        (vec![Some(0.0), Some(0.5)], Some(1)),
        (vec![Some(0.0), Some(3.5)], None),
    ] {
        j.costs = costs;
        let (mut p, _) = scripted(scores.clone(), None);
        assert_eq!(p.run(&j).best, want, "{:?}", j.costs);
    }
}

#[test]
fn a_cheaper_candidate_needs_less_from_the_model() {
    let (mut p, _) = scripted(Some(vec![-20.0, -19.0]), None);
    let mut j = job(&["甲", "乙"]);
    j.costs = vec![Some(1.0), Some(-1.0)];
    assert_eq!(p.run(&j).best, Some(1));
}

#[test]
fn keeps_current_when_it_scores_best() {
    let (mut p, _) = scripted(Some(vec![9.0, 1.0, 2.0]), None);
    assert_eq!(p.run(&job(&["a", "b", "c"])).best, None);
}

#[test]
fn invalid_scores_change_nothing() {
    for scores in [
        Some(vec![0.0]),
        Some(vec![f32::NAN, 9.0]),
        Some(vec![0.0, f32::NAN]),
        Some(vec![0.0, f32::INFINITY]),
        None,
    ] {
        let (mut p, _) = scripted(scores.clone(), None);
        assert_eq!(p.run(&job(&["a", "b"])).best, None, "{scores:?}");
    }
}

#[test]
fn nan_candidate_is_skipped_but_others_still_compete() {
    let (mut p, _) = scripted(Some(vec![0.0, f32::NAN, 5.0]), None);
    assert_eq!(p.run(&job(&["a", "b", "c"])).best, Some(2));
}

#[test]
fn single_candidate_is_not_scored() {
    let (mut p, seen) = scripted(Some(vec![0.0]), None);
    p.run(&job(&["a"]));
    assert!(seen.lock().unwrap().is_empty());
}

#[test]
fn ghost_follows_the_chosen_candidate_and_is_trimmed() {
    let (mut p, seen) = scripted(Some(vec![0.0, 5.0]), Some("適合出門，帶傘"));
    let mut j = job(&["很糟", "很好"]);
    j.context = "今天天氣".into();
    j.want_prediction = true;
    let r = p.run(&j);
    assert_eq!(r.best, Some(1));
    assert_eq!(r.ghost.as_deref(), Some("適合出門"));
    assert_eq!(r.ghost_breaks, vec![2]);
    assert!(
        seen.lock()
            .unwrap()
            .contains(&"breaks:適合出門".to_string())
    );
    assert!(
        seen.lock()
            .unwrap()
            .contains(&"predict:今天天氣很好".to_string())
    );
}

#[test]
fn ghost_is_skipped_unless_requested() {
    let (mut p, seen) = scripted(None, Some("x"));
    assert_eq!(p.run(&job(&["a"])).ghost, None);
    assert!(seen.lock().unwrap().is_empty());
}

#[test]
fn blank_ghost_is_dropped() {
    let (mut p, _) = scripted(None, Some("   "));
    let mut j = job(&["a"]);
    j.want_prediction = true;
    assert_eq!(p.run(&j).ghost, None);
}

#[test]
fn context_is_limited_to_recent_characters() {
    let (mut p, seen) = scripted(Some(vec![0.0, 0.0]), None);
    let mut j = job(&["a", "b"]);
    j.context = "舊".repeat(300) + "新";
    p.run(&j);
    let call = seen.lock().unwrap()[0].clone();
    let ctx = call.strip_prefix("score:").unwrap();
    assert_eq!(ctx.chars().count(), 200);
    assert!(ctx.ends_with('新'));
}

#[test]
fn punctuation_only_ghost_is_dropped() {
    let mut j = job(&["你好"]);
    j.want_prediction = true;
    assert_eq!(fake(&[], Some("，")).run(&j).ghost, None);
    assert_eq!(
        fake(&[], Some("，我是")).run(&j).ghost.as_deref(),
        Some("，我是")
    );
}

#[test]
fn ghost_threshold_is_passed_to_the_model() {
    struct Probe(Arc<Mutex<Option<f32>>>);
    impl LanguageModel for Probe {
        fn score(&mut self, _: &str, _: &[String]) -> Option<Vec<f32>> {
            None
        }
        fn predict(
            &mut self,
            _: &str,
            _: usize,
            min_prob: f32,
            _: &dyn Fn() -> bool,
        ) -> Option<String> {
            *self.0.lock().unwrap() = Some(min_prob);
            None
        }
        fn name(&self) -> &str {
            "probe"
        }
    }
    let seen = Arc::new(Mutex::new(None));
    let cfg = PredictorConfig {
        ghost_min_prob: 0.42,
        ..PredictorConfig::default()
    };
    let mut p = Predictor::new(Box::new(Probe(Arc::clone(&seen))), cfg);
    let mut j = job(&["你好"]);
    j.want_prediction = true;
    p.run(&j);
    assert_eq!(*seen.lock().unwrap(), Some(0.42));
}

#[test]
fn empty_job_does_not_panic() {
    let (mut p, _) = scripted(None, Some("x"));
    let mut j = job(&[]);
    j.want_prediction = true;
    let r = p.run(&j);
    assert_eq!((r.best, r.ghost.as_deref()), (None, None));
    assert!(r.is_for(&j));
}

#[test]
fn null_model_changes_nothing() {
    let mut p = Predictor::new(Box::new(NullModel), PredictorConfig::default());
    let mut j = job(&["a", "b"]);
    j.want_prediction = true;
    assert_eq!(p.run(&j), LlmResult::empty(&j));
    assert_eq!(p.model_name(), "null");
}

#[test]
fn trim_prediction_stops_at_punctuation_and_length() {
    let cases = [
        ("適合出門，帶傘", 8, Some("適合出門")),
        ("，適合出門", 8, Some("，適合出門")),
        ("好！再見", 8, Some("好！")),
        ("第一行\n第二行", 8, Some("第一行")),
        ("一二三四五六七八九十", 4, Some("一二三四")),
        ("\n開頭換行", 8, None),
        ("  ", 8, None),
        ("abc\u{0}def", 8, Some("abc")),
        ("任何", 0, None),
        (" know how are you", 2, Some(" know how ")),
        (" questions about it", 1, Some(" questions ")),
        ("你好 hello world", 3, Some("你好 hello ")),
        (" don't know", 1, Some(" don't ")),
    ];
    for (raw, n, want) in cases {
        assert_eq!(trim_prediction(raw, n).as_deref(), want, "{raw:?}");
    }
}

#[test]
fn drop_partial_word_removes_only_trailing_latin_letters() {
    for (raw, want) in [
        (" know ho", " know "),
        (" questio", " "),
        ("你好", "你好"),
        ("it's", ""),
    ] {
        let mut s = raw.to_string();
        drop_partial_word(&mut s);
        assert_eq!(s, want, "{raw:?}");
    }
}

#[test]
fn ghost_trailing_spaces_are_trimmed() {
    let mut j = job(&["I don't"]);
    j.want_prediction = true;
    assert_eq!(
        fake(&[], Some(" know how are")).run(&j).ghost.as_deref(),
        Some(" know how are")
    );
    let mut p = Predictor::new(
        Box::new(FakeModel {
            prefer: vec![],
            ghost: Some(" know how are you".into()),
        }),
        PredictorConfig {
            ghost_max_chars: 2,
            ..PredictorConfig::default()
        },
    );
    assert_eq!(p.run(&j).ghost.as_deref(), Some(" know how"));
}

fn tail(text: &str, max_chars: usize) -> &str {
    &text[tail_start(text, max_chars)..]
}

#[test]
fn tail_keeps_the_last_characters() {
    assert_eq!(tail("一二三", 2), "二三");
    assert_eq!(tail("一二三", 5), "一二三");
    assert_eq!(tail("一二三", 0), "");
    assert_eq!(tail("", 3), "");
}

struct Slow {
    gate: Arc<(Mutex<bool>, Condvar)>,
}

impl LanguageModel for Slow {
    fn score(&mut self, _: &str, c: &[String]) -> Option<Vec<f32>> {
        let (lock, cv) = &*self.gate;
        let mut open = lock.lock().unwrap();
        while !*open {
            open = cv.wait(open).unwrap();
        }
        Some(vec![0.0; c.len()])
    }

    fn predict(&mut self, _: &str, _: usize, _: f32, _: &dyn Fn() -> bool) -> Option<String> {
        None
    }

    fn name(&self) -> &str {
        "slow"
    }
}

#[test]
fn worker_keeps_only_the_latest_job_per_context() {
    let gate = Arc::new((Mutex::new(false), Condvar::new()));
    let worker = PredictorWorker::spawn(Predictor::new(
        Box::new(Slow {
            gate: Arc::clone(&gate),
        }),
        PredictorConfig {
            debounce: Duration::ZERO,
            ..PredictorConfig::default()
        },
    ));
    let mk = |ctx, generation| LlmJob {
        ctx,
        generation,
        ..job(&["a", "b"])
    };
    worker.submit(mk(1, 1));
    std::thread::sleep(Duration::from_millis(50));
    for g in 2..=5 {
        worker.submit(mk(1, g));
    }
    worker.submit(mk(2, 1));
    worker.submit(mk(3, 1));
    worker.cancel(3);
    *gate.0.lock().unwrap() = true;
    gate.1.notify_all();

    let got: Vec<(CtxId, u64)> = (0..2)
        .map(|_| {
            let r = worker
                .results()
                .recv_timeout(Duration::from_secs(5))
                .unwrap();
            (r.ctx, r.generation)
        })
        .collect();
    assert_eq!(got, [(1, 5), (2, 1)]);
    assert!(
        worker
            .results()
            .recv_timeout(Duration::from_millis(100))
            .is_err()
    );
}

#[test]
fn worker_sends_the_correction_before_the_ghost() {
    struct Gated(Arc<(Mutex<bool>, Condvar)>);
    impl LanguageModel for Gated {
        fn score(&mut self, _: &str, c: &[String]) -> Option<Vec<f32>> {
            Some((0..c.len()).map(|i| i as f32 * 5.0).collect())
        }
        fn predict(&mut self, _: &str, _: usize, _: f32, _: &dyn Fn() -> bool) -> Option<String> {
            let (lock, cv) = &*self.0;
            let mut open = lock.lock().unwrap();
            while !*open {
                open = cv.wait(open).unwrap();
            }
            Some("出門".into())
        }
        fn name(&self) -> &str {
            "gated"
        }
    }
    let gate = Arc::new((Mutex::new(false), Condvar::new()));
    let worker = PredictorWorker::spawn(Predictor::new(
        Box::new(Gated(Arc::clone(&gate))),
        PredictorConfig {
            debounce: Duration::ZERO,
            ..PredictorConfig::default()
        },
    ));
    let mut j = job(&["很糟", "很好"]);
    j.want_prediction = true;
    worker.submit(j);
    let first = worker
        .results()
        .recv_timeout(Duration::from_secs(5))
        .unwrap();
    assert_eq!((first.best, first.ghost.as_deref()), (Some(1), None));
    *gate.0.lock().unwrap() = true;
    gate.1.notify_all();
    let second = worker
        .results()
        .recv_timeout(Duration::from_secs(5))
        .unwrap();
    assert_eq!((second.best, second.ghost.as_deref()), (None, Some("出門")));
}

#[test]
fn worker_sends_one_result_when_nothing_changes() {
    let worker = PredictorWorker::spawn(Predictor::new(
        Box::new(NullModel),
        PredictorConfig {
            debounce: Duration::ZERO,
            ..PredictorConfig::default()
        },
    ));
    let mut j = job(&["a", "b"]);
    j.want_prediction = true;
    worker.submit(j.clone());
    let r = worker
        .results()
        .recv_timeout(Duration::from_secs(5))
        .unwrap();
    assert_eq!(r, LlmResult::empty(&j));
    assert!(
        worker
            .results()
            .recv_timeout(Duration::from_millis(100))
            .is_err()
    );
}

#[test]
fn worker_waits_for_typing_to_pause() {
    let worker = PredictorWorker::spawn(Predictor::new(
        Box::new(NullModel),
        PredictorConfig {
            debounce: Duration::from_millis(200),
            ..PredictorConfig::default()
        },
    ));
    for g in 1..=4 {
        worker.submit(LlmJob {
            generation: g,
            ..job(&["a"])
        });
        std::thread::sleep(Duration::from_millis(20));
    }
    let r = worker
        .results()
        .recv_timeout(Duration::from_secs(5))
        .unwrap();
    assert_eq!(r.generation, 4);
    assert!(
        worker
            .results()
            .recv_timeout(Duration::from_millis(300))
            .is_err()
    );
}

#[test]
fn stale_ghost_stops_early() {
    struct Counting(Arc<Mutex<usize>>);
    impl LanguageModel for Counting {
        fn score(&mut self, _: &str, _: &[String]) -> Option<Vec<f32>> {
            None
        }
        fn predict(
            &mut self,
            _: &str,
            _: usize,
            _: f32,
            stop: &dyn Fn() -> bool,
        ) -> Option<String> {
            while !stop() {
                *self.0.lock().unwrap() += 1;
            }
            Some("x".into())
        }
        fn name(&self) -> &str {
            "counting"
        }
    }
    let steps = Arc::new(Mutex::new(0));
    let mut p = Predictor::new(
        Box::new(Counting(Arc::clone(&steps))),
        PredictorConfig::default(),
    );
    let mut j = job(&["a"]);
    j.want_prediction = true;
    let calls = Mutex::new(0);
    let stale = || {
        let mut n = calls.lock().unwrap();
        *n += 1;
        *n > 3
    };
    assert_eq!(p.run_until(&j, &stale), None);
    assert!(*steps.lock().unwrap() <= 3);
}

#[test]
fn idle_model_is_unloaded_and_reloaded_on_demand() {
    struct Source(Arc<Mutex<Vec<&'static str>>>);
    impl ModelSource for Source {
        fn load(&mut self) -> Option<Box<dyn LanguageModel>> {
            self.0.lock().unwrap().push("load");
            Some(Box::new(FakeModel {
                prefer: vec![("b".into(), 9.0)],
                ghost: None,
            }))
        }
        fn unloaded(&mut self) {
            self.0.lock().unwrap().push("unload");
        }
    }
    let events = Arc::new(Mutex::new(Vec::new()));
    let worker = PredictorWorker::spawn_unloading(
        Predictor::new(
            Box::new(FakeModel {
                prefer: vec![("b".into(), 9.0)],
                ghost: None,
            }),
            PredictorConfig {
                debounce: Duration::ZERO,
                ..PredictorConfig::default()
            },
        ),
        Duration::from_millis(50),
        Box::new(Source(Arc::clone(&events))),
    );
    let deadline = Instant::now() + Duration::from_secs(5);
    while events.lock().unwrap().is_empty() {
        assert!(Instant::now() < deadline);
        std::thread::sleep(Duration::from_millis(5));
    }
    worker.submit(job(&["a", "b"]));
    let r = worker
        .results()
        .recv_timeout(Duration::from_secs(5))
        .unwrap();
    assert_eq!(r.best, Some(1));
    assert_eq!(*events.lock().unwrap(), ["unload", "load"]);
}

#[test]
fn priming_scores_the_window_and_sends_nothing() {
    let (mut p, seen) = scripted(Some(vec![0.0]), Some("好"));
    let r = p.run(&LlmJob::priming(1, 4, "你好".into()));
    assert_eq!((r.best, r.ghost), (None, None));
    assert_eq!(*seen.lock().unwrap(), vec!["score:你好".to_string()]);

    let (mut p, seen) = scripted(Some(vec![0.0]), None);
    p.run(&LlmJob::priming(1, 4, "  ".into()));
    assert!(seen.lock().unwrap().is_empty());
}

#[test]
fn priming_does_not_wake_an_unloaded_model() {
    struct Source(Arc<Mutex<Vec<&'static str>>>);
    impl ModelSource for Source {
        fn load(&mut self) -> Option<Box<dyn LanguageModel>> {
            self.0.lock().unwrap().push("load");
            Some(Box::new(NullModel))
        }
        fn unloaded(&mut self) {
            self.0.lock().unwrap().push("unload");
        }
    }
    let events = Arc::new(Mutex::new(Vec::new()));
    let worker = PredictorWorker::spawn_unloading(
        Predictor::new(
            Box::new(NullModel),
            PredictorConfig {
                debounce: Duration::ZERO,
                ..PredictorConfig::default()
            },
        ),
        Duration::from_millis(30),
        Box::new(Source(Arc::clone(&events))),
    );
    let deadline = Instant::now() + Duration::from_secs(5);
    while events.lock().unwrap().is_empty() {
        assert!(Instant::now() < deadline);
        std::thread::sleep(Duration::from_millis(5));
    }
    worker.submit(LlmJob::priming(1, 1, "你好".into()));
    std::thread::sleep(Duration::from_millis(100));
    assert_eq!(*events.lock().unwrap(), ["unload"]);
    worker.submit(job(&["a", "b"]));
    worker
        .results()
        .recv_timeout(Duration::from_secs(5))
        .unwrap();
    assert_eq!(*events.lock().unwrap(), ["unload", "load"]);
}

#[test]
fn the_context_window_slides_in_halves_so_the_cache_survives() {
    let seen = Arc::new(Mutex::new(Vec::new()));
    let mut p = Predictor::new(
        Box::new(Scripted {
            scores: Some(vec![0.0, 0.0]),
            seen: Arc::clone(&seen),
            ghost: None,
        }),
        PredictorConfig {
            max_context_chars: 10,
            ..PredictorConfig::default()
        },
    );
    let alphabet = "abcdefghijklmnopqrstuvwxyz";
    for n in 8..=17 {
        p.run(&LlmJob {
            context: alphabet[..n].into(),
            ..job(&["x", "y"])
        });
    }
    p.run(&LlmJob {
        context: "ZZZZZZZZZZZZZZZZZZ".into(),
        ..job(&["x", "y"])
    });
    let windows: Vec<String> = seen
        .lock()
        .unwrap()
        .iter()
        .filter_map(|l| l.strip_prefix("score:").map(String::from))
        .collect();
    assert_eq!(
        windows,
        [
            "abcdefgh",
            "abcdefghi",
            "abcdefghij",
            "ghijk",
            "ghijkl",
            "ghijklm",
            "ghijklmn",
            "ghijklmno",
            "ghijklmnop",
            "mnopq",
            "ZZZZZZZZZZ",
        ]
    );
}

#[test]
fn the_first_job_with_overlong_context_keeps_the_full_tail() {
    let seen = Arc::new(Mutex::new(Vec::new()));
    let mut p = Predictor::new(
        Box::new(Scripted {
            scores: Some(vec![0.0, 0.0]),
            seen: Arc::clone(&seen),
            ghost: None,
        }),
        PredictorConfig {
            max_context_chars: 10,
            ..PredictorConfig::default()
        },
    );
    p.run(&LlmJob {
        context: "abcdefghijklmnopqrstuvwxyz".into(),
        ..job(&["x", "y"])
    });
    let windows: Vec<String> = seen
        .lock()
        .unwrap()
        .iter()
        .filter_map(|l| l.strip_prefix("score:").map(String::from))
        .collect();
    assert_eq!(windows, ["qrstuvwxyz"]);
}

#[test]
fn dropping_the_worker_stops_the_thread() {
    let worker = PredictorWorker::spawn(Predictor::new(
        Box::new(NullModel),
        PredictorConfig::default(),
    ));
    worker.submit(job(&["a"]));
    worker
        .results()
        .recv_timeout(Duration::from_secs(5))
        .unwrap();
    drop(worker);
}

#[test]
fn handle_submits_from_other_threads() {
    let worker = PredictorWorker::spawn(Predictor::new(
        Box::new(NullModel),
        PredictorConfig::default(),
    ));
    let handle = worker.handle();
    std::thread::spawn(move || handle.submit(job(&["a"])))
        .join()
        .unwrap();
    let r = worker
        .results()
        .recv_timeout(Duration::from_secs(5))
        .unwrap();
    assert_eq!((r.ctx, r.generation), (1, 3));
}

#[test]
fn reload_swaps_the_model_and_a_failed_reload_keeps_the_old_one() {
    struct Source(Arc<Mutex<Vec<Option<&'static str>>>>);
    impl ModelSource for Source {
        fn load(&mut self) -> Option<Box<dyn LanguageModel>> {
            let next = self.0.lock().unwrap().remove(0)?;
            Some(Box::new(FakeModel {
                prefer: vec![(next.into(), 9.0)],
                ghost: None,
            }))
        }
    }
    let plan = Arc::new(Mutex::new(vec![Some("c"), None]));
    let worker = PredictorWorker::spawn_reloadable(
        Predictor::new(
            Box::new(FakeModel {
                prefer: vec![("b".into(), 9.0)],
                ghost: None,
            }),
            PredictorConfig {
                debounce: Duration::ZERO,
                ..PredictorConfig::default()
            },
        ),
        None,
        Box::new(Source(Arc::clone(&plan))),
    );
    let best = |generation: u64| {
        let mut j = job(&["a", "b", "c"]);
        j.generation = generation;
        worker.submit(j);
        worker
            .results()
            .recv_timeout(Duration::from_secs(5))
            .unwrap()
            .best
    };
    let drained = |left: usize| {
        let deadline = Instant::now() + Duration::from_secs(5);
        while plan.lock().unwrap().len() > left {
            assert!(Instant::now() < deadline);
            std::thread::sleep(Duration::from_millis(5));
        }
    };

    assert_eq!(best(1), Some(1));
    worker.handle().reload();
    drained(1);
    assert_eq!(best(2), Some(2));
    worker.handle().reload();
    drained(0);
    assert_eq!(best(3), Some(2));
}

fn two_change_job(costs: Vec<Option<f32>>) -> LlmJob {
    let mut j = job(&["甲乙", "子丑"]);
    j.costs = costs;
    j.splits = vec![vec![], vec!["甲丑".into(), "子乙".into()]];
    j
}

#[test]
fn joint_checks_reuse_first_round_variants_in_split_order() {
    let mut j = two_change_job(vec![Some(0.0); 4]);
    j.candidates.extend(["子乙".into(), "甲丑".into()]);
    let (mut p, seen) = scripted(Some(vec![0.0, 5.0, 4.8, 0.2]), None);
    let r = p.run(&j);
    assert_eq!(r.best, Some(1));
    assert_eq!(r.keep, [true, false]);
    assert_eq!(seen.lock().unwrap().len(), 1);
}

#[test]
fn incomplete_word_checks_fall_back_to_a_verified_single_edit() {
    let mut j = two_change_job(vec![Some(0.0); 4]);
    j.candidates.extend(["辰乙".into(), "甲巳".into()]);
    // Scripted returns four scores for a check of the winner and two variants.
    let (mut p, _) = scripted(Some(vec![0.0, 5.0, 3.0, 0.2]), None);
    assert_eq!(p.run(&j).best, Some(2));
}

#[test]
fn nonfinite_word_evidence_does_not_authorize_a_change() {
    let j = two_change_job(vec![Some(0.0); 2]);
    let r = fake(&[("子丑", 5.0), ("甲丑", f32::NAN)], None).run(&j);
    assert_eq!(r.keep, [false, true]);
}

#[test]
fn contextual_word_checks_compare_against_the_same_batch() {
    let mut j = two_change_job(vec![Some(0.0); 2]);
    j.context = "前文".into();
    let mut p = fake(&[("子", 5.0), ("丑", 0.2)], None);
    // The first batch scored a longer prefix, shifting all scores by -10.
    assert_eq!(
        p.confident_words("前文", &j, 1, &[-10.0, -4.8], &|| false),
        [true, false]
    );
    assert_eq!(
        p.confident_words("前文", &j, 1, &[-10.0, -4.8], &|| true),
        [false, false]
    );
}

#[test]
fn a_weak_word_of_a_multi_word_change_is_not_overwritten() {
    let j = two_change_job(vec![Some(0.0), Some(0.0)]);
    let r = fake(&[("子", 5.0), ("丑", 0.2)], None).run(&j);
    assert_eq!(r.best, Some(1));
    assert_eq!(r.keep, vec![true, false]);
}

#[test]
fn a_multi_word_change_with_confident_words_is_applied_whole() {
    let j = two_change_job(vec![Some(0.0), Some(0.0)]);
    let r = fake(&[("子", 5.0), ("丑", 4.0)], None).run(&j);
    assert_eq!(r.best, Some(1));
    assert!(r.keep.is_empty());
}

#[test]
fn nothing_is_applied_when_no_word_of_the_change_is_confident() {
    let j = two_change_job(vec![Some(0.0), Some(-2.0)]);
    let r = fake(&[("子", 0.9), ("丑", 0.9)], None).run(&j);
    assert_eq!(r.best, None);
}

#[test]
fn a_rejected_joint_change_does_not_hide_a_confident_single_change() {
    let mut j = two_change_job(vec![Some(0.0), Some(-2.0), Some(0.0)]);
    j.candidates.push("辰乙".into());
    let r = fake(&[("子", 0.9), ("丑", 0.9), ("辰", 2.5)], None).run(&j);
    assert_eq!(r.best, Some(2));
    assert!(r.keep.is_empty());
}

#[test]
fn the_word_margin_can_be_turned_off() {
    let j = two_change_job(vec![Some(0.0), Some(0.0)]);
    let mut p = Predictor::new(
        Box::new(FakeModel {
            prefer: vec![("子".into(), 5.0), ("丑".into(), 0.2)],
            ghost: None,
        }),
        PredictorConfig {
            word_margin: 0.0,
            ..PredictorConfig::default()
        },
    );
    let r = p.run(&j);
    assert_eq!(r.best, Some(1));
    assert!(r.keep.is_empty());
}

#[test]
fn failed_load_stays_unloaded_and_does_not_spin() {
    struct Source(Arc<Mutex<u32>>);
    impl ModelSource for Source {
        fn load(&mut self) -> Option<Box<dyn LanguageModel>> {
            *self.0.lock().unwrap() += 1;
            None
        }
    }
    let loads = Arc::new(Mutex::new(0));
    let worker = PredictorWorker::spawn_unloading(
        Predictor::new(
            Box::new(NullModel),
            PredictorConfig {
                debounce: Duration::ZERO,
                ..PredictorConfig::default()
            },
        ),
        Duration::from_millis(30),
        Box::new(Source(Arc::clone(&loads))),
    );
    std::thread::sleep(Duration::from_millis(150));
    worker.submit(job(&["a", "b"]));
    std::thread::sleep(Duration::from_millis(150));
    worker.submit(job(&["a", "b"]));
    std::thread::sleep(Duration::from_millis(150));
    // 失敗後退避：不會每個工作都重試
    assert_eq!(*loads.lock().unwrap(), 1);
}

#[test]
fn gate_accounts_for_the_model_weight_of_a_competing_segmentation() {
    let mut j = job(&["甲乙丙丁", "甲己丙丁"]);
    j.costs = vec![Some(0.0), Some(6.5)];
    let p = fake(&[], None);
    assert!(p.skips_rerank(&j));
    j.resegmented.push(1);
    assert!(!p.skips_rerank(&j));
    j.costs[1] = Some(8.0);
    assert!(p.skips_rerank(&j));
}

#[test]
fn right_context_reranks_at_document_start_without_becoming_output() {
    let mut j = job(&["會意", "會議"]);
    j.costs = vec![Some(0.0), Some(8.0)];
    let mut p = fake(&[("會議延後", 10.0)], None);
    assert!(p.skips_rerank(&j));
    j.right_context = "延後".into();
    assert!(!p.skips_rerank(&j));
    assert_eq!(p.score_candidates(&j).unwrap(), [0.0, 10.0]);
    assert_eq!(p.run(&j).best_in(&j), Some("會議"));
    let (mut p, seen) = scripted(Some(vec![0., 10.]), None);
    j.want_prediction = true;
    p.run(&j);
    assert!(seen.lock().unwrap().iter().all(|s| !s.contains("延後")));
}

#[test]
fn independent_word_checks_use_the_same_editor_suffix() {
    let mut j = two_change_job(vec![Some(0.0); 2]);
    j.right_context = "後".into();
    let mut p = fake(&[("子丑後", 5.0), ("子乙後", 4.8)], None);
    assert_eq!(p.run(&j).keep, [true, false]);
}

#[test]
fn worker_applies_ghost_limit_changes_without_reloading_the_model() {
    let worker = PredictorWorker::spawn(fake(&[], Some("你好世界")));
    let handle = worker.handle();
    for (generation, limit, expected) in
        [(1, 2, Some("你好")), (2, 0, None), (3, 4, Some("你好世界"))]
    {
        handle.set_ghost_chars(limit);
        handle.submit(LlmJob {
            generation,
            want_prediction: true,
            ..job(&["早安"])
        });
        let r = worker
            .results()
            .recv_timeout(Duration::from_secs(2))
            .unwrap();
        assert_eq!(r.ghost.as_deref(), expected);
    }
}

#[test]
fn disabled_ghost_never_confirms_a_dictionary_completion() {
    let (mut p, seen) = scripted(Some(vec![-1.0]), None);
    p.cfg.ghost_max_chars = 0;
    assert!(p.run(&completion_job("你好")).ghost.is_none());
    assert!(seen.lock().unwrap().is_empty());
}

#[test]
fn pruned_word_evidence_is_rescored_with_the_winner() {
    let mut j = two_change_job(vec![Some(0.0); 4]);
    j.candidates.extend(["甲丑".into(), "子乙".into()]);
    let mut p = fake(&[("子", 5.0), ("丑", 0.2)], None);
    assert_eq!(
        p.confident_words(
            "前文",
            &j,
            1,
            &[0.0, 5.2, 0.2, f32::NEG_INFINITY],
            &|| false
        ),
        [true, false]
    );
}

#[test]
fn cpu_scoring_keeps_late_alternatives_at_the_same_position() {
    let mut p = fake(&[("天", 12.0)], None);
    let mut j = job(&[
        "甲乙丙丁戊己庚",
        "甲乙丙丁戊己一",
        "甲乙丙丁戊己二",
        "甲乙丙丁戊己三",
        "甲乙丙丁戊己四",
        "甲乙丙丁戊己五",
        "甲乙丙丁戊己六",
        "甲乙丙丁戊己七",
        "天乙丙丁戊己庚",
        "甲乙丙丁戊己八",
        "甲乙丙丁戊己九",
    ]);
    j.costs = vec![Some(2.0); 11];
    j.costs[0] = Some(0.0);
    assert!(p.use_long_han_weight(&j));
    // Even the last of many edits at one position can win on model evidence.
    let mut late = fake(&[("九", 12.0)], None);
    assert_eq!(late.run(&j).best, Some(10));
    assert_eq!(p.run(&j).best, Some(8));
    assert_eq!(p.score_candidates(&j).unwrap().len(), 11);
    // A single viable change still wins under the original switch threshold.
    j.costs[8] = Some(6.0);
    assert_eq!(p.run(&j).best, Some(8));
    // Two viable corrections compete using the fitted decoder weight.
    let mut competing = fake(&[("天", 12.0), ("一", 8.0)], None);
    assert_eq!(competing.run(&j).best, Some(1));
    j.right_context = "人".into();
    assert!(!p.use_long_han_weight(&j));
    j.right_context.clear();
    j.context = "前文".into();
    assert!(!p.use_long_han_weight(&j));
    j.context.clear();
    j.costs[8] = None;
    assert!(!p.use_long_han_weight(&j));
    j.costs[8] = Some(0.0);
    j.candidates[8] = "hello".into();
    assert!(!p.use_long_han_weight(&j));
}

#[test]
fn new_lattice_edges_do_not_displace_the_old_beam_or_change_its_score_origin() {
    struct Separate {
        extra: Option<f32>,
    }
    impl LanguageModel for Separate {
        fn name(&self) -> &str {
            "separate"
        }
        fn predict(&mut self, _: &str, _: usize, _: f32, _: &dyn Fn() -> bool) -> Option<String> {
            None
        }
        fn score(&mut self, _: &str, paths: &[String]) -> Option<Vec<f32>> {
            assert_eq!(paths.len(), 2);
            assert_eq!(paths[0], "原文");
            match paths[1].as_str() {
                "原聞" => Some(vec![-101., -97.]),
                "原紋" => self.extra.map(|delta| vec![-10., -10. + delta]),
                _ => unreachable!(),
            }
        }
    }
    let mut j = job(&["原文", "原聞", "原紋"]);
    j.costs = vec![Some(0.); 3];
    j.guided_start = std::num::NonZeroUsize::new(2);
    for (extra, expected) in [(Some(3.), 1), (Some(5.), 2), (None, 1)] {
        let mut p = Predictor::new(Box::new(Separate { extra }), PredictorConfig::default());
        assert_eq!(p.run(&j).best, Some(expected));
    }
}

#[test]
fn insertion_compares_suffix_support_and_preserves_raw_exports() {
    let mut j = job(&["甲", "乙"]);
    j.context = "前".into();
    j.right_context = "後".into();
    j.costs = vec![Some(0.0); 2];
    let mut p = fake(&[("乙", 12.), ("甲後", 6.)], None);
    assert_eq!(p.score_candidates(&j).unwrap(), [6., 12.]);
    assert_eq!(p.run(&j).best, None);
    let mut p = fake(&[("甲", 12.), ("乙後", 6.)], None);
    assert_eq!(p.run(&j).best, Some(1));
    j.right_context.clear();
    assert_eq!(p.run(&j).best, None);
}

#[test]
fn local_scores_follow_the_clause_across_cursor_and_refinement() {
    let mut p = fake(&[("先定位問題", 5.0)], None);
    let mut j = job(&["先訂位問題", "先定位問題"]);
    j.context = "昨天訂位。".into();
    j.costs = vec![Some(0.0), Some(8.0)];
    assert_eq!(p.local_choice(&j, 1, false, &|| false), Some(true));
    j.candidates.swap(0, 1);
    j.costs.swap(0, 1);
    assert_eq!(p.local_choice(&j, 1, true, &|| false), Some(false));

    // The same phrase straddles the cursor. The committed lead belongs
    // to the context, and only the editable part and suffix are scored.
    let mut p = fake(&[("定位問題", 5.0)], None);
    let mut j = job(&["訂位", "定位"]);
    j.context = "先".into();
    j.right_context = "問題".into();
    j.costs = vec![Some(0.0), Some(5.0)];
    assert_eq!(p.local_choice(&j, 1, false, &|| false), Some(true));
    assert_eq!(p.local_choice(&j, 1, false, &|| true), None);
    assert_eq!(j.candidates, ["訂位", "定位"]);
    let batch = p.clause_scores.as_ref().unwrap();
    assert_eq!(batch.context, "。先");
    assert_eq!(batch.texts, ["訂位問題", "定位問題"]);
    j.candidates.swap(0, 1);
    j.costs.swap(0, 1);
    assert_eq!(p.local_choice(&j, 1, true, &|| false), Some(false));
}

#[test]
fn local_scores_compare_only_one_han_substitution() {
    assert_eq!(Predictor::single_edit("修改", "修改"), None);
    assert_eq!(Predictor::single_edit("改好", "蓋號"), None);
    assert_eq!(Predictor::single_edit("改好", "改好了"), None);
    assert_eq!(Predictor::single_edit("cat", "cut"), None);
    let mut p = fake(&[("在改的同時", 4.0), ("再改一次", 4.0)], None);
    let mut j = job(&["再改", "在改"]);
    j.costs = vec![Some(0.0), Some(2.0)];
    j.context = "你".into();
    j.right_context = "的同時".into();
    assert_eq!(p.local_choice(&j, 1, false, &|| false), Some(true));
    j.right_context = "一次".into();
    assert_eq!(p.local_choice(&j, 1, false, &|| false), Some(false));
}

#[test]
fn common_continuation_needs_support_from_the_left_context() {
    let mut p = fake(&[("乙丙丁", 3.0), ("前文甲丙丁", 1.5)], None);
    let mut j = job(&["甲丙丁", "乙丙丁"]);
    j.costs = vec![Some(0.0), Some(1.0)];
    j.context = "前文".into();
    assert_eq!(p.local_choice(&j, 1, false, &|| false), Some(false));
    j.context = "其他".into();
    assert_eq!(p.local_choice(&j, 1, false, &|| false), Some(true));
}

#[test]
fn clause_evidence_can_select_a_candidate_in_the_first_ranking() {
    struct ContextualScores {
        sentence: Vec<f32>,
        clause: Vec<f32>,
    }
    impl LanguageModel for ContextualScores {
        fn local_rescore(&self) -> bool {
            true
        }
        fn score(&mut self, context: &str, _: &[String]) -> Option<Vec<f32>> {
            if context == "。" {
                Some(self.clause.clone())
            } else {
                Some(self.sentence.clone())
            }
        }
        fn predict(&mut self, _: &str, _: usize, _: f32, _: &dyn Fn() -> bool) -> Option<String> {
            None
        }
        fn name(&self) -> &str {
            "contextual-scores"
        }
    }

    let mut j = job(&["甲乙丙丁戊己", "甲乙丙丁庚己"]);
    j.costs = vec![Some(0.), Some(3.)];
    let mut p = Predictor::new(
        Box::new(ContextualScores {
            sentence: vec![-39., -40.],
            clause: vec![0., 0., 0., -0.2, -3., 0.7],
        }),
        PredictorConfig::default(),
    );
    let (result, trace) = p.run_traced(&j);
    assert_eq!(trace.scores, Some(vec![-39., -40.]));
    assert!(matches!(trace.clause_margins.as_slice(), [(1, margin)] if *margin > 0.0));
    assert_eq!(trace.first_pick, Some(1));
    assert_eq!(result.best, Some(1));

    // When the contextual winner is on screen, a rejected reversal must
    // keep competing with a lower-ranked edit to a different character.
    j.candidates.swap(0, 1);
    j.candidates.push("甲乙丙辛庚己".into());
    j.costs = vec![Some(0.), Some(-3.), Some(0.)];
    let mut p = Predictor::new(
        Box::new(ContextualScores {
            sentence: vec![-40., -39., -38.],
            clause: vec![-0.2, -3., 0.7, 0., 0., 0.],
        }),
        PredictorConfig::default(),
    );
    let (result, trace) = p.run_traced(&j);
    assert!(matches!(trace.clause_margins.as_slice(), [(1, margin)] if *margin < 0.0));
    assert_eq!(trace.first_pick, Some(0));
    assert_eq!(result.best, None);
}

#[test]
fn clause_context_compares_multiple_homophones_before_an_unchanged_ending() {
    let mut j = job(&["甲乙丙丁戊", "甲乙丙己戊", "甲乙丙庚戊", "甲乙丙辛戊"]);
    j.costs = vec![Some(0.), Some(1.), Some(2.), Some(1.)];
    let (mut p, _) = scripted(Some(vec![0., 0., 2., 1., 1., -3., -2., -8.]), None);
    // 己 wins even in the short context. 辛 gains in the full
    // context but still loses. Only 庚 reverses the ranking.
    assert!(matches!(p.clause_margins(&j, &|| false).as_slice(), [(2, margin)] if *margin > 0.0));
    assert!(p.clause_margins(&j, &|| true).is_empty());
    j.costs[2] = Some(5.);
    let (mut p, _) = scripted(Some(vec![0., 0., 2., 1., -2., -8.]), None);
    assert!(p.clause_margins(&j, &|| false).is_empty());
}

#[test]
fn clause_context_checks_the_same_pair_when_the_decoder_baseline_reverses() {
    let mut j = job(&["甲乙丙己戊", "甲乙丙丁戊"]);
    j.costs = vec![Some(0.), Some(-2.)];
    let (mut p, _) = scripted(Some(vec![0., 0., -1., 3.]), None);
    assert!(matches!(p.clause_margins(&j, &|| false).as_slice(), [(1, margin)] if *margin < 0.0));
}

#[test]
fn clause_context_vetoes_a_shorter_window_when_counterevidence_is_stronger() {
    let mut j = job(&["甲乙丙丁戊己", "甲乙丙丁庚己"]);
    j.costs = vec![Some(0.), Some(3.)];
    for (full_gain, expected) in [(-0.2, Some(1)), (-0.9, None)] {
        let (mut p, _) = scripted(Some(vec![0., 0., 0., full_gain, -3., 0.7]), None);
        assert_eq!(
            p.clause_margins(&j, &|| false).first().map(|&(i, _)| i),
            expected
        );
    }
}

#[test]
fn overlapping_windows_keep_the_same_choice_across_cpu_rounding_differences() {
    let mut j = job(&["甲乙丙丁戊己", "甲乙丙丁庚己"]);
    j.costs = vec![Some(0.), Some(3.165)];
    for (full, near, shorter) in [(-0.214, -3.080, 0.411), (-0.1, -3.1, 0.5)] {
        let (mut p, _) = scripted(Some(vec![0., 0., 0., full, near, shorter]), None);
        assert!(
            matches!(p.clause_margins(&j, &|| false).as_slice(), [(1, margin)] if *margin > 0.0)
        );
    }
}

#[test]
fn clause_context_can_back_off_to_two_overlapping_windows() {
    let mut j = job(&["甲乙丙丁戊己庚", "甲乙丙丁戊辛庚"]);
    j.costs = vec![Some(0.), Some(2.)];
    for (shorter_gain, expected) in [(0.9, Some(1)), (-0.5, None)] {
        let (mut p, _) = scripted(Some(vec![0., 0., 0., 0., -4., -3., shorter_gain, 1.]), None);
        assert_eq!(
            p.clause_margins(&j, &|| false).first().map(|&(i, _)| i),
            expected
        );
    }
}

#[test]
fn a_review_reports_which_text_won_against_the_decoder_baseline() {
    // The correction needs no extra margin over itself, and the baseline
    // needs none to return: both are judged as if seen for the first time.
    let mut j = job(&["指導星期五", "只到星期五"]);
    j.costs = vec![Some(0.0), Some(2.0)];
    j.shown = ime_core::llm::ShownCandidate::Ranked(1);
    for (gain, best) in [(2.0, 0), (3.0, 1)] {
        let mut p = fake(&[("只到", gain)], None);
        assert_eq!(p.run(&j).best, Some(best), "{gain}");
        let fresh = LlmJob {
            shown: Default::default(),
            ..j.clone()
        };
        assert_eq!(p.run(&fresh).best, Some(best).filter(|&b| b > 0), "{gain}");
    }
}

#[test]
fn a_failed_review_neither_confirms_nor_takes_back_a_correction() {
    let (mut p, seen) = scripted(None, Some("再說"));
    let mut j = job(&["指導你", "只到你"]);
    j.costs = vec![Some(0.0), Some(1.0)];
    j.shown = ime_core::llm::ShownCandidate::Ranked(1);
    j.want_prediction = true;
    let result = p.run(&j);
    assert_eq!(result.best, None);
    assert_eq!(result.ghost.as_deref(), Some("再說"));
    let seen = seen.lock().unwrap();
    assert_eq!(
        seen.last().unwrap(),
        "breaks:再說",
        "續寫要接在畫面上的文字後面"
    );
    assert!(seen.contains(&"predict:只到你".to_string()), "{seen:?}");
}

#[test]
fn a_confirmed_correction_can_still_complete_the_word_on_screen() {
    let (mut p, _) = scripted(Some(vec![0.0, 9.0]), None);
    let mut j = job(&["指導你", "只到你"]);
    j.costs = vec![Some(0.0), Some(1.0)];
    j.shown = ime_core::llm::ShownCandidate::Ranked(1);
    j.want_prediction = true;
    j.completion = Some(CompletionHint {
        rest: "們家".into(),
        conf: 0.9,
    });
    let result = p.run(&j);
    assert_eq!(result.best, Some(1));
    assert_eq!(result.ghost.as_deref(), Some("們家"));
}

#[test]
fn continuation_evidence_is_symmetric_and_rejects_ambiguous_edits() {
    // Synthetic strings avoid any dependency on grammar or dictionary data.
    // 甲乙 is common in isolation, but it predicts the ending poorly.
    let mut p = fake(&[("甲乙", 6.0), ("甲乙丙丁", -6.5)], None);
    let mut j = job(&["甲乙丙丁", "戊己丙丁"]);
    j.costs = vec![Some(0.), Some(2.)];
    assert_eq!(p.continuation_choice(&j, 0, &|| false), Some(1));
    j.candidates.swap(0, 1);
    j.costs.swap(0, 1);
    assert_eq!(p.continuation_choice(&j, 1, &|| false), Some(0));
    j.candidates.swap(0, 1);
    j.costs.swap(0, 1);
    j.candidates.push("庚辛丙丁".into());
    j.costs.push(Some(1.));
    assert_eq!(p.continuation_choice(&j, 0, &|| false), None);
}

#[test]
fn continuation_evidence_respects_word_checks_costs_cancellation_and_suffix_length() {
    let mut p = fake(&[("甲乙", 6.0), ("甲乙丙丁", -6.5)], None);
    let mut j = job(&["甲乙丙丁", "戊己丙丁"]);
    j.costs = vec![Some(0.), Some(1.)];
    assert_eq!(p.continuation_choice(&j, 0, &|| true), None);
    j.splits = vec![vec![], vec!["甲己丙丁".into(), "戊乙丙丁".into()]];
    assert_eq!(p.continuation_choice(&j, 0, &|| false), None);
    j.splits.clear();
    j.costs[1] = Some(12.);
    assert_eq!(p.continuation_choice(&j, 0, &|| false), None);
    j.costs[1] = Some(f32::NAN);
    assert_eq!(p.continuation_choice(&j, 0, &|| false), None);
    j.costs[1] = Some(1.);
    j.candidates[1] = "戊己丙庚".into();
    assert_eq!(p.continuation_choice(&j, 0, &|| false), None);
    j.candidates[1] = "abcd".into();
    assert_eq!(p.continuation_choice(&j, 0, &|| false), None);
}

#[test]
fn a_single_character_needs_a_new_boundary_for_prefix_discounting() {
    let mut p = fake(&[("甲乙", 6.0), ("甲乙丙丁", -6.5)], None);
    let mut j = job(&["甲乙丙丁", "甲己丙丁"]);
    j.costs = vec![Some(0.), Some(1.)];
    assert_eq!(p.continuation_choice(&j, 0, &|| false), None);
    j.resegmented.push(1);
    assert_eq!(p.continuation_choice(&j, 0, &|| false), Some(1));
}

#[test]
fn a_short_left_context_requires_support_before_and_after_the_edit() {
    let mut j = job(&["甲乙丙丁", "甲己丙丁"]);
    j.costs = vec![Some(0.), Some(1.)];
    let mut p = fake(&[("甲己", 3.), ("甲己丙丁", -0.5)], None);
    assert_eq!(p.local_choice(&j, 1, false, &|| false), Some(true));
    j.costs[1] = Some(4.5);
    assert_eq!(p.local_choice(&j, 1, false, &|| false), Some(true));
    j.context = "甲".into();
    j.candidates = vec!["乙丙丁".into(), "己丙丁".into()];
    assert_eq!(p.local_choice(&j, 1, false, &|| false), Some(true));

    j.context.clear();
    j.candidates = vec!["甲乙丙丁".into(), "甲己丙丁".into()];
    j.costs[1] = Some(1.);
    let mut p = fake(&[("甲己", 5.), ("甲己丙丁", -2.)], None);
    assert_eq!(p.local_choice(&j, 1, false, &|| false), None);
    let mut p = fake(&[("甲己丙丁", 3.)], None);
    assert_eq!(p.local_choice(&j, 1, false, &|| false), None);
}

#[test]
fn a_failed_review_cannot_predict_from_an_absent_candidate() {
    let (mut p, seen) = scripted(None, Some("再說"));
    let mut j = job(&["指導你", "指導妳"]);
    j.shown = ime_core::llm::ShownCandidate::Missing;
    j.want_prediction = true;
    let result = p.run(&j);
    assert_eq!((result.best, result.ghost), (None, None));
    assert!(
        !seen
            .lock()
            .unwrap()
            .iter()
            .any(|s| s.starts_with("predict:"))
    );
}

#[test]
fn conditional_evidence_survives_reversed_refinement_order() {
    // The joint sentence favors 乙, but with 甲 already supplied the
    // first following character favors 己 and the whole suffix is close.
    let mut p = fake(
        &[
            ("甲己", 2.),
            ("己丙", 1.),
            ("甲己丙丁", -3.),
            ("己丙丁", -1.25),
        ],
        None,
    );
    let mut j = job(&["乙丙丁", "己丙丁"]);
    j.context = "甲".into();
    j.costs = vec![Some(0.), Some(0.5)];
    assert_eq!(p.local_choice(&j, 1, false, &|| false), None);
    j.resegmented.push(1);
    assert_eq!(p.local_choice(&j, 1, false, &|| false), Some(true));
    j.candidates.swap(0, 1);
    j.costs.swap(0, 1);
    assert_eq!(p.local_choice(&j, 1, true, &|| false), Some(false));

    let mut inline = job(&["甲乙丙丁", "甲己丙丁"]);
    inline.costs = vec![Some(0.), Some(0.5)];
    inline.resegmented.push(1);
    assert_eq!(p.local_choice(&inline, 1, false, &|| false), None);
    j.candidates.swap(0, 1);
    j.costs = vec![Some(0.), Some(3.)];
    assert_eq!(p.local_choice(&j, 1, false, &|| false), None);
}

#[test]
fn conditional_evidence_cannot_override_a_contradictory_suffix() {
    let mut p = fake(&[("甲己", 3.), ("己丙", 1.), ("己丙丁", -3.)], None);
    let mut j = job(&["乙丙丁", "己丙丁"]);
    j.context = "甲".into();
    j.resegmented.push(1);
    j.costs = vec![Some(0.), Some(0.5)];
    assert_eq!(p.local_choice(&j, 1, false, &|| false), None);
}

#[test]
fn a_costly_proposal_needs_to_overcome_a_conflicting_prefix() {
    let mut j = job(&["乙丙丁", "己丙丁"]);
    j.context = "甲".into();
    j.resegmented.push(1);
    j.costs = vec![Some(0.), Some(2.)];
    let mut weak = fake(&[("甲己", -2.), ("甲己丙丁", 3.)], None);
    let mut strong = fake(&[("甲己", -2.), ("甲己丙丁", 6.)], None);
    assert_eq!(weak.local_choice(&j, 1, true, &|| false), Some(false));
    assert_eq!(strong.local_choice(&j, 1, true, &|| false), Some(true));
}

#[test]
fn local_batch_reuses_only_matching_pairs_in_the_same_context() {
    let (mut p, calls) = scripted(Some(vec![1., 2., 3., 4.]), None);
    let mut cached = None;
    let mut score = |ctx, prefix: &str, texts: [&str; 4], stale| {
        LocalBatch::score(
            &mut cached,
            &mut *p.model,
            ctx,
            prefix,
            texts.map(String::from).into(),
            &|| stale,
        )
    };
    let first = ["甲", "乙", "甲丙", "乙丙"];
    let reversed = ["乙", "甲", "乙丙", "甲丙"];
    assert_eq!(score(1, "。", first, false), Some(vec![1., 2., 3., 4.]));
    assert_eq!(score(1, "。", reversed, false), Some(vec![2., 1., 4., 3.]));
    assert_eq!(score(1, "。", first, true), None);
    assert_eq!(calls.lock().unwrap().len(), 1);
    score(2, "。", first, false);
    score(2, "。你", first, false);
    score(2, "。你", ["乙", "甲", "甲丙", "乙丙"], false);
    assert_eq!(calls.lock().unwrap().len(), 4);
}

#[test]
fn separated_edits_need_more_support_than_one_word() {
    let mut p = fake(&[("丁乙戊", 2.1), ("丁戊丙", 2.1)], None);
    let mut j = job(&["甲乙丙", "丁乙戊"]);
    j.costs = vec![Some(0.), Some(1.)];
    j.resegmented.push(1);
    j.splits = vec![vec![], vec!["丁乙丙".into(), "甲乙戊".into()]];
    assert_eq!(p.pick("", &j, &|| false, None).unwrap().index, 0);
    let splits = std::mem::take(&mut j.splits);
    j.candidates[1] = "丁戊丙".into();
    assert_eq!(p.pick("", &j, &|| false, None).unwrap().index, 1);
    j.candidates[1] = "丁乙戊".into();
    j.splits = splits;
    let mut strong = fake(&[("丁乙戊", 4.)], None);
    assert_eq!(strong.pick("", &j, &|| false, None).unwrap().index, 1);
}

#[test]
fn reopening_a_cheaper_internal_word_needs_suffix_support() {
    let mut p = fake(&[("甲己", 2.), ("甲己丙丁", -0.25)], None);
    let mut j = job(&["甲乙丙丁", "甲己丙丁"]);
    j.costs = vec![Some(0.), Some(0.5)];
    assert_eq!(p.local_choice(&j, 1, false, &|| false), Some(true));
    j.resegmented.push(1);
    assert_eq!(p.local_choice(&j, 1, false, &|| false), None);
}

#[test]
fn reopening_an_initial_homophone_needs_a_clear_local_win() {
    let mut j = job(&["甲乙", "丙乙"]);
    j.context = "前文".into();
    j.costs = vec![Some(0.), Some(1.)];
    let mut weak = fake(&[("前文丙乙", 1.)], None);
    assert_eq!(weak.local_choice(&j, 1, false, &|| false), Some(false));
    assert_eq!(weak.local_choice(&j, 1, true, &|| false), Some(true));
    let mut strong = fake(&[("前文丙乙", 3.)], None);
    assert_eq!(strong.local_choice(&j, 1, false, &|| false), Some(true));
}

#[test]
fn changing_two_characters_and_a_boundary_needs_extra_support_after_one_character() {
    let mut j = job(&["甲乙丙", "丁戊丙"]);
    j.context = "他".into();
    j.costs = vec![Some(0.); 2];
    j.resegmented.push(1);
    let mut p = fake(&[("丁戊丙", 1.5)], None);
    assert_eq!(p.run(&j).best, None);
    let mut strong = fake(&[("丁戊丙", 3.)], None);
    assert_eq!(strong.run(&j).best, Some(1));
    j.resegmented.clear();
    assert_eq!(p.run(&j).best, Some(1));
}
