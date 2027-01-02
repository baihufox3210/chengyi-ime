mod worker;
pub use worker::{ModelSource, PredictorHandle, PredictorWorker};

use ime_core::engine::{LlmPreparation, LlmRequest, PreparedLlm};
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

/// A scored choice. Index zero confirms the baseline.
struct Pick {
    index: usize,
    keep: Vec<bool>,
    contextual: bool,
}

/// Observations from the same ranking pass that produced the result.
#[derive(Debug, Default)]
pub struct RankingTrace {
    pub skipped_rerank: bool,
    /// Scores in candidate order. Non-finite entries have no usable score.
    pub scores: Option<Vec<f32>>,
    /// Pairwise margins against candidate zero, when the clause resolves the pair.
    pub clause_margins: Vec<(usize, f32)>,
    /// Choice after primary ranking and word verification, before follow-up checks.
    pub first_pick: Option<usize>,
}

impl Pick {
    fn whole(index: usize) -> Self {
        Self {
            index,
            keep: Vec::new(),
            contextual: false,
        }
    }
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
    fn choose_edge(&mut self, _prefix: &str, _edges: &[String]) -> Option<usize> {
        None
    }

    fn rank_edges(&mut self, prefix: &str, edges: &[String]) -> Vec<usize> {
        self.choose_edge(prefix, edges).into_iter().collect()
    }

    /// Rank independent graph vertices in order. Each prefix includes editor context.
    fn rank_edge_batch(
        &mut self,
        requests: &[(&str, &[String])],
        stop: &dyn Fn() -> bool,
    ) -> Vec<Vec<usize>> {
        requests
            .iter()
            .take_while(|_| !stop())
            .map(|&(prefix, edges)| self.rank_edges(prefix, edges))
            .collect()
    }

    /// Supports comparing short, independently framed Chinese text spans.
    fn local_rescore(&self) -> bool {
        false
    }

    fn cpu_rerank(&self) -> bool {
        false
    }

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
    /// Selection only. Entries that cannot beat candidate zero may be
    /// returned as negative infinity. Full scoring always uses score_until.
    fn score_for_pick(
        &mut self,
        context: &str,
        candidates: &[String],
        _loses: &dyn Fn(usize, f32, f32) -> bool,
        stop: &dyn Fn() -> bool,
    ) -> Option<Vec<f32>> {
        self.score_until(context, candidates, stop)
    }

    /// Search token prefixes with a decoder contribution for each path.
    /// Models without an incremental backend use exhaustive selection.
    fn search_paths(
        &mut self,
        context: &str,
        candidates: &[String],
        offsets: &[f32],
        stop: &dyn Fn() -> bool,
    ) -> Option<Vec<f32>> {
        if offsets.len() != candidates.len() {
            return None;
        }
        self.score_for_pick(
            context,
            candidates,
            &|i, upper, base| upper + offsets[i] < base,
            stop,
        )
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
            rerank_min_gap: 5.0,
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

// Local rescoring always compares pairs. A refinement may reverse every
// pair without changing any model input. Keep raw scores only, never a
// decision that depends on the current lattice costs or winner.
struct LocalBatch {
    ctx: CtxId,
    context: String,
    texts: Vec<String>,
    scores: Vec<f32>,
}

impl LocalBatch {
    fn score(
        slot: &mut Option<Self>,
        model: &mut dyn LanguageModel,
        ctx: CtxId,
        context: &str,
        texts: Vec<String>,
        stale: &dyn Fn() -> bool,
    ) -> Option<Vec<f32>> {
        if stale() {
            return None;
        }
        if let Some(old) = slot
            && old.ctx == ctx
            && old.context == context
            && texts.len() == old.texts.len()
        {
            if texts == old.texts {
                return Some(old.scores.clone());
            }
            if texts
                .iter()
                .enumerate()
                .all(|(i, s)| old.texts.get(i ^ 1) == Some(s))
            {
                let mut scores = old.scores.clone();
                for pair in scores.as_chunks_mut::<2>().0 {
                    pair.swap(0, 1);
                }
                return Some(scores);
            }
        }
        let scores = model.score_until(context, &texts, stale)?;
        if stale() || scores.len() != texts.len() {
            return None;
        }
        if scores.iter().all(|s| s.is_finite()) {
            *slot = Some(Self {
                ctx,
                context: context.to_owned(),
                texts,
                scores: scores.clone(),
            });
        }
        Some(scores)
    }
}

pub struct Predictor {
    model: Box<dyn LanguageModel>,
    cfg: PredictorConfig,
    calibration: Option<RerankCalibration>,
    anchor: String,
    clause_scores: Option<LocalBatch>,
    conditional_scores: Option<LocalBatch>,
}

impl Predictor {
    pub fn new(model: Box<dyn LanguageModel>, cfg: PredictorConfig) -> Self {
        Predictor {
            model,
            cfg,
            calibration: None,
            anchor: String::new(),
            clause_scores: None,
            conditional_scores: None,
        }
    }

    pub fn prepare(
        &mut self,
        snapshot: LlmPreparation,
        stale: &dyn Fn() -> bool,
    ) -> Option<PreparedLlm> {
        if stale() {
            return None;
        }
        let mut lead = None;
        let mut prefixes = Vec::<String>::new();
        let prepared = snapshot.prepare_batched(&mut |context, requests, invalid| {
            let stop = || stale() || invalid();
            if stop() {
                return Vec::new();
            }
            let lead = lead.get_or_insert_with(|| self.scoring_context(context).to_owned());
            prefixes.resize_with(requests.len(), String::new);
            let batch: Vec<_> = prefixes
                .iter_mut()
                .zip(requests)
                .map(|(prefix, &(path, edges))| {
                    prefix.clear();
                    prefix.push_str(lead);
                    prefix.push_str(path);
                    (prefix.as_str(), edges)
                })
                .collect();
            self.model.rank_edge_batch(&batch, &stop)
        });
        if stale() { None } else { prepared }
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

    fn fused(cfg: &PredictorConfig, job: &LlmJob, score: f32, i: usize) -> f32 {
        match (job.cost(0), job.cost(i)) {
            (Some(c0), Some(ci)) => score - cfg.cost_weight * (ci - c0) - cfg.switch_bias,
            _ => score - cfg.switch_margin,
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

    // For an insertion between existing text, compare how well each
    // completion predicts the fixed suffix. Subtracting the prefix score
    // removes the left-only preference. Both batches use the same candidates
    // in the same order, and their shared normalization cancels in differences.
    fn score_insertion(
        &mut self,
        context: &str,
        job: &LlmJob,
        candidates: &[String],
        stale: &dyn Fn() -> bool,
    ) -> Option<Vec<f32>> {
        let joint = self.score_edits(context, candidates, &job.right_context, stale)?;
        if job.right_context.is_empty()
            || job.context.trim().is_empty()
            || self.calibration.is_some()
        {
            return Some(joint);
        }
        if stale() {
            return None;
        }
        let prefix = self.model.score_until(context, candidates, stale)?;
        if prefix.len() != joint.len() || stale() {
            return None;
        }
        Some(
            joint
                .into_iter()
                .zip(prefix)
                .map(|(full, left)| full - left)
                .collect(),
        )
    }

    const LONG_HAN_COST_WEIGHT: f32 = 2.0;

    fn uniform_han(job: &LlmJob) -> bool {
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

    // Preserve the domain of the existing long-sentence tie breaker.
    fn use_long_han_weight(&self, job: &LlmJob) -> bool {
        let defaults = PredictorConfig::default();
        self.model.cpu_rerank()
            && self.calibration.is_none()
            && self.cfg.cost_weight == defaults.cost_weight
            && self.cfg.switch_bias == defaults.switch_bias
            && self.cfg.rerank_min_gap == defaults.rerank_min_gap
            && job.context.is_empty()
            && job.right_context.is_empty()
            && job.ordinary_len() > 10
            && job.candidates[0].chars().nth(6).is_some()
            && (0..job.candidates.len()).all(|i| job.cost(i).is_some_and(f32::is_finite))
            && Self::uniform_han(job)
    }

    fn pick(
        &mut self,
        context: &str,
        job: &LlmJob,
        stale: &dyn Fn() -> bool,
        mut trace: Option<&mut RankingTrace>,
    ) -> Option<Pick> {
        let candidates = &job.candidates;
        if candidates.len() < 2 {
            return Some(Pick::whole(0));
        }
        let cfg = &self.cfg;
        let long_han = self.use_long_han_weight(job);
        let selection = self.calibration.is_none() && job.right_context.is_empty();
        let scores = if selection
            && Self::uniform_han(job)
            && (0..candidates.len()).all(|i| job.cost(i).is_some_and(f32::is_finite))
        {
            let offsets: Vec<_> = (0..candidates.len())
                .map(|i| {
                    if i == 0 {
                        0.0
                    } else {
                        Self::fused(cfg, job, 0.0, i)
                    }
                })
                .collect();
            // Extra edges must not change which original prefixes survive
            // the beam, nor change the shape of their quantized batches.
            // Token merges can change the shared left boundary, so compare
            // both batches relative to the same displayed composition.
            let start = job.ordinary_len();
            if start < candidates.len() {
                let mut primary = self.model.search_paths(
                    context,
                    &candidates[..start],
                    &offsets[..start],
                    stale,
                )?;
                if primary.len() != start || stale() {
                    return None;
                }
                let extra: Vec<_> = std::iter::once(&candidates[0])
                    .chain(&candidates[start..])
                    .cloned()
                    .collect();
                let weights: Vec<_> = std::iter::once(0.0)
                    .chain(offsets[start..].iter().copied())
                    .collect();
                let values = self.model.search_paths(context, &extra, &weights, stale);
                if stale() {
                    return None;
                }
                if let Some(values) = values.filter(|v| v.len() == extra.len() && v[0].is_finite())
                {
                    let base = primary[0];
                    primary.extend(values[1..].iter().map(|v| base + (*v - values[0])));
                } else {
                    primary.resize(candidates.len(), f32::NEG_INFINITY);
                }
                primary
            } else {
                self.model
                    .search_paths(context, candidates, &offsets, stale)?
            }
        } else if selection {
            self.model.score_for_pick(
                context,
                candidates,
                &|i, upper, base| Self::fused(cfg, job, upper, i) < base,
                stale,
            )?
        } else {
            self.score_insertion(context, job, candidates, stale)?
        };
        if scores.len() != candidates.len() || !scores[0].is_finite() {
            return None;
        }
        let clause = if self.uses_local_rescore() {
            self.clause_margins(job, stale)
        } else {
            Vec::new()
        };
        if let Some(trace) = &mut trace {
            trace.clause_margins.clone_from(&clause);
        }
        if stale() {
            return None;
        }
        let scores = if let Some(trace) = trace {
            trace.scores.insert(scores).as_slice()
        } else {
            &scores
        };
        let cfg = &self.cfg;
        let calibrated_ranks = self
            .calibration
            .and_then(|profile| profile.ranks(job, scores));
        let short_context = job.right_context.is_empty()
            && job.context.chars().take(2).count() == 1
            && Self::uniform_han(job);
        let mut best = None;
        let mut independent = None;
        let mut defended_baseline: Option<f64> = None;
        for i in 1..scores.len() {
            let contextual = clause
                .iter()
                .find(|(index, _)| *index == i)
                .map(|(_, margin)| *margin);
            if !scores[i].is_finite() && contextual.is_none_or(|margin| margin <= 0.0) {
                continue;
            }
            let score = match &calibrated_ranks {
                Some(ranks) => ranks[i],
                None => {
                    let contextual_score = contextual
                        .filter(|&margin| margin > 0.0)
                        .map(|margin| scores[0] + margin);
                    let score = if scores[i].is_finite() {
                        Self::fused(cfg, job, scores[i], i)
                    } else {
                        f32::NEG_INFINITY
                    };
                    // A more expensive resegmentation may reopen several
                    // independent words. The fused score already pays for one
                    // switch. Require enough joint evidence for the others
                    // before checking each word against its own alternative.
                    let extra = job.split(i).len().saturating_sub(1);
                    if selection
                        && extra > 0
                        && contextual_score.is_none()
                        && job.resegmented.contains(&i)
                        && job.cost(i).zip(job.cost(0)).is_some_and(|(a, b)| a > b)
                        && score - cfg.switch_bias * (extra as f32) < scores[0]
                    {
                        continue;
                    }
                    if score < scores[0] && contextual_score.is_none() {
                        continue;
                    }
                    // A short external prefix gives little evidence for rewriting
                    // multiple characters across a word boundary. Require an
                    // extra switch margin when there is no suffix to check.
                    if contextual_score.is_none()
                        && short_context
                        && job.resegmented.contains(&i)
                        && Self::single_edit(&candidates[0], &candidates[i]).is_none()
                        && score < scores[0] + cfg.switch_bias
                    {
                        continue;
                    }
                    // Use the fitted cost weight only to break competition between
                    // viable corrections. It must never veto the sole correction.
                    let score = if long_han {
                        let delta = job.cost(i)? - job.cost(0)?;
                        score - (Self::LONG_HAN_COST_WEIGHT - self.cfg.cost_weight) * delta
                    } else {
                        score
                    };
                    if contextual.is_some_and(|margin| margin < 0.0) {
                        // This proposal met the primary threshold, but the
                        // contextual comparison preferred keeping the text.
                        // Keep that verdict in competition with other edits.
                        let rank = f64::from(score);
                        if rank.is_finite() {
                            defended_baseline =
                                Some(defended_baseline.map_or(rank, |prev| prev.max(rank)));
                        }
                        continue;
                    }
                    // Both passes already account for the decoder prior.
                    // Compare their margins without adding the prior twice.
                    f64::from(contextual_score.map_or(score, |contextual| score.max(contextual)))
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
        let beats_baseline = |rank: f64| defended_baseline.is_none_or(|base| rank > base);
        let mut winner = best.filter(|&(_, rank)| beats_baseline(rank));
        let mut keep = winner.map_or_else(Vec::new, |(i, _)| {
            self.confident_words(context, job, i, scores, stale)
        });
        if !keep.is_empty() && !keep.contains(&true) {
            // Reuse the best independent edit when a joint edit is rejected.
            winner = independent.filter(|&(_, rank)| beats_baseline(rank));
            keep.clear();
        }
        let index = winner.map_or(0, |(i, _)| i);
        let contextual = if index == 0 {
            defended_baseline.is_some()
        } else {
            clause.iter().any(|&(i, margin)| i == index && margin > 0.0)
        };
        Some(Pick {
            index,
            keep,
            contextual,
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
                let start = job.ordinary_len();
                if (i >= start) != (index >= start) {
                    return None;
                }
                // A pruned variant needs the full joint check below.
                scores[i]
                    .is_finite()
                    .then(|| confident(scores[index], scores[i]))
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
            .score_insertion(context, job, &batch, stale)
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
        self.collect(job, stale, None)
    }

    pub fn run_traced(&mut self, job: &LlmJob) -> (LlmResult, RankingTrace) {
        let mut trace = RankingTrace::default();
        let result = self
            .collect(job, &|| false, Some(&mut trace))
            .unwrap_or_else(|| LlmResult::empty(job));
        (result, trace)
    }

    fn collect(
        &mut self,
        job: &LlmJob,
        stale: &dyn Fn() -> bool,
        trace: Option<&mut RankingTrace>,
    ) -> Option<LlmResult> {
        let merged: RefCell<Option<LlmResult>> = RefCell::new(None);
        self.work(job, stale, trace, &|res| {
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
            let mut cost_gap = f64::from(cost) - f64::from(base_cost);
            if job.resegmented.contains(&i) {
                // A competing segmentation can have a high dictionary cost
                // even when it explains an unchanged continuation better.
                // Compare its gap in the same units used for model fusion.
                cost_gap *= f64::from(self.cfg.cost_weight);
            }
            weight += (gap - cost_gap).exp();
            if weight > 1.0 {
                return false;
            }
        }
        Self::uniform_han(job)
    }

    fn rerank(
        &mut self,
        job: &LlmJob,
        stale: &dyn Fn() -> bool,
        mut trace: Option<&mut RankingTrace>,
    ) -> Option<Pick> {
        let scoring = self.scoring_context(&job.context);
        if self.skips_rerank(job) {
            if let Some(trace) = trace {
                trace.skipped_rerank = true;
            }
            if timing_enabled() {
                eprintln!("[ime-llm] rerank skipped");
            }
            return Some(Pick::whole(0));
        }
        let pick = self.pick(scoring, job, stale, trace.as_deref_mut())?;
        if let Some(trace) = trace {
            trace.first_pick = Some(pick.index);
        }
        if pick.contextual || !self.uses_local_rescore() || stale() {
            return Some(pick);
        }
        // Keep independent word checks and cursor-specific rescoring intact.
        if job.context.trim().is_empty()
            && job.right_context.is_empty()
            && let Some(index) = self.continuation_choice(job, pick.index, stale)
        {
            return Some(Pick::whole(index));
        }
        // The clause comparison below only handles single-character edits.
        let proposed = pick.index > 0;
        let index = if proposed {
            pick.index
        } else {
            match (1..job.ordinary_len())
                .find(|&i| Self::single_edit(&job.candidates[0], &job.candidates[i]).is_some())
            {
                Some(index) => index,
                None => return Some(pick),
            }
        };
        Some(match self.local_choice(job, index, proposed, stale) {
            Some(true) => Pick::whole(index),
            Some(false) => Pick::whole(0),
            None => pick,
        })
    }

    fn uses_local_rescore(&self) -> bool {
        let defaults = PredictorConfig::default();
        self.model.local_rescore()
            && self.calibration.is_none()
            && self.cfg.cost_weight == defaults.cost_weight
            && self.cfg.switch_bias == defaults.switch_bias
    }

    // A frequent prefix can win even when it predicts the rest of the input
    // poorly. Compare P(tail | prefix) with the same tokenizer and framing
    // for both alternatives. Each pair has its own common suffix boundary.
    fn continuation_choice(
        &mut self,
        job: &LlmJob,
        proposed: usize,
        stale: &dyn Fn() -> bool,
    ) -> Option<usize> {
        // Restrict this additional batch to a short, ambiguous opening.
        // uniform_han guarantees three UTF-8 bytes per syllable in every path.
        const HAN: usize = 3;
        const MAX_PREFIX: usize = 3;
        const MAX_SUFFIX: usize = 6;
        const MAX_RIVALS: usize = 2;
        let base = job.candidates.first()?;
        if stale() || base.len() < 4 * HAN || !Self::uniform_han(job) {
            return None;
        }
        let mut batch = Vec::new();
        let mut choices = Vec::new();
        for i in 1..job.ordinary_len() {
            if proposed != 0 && proposed != i {
                continue;
            }
            let gap = job.cost(i)? - job.cost(0)?;
            if !gap.is_finite() || gap.abs() > 5.0 || !job.split(i).is_empty() {
                continue;
            }
            let alt = &job.candidates[i];
            let mut changes = base
                .char_indices()
                .zip(alt.chars())
                .filter(|((_, a), b)| a != b);
            let Some(((start, _), _)) = changes.next() else {
                continue;
            };
            let last = changes.last().map_or(start, |((at, _), _)| at);
            if last == start && !job.resegmented.contains(&i) {
                continue;
            }
            // Include at least two characters on each side. A lone initial
            // character has a very different prior from a complete word.
            let end = (last + HAN).max(2 * HAN);
            if end > MAX_PREFIX * HAN || base.len() - end < 2 * HAN {
                continue;
            }
            let right = base.len().min(end + MAX_SUFFIX * HAN);
            for indent in ["", "　"] {
                for text in [base, alt] {
                    batch.push(format!("{indent}{}", &text[..right]));
                    batch.push(format!("{indent}{}", &text[..end]));
                }
            }
            choices.push((i, gap));
            if choices.len() == MAX_RIVALS {
                break;
            }
        }
        if choices.is_empty() || stale() {
            return None;
        }
        let scores = self.model.score_until(NEUTRAL_CONTEXT, &batch, stale)?;
        if scores.len() != batch.len() || stale() {
            return None;
        }
        // Orient the differences against the first pass winner, including
        // when a refinement asks about the same pair in reverse order.
        let sign = if proposed == 0 { 1.0 } else { -1.0 };
        let mut best = None;
        for ((index, gap), s) in choices.into_iter().zip(scores.as_chunks::<8>().0) {
            if !s.iter().all(|v| v.is_finite()) {
                continue;
            }
            let joint = ((s[2] - s[0]) + (s[6] - s[4])) * 0.5;
            let prior = ((s[3] - s[1]) + (s[7] - s[5])) * 0.5;
            let suffix = joint - prior;
            // Penalize a worse joint score, without counting a better one
            // twice. Ambiguous evidence leaves the first pass untouched.
            let evidence = sign * suffix + (joint * sign).min(0.0);
            let threshold = 1.5 + 0.35 * (sign * gap).max(0.0);
            // Only discount a demonstrably strong, conflicting prefix prior.
            if -sign * prior >= self.cfg.switch_bias && evidence > threshold {
                if best.is_some() {
                    return None;
                }
                best = Some(if proposed == 0 { index } else { 0 });
            }
        }
        best
    }

    // Compare a suffix in the whole clause and with only its adjacent
    // character. The difference measures what the decoder's word pairs
    // cannot see: support for the reading from farther back in the clause.
    fn clause_margins(&mut self, job: &LlmJob, stale: &dyn Fn() -> bool) -> Vec<(usize, f32)> {
        self.score_clause_margins(job, stale).unwrap_or_default()
    }

    fn score_clause_margins(
        &mut self,
        job: &LlmJob,
        stale: &dyn Fn() -> bool,
    ) -> Option<Vec<(usize, f32)>> {
        let base = job.candidates.first()?;
        if stale() || !job.right_context.is_empty() || !Self::uniform_han(job) {
            return None;
        }
        let (end_start, _) = base.char_indices().rev().nth(1)?;
        let (left, ending) = base.split_at(end_start);
        let preceding = job
            .context
            .rsplit(['。', '，', '！', '？', '；', '\n'])
            .next()?;
        let full_left = format!("{preceding}{left}");
        if full_left.chars().count() < 3 {
            return None;
        }
        let near = &full_left[tail_start(&full_left, 1)..];
        let far = &full_left[tail_start(&full_left, 8)..];
        let endings: Vec<_> = (1..job.ordinary_len())
            .filter_map(|i| {
                let alt = &job.candidates[i];
                let (at, _, _) = Self::single_edit(base, alt)?;
                let gap = job.cost(i)? - job.cost(0)?;
                (at == end_start && gap.is_finite() && gap.abs() <= 4.0 && job.split(i).is_empty())
                    .then(|| (i, gap, &alt[at..]))
            })
            .take(4)
            .collect();
        if endings.is_empty() {
            return None;
        }
        // Score each distinct shorter window. A four-character lead has
        // one neighboring window; longer leads can compare two.
        let far_len = far.chars().count();
        let shorter = [3, 4]
            .into_iter()
            .filter(|&len| len < far_len)
            .map(|len| &far[tail_start(far, len)..]);
        let contexts: Vec<_> = [far, near].into_iter().chain(shorter).collect();
        let batch: Vec<_> = std::iter::once(ending)
            .chain(endings.iter().map(|&(_, _, text)| text))
            .flat_map(|text| contexts.iter().map(move |prefix| format!("{prefix}{text}")))
            .collect();
        let scores = self.model.score_until("。", &batch, stale)?;
        if scores.len() != batch.len() || stale() {
            return None;
        }
        let mut rows = scores.chunks_exact(contexts.len());
        let baseline = rows.next()?;
        let mut margins = Vec::new();
        for (&(index, gap, _), row) in endings.iter().zip(rows) {
            if !row.iter().chain(baseline).all(|score| score.is_finite()) {
                continue;
            }
            let gain = |j| row[j] - baseline[j];
            // Evaluate the same pair in both directions when a refinement
            // presents the previous correction as the decoder baseline.
            let sign = if gain(1) > 0.0 { -1.0 } else { 1.0 };
            let near = sign * gain(1);
            let full = sign * gain(0);
            let support = match row.len() {
                // The two windows share a suffix. Let the full clause veto
                // a shorter view if its counterevidence outweighs the gain,
                // but don't subtract it again from the winning view.
                3 if full + sign * gain(2) > 0.0 => full.max(sign * gain(2)),
                // Two shorter views must agree.
                4 => full.max((sign * gain(2)).min(sign * gain(3))),
                _ => full,
            };
            let margin =
                support - near - self.cfg.cost_weight * (sign * gap) - self.cfg.switch_bias;
            if support > 0.0 && near < 0.0 && margin.is_finite() && margin > 0.0 {
                margins.push((index, sign * margin));
            }
        }
        Some(margins)
    }

    fn single_edit(base: &str, alt: &str) -> Option<(usize, char, char)> {
        if base.len() != alt.len() {
            return None;
        }
        let mut diff = base
            .char_indices()
            .zip(alt.chars())
            .filter(|((_, a), b)| a != b);
        let ((at, a), b) = diff.next()?;
        (diff.next().is_none() && [a, b].into_iter().all(|c| matches!(c, '一'..='鿿')))
            .then_some((at, a, b))
    }

    // Score a local substitution in its clause, independently of whether the
    // editor or the active composition supplied the neighbouring characters.
    fn local_choice(
        &mut self,
        job: &LlmJob,
        index: usize,
        proposed: bool,
        stale: &dyn Fn() -> bool,
    ) -> Option<bool> {
        let base = job.candidates.first()?;
        let alt = job.candidates.get(index)?;
        let (at, a, b) = Self::single_edit(base, alt)?;
        let gap = job.cost(index)? - job.cost(0)?;
        let clause = job
            .context
            .rsplit(['。', '，', '！', '？', '；', '\n'])
            .next()?;
        let reset = clause.len() < job.context.len();
        // Single-character insertions already get conditional suffix scoring.
        // Preserve names and spelling preferences inherited from earlier clauses.
        if base.len() <= a.len_utf8() || !gap.is_finite() {
            return None;
        }
        // The order of candidates can reverse during refinement. Check both
        // spellings for a repeated pair so the second pass sees the same evidence.
        if reset
            && clause.is_empty()
            && ![base, alt].iter().any(|text| {
                let mut chars = text[at..].chars();
                chars.nth(1).is_some()
                    && job
                        .context
                        .contains(&text[at..text.len() - chars.as_str().len()])
            })
        {
            return None;
        }
        let left = format!("{}{}", clause, &base[..at]);
        let right = format!("{}{}", &base[at + a.len_utf8()..], job.right_context);
        if left.is_empty() || right.is_empty() {
            return None;
        }
        let internal = at > 0 && !reset;
        let single_lead = !reset
            && job.right_context.is_empty()
            && left.chars().count() == 1
            && right.chars().count() >= 2;
        let short_lead = single_lead && !proposed;
        // Only a committed lead is fixed across alternative segmentations.
        // An internal lead can itself be part of the word being replaced.
        let boundary = single_lead && at == 0 && job.resegmented.contains(&index);
        let check_prefix = short_lead || boundary;
        // This contrast tests the prefix and the whole expression separately,
        // so let the final margin account for the cost of reopening the word.
        if gap > 4.0 && !reset && job.right_context.is_empty() && !short_lead {
            return None;
        }
        if internal
            && !proposed
            && !short_lead
            && (left.chars().count() < 2 || right.chars().count() < 3)
        {
            return None;
        }
        let left = &left[tail_start(&left, 8)..];
        let right: String = right.chars().take(8).collect();
        // With a substantive left context, discount the model's preference
        // for a frequent completion in isolation. Compare both framings in
        // the same batch so their common normalization cancels.
        let contrast =
            at == 0 && !reset && left.chars().nth(1).is_some() && job.right_context.is_empty();
        let insertion = at == 0 && !job.right_context.is_empty();
        let gain = if insertion || (!contrast && right.chars().count() == 1) {
            // At the insertion boundary the editor's left text is fixed.
            // Condition on it as for a one-character suffix. Generating
            // it again lets token merges with the first edited character
            // change the score of text the user has already committed.
            let texts = [a, b].map(|c| format!("{c}{right}"));
            let scores = LocalBatch::score(
                &mut self.clause_scores,
                &mut *self.model,
                job.ctx,
                &format!("。{left}"),
                texts.into(),
                stale,
            )?;
            let [x, y] = scores.as_slice() else {
                return None;
            };
            y - x
        } else {
            // Average sentence and indented paragraph starts in a single batch.
            // Neither framing token is ever returned to the application.
            let mut batch = Vec::with_capacity(if contrast || check_prefix { 8 } else { 4 });
            for prefix in [left, ""].into_iter().take(if contrast { 2 } else { 1 }) {
                for indent in ["", "　"] {
                    for c in [a, b] {
                        batch.push(format!("{indent}{prefix}{c}{right}"));
                    }
                }
            }
            if check_prefix {
                for indent in ["", "　"] {
                    for c in [a, b] {
                        batch.push(format!("{indent}{left}{c}"));
                    }
                }
            }
            let scores = LocalBatch::score(
                &mut self.clause_scores,
                &mut *self.model,
                job.ctx,
                "。",
                batch,
                stale,
            )?;
            let advantage = |s: &[f32]| ((s[1] - s[0]) + (s[3] - s[2])) * 0.5;
            let joint = advantage(&scores);
            if check_prefix {
                let prefix = advantage(&scores[4..]);
                if !prefix.is_finite() || !joint.is_finite() {
                    return None;
                }
                // An alternative that loses both the prefix and the decoder
                // vote must recover its cost from the complete clause.
                if boundary
                    && proposed
                    && prefix < 0.0
                    && gap > 0.0
                    && Self::fused(&self.cfg, job, joint, index) <= 0.0
                {
                    return Some(false);
                }
                // Refinement can swap the displayed and proposed candidates.
                // Orient every margin toward the rival of the first-pass winner.
                let sign = if proposed { -1.0 } else { 1.0 };
                let bias = self.cfg.switch_bias;
                if boundary
                    && gap.abs() <= bias
                    && sign * prefix > bias
                    && sign * (prefix - joint) > bias
                {
                    // A joint score includes the likelihood of generating the
                    // lead itself. Condition on it instead and check whether
                    // the next character and the full suffix sustain the edit.
                    let next = right.chars().next()?;
                    let batch = [
                        format!("{a}{next}"),
                        format!("{b}{next}"),
                        format!("{a}{right}"),
                        format!("{b}{right}"),
                    ];
                    let scoped = LocalBatch::score(
                        &mut self.conditional_scores,
                        &mut *self.model,
                        job.ctx,
                        &format!("。{left}"),
                        batch.into(),
                        stale,
                    )?;
                    if let [x, y, u, v] = scoped.as_slice()
                        && scoped.iter().all(|s| s.is_finite())
                        && !stale()
                    {
                        let adjacent = sign * (y - x);
                        let full = sign * (v - u);
                        let cost = self.cfg.cost_weight * (sign * gap).max(0.0);
                        if adjacent > 0.0
                            && full > -bias
                            && sign * prefix + adjacent + full > bias + cost
                        {
                            return Some(!proposed);
                        }
                    }
                }
                // An internal lead may itself be absorbed by the alternative.
                // Require the suffix to support reopening a cheaper segmentation.
                if short_lead
                    && internal
                    && gap > 0.0
                    && job.resegmented.contains(&index)
                    && joint <= prefix
                {
                    return None;
                }
                if short_lead && (prefix <= 0.0 || joint < prefix - bias) {
                    return None;
                }
            }
            if contrast {
                joint - 0.5 * advantage(&scores[4..]).max(0.0)
            } else {
                joint
            }
        };
        let margin = if short_lead {
            gain - 0.75 - 0.25 * gap.max(0.0)
        } else if !proposed
            && at == 0
            && job.right_context.is_empty()
            && (contrast || reset)
            && (left.chars().count() <= 2 || right.chars().count() <= 2)
        {
            // With little evidence on one side, require the normal switch
            // margin to overrule both the decoder and the primary ranking.
            // A prefix contrast already discounts common completions.
            let weight = if contrast {
                0.5 * self.cfg.cost_weight
            } else {
                self.cfg.cost_weight
            };
            gain - self.cfg.switch_bias - weight * gap.max(0.0)
        } else if internal {
            Self::fused(&self.cfg, job, gain, index)
        } else {
            gain - 0.25 - 0.20 * gap.max(0.0)
        };
        margin.is_finite().then_some(margin > 0.0)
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
        let ghost = best
            .or(job.shown.index())
            .and_then(|i| job.candidates.get(i))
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

    fn reads_as_english(&mut self, job: &LlmJob, stale: &dyn Fn() -> bool) -> bool {
        // Clear of every Chinese sentence tried; English ones mostly score higher.
        const MARGIN: f32 = 0.5;
        let Some(reading) = &job.reading else {
            return false;
        };
        let context = self.scoring_context(&job.context);
        let both = [reading.chinese.clone(), reading.english.clone()];
        let scores = self.model.score_until(context, &both, stale);
        !stale() && scores.is_some_and(|s| s.len() == 2 && s[1] - s[0] > MARGIN)
    }

    fn work(
        &mut self,
        job: &LlmJob,
        stale: &dyn Fn() -> bool,
        trace: Option<&mut RankingTrace>,
        send: &dyn Fn(LlmResult) -> bool,
    ) {
        if stale() {
            return;
        }
        if job.is_priming() {
            self.prime(&job.context, stale);
            return;
        }
        if job.reading.is_some() && timed("reading", || self.reads_as_english(job, stale)) {
            send(LlmResult {
                english: true,
                ..LlmResult::empty(job)
            });
            return;
        }
        let pick = timed("rerank", || self.rerank(job, stale, trace));
        if stale() {
            return;
        }
        let partial = pick.as_ref().is_some_and(|p| p.keep.contains(&false));
        // Confirming the baseline takes back an earlier correction.
        let best = pick
            .as_ref()
            .map(|p| p.index)
            .filter(|&i| i > 0 || job.shown != ime_core::llm::ShownCandidate::Unreviewed);
        let shown = job.shown.index();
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
        if best.is_none_or(|best| Some(best) == shown && !partial)
            && self.wants_ghost(job)
            && let Some(hint) = &job.completion
            && let Some(shown) = shown.and_then(|i| job.candidates.get(i))
            && timed("completion", || {
                self.confirms_completion(&job.context, shown, hint)
            })
        {
            if !stale() && (best.is_none() || send(result(best, None))) {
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

#[cfg(test)]
mod tests;
