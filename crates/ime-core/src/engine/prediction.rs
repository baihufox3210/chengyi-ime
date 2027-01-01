use super::*;
use crate::llm::Reading;

const EN_LLM_VARIANTS: usize = 6;
const LLM_TOKEN_BUDGET: usize = 64;
const EN_VARIANTS_PER_WORD: usize = 3;
const REVERTS_TO_BLOCK: u32 = 2;
const WORD_KEYS_PER_SYLLABLE: f32 = 3.0;
const WORD_ATTENTION: f32 = 0.5;
const WORD_TAIL_SEGMENTS: usize = 3;

/// Select a dictionary edge given the editor context and the path walked so far.
pub type EdgeSelector<'a> = dyn FnMut(&str, &str, &[String]) -> Option<usize> + 'a;

/// Rank legal outgoing edges, best first. The walk uses up to three distinct choices.
pub type EdgeRanker<'a> = dyn FnMut(&str, &str, &[String]) -> Vec<usize> + 'a;

/// One row per (path prefix, legal edges) pair, in request order.
pub type EdgeBatchRanker<'a> =
    dyn FnMut(&str, &[(&str, &[String])], &dyn Fn() -> bool) -> Vec<Vec<usize>> + 'a;

pub struct LlmPreparation {
    request: LlmRequest,
    current: Weak<()>,
    state: CtxState,
    lex: Arc<dyn Lexicon>,
    en: Arc<EnglishLexicon>,
    max_candidates: usize,
    ambiguous_tail: bool,
    completion: Option<f32>,
}

pub struct PreparedLlm {
    job: LlmJob,
    alts: Vec<Option<Vec<WordEdit>>>,
    base: Option<Vec<Segment>>,
    reading: Option<(Range<usize>, String, String)>,
    current: Weak<()>,
}

impl LlmPreparation {
    pub fn prepare(self) -> PreparedLlm {
        self.build(false, None)
            .expect("uncancelled candidate preparation")
    }

    /// Prepare on a background thread until the engine invalidates this snapshot.
    pub fn prepare_if_current(self) -> Option<PreparedLlm> {
        self.build(true, None)
    }

    pub fn prepare_guided(self, selector: &mut EdgeSelector<'_>) -> Option<PreparedLlm> {
        self.prepare_ranked(&mut |ctx, prefix, edges| {
            selector(ctx, prefix, edges).into_iter().collect()
        })
    }

    pub fn prepare_ranked(self, selector: &mut EdgeRanker<'_>) -> Option<PreparedLlm> {
        self.prepare_batched(&mut |ctx, requests, stale| {
            requests
                .iter()
                .take_while(|_| !stale())
                .map(|&(path, edges)| selector(ctx, path, edges))
                .collect()
        })
    }

    pub fn prepare_batched(self, selector: &mut EdgeBatchRanker<'_>) -> Option<PreparedLlm> {
        self.build(true, Some(selector))
    }

    fn build(
        mut self,
        cancellable: bool,
        selector: Option<&mut EdgeBatchRanker<'_>>,
    ) -> Option<PreparedLlm> {
        let stale = || cancellable && self.current.strong_count() == 0;
        if stale() {
            return None;
        }
        // Completions extend the text on screen, so look them up first.
        let completion = self
            .completion
            .filter(|_| self.request.prediction)
            .and_then(|min| Engine::word_completion(&self.state, &*self.lex, min));
        let recent = Arc::clone(&self.state.recent);
        let lex = recent.over_with_pronoun(&*self.lex, self.state.pronoun_hint);
        let shown = (self.max_candidates > 1)
            .then(|| Engine::set_aside_corrections(&mut self.state, &lex, &self.en))
            .flatten();
        let mut job = Engine::make_job(
            self.request.ctx,
            &mut self.state,
            shown.as_deref(),
            &lex,
            &self.en,
            self.max_candidates,
            self.ambiguous_tail,
            selector,
            &stale,
        )?;
        job.want_prediction = self.request.prediction && job.want_prediction;
        if job.want_prediction {
            job.completion = completion;
        }
        if stale() {
            return None;
        }
        Some(PreparedLlm {
            job,
            alts: self.state.job_alts,
            base: shown.map(|_| self.state.segments),
            reading: self.state.job_reading,
            current: self.current,
        })
    }
}

impl Engine {
    pub(super) fn refresh(&mut self, ctx: CtxId, recompute: bool) -> Vec<Action> {
        let s = self.ctxs.get_mut(&ctx).unwrap();
        // Only an append with the same completed spans can reuse the review.
        let reviewed = s.reviewed_end.filter(|_| !recompute && s.cand.is_none());
        s.invalidate_prediction(self.tick);
        s.reviewed_end = reviewed;
        if recompute {
            Self::recompute(s, &*self.keymap, &*self.lex, &self.en, &self.cfg.costs);
        }
        if self.cfg.ghost_chars > 0 {
            Self::offer_word_ghost(s, &self.en);
        }
        if s.record() && !s.raw.is_empty() && s.cand.is_none() {
            let wants_prediction = Self::wants_prediction(s);
            if wants_prediction && self.cfg.ghost_chars > 0 {
                let history = self.cfg.enable_llm.then_some(&*self.phrases);
                s.ghost =
                    Self::phrase_prediction(s, &self.plugin_phrases, history, self.cfg.ghost_chars);
                s.local_ghost = s.ghost.is_some();
                s.ghost_breaks.clear();
            }
            if self.cfg.enable_llm && s.reviewed_end.is_none() {
                self.effects.push(Effect::PrepareLlm(LlmRequest {
                    ctx,
                    generation: s.generation,
                    prediction: wants_prediction && s.ghost.is_none(),
                    completion: true,
                    completed_right: wants_prediction
                        && self.cfg.max_llm_candidates > 1
                        && !s.context.right().is_empty(),
                }));
            }
        }
        self.render(ctx)
    }

    fn phrase_prediction(
        s: &CtxState,
        plugins: &PhraseBook,
        history: Option<&PhraseBook>,
        limit: usize,
    ) -> Option<String> {
        let history = history.filter(|book| !book.is_empty());
        if plugins.is_empty() && history.is_none() {
            return None;
        }
        let typed = format!("{}{}", s.context.text(), s.text());
        plugins
            .predict_authored(&typed, limit)
            .or_else(|| history?.predict_limited(&typed, limit))
    }

    /// Offers the rest of the English word at the end of the composition.
    fn offer_word_ghost(s: &mut CtxState, en: &EnglishLexicon) {
        if !s.at_end() || s.cand.is_some() {
            return;
        }
        let Some(rest) = s
            .segments
            .last()
            .filter(|g| g.kind == SegKind::En && !g.locked)
            .and_then(|g| english::completion(&g.text, en))
        else {
            return;
        };
        s.ghost = Some(rest);
        s.ghost_breaks.clear();
        s.local_ghost = true;
        s.word_ghost = true;
    }

    fn can_apply_llm(enabled: bool, s: &CtxState, generation: u64) -> bool {
        enabled && generation == s.generation && s.record() && !s.raw.is_empty() && s.cand.is_none()
    }

    pub fn snapshot_llm(&self, request: LlmRequest) -> Option<LlmPreparation> {
        let s = self.ctxs.get(&request.ctx)?;
        if !Self::can_apply_llm(self.cfg.enable_llm, s, request.generation) {
            return None;
        }
        let mut decoder = Decoder::new(s.decoder.config().clone());
        decoder.set_lead(s.decoder.lead());
        Some(LlmPreparation {
            // Preserve the completed-input debounce even when ghosts are disabled.
            request: LlmRequest {
                prediction: request.prediction && self.cfg.ghost_chars > 0,
                ..request
            },
            current: s.preparation_token(),
            state: CtxState {
                caps: s.caps,
                auto_casing: s.auto_casing,
                auto_correct: s.auto_correct,
                raw: s.raw.clone(),
                cursor: s.cursor,
                spans: s.spans.clone(),
                overrides: s.overrides.clone(),
                picks: s.picks.clone(),
                segments: s.segments.clone(),
                agreements: s.agreements.clone(),
                generation: s.generation,
                refined: s.refined,
                context: s.context.clone(),
                pronoun_hint: s.pronoun_hint,
                recent: Arc::clone(&s.recent),
                decoder,
                ..CtxState::default()
            },
            lex: Arc::clone(&self.lex),
            en: Arc::clone(&self.en),
            max_candidates: self.cfg.max_llm_candidates,
            ambiguous_tail: s
                .segments
                .last()
                .is_some_and(|g| g.kind == SegKind::En && !g.locked)
                && Self::reviewed_prefix(s, &*self.keymap).is_some(),
            completion: self.cfg.word_completion.filter(|_| request.completion),
        })
    }

    pub fn install_llm(&mut self, prepared: PreparedLlm) -> Option<LlmJob> {
        let s = self.ctxs.get_mut(&prepared.job.ctx)?;
        if prepared.current.strong_count() == 0
            || !Self::can_apply_llm(self.cfg.enable_llm, s, prepared.job.generation)
        {
            return None;
        }
        s.job_alts = prepared.alts;
        s.job_base = prepared.base;
        s.job_reading = prepared.reading;
        Some(prepared.job)
    }

    fn word_completion(s: &CtxState, lex: &dyn Lexicon, min_conf: f32) -> Option<CompletionHint> {
        if !s.at_end() {
            return None;
        }
        (1..=WORD_TAIL_SEGMENTS.min(s.segments.len()))
            .filter_map(|k| {
                let tail = &s.segments[s.segments.len() - k..];
                if tail.iter().any(|g| g.kind != SegKind::Zh) {
                    return None;
                }
                let syls: Vec<_> = tail
                    .iter()
                    .flat_map(|g| g.syllables.iter().copied())
                    .collect();
                let shown: String = tail.iter().map(|g| s.seg_text(g)).collect();
                if syls.is_empty() || shown.chars().count() != syls.len() {
                    return None;
                }
                let before: String = s.context.text().to_string()
                    + &s.segments[..s.segments.len() - k]
                        .iter()
                        .map(|g| s.seg_text(g))
                        .collect::<String>();
                let best = lex
                    .completions(&syls, &before, 8)
                    .into_iter()
                    .find(|c| c.text.starts_with(&shown))?;
                let saved = best.extra as f32 * WORD_KEYS_PER_SYLLABLE - 1.0;
                (best.conf >= min_conf && best.conf * saved > WORD_ATTENTION).then(|| {
                    (
                        best.conf,
                        best.text.chars().skip(syls.len()).collect::<String>(),
                    )
                })
            })
            .max_by(|a, b| a.0.total_cmp(&b.0))
            .map(|(conf, rest)| CompletionHint { rest, conf })
    }

    pub(super) fn is_han(c: char) -> bool {
        matches!(c, '\u{3400}'..='\u{9fff}' | '\u{f900}'..='\u{faff}')
    }

    fn wants_prediction(s: &CtxState) -> bool {
        s.at_end()
            && s.segments.last().is_some_and(|g| {
                !g.pending && s.seg_text(g).chars().last().is_some_and(Self::is_han)
            })
    }

    /// An earlier correction was judged without the keys typed since. Take
    /// it back so the decoder reads the current input with every boundary
    /// open, and return what is on screen for the result to replace. Later
    /// refinement rounds build on the corrections from the same keys.
    fn set_aside_corrections(
        s: &mut CtxState,
        lex: &dyn Lexicon,
        en: &EnglishLexicon,
    ) -> Option<Vec<Segment>> {
        if s.refined > 0 || !s.overrides.values().any(Override::is_tentative) {
            return None;
        }
        s.overrides.retain(|_, o| !o.is_tentative());
        let shown = std::mem::take(&mut s.segments);
        let spans = std::mem::take(&mut s.spans);
        Self::resegment(s, &spans, lex, en);
        s.spans = spans;
        Some(shown)
    }

    fn word_diffs<'a>(s: &CtxState, base: &[Segment], alts: &'a [WordEdit]) -> Vec<&'a WordEdit> {
        alts.iter()
            .filter(|(r, t)| !base.iter().any(|g| g.raw == *r && g.text == *t))
            .filter(|(r, _)| {
                !s.overrides
                    .iter()
                    .any(|(&(b, e), o)| o.locked && overlaps(&(b..e), r))
            })
            .collect()
    }

    fn diff_units(base: &[Segment], diffs: &[&WordEdit]) -> (Vec<usize>, usize) {
        // A decoder path and the displayed segments are both ordered and disjoint
        // within each list. Adjacent edits are linked iff one segment spans both.
        debug_assert!(diffs.windows(2).all(|w| w[0].0.end <= w[1].0.start));
        let mut units = Vec::with_capacity(diffs.len());
        let mut segments = base;
        let mut prev_end = 0;
        let mut count = 0;
        for (range, _) in diffs {
            while segments.first().is_some_and(|g| g.raw.end < prev_end) {
                segments = &segments[1..];
            }
            let linked = segments
                .first()
                .is_some_and(|g| g.raw.start < prev_end && range.start < g.raw.end);
            if !linked {
                count += 1;
            }
            units.push(count - 1);
            prev_end = range.end;
        }
        (units, count)
    }

    fn apply_diffs(
        s: &CtxState,
        parts: &[Cow<'_, str>],
        diffs: &[&WordEdit],
        units: &[usize],
        reverted: Option<usize>,
    ) -> String {
        let mut out = String::new();
        let mut first = 0;
        for (g, part) in s.segments.iter().zip(parts) {
            while first < diffs.len() && diffs[first].0.end <= g.raw.start {
                first += 1;
            }
            let mut replaced = false;
            for i in first..diffs.len() {
                let (range, text) = diffs[i];
                if range.start >= g.raw.end {
                    break;
                }
                if Some(units[i]) == reverted {
                    continue;
                }
                replaced = true;
                // Later segments covered by the same edit contribute no text.
                if range.start >= g.raw.start {
                    out.push_str(text);
                }
            }
            if !replaced {
                out.push_str(part);
            }
        }
        out
    }

    fn split_variants(
        s: &CtxState,
        parts: &[Cow<'_, str>],
        diffs: &[&WordEdit],
        full: &str,
    ) -> Vec<String> {
        if diffs.len() < 2 {
            return Vec::new();
        }
        let (units, count) = Self::diff_units(&s.segments, diffs);
        if count < 2 || Self::apply_diffs(s, parts, diffs, &units, None) != full {
            return Vec::new();
        }
        (0..count)
            .map(|u| Self::apply_diffs(s, parts, diffs, &units, Some(u)))
            .collect()
    }

    #[allow(clippy::too_many_arguments)]
    fn make_job(
        ctx: CtxId,
        s: &mut CtxState,
        shown: Option<&[Segment]>,
        lex: &dyn Lexicon,
        en: &EnglishLexicon,
        max: usize,
        ambiguous_tail: bool,
        selector: Option<&mut EdgeBatchRanker<'_>>,
        stale: &dyn Fn() -> bool,
    ) -> Option<LlmJob> {
        let parts: Vec<_> = s.segments.iter().map(|g| s.seg_text(g)).collect();
        let mut candidates = vec![parts.concat()];
        let mut costs = vec![None];
        let mut job_alts = vec![None];
        let mut splits = vec![Vec::new()];
        let mut guided_start = None;
        let mut resegmented = Vec::new();
        let shown_text = shown.map(|segs| segs.iter().map(|g| s.seg_text(g)).collect::<String>());
        if max > 1 {
            costs[0] = Some(0.0);
            // Joint search budgets live token paths, not the sum of all
            // overlapping suffixes. Keep the old bound for editor suffixes
            // and mixed text, which still use exhaustive scoring.
            let joint = s.context.right().is_empty() && candidates[0].chars().all(Self::is_han);
            let mut spent = 0;
            let walked = if joint && let Some(select) = selector {
                guided_walk(s, lex, select, stale)?
            } else {
                Vec::new()
            };
            let edits = window_edits(s, lex, &candidates[0], &parts, &walked, stale)?;
            for e in edits {
                if candidates.len() >= max {
                    break;
                }
                if stale() {
                    return None;
                }
                if !joint {
                    let shared = e
                        .text
                        .chars()
                        .zip(candidates[0].chars())
                        .take_while(|(a, b)| a == b)
                        .count();
                    let cost = e.text.chars().count() - shared;
                    if spent + cost > LLM_TOKEN_BUDGET {
                        continue;
                    }
                    spent += cost;
                }
                if e.extra {
                    guided_start.get_or_insert(candidates.len());
                }
                // Each window rejoins the baseline at its outer edges. Any
                // different range inside it therefore changes a word boundary.
                if e.alts
                    .iter()
                    .any(|(range, _)| !s.segments.iter().any(|g| g.raw == *range))
                {
                    resegmented.push(candidates.len());
                }
                splits.push(Self::split_variants(
                    s,
                    &parts,
                    &Self::word_diffs(s, &s.segments, &e.alts),
                    &e.text,
                ));
                candidates.push(e.text);
                costs.push(Some(e.delta).filter(|d| d.is_finite()));
                job_alts.push(Some(e.alts));
            }
            let mut added = 0;
            'words: for (i, g) in s.segments.iter().enumerate().rev() {
                if candidates.len() >= max {
                    break;
                }
                if stale() {
                    return None;
                }
                let word = !g.text.is_empty()
                    && g.text.chars().all(|c| c.is_ascii_alphabetic() || c == '\'');
                if g.kind != SegKind::En
                    || !word
                    || g.locked
                    || g.auto_corrected
                    || g.raw.end >= s.raw.len()
                {
                    continue;
                }
                for alt in english::contextual(&g.text, en, EN_VARIANTS_PER_WORD) {
                    let text: String = parts[..i]
                        .iter()
                        .map(Cow::as_ref)
                        .chain(std::iter::once(alt.as_str()))
                        .chain(parts[i + 1..].iter().map(Cow::as_ref))
                        .collect();
                    if candidates.contains(&text) {
                        continue;
                    }
                    candidates.push(text);
                    costs.push(None);
                    splits.push(Vec::new());
                    job_alts.push(Some(vec![(g.raw.clone(), alt)]));
                    added += 1;
                    if added >= EN_LLM_VARIANTS || candidates.len() >= max {
                        break 'words;
                    }
                }
            }
        }
        // The screen never adds a candidate of its own. Someone who types
        // faster than the model would not get it scored.
        use crate::llm::ShownCandidate;
        let shown = shown_text.map_or(ShownCandidate::Unreviewed, |text| {
            candidates
                .iter()
                .position(|c| *c == text)
                .map_or(ShownCandidate::Missing, ShownCandidate::Ranked)
        });
        s.job_alts = job_alts;
        // A fast typist may reach the ambiguous ASCII suffix before the
        // first answer. Score the same completed prefix in either order.
        let pending = if ambiguous_tail {
            1
        } else {
            s.segments.iter().rev().take_while(|g| g.pending).count()
        };
        let typing = parts[parts.len() - pending..].concat();
        if !typing.is_empty() {
            for c in candidates.iter_mut().chain(splits.iter_mut().flatten()) {
                if let Some(head) = c.strip_suffix(typing.as_str()) {
                    c.truncate(head.len());
                }
            }
        }

        let reading = Self::name_reading(s).map(|(keys, zh, en, name)| {
            s.job_reading = Some((keys, name.clone().0, name.1));
            Reading {
                chinese: zh,
                english: en,
            }
        });
        Some(LlmJob {
            ctx,
            generation: s.generation,
            context: s.context.text().to_string(),
            // A pending keystroke lies between the scored text and the suffix.
            right_context: if typing.is_empty() && candidates.len() > 1 {
                s.context.right().to_owned()
            } else {
                String::new()
            },
            candidates,
            shown,
            costs,
            resegmented,
            guided_start: guided_start.and_then(std::num::NonZeroUsize::new),
            splits,
            want_prediction: Self::wants_prediction(s),
            completion: None,
            reading,
        })
    }

    /// The last lone syllable whose keys also spell a name, with the text
    /// as it reads now and with the name instead.
    #[allow(clippy::type_complexity)]
    fn name_reading(s: &CtxState) -> Option<(Range<usize>, String, String, (String, String))> {
        if !s.auto_correct {
            return None;
        }
        let last = s.segments.len().checked_sub(1)?;
        let (i, name) = s.segments.iter().enumerate().rev().find_map(|(i, g)| {
            let keys = &s.raw[g.raw.clone()];
            let letters: String = keys.iter().map(|k| k.ch).filter(|&c| c != ' ').collect();
            let usable = g.kind == SegKind::Zh
                && g.syllables.len() == 1
                && !g.locked
                && !g.auto_corrected
                && !(i == last && g.pending)
                && keys.iter().all(|k| k.hint == LangHint::Auto);
            (usable && english::is_term(&letters)).then(|| {
                let name = english::spelling(&letters).filter(|_| s.auto_casing);
                (i, name.map_or(letters, str::to_string))
            })
        })?;
        // Nothing to judge the name by.
        if i == 0 && s.context.text().trim().is_empty() {
            return None;
        }
        let text = |segs: &[Segment]| {
            let mut out = String::new();
            for (g, gap) in segs.iter().zip(s.gaps(segs, true)) {
                if gap {
                    out.push(' ');
                }
                out.push_str(&s.seg_text(g));
            }
            out
        };
        let mut segs = s.segments.clone();
        let zh = s.seg_text(&segs[i]).into_owned();
        let chinese = text(&segs);
        segs[i].kind = SegKind::En;
        segs[i].text = name.clone();
        Some((s.segments[i].raw.clone(), chinese, text(&segs), (zh, name)))
    }

    fn selected_edits(
        s: &CtxState,
        base: &[Segment],
        chosen: &[WordEdit],
        keep: &[bool],
    ) -> Vec<WordEdit> {
        let diffs = Self::word_diffs(s, base, chosen);
        if !keep.is_empty() {
            let (units, count) = Self::diff_units(base, &diffs);
            if keep.len() == count {
                return diffs
                    .into_iter()
                    .zip(units)
                    .filter_map(|(edit, unit)| keep[unit].then_some(edit))
                    .cloned()
                    .collect();
            }
        }
        diffs.into_iter().cloned().collect()
    }

    /// Reads the syllable the model chose as the English name it also spells.
    fn apply_reading(&mut self, ctx: CtxId) -> Option<Vec<Action>> {
        let s = self.ctxs.get_mut(&ctx)?;
        let (keys, zh, name) = s.job_reading.take()?;
        if !s.auto_correct
            || self
                .reverted
                .get(&(zh.clone(), name.clone()))
                .is_some_and(|&n| n >= REVERTS_TO_BLOCK)
        {
            return None;
        }
        for k in s.raw.get_mut(keys.clone())? {
            if k.ch != ' ' {
                k.hint = LangHint::En;
            }
        }
        s.clear_overlapping(&keys, false);
        s.last_auto = None;
        s.last_reading = Some((keys, zh, name));
        Some(self.refresh(ctx, true))
    }

    pub fn apply_llm(&mut self, res: LlmResult) -> Option<Vec<Action>> {
        let s = self.ctxs.get_mut(&res.ctx)?;
        if !Self::can_apply_llm(self.cfg.enable_llm, s, res.generation) {
            return None;
        }
        if res.english {
            return self.apply_reading(res.ctx);
        }
        let s = self.ctxs.get_mut(&res.ctx)?;
        s.reviewed_end = Self::reviewed_prefix(s, &*self.keymap);
        let (mut changed, mut edited, mut visible, mut corrected) = (false, false, false, false);
        let mut unchanged = Vec::new();
        let reviewed = res.best.and_then(|_| s.job_base.take());
        if let Some(chosen) = res
            .best
            .filter(|&b| b > 0 || reviewed.is_some())
            .and_then(|b| s.job_alts.get(b))
        {
            let base = reviewed.as_deref().unwrap_or(&s.segments);
            let chosen = chosen.as_deref().unwrap_or_default();
            let diffs = Self::selected_edits(s, base, chosen, &res.keep);
            let replaced = |g: &&Segment| diffs.iter().any(|(r, _)| overlaps(&g.raw, r));
            if !diffs.is_empty() {
                unchanged = characters(base, &s.spans)
                    .into_iter()
                    .filter(|(raw, c)| {
                        Self::is_han(*c)
                            && !diffs.iter().any(|(edit, _)| overlaps(edit, raw))
                            && !base.iter().any(|g| g.pending && overlaps(&g.raw, raw))
                    })
                    .map(|(raw, c)| Lock {
                        raw,
                        text: c.to_string(),
                    })
                    .collect();
            }
            if !self.reverted.is_empty() && !diffs.is_empty() {
                let before: String = base
                    .iter()
                    .filter(replaced)
                    .map(|g| g.text.as_str())
                    .collect();
                let after: String = diffs.iter().map(|(_, t)| t.as_str()).collect();
                if self
                    .reverted
                    .get(&(before, after))
                    .is_some_and(|&n| n >= REVERTS_TO_BLOCK)
                {
                    s.generation += 1;
                    s.job_alts.clear();
                    return None;
                }
            }
            // Undo restores the text on screen, which an earlier correction
            // may have changed from the baseline.
            let mut target: Vec<WordEdit> = base
                .iter()
                .filter(|g| !replaced(g))
                .map(|g| (g.raw.clone(), g.text.clone()))
                .chain(diffs.iter().cloned())
                .collect();
            target.sort_by_key(|(r, _)| r.start);
            let original: Vec<WordEdit> = s
                .segments
                .iter()
                .map(|g| (g.raw.clone(), g.text.clone()))
                .filter(|g| !target.contains(g))
                .collect();
            target.retain(|(r, t)| !s.segments.iter().any(|g| g.raw == *r && g.text == *t));
            edited = !target.is_empty();
            corrected = !diffs.is_empty();
            let joined = |words: &[WordEdit]| -> String {
                words.iter().map(|(_, text)| text.as_str()).collect()
            };
            visible = joined(&original) != joined(&target);
            if reviewed.is_some() {
                s.overrides.retain(|_, o| !o.is_tentative());
                s.job_alts.clear();
            }
            for (r, text) in diffs {
                s.clear_overlapping(&r, true);
                s.overrides.insert(
                    (r.start, r.end),
                    Override {
                        text,
                        locked: false,
                        auto: true,
                    },
                );
            }
            if visible {
                let mut edit = AutoEdit {
                    added: target,
                    original,
                };
                if s.refined > 0
                    && let Some(prev) = s.last_auto.take()
                {
                    edit.original
                        .retain(|(r, _)| !prev.added.iter().any(|(a, _)| overlaps(a, r)));
                    edit.original.extend(prev.original);
                    edit.original.sort_by_key(|(r, _)| r.start);
                    let replaced =
                        |r: &Range<usize>| edit.added.iter().any(|(a, _)| overlaps(a, r));
                    let earlier: Vec<_> = prev
                        .added
                        .into_iter()
                        .filter(|(r, _)| !replaced(r))
                        .collect();
                    edit.added.extend(earlier);
                    edit.added.sort_by_key(|(r, _)| r.start);
                }
                s.last_auto = Some(edit);
                changed = true;
            }
        }
        if edited || reviewed.is_some() {
            let before = std::mem::take(&mut s.segments);
            // The model scored a complete composition. Reuse the current
            // spans and spellings so rediscovering word boundaries cannot
            // change an unedited character before the user sees the result.
            let recent = Arc::clone(&s.recent);
            let lex = recent.over_with_pronoun(&*self.lex, s.pronoun_hint);
            let spans = std::mem::take(&mut s.spans);
            Self::resegment_with_picks(s, &spans, &lex, &self.en, unchanged);
            s.spans = spans;
            changed |= before != s.segments;
        }
        if visible {
            s.ghost = if self.cfg.ghost_chars > 0 && Self::wants_prediction(s) {
                Self::phrase_prediction(
                    s,
                    &self.plugin_phrases,
                    Some(&self.phrases),
                    self.cfg.ghost_chars,
                )
            } else {
                None
            };
            s.ghost_breaks.clear();
            s.local_ghost = s.ghost.is_some();
            s.word_ghost = false;
            if self.cfg.ghost_chars > 0 {
                Self::offer_word_ghost(s, &self.en);
            }
        }
        // The worker may deliver the correction and continuation separately.
        if self.cfg.ghost_chars > 0
            && !s.local_ghost
            && s.at_end()
            && let Some(mut ghost) = res.ghost
        {
            let original_len = ghost.len();
            ghost.retain(|c| !c.is_control());
            if !ghost.is_empty() {
                s.ghost_breaks = if ghost.len() == original_len {
                    res.ghost_breaks
                } else {
                    Vec::new()
                };
                s.ghost = Some(ghost);
                changed = true;
            }
        }
        // A correction that held up can still unlock another one nearby. The
        // running job already predicts what follows text that did not change.
        if corrected && s.refined < REFINE_ROUNDS {
            s.job_alts.clear();
            s.refined += 1;
            self.effects.push(Effect::PrepareLlm(LlmRequest {
                ctx: res.ctx,
                generation: s.generation,
                prediction: visible && !s.local_ghost,
                completion: false,
                completed_right: false,
            }));
        }
        changed.then(|| self.render(res.ctx))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn edits_linked_across_word_boundaries_revert_together() {
        let mut state = CtxState::default();
        for start in [0, 2, 4, 6] {
            state.segments.push(Segment {
                raw: start..start + 2,
                kind: SegKind::Zh,
                text: String::new(),
                syllables: vec![],
                alternatives: vec![],
                locked: false,
                pending: false,
                auto_corrected: false,
            });
        }
        let parts = ["甲乙", "丙丁", "戊己", "庚辛"].map(Cow::Borrowed);
        let edits: [WordEdit; 4] = [
            (0..1, "A".into()),
            (1..5, "B".into()),
            (5..6, "C".into()),
            (6..8, "D".into()),
        ];
        let diffs = edits.each_ref();
        let (units, count) = Engine::diff_units(&state.segments, &diffs);
        assert_eq!(count, 2);
        assert_eq!(units, [0, 0, 0, 1]);
        assert_eq!(
            Engine::split_variants(&state, &parts, &diffs, "ABCD"),
            ["甲乙丙丁戊己D", "ABC庚辛"]
        );
    }
}
