use ime_core::engine::LlmRequest;
use ime_core::llm::{CompletionHint, LlmJob, LlmResult};
use ime_protocol::CtxId;
use std::cell::RefCell;
use std::collections::HashMap;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::mpsc::{self, Receiver, Sender};
use std::sync::{Arc, Condvar, Mutex, OnceLock, PoisonError};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

#[cfg(feature = "llama")]
pub mod llama;
#[cfg(feature = "llama")]
mod softmax;

struct Pick {
    index: usize,
    keep: Vec<bool>,
}

fn timing_enabled() -> bool {
    static ENABLED: OnceLock<bool> = OnceLock::new();
    *ENABLED.get_or_init(|| std::env::var_os("IME_LLM_TIMING").is_some_and(|v| v != "0"))
}

fn timed<T>(stage: &str, run: impl FnOnce() -> T) -> T {
    if !timing_enabled() {
        return run();
    }
    let start = Instant::now();
    let value = run();
    log_elapsed(stage, start);
    value
}

fn log_elapsed(stage: &str, start: Instant) {
    eprintln!(
        "[ime-llm] {stage} {:.3} ms",
        start.elapsed().as_secs_f64() * 1000.0
    );
}

pub trait LanguageModel: Send {
    fn score(&mut self, context: &str, candidates: &[String]) -> Option<Vec<f32>>;
    fn score_until(
        &mut self,
        context: &str,
        candidates: &[String],
        stop: &dyn Fn() -> bool,
    ) -> Option<Vec<f32>> {
        if stop() {
            return None;
        }
        self.score(context, candidates)
    }
    /// Score complete candidate + editor suffix strings in the same batch.
    fn score_with_right_until(
        &mut self,
        context: &str,
        candidates: &[String],
        right: &str,
        stop: &dyn Fn() -> bool,
    ) -> Option<Vec<f32>> {
        let joined: Vec<_> = candidates.iter().map(|c| format!("{c}{right}")).collect();
        self.score_until(context, &joined, stop)
    }

    fn predict(
        &mut self,
        text: &str,
        max_chars: usize,
        min_prob: f32,
        stop: &dyn Fn() -> bool,
    ) -> Option<String>;
    fn name(&self) -> &str;

    fn word_breaks(&mut self, _text: &str) -> Vec<usize> {
        Vec::new()
    }

    fn warm_up(&mut self) {}

    fn wake_up(&mut self) {
        self.warm_up();
    }
}

pub struct NullModel;

impl LanguageModel for NullModel {
    fn score(&mut self, _: &str, _: &[String]) -> Option<Vec<f32>> {
        None
    }

    fn predict(&mut self, _: &str, _: usize, _: f32, _: &dyn Fn() -> bool) -> Option<String> {
        None
    }

    fn name(&self) -> &str {
        "null"
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct PredictorConfig {
    pub switch_margin: f32,
    pub switch_bias: f32,
    pub word_margin: f32,
    pub cost_weight: f32,
    /// Minimum decoder cost gap against all alternatives combined. Zero disables the gate.
    pub rerank_min_gap: f64,
    pub ghost_max_chars: usize,
    pub ghost_min_prob: f32,
    pub completion_weight: f32,
    pub completion_floor: f32,
    pub max_context_chars: usize,
    pub debounce: Duration,
}

impl Default for PredictorConfig {
    fn default() -> Self {
        PredictorConfig {
            switch_margin: 3.0,
            switch_bias: 1.0,
            word_margin: 1.0,
            cost_weight: 0.75,
            rerank_min_gap: 6.0,
            ghost_max_chars: 8,
            ghost_min_prob: 0.5,
            completion_weight: 0.45,
            completion_floor: -5.5,
            max_context_chars: 200,
            debounce: Duration::from_millis(15),
        }
    }
}

#[derive(Clone, Copy, Debug)]
pub struct RerankCalibration {
    min_logit: f64,
    intercept: f64,
    lm_weight: f64,
    cost_weight: f64,
    gap_weight: f64,
}

impl std::str::FromStr for RerankCalibration {
    type Err = &'static str;

    fn from_str(profile: &str) -> Result<Self, Self::Err> {
        const FORMAT: &str = "預期五個以逗號分隔的有限數值：機率門檻、截距、ΔLM、Δcost、模型分差";
        let values = profile
            .split(',')
            .map(|v| v.trim().parse::<f64>())
            .collect::<Result<Vec<_>, _>>()
            .map_err(|_| FORMAT)?;
        let [threshold, intercept, lm_weight, cost_weight, gap_weight] = values[..] else {
            return Err(FORMAT);
        };
        if values.iter().any(|x| !x.is_finite()) {
            return Err(FORMAT);
        }
        if !(0.0..=1.0).contains(&threshold) {
            return Err("機率門檻必須介於 0 和 1");
        }
        Ok(Self {
            min_logit: threshold.ln() - (-threshold).ln_1p(),
            intercept,
            lm_weight,
            cost_weight,
            gap_weight,
        })
    }
}

impl RerankCalibration {
    fn ranks(self, job: &LlmJob, scores: &[f32]) -> Option<Vec<f64>> {
        let costs: Vec<_> = (0..scores.len())
            .map(|i| job.cost(i).filter(|cost| cost.is_finite()).map(f64::from))
            .collect::<Option<_>>()?;
        let finite = scores
            .iter()
            .copied()
            .enumerate()
            .filter(|(_, s)| s.is_finite());
        let (top_index, top) = finite.clone().max_by(|a, b| a.1.total_cmp(&b.1))?;
        let runner_up = finite
            .filter(|&(i, _)| i != top_index)
            .map(|(_, s)| s)
            .max_by(f32::total_cmp)
            .unwrap_or(scores[0]);
        let rank = |(i, &score): (usize, &f32)| {
            let other = if i == top_index { runner_up } else { top };
            let score = f64::from(score);
            let logit = self.intercept
                + self.lm_weight * (score - f64::from(scores[0]))
                + self.cost_weight * (costs[i] - costs[0])
                + self.gap_weight * (score - f64::from(other));
            if logit >= self.min_logit {
                logit
            } else {
                f64::NEG_INFINITY
            }
        };
        Some(scores.iter().enumerate().map(rank).collect())
    }
}

const NEUTRAL_CONTEXT: &str = "說：「";
const HIGH_CONFIDENCE_COMPLETION: f32 = 0.8;
const STOP_AFTER: &[char] = &['。', '！', '？', '!', '?', '…'];
const STOP_BEFORE: &[char] = &['\n', '\r', '，', '、', '；', '：', ',', ';', ':'];

fn is_word_char(c: char) -> bool {
    c.is_ascii_alphanumeric() || c == '\''
}

pub fn drop_partial_word(text: &mut String) {
    let keep = text.trim_end_matches(is_word_char).len();
    text.truncate(keep);
}

pub fn trim_prediction(raw: &str, max_units: usize) -> Option<String> {
    let mut out = String::new();
    let mut units = 0;
    let mut in_word = false;
    for (i, c) in raw.chars().enumerate() {
        if c.is_control() && c != '\n' && c != '\r' {
            break;
        }
        if STOP_BEFORE.contains(&c) && (i > 0 || c == '\n' || c == '\r') {
            break;
        }
        let word = is_word_char(c);
        if !c.is_whitespace() && !(word && in_word) {
            units += 1;
        }
        if units > max_units {
            break;
        }
        in_word = word;
        out.push(c);
        if STOP_AFTER.contains(&c) {
            break;
        }
    }
    (!out.trim().is_empty()).then_some(out)
}

fn tail_start(text: &str, max_chars: usize) -> usize {
    let skip = text.chars().count().saturating_sub(max_chars);
    text.char_indices()
        .nth(skip)
        .map_or(if skip == 0 { 0 } else { text.len() }, |(i, _)| i)
}

const ANCHOR_CHARS: usize = 24;

pub struct Predictor {
    model: Box<dyn LanguageModel>,
    cfg: PredictorConfig,
    calibration: Option<RerankCalibration>,
    anchor: String,
}

impl Predictor {
    pub fn new(model: Box<dyn LanguageModel>, cfg: PredictorConfig) -> Self {
        Predictor {
            model,
            cfg,
            calibration: None,
            anchor: String::new(),
        }
    }

    pub fn config(&self) -> &PredictorConfig {
        &self.cfg
    }

    pub fn with_calibration(mut self, calibration: RerankCalibration) -> Self {
        self.calibration = Some(calibration);
        self
    }

    pub fn debounce(&self) -> Duration {
        self.cfg.debounce
    }

    pub fn model_name(&self) -> &str {
        self.model.name()
    }

    fn window<'a>(&mut self, context: &'a str) -> &'a str {
        let max = self.cfg.max_context_chars;
        if max == 0 {
            return "";
        }
        let kept = (!self.anchor.is_empty())
            .then(|| context.find(&self.anchor))
            .flatten();
        let start = match kept {
            Some(i) if context[i..].chars().count() <= max => i,
            Some(_) => tail_start(context, max / 2),
            None => tail_start(context, max),
        };
        let window = &context[start..];
        self.anchor = window.chars().take(ANCHOR_CHARS).collect();
        window
    }

    pub fn confirms_completion(
        &mut self,
        context: &str,
        shown: &str,
        hint: &CompletionHint,
    ) -> bool {
        if (HIGH_CONFIDENCE_COMPLETION..=1.0).contains(&hint.conf)
            && hint.rest.chars().nth(1).is_some()
        {
            return true;
        }
        let text = format!("{}{shown}", self.window(context));
        self.model
            .score(&text, std::slice::from_ref(&hint.rest))
            .and_then(|s| s.first().copied())
            .is_some_and(|lp| {
                hint.conf.ln() + self.cfg.completion_weight * lp >= self.cfg.completion_floor
            })
    }

    fn fused(&self, job: &LlmJob, scores: &[f32], i: usize) -> f32 {
        if i == 0 {
            return scores[0];
        }
        match (job.cost(0), job.cost(i)) {
            (Some(c0), Some(ci)) => {
                scores[i] - self.cfg.cost_weight * (ci - c0) - self.cfg.switch_bias
            }
            _ => scores[i] - self.cfg.switch_margin,
        }
    }

    // Score the suffix jointly with each alternative, without ever changing
    // the text returned to the editor or used for prediction.
    fn score_edits(
        &mut self,
        context: &str,
        candidates: &[String],
        right: &str,
        stale: &dyn Fn() -> bool,
    ) -> Option<Vec<f32>> {
        if right.is_empty() {
            return self.model.score_until(context, candidates, stale);
        }
        self.model
            .score_with_right_until(context, candidates, right, stale)
    }

    fn pick(&mut self, context: &str, job: &LlmJob, stale: &dyn Fn() -> bool) -> Option<Pick> {
        let candidates = &job.candidates;
        if candidates.len() < 2 {
            return None;
        }
        let scores = self.score_edits(context, candidates, &job.right_context, stale)?;
        if scores.len() != candidates.len() || !scores[0].is_finite() {
            return None;
        }
        let calibrated_ranks = self
            .calibration
            .and_then(|profile| profile.ranks(job, &scores));
        let mut best = None;
        let mut independent = None;
        for i in (1..scores.len()).filter(|&i| scores[i].is_finite()) {
            let score = match &calibrated_ranks {
                Some(ranks) => ranks[i],
                None => {
                    let score = self.fused(job, &scores, i);
                    if score < scores[0] {
                        continue;
                    }
                    f64::from(score)
                }
            };
            if !score.is_finite() {
                continue;
            }
            if best.is_none_or(|(_, previous)| score >= previous) {
                best = Some((i, score));
            }
            if job.split(i).len() < 2 && independent.is_none_or(|(_, previous)| score >= previous) {
                independent = Some((i, score));
            }
        }
        let (index, _) = best?;
        let keep = self.confident_words(context, job, index, &scores, stale);
        if keep.is_empty() || keep.contains(&true) {
            return Some(Pick { index, keep });
        }
        // Candidates without independent word changes already passed every
        // applicable check. Reuse their scores when a joint edit is rejected.
        let (index, _) = independent?;
        Some(Pick {
            index,
            keep: Vec::new(),
        })
    }

    fn confident_words(
        &mut self,
        context: &str,
        job: &LlmJob,
        index: usize,
        scores: &[f32],
        stale: &dyn Fn() -> bool,
    ) -> Vec<bool> {
        let variants = job.split(index);
        if variants.len() < 2 || self.cfg.word_margin <= 0.0 {
            return Vec::new();
        }
        // Compare scores from one batch. The tokenizer can merge the end of
        // the context with a candidate, changing the shared prefix per batch.
        let margin = self.cfg.word_margin;
        let confident = |chosen: f32, without: f32| {
            chosen.is_finite() && without.is_finite() && chosen - without >= margin
        };
        let cached: Option<Vec<_>> = variants
            .iter()
            .map(|text| {
                let i = job.candidates.iter().position(|c| c == text)?;
                Some(confident(scores[index], scores[i]))
            })
            .collect();
        if let Some(keep) = cached {
            return keep;
        }

        let batch = std::iter::once(&job.candidates[index])
            .chain(variants)
            .cloned()
            .collect::<Vec<_>>();
        let Some(check) = self
            .score_edits(context, &batch, &job.right_context, stale)
            .filter(|values| values.len() == batch.len())
        else {
            // Empty means accept everything. Reject an unverified joint edit.
            return vec![false; variants.len()];
        };
        check[1..].iter().map(|&w| confident(check[0], w)).collect()
    }

    pub fn run(&mut self, job: &LlmJob) -> LlmResult {
        self.run_until(job, &|| false)
            .unwrap_or_else(|| LlmResult::empty(job))
    }

    pub fn run_until(&mut self, job: &LlmJob, stale: &dyn Fn() -> bool) -> Option<LlmResult> {
        let merged: RefCell<Option<LlmResult>> = RefCell::new(None);
        self.work(job, stale, &|res| {
            let mut merged = merged.borrow_mut();
            match merged.as_mut() {
                Some(m) => {
                    m.ghost = res.ghost;
                    m.ghost_breaks = res.ghost_breaks;
                }
                None => *merged = Some(res),
            }
            true
        });
        merged.into_inner()
    }

    fn scoring_context<'a>(&mut self, context: &'a str) -> &'a str {
        let context = self.window(context);
        if context.trim().is_empty() {
            NEUTRAL_CONTEXT
        } else {
            context
        }
    }

    /// Model scores for offline evaluation, before cost fusion and word checks.
    pub fn score_candidates(&mut self, job: &LlmJob) -> Option<Vec<f32>> {
        let scoring = self.scoring_context(&job.context);
        if job.candidates.len() < 2 {
            return None;
        }
        self.score_edits(scoring, &job.candidates, &job.right_context, &|| false)
    }

    /// Whether a multi-candidate job can keep the decoder choice without model scoring.
    pub fn skips_rerank(&self, job: &LlmJob) -> bool {
        let gap = self.cfg.rerank_min_gap;
        let defaults = PredictorConfig::default();
        if !gap.is_finite()
            || gap <= 0.0
            || self.calibration.is_some()
            || self.cfg.cost_weight != defaults.cost_weight
            || self.cfg.switch_bias != defaults.switch_bias
            || !job.context.trim().is_empty()
            || !job.right_context.is_empty()
            || job.candidates.len() < 2
        {
            return false;
        }
        let Some(base_cost) = job.cost(0).filter(|cost| cost.is_finite()) else {
            return false;
        };
        // Every challenger adds relative weight, so several plausible alternatives
        // can trigger scoring even when each one is individually well behind.
        let mut weight = 0.0;
        for i in 1..job.candidates.len() {
            let Some(cost) = job.cost(i).filter(|cost| cost.is_finite()) else {
                return false;
            };
            let cost_gap = f64::from(cost) - f64::from(base_cost);
            weight += (gap - cost_gap).exp();
            if weight > 1.0 {
                return false;
            }
        }
        // The gate was measured on same-length Han candidates with no context.
        // The Han ranges used by the decoder occupy three bytes per character.
        let len = job.candidates[0].len();
        len > 0
            && job.candidates.iter().all(|candidate| {
                candidate.len() == len
                    && candidate.chars().all(|c| {
                        matches!(c, '\u{3400}'..='\u{4dbf}' | '\u{4e00}'..='\u{9fff}' | '\u{f900}'..='\u{faff}')
                    })
            })
    }

    fn rerank(&mut self, job: &LlmJob, stale: &dyn Fn() -> bool) -> Option<Pick> {
        let scoring = self.scoring_context(&job.context);
        if self.skips_rerank(job) {
            if timing_enabled() {
                eprintln!("[ime-llm] rerank skipped");
            }
            return None;
        }
        self.pick(scoring, job, stale)
    }

    fn wants_ghost(&self, job: &LlmJob) -> bool {
        job.want_prediction && self.cfg.ghost_max_chars > 0
    }

    fn ghost(
        &mut self,
        job: &LlmJob,
        best: Option<usize>,
        stale: &dyn Fn() -> bool,
    ) -> Option<Option<(String, Vec<usize>)>> {
        if !self.wants_ghost(job) {
            return Some(None);
        }
        let context = self.window(&job.context);
        let ghost = job
            .candidates
            .get(best.unwrap_or(0))
            .and_then(|shown| {
                let text = format!("{context}{shown}");
                let raw = self.model.predict(
                    &text,
                    self.cfg.ghost_max_chars,
                    self.cfg.ghost_min_prob,
                    stale,
                )?;
                trim_prediction(&raw, self.cfg.ghost_max_chars)
            })
            .map(|g| g.trim_end().to_string())
            .filter(|g| g.chars().any(char::is_alphanumeric))
            .map(|g| {
                let breaks = self.model.word_breaks(&g);
                (g, breaks)
            });
        (!stale()).then_some(ghost)
    }

    fn prime(&mut self, context: &str, stale: &dyn Fn() -> bool) {
        let window = self.window(context);
        if !window.trim().is_empty() {
            self.model.score_until(window, &[String::new()], stale);
        }
    }

    fn work(&mut self, job: &LlmJob, stale: &dyn Fn() -> bool, send: &dyn Fn(LlmResult) -> bool) {
        if stale() {
            return;
        }
        if job.is_priming() {
            self.prime(&job.context, stale);
            return;
        }
        let pick = timed("rerank", || self.rerank(job, stale));
        if stale() {
            return;
        }
        let partial = pick.as_ref().is_some_and(|p| p.keep.contains(&false));
        let best = pick.as_ref().map(|p| p.index);
        let result = |best: Option<usize>, ghost: Option<(String, Vec<usize>)>| {
            let (ghost, ghost_breaks) = ghost.map_or((None, Vec::new()), |(g, b)| (Some(g), b));
            LlmResult {
                best,
                keep: pick
                    .as_ref()
                    .filter(|_| best.is_some() && partial)
                    .map_or_else(Vec::new, |p| p.keep.clone()),
                ghost,
                ghost_breaks,
                ..LlmResult::empty(job)
            }
        };
        if best.is_none()
            && self.wants_ghost(job)
            && let Some(hint) = &job.completion
            && let Some(shown) = job.candidates.first()
            && timed("completion", || {
                self.confirms_completion(&job.context, shown, hint)
            })
        {
            if !stale() {
                send(result(
                    None,
                    trim_prediction(&hint.rest, self.cfg.ghost_max_chars)
                        .map(|text| (text, Vec::new())),
                ));
            }
            return;
        }
        if !self.wants_ghost(job) || partial {
            send(result(best, None));
            return;
        }
        if best.is_some() && !send(result(best, None)) {
            return;
        }
        if !stale()
            && let Some(ghost) = timed("ghost", || self.ghost(job, best, stale))
            && (best.is_none() || ghost.is_some())
        {
            send(result(None, ghost));
        }
    }
}

pub trait ModelSource: Send {
    fn load(&mut self) -> Option<Box<dyn LanguageModel>>;

    fn reload(&mut self) -> Option<Box<dyn LanguageModel>> {
        self.load()
    }

    fn unloaded(&mut self) {}
}

enum JobInput {
    Ready(LlmJob),
    Deferred {
        ctx: CtxId,
        generation: u64,
        completed: bool,
        completed_right: bool,
        prepare: Box<dyn FnOnce() -> Option<LlmJob> + Send>,
    },
}

impl JobInput {
    fn id(&self) -> (CtxId, u64) {
        match self {
            Self::Ready(job) => (job.ctx, job.generation),
            Self::Deferred {
                ctx, generation, ..
            } => (*ctx, *generation),
        }
    }

    fn is_priming(&self) -> bool {
        matches!(self, Self::Ready(job) if job.is_priming())
    }

    fn is_completed(&self) -> bool {
        matches!(
            self,
            Self::Deferred {
                completed: true,
                ..
            } | Self::Deferred {
                completed_right: true,
                ..
            }
        )
    }

    fn debounce(&self, debounce: Duration, replacing_completed_work: bool) -> Duration {
        match self {
            Self::Deferred {
                completed_right: true,
                ..
            } if !replacing_completed_work => debounce.min(Duration::from_millis(3)),
            Self::Deferred {
                completed: true, ..
            } => debounce.min(Duration::from_millis(6)),
            _ => debounce,
        }
    }

    fn prepare(self) -> Option<LlmJob> {
        match self {
            Self::Ready(job) => Some(job),
            Self::Deferred { prepare, .. } => prepare(),
        }
    }
}

const LOAD_RETRY_BASE: Duration = Duration::from_secs(15);
const LOAD_RETRY_MAX: Duration = Duration::from_secs(600);

enum Next {
    Job(JobInput, Instant),
    Idle,
    Wanted,
    Reload,
}

struct PendingJob {
    input: JobInput,
    queued_at: Instant,
    replacing_completed_work: bool,
}

#[derive(Default)]
struct Queue {
    pending: HashMap<CtxId, PendingJob>,
    order: Vec<CtxId>,
    latest: HashMap<CtxId, u64>,
    running: Option<CtxId>,
    reload: bool,
    closed: bool,
}

#[derive(Default)]
struct Shared {
    queue: Mutex<Queue>,
    ghost_chars: AtomicUsize,
    ready: Condvar,
}

pub struct PredictorWorker {
    shared: Arc<Shared>,
    results: Receiver<LlmResult>,
    handle: Option<JoinHandle<()>>,
}

impl PredictorWorker {
    pub fn spawn(predictor: Predictor) -> Self {
        Self::start(predictor, None, None)
    }

    pub fn spawn_unloading(
        predictor: Predictor,
        idle: Duration,
        source: Box<dyn ModelSource>,
    ) -> Self {
        Self::start(predictor, Some(idle), Some(source))
    }

    pub fn spawn_reloadable(
        predictor: Predictor,
        idle: Option<Duration>,
        source: Box<dyn ModelSource>,
    ) -> Self {
        Self::start(predictor, idle, Some(source))
    }

    fn start(
        mut predictor: Predictor,
        idle: Option<Duration>,
        mut source: Option<Box<dyn ModelSource>>,
    ) -> Self {
        let shared = Arc::new(Shared {
            ghost_chars: AtomicUsize::new(predictor.cfg.ghost_max_chars),
            ..Shared::default()
        });
        let (tx, results): (Sender<LlmResult>, _) = mpsc::channel();
        let worker = Arc::clone(&shared);
        let handle = std::thread::Builder::new()
            .name("ime-predictor".into())
            .spawn(move || {
                timed("startup-warmup", || predictor.model.warm_up());
                let mut debounce = predictor.debounce();
                let mut loaded = true;
                let mut fails = 0u32;
                let mut retry_at: Option<Instant> = None;
                let idle_after = || idle.map(|idle| Instant::now() + idle);
                let mut idle_at = idle_after();
                loop {
                    match worker.next(debounce, idle_at.filter(|_| loaded), loaded, retry_at) {
                        None => break,
                        Some(Next::Idle) => {
                            predictor.model = Box::new(NullModel);
                            loaded = false;
                            if let Some(source) = source.as_mut() {
                                source.unloaded();
                            }
                        }
                        Some(Next::Wanted) => {
                            if let Some(mut model) = timed("idle-load", || source.as_mut()?.load())
                            {
                                timed("idle-warmup", || model.wake_up());
                                predictor.model = model;
                                debounce = predictor.debounce();
                                loaded = true;
                                fails = 0;
                                retry_at = None;
                                idle_at = idle_after();
                            } else {
                                // 載入失敗：維持未載入，退避後再試（與 daemon 端重試退避一致）
                                let wait = LOAD_RETRY_BASE
                                    .saturating_mul(1u32 << fails.min(10))
                                    .min(LOAD_RETRY_MAX);
                                fails = fails.saturating_add(1);
                                retry_at = Some(Instant::now() + wait);
                            }
                        }
                        Some(Next::Reload) => {
                            if let Some(source) = source.as_mut()
                                && let Some(mut model) = source.reload()
                            {
                                model.warm_up();
                                predictor.model = model;
                                debounce = predictor.debounce();
                                loaded = true;
                                fails = 0;
                                retry_at = None;
                                idle_at = idle_after();
                            }
                        }
                        Some(Next::Job(input, queued_at)) => {
                            let (ctx, generation) = input.id();
                            let stale = || !worker.is_current(ctx, generation);
                            let send = |res| tx.send(res).is_ok();
                            let priming = input.is_priming();
                            if timing_enabled() && !priming {
                                log_elapsed("queue", queued_at);
                            }
                            if !stale()
                                && let Some(job) = timed("prepare", || input.prepare())
                            {
                                predictor.cfg.ghost_max_chars =
                                    worker.ghost_chars.load(Ordering::Relaxed);
                                predictor.work(&job, &stale, &send);
                            }
                            worker.finish(ctx, generation);
                            if !priming {
                                idle_at = idle_after();
                            }
                        }
                    }
                }
            })
            .expect("無法建立預測執行緒");
        PredictorWorker {
            shared,
            results,
            handle: Some(handle),
        }
    }

    pub fn handle(&self) -> PredictorHandle {
        PredictorHandle {
            shared: Arc::clone(&self.shared),
        }
    }

    pub fn submit(&self, job: LlmJob) {
        self.shared.submit(JobInput::Ready(job));
    }

    pub fn cancel(&self, ctx: CtxId) {
        self.shared.cancel(ctx);
    }

    pub fn results(&self) -> &Receiver<LlmResult> {
        &self.results
    }

    pub fn try_results(&self) -> Vec<LlmResult> {
        self.results.try_iter().collect()
    }
}

#[derive(Clone)]
pub struct PredictorHandle {
    shared: Arc<Shared>,
}

impl PredictorHandle {
    pub fn set_ghost_chars(&self, limit: usize) {
        self.shared.ghost_chars.store(limit, Ordering::Relaxed);
    }

    pub fn submit(&self, job: LlmJob) {
        self.shared.submit(JobInput::Ready(job));
    }

    pub fn submit_deferred(
        &self,
        ctx: CtxId,
        generation: u64,
        prepare: impl FnOnce() -> Option<LlmJob> + Send + 'static,
    ) {
        self.submit_with_completion(ctx, generation, false, prepare);
    }

    pub fn submit_with_completion(
        &self,
        ctx: CtxId,
        generation: u64,
        completed: bool,
        prepare: impl FnOnce() -> Option<LlmJob> + Send + 'static,
    ) {
        self.defer(ctx, generation, completed, false, prepare);
    }

    pub fn submit_request(
        &self,
        request: LlmRequest,
        prepare: impl FnOnce() -> Option<LlmJob> + Send + 'static,
    ) {
        self.defer(
            request.ctx,
            request.generation,
            request.is_completed_input(),
            request.has_completed_right_context(),
            prepare,
        );
    }

    fn defer(
        &self,
        ctx: CtxId,
        generation: u64,
        completed: bool,
        completed_right: bool,
        prepare: impl FnOnce() -> Option<LlmJob> + Send + 'static,
    ) {
        self.shared.submit(JobInput::Deferred {
            ctx,
            generation,
            completed,
            completed_right,
            prepare: Box::new(prepare),
        });
    }

    pub fn cancel(&self, ctx: CtxId) {
        self.shared.cancel(ctx);
    }

    pub fn reload(&self) {
        self.shared.reload();
    }
}

impl Shared {
    fn submit(&self, job: JobInput) {
        let mut q = self.lock();
        if q.closed {
            return;
        }
        let (ctx, generation) = job.id();
        // Completing a pending syllable can use the fast debounce. Repeated
        // completions and updates during inference keep the usual delay.
        let replacing_completed_work =
            q.running == Some(ctx) || q.pending.get(&ctx).is_some_and(|p| p.input.is_completed());
        q.latest.insert(ctx, generation);
        let pending = PendingJob {
            input: job,
            queued_at: Instant::now(),
            replacing_completed_work,
        };
        if q.pending.insert(ctx, pending).is_none() {
            q.order.push(ctx);
        }
        drop(q);
        self.ready.notify_one();
    }

    fn cancel(&self, ctx: CtxId) {
        let mut q = self.lock();
        q.pending.remove(&ctx);
        q.order.retain(|c| *c != ctx);
        q.latest.remove(&ctx);
        drop(q);
        self.ready.notify_one();
    }

    fn reload(&self) {
        self.lock().reload = true;
        self.ready.notify_one();
    }

    fn finish(&self, ctx: CtxId, generation: u64) {
        let mut q = self.lock();
        q.running = None;
        if q.latest.get(&ctx) == Some(&generation) && !q.pending.contains_key(&ctx) {
            q.latest.remove(&ctx);
        }
    }

    fn is_current(&self, ctx: CtxId, generation: u64) -> bool {
        self.lock().latest.get(&ctx) == Some(&generation)
    }

    fn lock(&self) -> std::sync::MutexGuard<'_, Queue> {
        self.queue.lock().unwrap_or_else(PoisonError::into_inner)
    }

    fn next(
        &self,
        debounce: Duration,
        idle_at: Option<Instant>,
        loaded: bool,
        retry_at: Option<Instant>,
    ) -> Option<Next> {
        let mut q = self.lock();
        loop {
            if q.closed {
                return None;
            }
            if q.reload {
                q.reload = false;
                return Some(Next::Reload);
            }
            let now = Instant::now();
            let mut wait: Option<Duration> = None;
            // The queue may have slept through the entire backoff. Recheck
            // the deadline on every wake before dispatching a job to NullModel.
            if !loaded && q.pending.values().any(|p| !p.input.is_priming()) {
                match retry_at {
                    Some(at) if now < at => wait = Some(at - now),
                    _ => return Some(Next::Wanted),
                }
            }
            let due = q.order.iter().position(|c| {
                let Some(pending) = q.pending.get(c) else {
                    return false;
                };
                let delay = pending
                    .input
                    .debounce(debounce, pending.replacing_completed_work);
                let left = (pending.queued_at + delay).saturating_duration_since(now);
                if left.is_zero() {
                    return true;
                }
                wait = Some(wait.map_or(left, |w| w.min(left)));
                false
            });
            if let Some(pos) = due {
                let ctx = q.order.remove(pos);
                if let Some(pending) = q.pending.remove(&ctx) {
                    if !pending.input.is_priming() {
                        q.running = Some(ctx);
                    }
                    return Some(Next::Job(pending.input, pending.queued_at));
                }
                continue;
            }
            if let Some(at) = idle_at.filter(|_| q.pending.is_empty()) {
                let left = at.saturating_duration_since(now);
                if left.is_zero() {
                    return Some(Next::Idle);
                }
                wait = Some(wait.map_or(left, |w| w.min(left)));
            }
            q = match wait {
                Some(d) => {
                    self.ready
                        .wait_timeout(q, d)
                        .unwrap_or_else(PoisonError::into_inner)
                        .0
                }
                None => self.ready.wait(q).unwrap_or_else(PoisonError::into_inner),
            };
        }
    }
}

impl Drop for PredictorWorker {
    fn drop(&mut self) {
        self.shared.lock().closed = true;
        self.shared.ready.notify_all();
        if let Some(h) = self.handle.take() {
            h.join().ok();
        }
    }
}

#[cfg(test)]
mod tests;
