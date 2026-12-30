use crate::abbrev::AbbrevTable;
use crate::context::ContextBuffer;
use crate::decoder::{
    Before, Candidate, Constraints, DecodeConfig, Decoder, Lock, SegKind, Segment,
};
use crate::english;
use crate::grammar::{Agreement, characters, preference};
use crate::keymap::{Keymap, can_start_preedit};
use crate::lexicon::{EnglishLexicon, Lexicon, bigram_after, bigram_before};
use crate::llm::{CompletionHint, LlmJob, LlmResult};
use crate::palette::{GRID_COLUMNS, GRID_PAGE_SIZE, SymbolPalettes};
use crate::phrases::PhraseBook;
use crate::privacy;
use crate::punct;
use crate::recent::Recent;
use crate::segment::{Costs, Span, SpanKind, segment_with_pins};
use crate::{LangHint, RawKey};
use ime_protocol::{
    Action, CtxId, KeyEvent, NamedKey, PreeditSeg, Response, ShellMsg, caps, mods, style,
};
use std::collections::HashMap;
use std::ops::Range;
use std::sync::{Arc, Weak};

mod slide;
mod state;
mod window;

use slide::*;
use state::*;
use window::*;

pub const MAX_PAGE_SIZE: usize = 9;
pub const DEFAULT_PAGE_SIZE: usize = MAX_PAGE_SIZE;

#[derive(Debug, Clone)]
pub struct EngineConfig {
    pub max_raw_keys: usize,
    pub preedit_chars: usize,
    pub context_chars: usize,
    pub costs: Costs,
    pub enable_llm: bool,
    pub ghost_chars: usize,
    pub record_history: bool,
    pub max_llm_candidates: usize,
    pub page_size: usize,
    pub max_contexts: usize,
    pub decode: DecodeConfig,
    pub word_completion: Option<f32>,
}

impl Default for EngineConfig {
    fn default() -> Self {
        EngineConfig {
            max_raw_keys: 80,
            preedit_chars: PREEDIT_CHARS,
            context_chars: ime_protocol::SURROUNDING_CHARS,
            costs: Costs::default(),
            enable_llm: true,
            ghost_chars: 8,
            record_history: true,
            max_llm_candidates: 32,
            page_size: DEFAULT_PAGE_SIZE,
            max_contexts: 256,
            word_completion: Some(WORD_COMPLETION_CONF),
            decode: DecodeConfig {
                segment_penalty: 1.0,
                ..DecodeConfig::default()
            },
        }
    }
}

#[derive(Debug, Clone)]
pub enum Effect {
    Committed {
        ctx: CtxId,
        program: String,
        text: String,
        words: Vec<String>,
        record: bool,
    },
    CandidateChosen {
        ctx: CtxId,
        program: String,
        zhuyin: String,
        chosen: String,
        record: bool,
    },
    LangToggled {
        ctx: CtxId,
        program: String,
        to_english: bool,
        record: bool,
    },
    AutoCorrectionReverted {
        ctx: CtxId,
        program: String,
        from: String,
        to: String,
        record: bool,
    },
    WordLearned {
        ctx: CtxId,
        program: String,
        zhuyin: String,
        text: String,
        record: bool,
    },
    Llm(LlmJob),
    PrepareLlm(LlmRequest),
}

#[derive(Debug, Clone, Copy)]
pub struct LlmRequest {
    pub ctx: CtxId,
    pub generation: u64,
    prediction: bool,
    completion: bool,
    completed_right: bool,
}

impl LlmRequest {
    pub fn is_completed_input(self) -> bool {
        self.prediction && self.completion
    }

    pub fn has_completed_right_context(self) -> bool {
        self.completed_right
    }
}

pub struct LlmPreparation {
    request: LlmRequest,
    current: Weak<()>,
    state: CtxState,
    lex: Arc<dyn Lexicon>,
    en: Arc<EnglishLexicon>,
    max_candidates: usize,
    completion: Option<f32>,
}

pub struct PreparedLlm {
    job: LlmJob,
    alts: Vec<Option<Vec<WordEdit>>>,
    current: Weak<()>,
}

impl LlmPreparation {
    pub fn prepare(self) -> PreparedLlm {
        self.build(false)
            .expect("uncancelled candidate preparation")
    }

    /// Prepare on a background thread until the engine invalidates this snapshot.
    pub fn prepare_if_current(self) -> Option<PreparedLlm> {
        self.build(true)
    }

    fn build(mut self, cancellable: bool) -> Option<PreparedLlm> {
        let stale = || cancellable && self.current.strong_count() == 0;
        if stale() {
            return None;
        }
        let recent = Arc::clone(&self.state.recent);
        let lex = recent.over_with_pronoun(&*self.lex, self.state.pronoun_hint);
        let mut job = Engine::make_job(
            self.request.ctx,
            &mut self.state,
            &lex,
            &self.en,
            self.max_candidates,
            &stale,
        )?;
        job.want_prediction = self.request.prediction && job.want_prediction;
        if job.want_prediction
            && let Some(min) = self.completion
        {
            job.completion = Engine::word_completion(&self.state, &*self.lex, min);
        }
        if stale() {
            return None;
        }
        Some(PreparedLlm {
            job,
            alts: self.state.job_alts,
            current: self.current,
        })
    }
}

const EN_CANDIDATES: usize = 26;
const LEARN_MIN_CHARS: usize = 2;
const LEARN_MAX_CHARS: usize = 6;
const EN_LLM_VARIANTS: usize = 6;
const REFINE_ROUNDS: u8 = 3;
const LLM_TOKEN_BUDGET: usize = 64;
const ABSORB_MARGIN: f32 = 4.0;
const ABSORB_NBEST: usize = 16;
const EN_VARIANTS_PER_WORD: usize = 3;
const REVERTS_TO_BLOCK: u32 = 2;
const WORD_COMPLETION_CONF: f32 = 0.15;
const WORD_KEYS_PER_SYLLABLE: f32 = 3.0;
const WORD_ATTENTION: f32 = 0.5;
const WORD_TAIL_SEGMENTS: usize = 3;
const GRAMMAR_LEAD_CHARS: usize = 12;
const PREEDIT_CHARS: usize = 20;
const KEYS_PER_PREEDIT_CHAR: usize = 5;
// Allow a word to be inserted at the start of a full composition without
// committing through the cursor. Keep a finite bound even for repeated Home.
const INSERT_RESERVE: usize = 32;

fn rejected(reverted: &HashMap<(String, String), u32>, original: &str, corrected: &str) -> bool {
    reverted
        .get(&(original.to_string(), corrected.to_string()))
        .is_some_and(|&n| n >= REVERTS_TO_BLOCK)
}

pub struct Engine {
    keymap: Box<dyn Keymap>,
    lex: Arc<dyn Lexicon>,
    en: Arc<EnglishLexicon>,
    cfg: EngineConfig,
    ctxs: HashMap<CtxId, CtxState>,
    effects: Vec<Effect>,
    tick: u64,
    reverted: HashMap<(String, String), u32>,
    phrases: Arc<PhraseBook>,
    plugin_phrases: PhraseBook,
    abbrevs: AbbrevTable,
    palettes: SymbolPalettes,
}

fn is_zhuyin_text(text: &str) -> bool {
    text.chars()
        .any(|c| ('\u{3105}'..='\u{312F}').contains(&c) || "ˊˇˋ˙".contains(c))
}

fn with_zhuyin(mut cands: Vec<Candidate>, sp: Option<&Span>) -> Vec<Candidate> {
    if let Some(Span {
        start,
        end,
        kind: SpanKind::Zhuyin(y),
    }) = sp
    {
        let text = y.to_string();
        if !cands.iter().any(|c| c.text == text) {
            cands.push(Candidate {
                text,
                raw: *start..*end,
                syllables: 1,
                cost: f32::INFINITY,
            });
        }
    }
    cands
}

fn pass() -> Response {
    Response {
        handled: false,
        actions: vec![],
    }
}

fn eat(actions: Vec<Action>) -> Response {
    Response {
        handled: true,
        actions,
    }
}

fn pass_with(actions: Vec<Action>) -> Response {
    Response {
        handled: false,
        actions,
    }
}

impl Engine {
    pub fn new(
        keymap: Box<dyn Keymap>,
        lex: Arc<dyn Lexicon>,
        en: Arc<EnglishLexicon>,
        mut cfg: EngineConfig,
    ) -> Self {
        cfg.page_size = cfg.page_size.clamp(1, MAX_PAGE_SIZE);
        Engine {
            keymap,
            lex,
            en,
            cfg,
            ctxs: HashMap::new(),
            effects: vec![],
            tick: 0,
            reverted: HashMap::new(),
            phrases: Arc::default(),
            plugin_phrases: PhraseBook::default(),
            abbrevs: AbbrevTable::default(),
            palettes: Default::default(),
        }
    }

    pub fn set_phrases(&mut self, phrases: PhraseBook) {
        self.phrases = Arc::new(phrases);
    }

    pub fn set_plugin_phrases(&mut self, phrases: PhraseBook) {
        self.plugin_phrases = phrases;
    }

    pub fn set_abbrevs(&mut self, abbrevs: AbbrevTable) {
        self.abbrevs = abbrevs;
    }

    pub fn set_symbol_palettes(&mut self, palettes: SymbolPalettes) {
        self.palettes = palettes;
    }

    pub fn set_reverted_corrections(&mut self, reverted: HashMap<(String, String), u32>) {
        self.reverted = reverted;
    }

    pub fn set_lexicon(&mut self, lex: Arc<dyn Lexicon>) {
        self.lex = lex;
        // Reload happens outside handle(), so it has no response in which to
        // publish a replacement preedit or candidate list. Keep both stable
        // until the next edit and reject results based on the old lexicon.
        self.tick += 1;
        for s in self.ctxs.values_mut() {
            s.recent = Arc::default();
            s.decoder.invalidate();
            s.ghost_withdrawn |= s.ghost.is_some() && s.at_end();
            s.invalidate_prediction(self.tick);
        }
    }

    pub fn set_typo_fix(&mut self, on: bool) {
        self.cfg.costs.typo_fix = on;
    }

    pub fn set_preedit_chars(&mut self, n: usize) {
        self.cfg.preedit_chars = n;
    }

    /// Set the candidate page size for subsequent focus events.
    pub fn set_page_size(&mut self, size: usize) {
        self.cfg.page_size = size.clamp(1, MAX_PAGE_SIZE);
    }

    pub fn set_record_history(&mut self, on: bool) {
        self.cfg.record_history = on;
    }

    pub fn set_ghost_chars(&mut self, limit: usize) {
        if self.cfg.ghost_chars == limit {
            return;
        }
        self.cfg.ghost_chars = limit;
        self.tick += 1;
        for s in self.ctxs.values_mut() {
            s.ghost_withdrawn |= s.ghost.is_some() && s.at_end();
            s.invalidate_prediction(self.tick);
        }
    }

    pub fn set_llm(&mut self, on: bool) {
        self.cfg.enable_llm = on;
        if !on {
            for s in self.ctxs.values_mut() {
                s.cancel_preparation();
            }
        }
    }

    pub fn llm_enabled(&self) -> bool {
        self.cfg.enable_llm
    }

    pub fn take_effects(&mut self) -> Vec<Effect> {
        self.take_deferred_effects()
            .into_iter()
            .filter_map(|effect| match effect {
                Effect::PrepareLlm(request) => {
                    let prepared = self.snapshot_llm(request)?.prepare();
                    self.install_llm(prepared).map(Effect::Llm)
                }
                effect => Some(effect),
            })
            .collect()
    }

    pub fn take_deferred_effects(&mut self) -> Vec<Effect> {
        let mut effects = std::mem::take(&mut self.effects);
        // Pause automatic recording before events leave the engine. Explicit
        // word management uses a separate channel and remains available.
        if !self.cfg.record_history {
            effects.retain(|e| matches!(e, Effect::Llm(_) | Effect::PrepareLlm(_)));
        }
        effects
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
                raw: s.raw.clone(),
                cursor: s.cursor,
                spans: s.spans.clone(),
                overrides: s.overrides.clone(),
                picks: s.picks.clone(),
                segments: s.segments.clone(),
                agreements: s.agreements.clone(),
                generation: s.generation,
                context: s.context.clone(),
                pronoun_hint: s.pronoun_hint,
                recent: Arc::clone(&s.recent),
                decoder,
                ..CtxState::default()
            },
            lex: Arc::clone(&self.lex),
            en: Arc::clone(&self.en),
            max_candidates: self.cfg.max_llm_candidates,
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
        Some(prepared.job)
    }

    pub fn composition(&self, ctx: CtxId) -> String {
        self.ctxs.get(&ctx).map(|s| s.text()).unwrap_or_default()
    }

    pub fn ghost(&self, ctx: CtxId) -> Option<String> {
        self.ctxs.get(&ctx).and_then(|s| s.ghost.clone())
    }

    fn state_mut(&mut self, ctx: CtxId) -> &mut CtxState {
        if !self.ctxs.contains_key(&ctx) && self.ctxs.len() >= self.cfg.max_contexts.max(1) {
            let oldest = self
                .ctxs
                .iter()
                .min_by_key(|(_, s)| s.last_used)
                .map(|(&c, _)| c);
            if let Some(c) = oldest {
                self.ctxs.remove(&c);
            }
        }
        let cc = self.cfg.context_chars;
        let dc = &self.cfg.decode;
        let tick = self.tick;
        let page_size = self.cfg.page_size;
        self.ctxs.entry(ctx).or_insert_with(|| CtxState {
            // Keys can arrive without FocusIn after eviction or a reconnect.
            // Allow composition but never infer permission to learn.
            caps: caps::SENSITIVE,
            context: ContextBuffer::new(cc),
            decoder: Decoder::new(dc.clone()),
            last_used: tick,
            generation: tick,
            page_size,
            ..Default::default()
        })
    }

    pub fn handle(&mut self, msg: ShellMsg) -> Response {
        self.tick += 1;
        let ctx = msg.ctx();
        let redraw = self.ctxs.get_mut(&ctx).is_some_and(|s| {
            s.last_used = self.tick;
            std::mem::take(&mut s.ghost_withdrawn)
        });
        // A suggestion withdrawn between key events may still be on screen.
        // Its acceptance key should dismiss it without toggling the language.
        if redraw
            && let ShellMsg::Key { key, .. } = &msg
            && matches!(key.named, NamedKey::Right | NamedKey::Tab)
            && key.mods & (mods::CTRL | mods::ALT | mods::SUPER) == 0
        {
            return eat(self.render(ctx));
        }
        let mut response = self.handle_message(msg);
        if redraw
            && !response
                .actions
                .iter()
                .any(|a| matches!(a, Action::Preedit { .. }))
        {
            response.actions.extend(self.render(ctx));
        }
        response
    }

    fn handle_message(&mut self, msg: ShellMsg) -> Response {
        match msg {
            ShellMsg::FocusIn { ctx, program, caps } => {
                let caps = caps | privacy::caps_for(&program);
                let private = caps::PASSWORD | caps::SENSITIVE | caps::TERMINAL;
                if self
                    .ctxs
                    .get(&ctx)
                    .is_some_and(|s| s.program != program || (s.caps ^ caps) & private != 0)
                {
                    // A reused input context must not carry text across trust boundaries.
                    self.ctxs.remove(&ctx);
                }
                let page_size = self.cfg.page_size;
                let s = self.state_mut(ctx);
                s.cancel_preparation();
                s.caps = caps;
                s.program = program;
                s.page_size = page_size;
                self.prime(ctx);
                pass_with(self.render(ctx))
            }
            ShellMsg::FocusOut { ctx } => {
                let actions = if self.ctxs.get(&ctx).is_some_and(|s| !s.raw.is_empty()) {
                    self.commit(ctx, None)
                } else {
                    vec![]
                };
                // Release surrounding text, decoder caches and partial predictions together.
                self.ctxs.remove(&ctx);
                pass_with(actions)
            }
            ShellMsg::Destroy { ctx } => {
                self.ctxs.remove(&ctx);
                pass()
            }
            ShellMsg::Surrounding { ctx, text, cursor } => {
                let Some(s) = self.ctxs.get_mut(&ctx).filter(|s| s.record()) else {
                    return pass();
                };
                let end = text.floor_char_boundary(cursor as usize);
                let chars = text[..end].chars().count();
                let changed = s.context.set_surrounding(&text, chars);
                if !s.raw.is_empty() {
                    if changed {
                        let recompute = s.cand.is_none();
                        s.surrounding_changed_while_choosing = !recompute;
                        return pass_with(self.refresh(ctx, recompute));
                    }
                } else if changed || s.prime_after_commit {
                    self.prime(ctx);
                }
                pass()
            }
            ShellMsg::Reset { ctx } => {
                if let Some(s) = self.ctxs.get_mut(&ctx) {
                    Self::clear(s);
                }
                pass_with(self.render(ctx))
            }
            ShellMsg::Key { ctx, key } => self.key(ctx, key),
        }
    }

    fn prime(&mut self, ctx: CtxId) {
        if !self.cfg.enable_llm {
            return;
        }
        if let Some(s) = self.ctxs.get_mut(&ctx)
            && s.record()
            && s.raw.is_empty()
            && !s.context.text().is_empty()
        {
            s.prime_after_commit = false;
            self.effects.push(Effect::Llm(LlmJob::priming(
                ctx,
                s.generation,
                s.context.text().to_string(),
            )));
        }
    }

    fn key(&mut self, ctx: CtxId, key: KeyEvent) -> Response {
        let s = self.state_mut(ctx);
        if s.disabled() {
            return pass();
        }
        let palette = if key.mods & !mods::SYMBOL_GRID == (mods::CTRL | mods::ALT)
            && key.named == NamedKey::None
        {
            key.ch.map(|ch| ch.to_ascii_lowercase())
        } else {
            None
        };
        if let Some(shortcut) = palette
            && self.palettes.contains(shortcut)
        {
            let s = self.ctxs.get_mut(&ctx).unwrap();
            s.cancel_preparation();
            s.ghost = None;
            let grid = key.mods & mods::SYMBOL_GRID != 0;
            s.cand = Some(CandMode {
                palette: Some(PaletteMode {
                    shortcut,
                    query: String::new(),
                    grid,
                }),
                items: vec![],
                selected: 0,
            });
            self.filter_symbols(ctx);
            return eat(self.render(ctx));
        }
        let s = self.ctxs.get_mut(&ctx).unwrap();
        let empty = s.raw.is_empty();

        if empty && s.ghost.is_some() {
            if key.mods & (mods::CTRL | mods::ALT | mods::SUPER) == 0
                && matches!(key.named, NamedKey::Right | NamedKey::Tab)
            {
                return eat(self.accept_ghost(ctx, key.mods & mods::SHIFT != 0));
            }
            s.ghost = None;
            let mut actions = self.render(ctx);
            let r = self.key(ctx, key);
            actions.extend(r.actions);
            return Response { actions, ..r };
        }

        if let Some(p) = s.ctrl_punct(&key) {
            s.cand = None;
            if empty {
                return eat(self.commit(ctx, Some(p.to_string())));
            }
            return self.insert(ctx, RawKey::new(p));
        }
        if key.mods & (mods::CTRL | mods::ALT | mods::SUPER) != 0 {
            return if empty {
                pass()
            } else {
                pass_with(self.commit(ctx, None))
            };
        }
        if s.cand.is_some() {
            return self.cand_key(ctx, key);
        }

        match key.named {
            NamedKey::None => {}
            _ if empty => return pass(),
            NamedKey::Enter => return eat(self.commit(ctx, None)),
            NamedKey::Escape => {
                Self::clear(s);
                return eat(self.render(ctx));
            }
            NamedKey::Backspace => {
                if let Some(edit) = s.last_auto.take() {
                    let from: String = edit
                        .added
                        .iter()
                        .filter_map(|r| s.overrides.remove(&(r.start, r.end)))
                        .map(|o| o.text)
                        .collect();
                    let to: String = edit.original.iter().map(|(_, t)| t.as_str()).collect();
                    for (r, text) in edit.original {
                        s.overrides.insert(
                            (r.start, r.end),
                            Override {
                                text,
                                locked: true,
                                auto: false,
                            },
                        );
                    }
                    let (program, record) = s.meta();
                    *self.reverted.entry((to.clone(), from.clone())).or_default() += 1;
                    self.effects.push(Effect::AutoCorrectionReverted {
                        ctx,
                        program,
                        from,
                        to,
                        record,
                    });
                } else if s.cursor > 0 {
                    let r = s.deletion(s.cursor, true);
                    s.remove_keys(r);
                } else {
                    return eat(vec![]);
                }
                return eat(self.changed(ctx));
            }
            NamedKey::Delete => {
                if s.at_end() {
                    return eat(vec![]);
                }
                s.last_auto = None;
                let r = s.deletion(s.cursor, false);
                s.remove_keys(r);
                return eat(self.changed(ctx));
            }
            NamedKey::Right | NamedKey::Tab if s.at_end() && s.ghost.is_some() => {
                return eat(self.accept_ghost(ctx, key.mods & mods::SHIFT != 0));
            }
            NamedKey::Tab => return eat(self.toggle_lang(ctx)),
            NamedKey::Down => return eat(self.open_cands(ctx)),
            NamedKey::Left | NamedKey::Right | NamedKey::Home | NamedKey::End => {
                s.cursor = match key.named {
                    NamedKey::Left => s.prev_stop(),
                    NamedKey::Right => s.next_stop(),
                    NamedKey::Home => 0,
                    _ => s.raw.len(),
                };
                s.last_auto = None;
                return eat(self.render(ctx));
            }
            _ => return eat(vec![]),
        }

        let Some(c) = key.ch else { return pass() };
        if c.is_control() {
            return pass();
        }
        if !c.is_ascii() {
            return if empty {
                pass()
            } else {
                pass_with(self.commit(ctx, None))
            };
        }
        if empty && !can_start_preedit(&*self.keymap, c) {
            return pass();
        }

        let hint = if c.is_ascii_uppercase() {
            LangHint::En
        } else {
            LangHint::Auto
        };
        self.insert(ctx, RawKey { ch: c, hint })
    }

    fn insert(&mut self, ctx: CtxId, key: RawKey) -> Response {
        let max_keys = self
            .cfg
            .max_raw_keys
            .max(self.cfg.preedit_chars.saturating_mul(KEYS_PER_PREEDIT_CHAR));
        let s = self.ctxs.get_mut(&ctx).unwrap();
        if !s.at_end() && s.raw.len() >= max_keys.saturating_add(INSERT_RESERVE) {
            return eat(vec![Action::Notice(
                "組字已滿，請先按 Enter 送出文字或刪除部分內容".into(),
            )]);
        }
        s.insert_key(key);
        s.last_auto = None;
        eat(self.typed(ctx, max_keys))
    }

    fn typed(&mut self, ctx: CtxId, max_keys: usize) -> Vec<Action> {
        let s = self.ctxs.get_mut(&ctx).unwrap();
        Self::recompute(s, &*self.keymap, &*self.lex, &self.en, &self.cfg.costs);
        if !s.at_end() {
            return self.refresh(ctx, false);
        }
        let mut cut = None;
        let limit = self.cfg.preedit_chars.saturating_mul(2);
        if limit > 0 && width(s, &s.segments) > limit {
            cut = slide_cut(s, |rest| width(s, rest) <= limit);
        }
        if cut.is_none() && s.raw.len() > max_keys {
            cut = slide_cut(s, |rest| {
                rest.first()
                    .is_none_or(|g| s.raw.len() - g.raw.start <= max_keys)
            });
            if cut.is_none() {
                cut = s.segments.len().checked_sub(1).filter(|&n| n > 0);
                if cut.is_none() {
                    return self.commit(ctx, None);
                }
            }
        }
        let Some(n) = cut else {
            return self.refresh(ctx, false);
        };
        let mut acts = self.commit_leading(ctx, n);
        acts.extend(self.changed(ctx));
        acts
    }

    fn english_cands(raw: Range<usize>, items: Vec<String>) -> impl Iterator<Item = Candidate> {
        items.into_iter().map(move |text| Candidate {
            text,
            raw: raw.clone(),
            syllables: 0,
            cost: 0.0,
        })
    }

    fn english_word_cands(g: &Segment, en: &EnglishLexicon) -> Vec<Candidate> {
        let items = std::iter::once(g.text.clone())
            .chain(english::alternatives(&g.text, en, EN_CANDIDATES))
            .collect();
        Self::english_cands(g.raw.clone(), items).collect()
    }

    fn rank_by_context(
        s: &CtxState,
        lex: &dyn Lexicon,
        mut cands: Vec<Candidate>,
    ) -> Vec<Candidate> {
        let texts: Vec<(&Segment, String)> =
            s.segments.iter().map(|g| (g, s.seg_text(g))).collect();
        let shown = if s.agreements.is_empty() {
            Vec::new()
        } else {
            characters(&s.segments, &s.spans)
        };
        let mut start = 0;
        while start < cands.len() {
            let n = cands[start..]
                .iter()
                .take_while(|c| c.syllables == cands[start].syllables)
                .count();
            if cands[start].syllables > 0 && n > 1 {
                // Candidates with the same syllable count share a raw range at this cursor.
                let raw = &cands[start].raw;
                let first = shown.partition_point(|(span, _)| span.start < raw.start);
                let tail = &shown[first..];
                let count = tail.partition_point(|(span, _)| span.end <= raw.end);
                let replaced = &tail[..count];
                let aligned = replaced.len() == cands[start].syllables
                    && replaced
                        .first()
                        .is_some_and(|(span, _)| span.start == raw.start)
                    && replaced.last().is_some_and(|(span, _)| span.end == raw.end);
                let mut before = s.context.text().to_string();
                let mut after = String::new();
                for (g, text) in &texts {
                    let start = raw.start.clamp(g.raw.start, g.raw.end);
                    if let Some(end) = s.zh_text_offset(g, text, start) {
                        before.push_str(&text[..end]);
                    }
                    let end = raw.end.clamp(g.raw.start, g.raw.end);
                    if let Some(start) = s.zh_text_offset(g, text, end) {
                        after.push_str(&text[start..]);
                    }
                }
                let mut keyed: Vec<(f32, Candidate)> = cands[start..start + n]
                    .iter()
                    .map(|c| {
                        let mut bonus = bigram_after(lex, &before, &c.text)
                            + bigram_before(lex, &c.text, &after);
                        if aligned && c.text.chars().count() == replaced.len() {
                            let edited: Vec<_> = replaced
                                .iter()
                                .zip(c.text.chars())
                                .map(|((span, _), ch)| (span.clone(), ch))
                                .collect();
                            bonus += preference(&s.agreements, &shown, &edited);
                        }
                        (c.cost - bonus, c.clone())
                    })
                    .collect();
                keyed.sort_by(|a, b| a.0.total_cmp(&b.0));
                for (slot, (_, c)) in cands[start..start + n].iter_mut().zip(keyed) {
                    *slot = c;
                }
            }
            start += n;
        }
        cands
    }

    fn cands_after_cursor(s: &CtxState, lex: &dyn Lexicon, en: &EnglishLexicon) -> Vec<Candidate> {
        if let Some(sp) = s.zh_spans().find(|sp| sp.start == s.cursor) {
            return Self::zh_cands(s, lex, s.decoder.candidates_at(&s.spans, lex, s.cursor), sp);
        }
        s.en_word(|g| g.raw.start == s.cursor)
            .map(|g| Self::english_word_cands(g, en))
            .unwrap_or_default()
    }

    fn cands_before_cursor(s: &CtxState, lex: &dyn Lexicon, en: &EnglishLexicon) -> Vec<Candidate> {
        if let Some(g) = s.en_word(|g| g.raw.end == s.cursor) {
            return Self::english_word_cands(g, en);
        }
        let Some(sp) = s.zh_spans().find(|sp| sp.end == s.cursor) else {
            return Vec::new();
        };
        let zh = Self::zh_cands(
            s,
            lex,
            s.decoder.candidates_ending_at(&s.spans, lex, s.cursor),
            sp,
        );
        let Some(run) = s.pending_letter_run() else {
            return zh;
        };
        let word: String = s.raw[run.clone()].iter().map(|k| k.ch).collect();
        Self::english_cands(run, english::alternatives(&word, en, EN_CANDIDATES))
            .chain(zh)
            .collect()
    }

    fn zh_cands(
        s: &CtxState,
        lex: &dyn Lexicon,
        mut cands: Vec<Candidate>,
        sp: &Span,
    ) -> Vec<Candidate> {
        cands.retain(|c| c.syllables == 1 || c.text.chars().count() == c.syllables);
        // The decoder lists longer words first. Keep that order across syllable counts.
        let mut items = with_zhuyin(Self::rank_by_context(s, lex, cands), Some(sp));
        let raw_text: String = s.raw[sp.start..sp.end].iter().map(|key| key.ch).collect();
        // Some architecture names are also complete Dachen syllables.
        if ["x86", "x64"]
            .iter()
            .any(|name| raw_text.eq_ignore_ascii_case(name))
        {
            items.extend(Self::english_cands(sp.start..sp.end, vec![raw_text]));
        }
        items
    }

    fn cands_at_cursor(s: &CtxState, lex: &dyn Lexicon, en: &EnglishLexicon) -> Vec<Candidate> {
        if !s.at_end() {
            let mut after = Self::cands_after_cursor(s, lex, en);
            if let Some(g) = s
                .segments
                .iter()
                .find(|g| g.kind == SegKind::Zh && g.raw.start < s.cursor && s.cursor < g.raw.end)
            {
                let mut whole = s.decoder.candidates_at(&s.spans, lex, g.raw.start);
                whole.retain(|c| c.raw == g.raw && c.text.chars().count() == c.syllables);
                let mut whole = Self::rank_by_context(s, lex, whole);
                whole.append(&mut after);
                if !whole.is_empty() {
                    return whole;
                }
            }
            if !after.is_empty() {
                return after;
            }
        }
        Self::cands_before_cursor(s, lex, en)
    }

    fn open_cands(&mut self, ctx: CtxId) -> Vec<Action> {
        let s = self.ctxs.get_mut(&ctx).unwrap();
        let lex = s.recent.over_with_pronoun(&*self.lex, s.pronoun_hint);
        let mut items = Self::cands_at_cursor(s, &lex, &self.en);
        if let Some(c) = Self::abbrev_cand(s, &self.abbrevs) {
            items.retain(|x| x.text != c.text || x.raw != c.raw);
            items.insert(0, c);
        }
        if !items.is_empty() {
            s.cancel_preparation();
            s.cand = Some(CandMode {
                palette: None,
                items,
                selected: 0,
            });
            s.ghost = None;
        }
        self.render(ctx)
    }

    fn abbrev_cand(s: &CtxState, abbrevs: &AbbrevTable) -> Option<Candidate> {
        if abbrevs.is_empty() || s.raw.is_empty() || !s.at_end() {
            return None;
        }
        let typed: String = s.raw.iter().map(|k| k.ch).collect();
        let expansion = abbrevs.get(&typed)?;
        Some(Candidate {
            text: expansion.to_string(),
            raw: 0..s.raw.len(),
            syllables: 0,
            cost: 0.0,
        })
    }

    fn filter_symbols(&mut self, ctx: CtxId) {
        let s = self.ctxs.get_mut(&ctx).unwrap();
        let mode = s.cand.as_mut().unwrap();
        let palette = mode.palette.as_ref().unwrap();
        let items = self.palettes.matches(palette.shortcut, &palette.query);
        mode.items = Self::english_cands(s.raw.len()..s.raw.len(), items).collect();
        mode.selected = 0;
    }

    fn cand_key(&mut self, ctx: CtxId, key: KeyEvent) -> Response {
        let s = self.ctxs.get_mut(&ctx).unwrap();
        let Some(cm) = s.cand.as_mut() else {
            return eat(vec![]);
        };
        let page = cm.page_size(s.page_size);
        if let Some(PaletteMode { query, .. }) = &mut cm.palette {
            if key.named == NamedKey::Backspace {
                query.pop();
                self.filter_symbols(ctx);
                return eat(self.render(ctx));
            }
            if key.named == NamedKey::None
                && let Some(ch) = key.ch.filter(|ch| {
                    ch.is_ascii_alphabetic() || *ch == '-' || (*ch == ' ' && !query.is_empty())
                })
            {
                if query.len() < 64 {
                    query.push(ch.to_ascii_lowercase());
                }
                self.filter_symbols(ctx);
                return eat(self.render(ctx));
            }
        }
        let last = cm.items.len().saturating_sub(1);

        if cm.palette.as_ref().is_some_and(|palette| palette.grid) {
            let column = cm.selected % GRID_COLUMNS;
            let next = match key.named {
                NamedKey::Down => Some(cm.selected + GRID_COLUMNS),
                NamedKey::Up => Some(cm.selected.checked_sub(GRID_COLUMNS).unwrap_or(cm.selected)),
                NamedKey::Left => Some(cm.selected - usize::from(column > 0)),
                NamedKey::Right => Some(cm.selected + usize::from(column + 1 < GRID_COLUMNS)),
                _ => None,
            };
            if let Some(next) = next {
                if next < cm.items.len() {
                    cm.selected = next;
                }
                return eat(self.render(ctx));
            }
        }

        let pick = match (key.named, key.ch) {
            (NamedKey::Escape, _) => {
                s.cand = None;
                let recompute = s.surrounding_changed_while_choosing;
                return eat(self.refresh(ctx, recompute));
            }
            (NamedKey::Down, _) => {
                cm.selected = (cm.selected + 1).min(last);
                return eat(self.render(ctx));
            }
            (NamedKey::Up, _) => {
                cm.selected = cm.selected.saturating_sub(1);
                return eat(self.render(ctx));
            }
            (NamedKey::Home, _) if cm.palette.is_some() => {
                cm.selected = 0;
                return eat(self.render(ctx));
            }
            (NamedKey::End, _) if cm.palette.is_some() => {
                cm.selected = last;
                return eat(self.render(ctx));
            }
            (NamedKey::PageUp | NamedKey::Left, _) => {
                cm.selected = (cm.selected / page).saturating_sub(1) * page;
                return eat(self.render(ctx));
            }
            (NamedKey::PageDown | NamedKey::Right, _) => {
                let next = (cm.selected / page + 1) * page;
                if next <= last {
                    cm.selected = next;
                }
                return eat(self.render(ctx));
            }
            (NamedKey::Enter, _) | (NamedKey::None, Some(' ')) => {
                cm.items.get(cm.selected).cloned()
            }
            (NamedKey::None, Some(c @ '\u{e000}'..='\u{e01f}')) if cm.palette.is_some() => {
                let offset = c as usize - 0xe000;
                cm.items
                    .get(cm.selected / page * page + offset)
                    .filter(|_| offset < page)
                    .cloned()
            }
            (NamedKey::None, Some(c @ '1'..='9')) => {
                let offset = c as usize - '1' as usize;
                cm.items
                    .get(cm.selected / page * page + offset)
                    .filter(|_| offset < page)
                    .cloned()
            }
            _ => None,
        };

        let Some(c) = pick else {
            return eat(vec![]);
        };
        if cm.palette.is_some() {
            return eat(self.commit(ctx, Some(c.text)));
        }
        if !s.pick(&c) {
            return eat(vec![]);
        }
        // A word-sized correction can overlap a pick that only replaces its suffix.
        let auto_prefixes: Vec<_> = s
            .overrides
            .iter()
            .filter(|&(&(b, e), o)| o.auto && !o.locked && b < c.raw.start && c.raw.start < e)
            .flat_map(|(&(b, e), o)| s.split_override(b, e, o, c.raw.start, c.raw.end))
            .filter(|((_, e), _)| *e <= c.raw.start)
            .collect();
        s.clear_overlapping(&c.raw, false);
        s.overrides
            .retain(|&(b, _), o| !(o.auto && !o.locked && b >= c.raw.end));
        s.overrides.extend(auto_prefixes);
        s.cursor = c.raw.end;
        s.cand = None;
        s.last_auto = None;
        let zhuyin = s.zhuyin_of(&c.raw);
        if c.syllables > 0 && !zhuyin.is_empty() && !is_zhuyin_text(&c.text) {
            let (program, record) = s.meta();
            self.effects.push(Effect::CandidateChosen {
                ctx,
                program,
                zhuyin,
                chosen: c.text,
                record,
            });
        }
        eat(self.changed(ctx))
    }

    fn toggle_lang(&mut self, ctx: CtxId) -> Vec<Action> {
        let s = self.ctxs.get_mut(&ctx).unwrap();
        let Some(i) = s.seg_before_cursor(|g| !g.text.trim().is_empty()) else {
            return vec![];
        };
        let target = s.segments[i].clone();
        let is_punct = s.raw[target.raw.clone()]
            .iter()
            .all(|k| k.hint != LangHint::En && !k.ch.is_ascii());
        let to_english = target.kind == SegKind::Zh || is_punct;
        let mut range = target.raw.clone();
        let forced_en = |k: &RawKey| k.hint == LangHint::En;
        if !to_english && s.raw[range.clone()].iter().all(forced_en) {
            while range.start > 0 && forced_en(&s.raw[range.start - 1]) {
                range.start -= 1;
            }
            while range.end < s.raw.len() && forced_en(&s.raw[range.end]) {
                range.end += 1;
            }
        }
        let hint = if to_english {
            LangHint::En
        } else {
            LangHint::Zh
        };
        for k in &mut s.raw[range.clone()] {
            k.hint = hint;
        }
        s.clear_overlapping(&range, false);
        s.clear_picks(&range);
        s.last_auto = None;
        let (program, record) = s.meta();
        self.effects.push(Effect::LangToggled {
            ctx,
            program,
            to_english,
            record,
        });
        self.changed(ctx)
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

    fn changed(&mut self, ctx: CtxId) -> Vec<Action> {
        self.refresh(ctx, true)
    }

    fn refresh(&mut self, ctx: CtxId, recompute: bool) -> Vec<Action> {
        let s = self.ctxs.get_mut(&ctx).unwrap();
        s.invalidate_prediction(self.tick);
        if recompute {
            Self::recompute(s, &*self.keymap, &*self.lex, &self.en, &self.cfg.costs);
        }
        if s.record() && !s.raw.is_empty() {
            let wants_prediction = Self::wants_prediction(s);
            if wants_prediction && self.cfg.ghost_chars > 0 {
                let history = self.cfg.enable_llm.then_some(&*self.phrases);
                s.ghost =
                    Self::phrase_prediction(s, &self.plugin_phrases, history, self.cfg.ghost_chars);
                s.local_ghost = s.ghost.is_some();
                s.ghost_breaks.clear();
            }
            if self.cfg.enable_llm {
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

    fn drop_absorbed_auto(s: &mut CtxState, spans: &[Span], lex: &dyn Lexicon, picks: &[Lock]) {
        let mut autos: Vec<_> = s
            .overrides
            .iter()
            .filter(|(_, o)| o.auto && !o.locked)
            .map(|(&k, _)| k)
            .enumerate()
            .collect();
        if autos.is_empty() {
            return;
        }
        autos.sort_unstable_by(|(_, a), (_, b)| b.cmp(a));
        let syllables = |from: usize, to: usize| {
            spans
                .iter()
                .filter(|sp| {
                    matches!(sp.kind, SpanKind::Zhuyin(_)) && from <= sp.start && sp.end <= to
                })
                .count()
        };
        let mut moves = Vec::new();
        for (order, (b, e)) in autos {
            let o = &s.overrides[&(b, e)];
            let mut base: Vec<Lock> = s
                .overrides
                .iter()
                .filter(|&(&k, x)| x.locked || (x.auto && k != (b, e)))
                .map(|(&(lb, le), x)| Lock {
                    raw: lb..le,
                    text: x.text.clone(),
                })
                .collect();
            base.extend(s.literal_picks());
            let nbest = s.decoder.nbest_scored_cached(
                spans,
                lex,
                Constraints {
                    locks: &base,
                    picks,
                },
                ABSORB_NBEST,
            );
            let Some((free_cost, free)) = nbest.first() else {
                continue;
            };
            let absorbed = free.iter().any(|g| {
                !g.pending
                    && g.raw.start <= b
                    && e <= g.raw.end
                    && (g.raw.start, g.raw.end) != (b, e)
                    // Preserve the earlier correction across a manual suffix choice.
                    && !picks
                        .iter()
                        .any(|pick| e <= pick.raw.start && pick.raw.end <= g.raw.end)
            });
            if !absorbed {
                continue;
            }
            let keep = nbest.iter().find_map(|(cost, sent)| {
                let g = sent.iter().find(|g| g.raw.start <= b && e <= g.raw.end)?;
                let skip = syllables(g.raw.start, b);
                let take = syllables(b, e);
                let shown: String = g.text.chars().skip(skip).take(take).collect();
                (shown == o.text).then(|| (*cost, g.raw.clone(), g.text.clone()))
            });
            let keep = keep.or_else(|| {
                let mut locks = base.clone();
                locks.push(Lock {
                    raw: b..e,
                    text: o.text.clone(),
                });
                let (cost, _) = s
                    .decoder
                    .nbest_scored_cached(
                        spans,
                        lex,
                        Constraints {
                            locks: &locks,
                            picks,
                        },
                        1,
                    )
                    .into_iter()
                    .next()?;
                Some((cost, b..e, o.text.clone()))
            });
            let target = keep
                .filter(|(cost, _, _)| cost - free_cost <= ABSORB_MARGIN)
                .map(|(_, raw, text)| (raw, text));
            moves.push((order, (b, e), target));
        }
        moves.sort_unstable_by_key(|&(order, _, _)| order);
        for (_, key, target) in moves {
            s.overrides.remove(&key);
            if let Some((raw, text)) = target {
                s.overrides.insert(
                    (raw.start, raw.end),
                    Override {
                        text,
                        locked: false,
                        auto: true,
                    },
                );
            }
        }
    }

    fn recompute(
        s: &mut CtxState,
        km: &dyn Keymap,
        lex: &dyn Lexicon,
        en: &EnglishLexicon,
        costs: &Costs,
    ) {
        s.surrounding_changed_while_choosing = false;
        let spans = segment_with_pins(&s.raw, km, lex, en, costs, s.picks.iter().map(|p| &p.span));
        // Grammar can look past intervening words. The bigram scorer keeps
        // its own shorter limit in bigram_after.
        let text = s.context.text();
        let start = text
            .char_indices()
            .rev()
            .nth(GRAMMAR_LEAD_CHARS - 1)
            .map_or(0, |(i, _)| i);
        s.decoder.set_lead(&text[start..]);
        if s.recent.text() != s.context.text() {
            s.recent = Arc::new(Recent::new(s.context.text(), lex));
            s.decoder.invalidate();
        }
        let recent = Arc::clone(&s.recent);
        let pronoun_hint = recent.pronoun_hint(&spans, lex);
        if s.pronoun_hint != pronoun_hint {
            s.pronoun_hint = pronoun_hint;
            s.decoder.invalidate();
        }
        let lex: &dyn Lexicon = &recent.over_with_pronoun(lex, pronoun_hint);
        let picks = s.character_picks();
        Self::drop_absorbed_auto(s, &spans, lex, &picks);
        let locks = s.locks();
        let mut segs = s.decoder.decode_without_alternatives(
            &spans,
            lex,
            Constraints {
                locks: &locks,
                picks: &picks,
            },
            s.context.right(),
        );
        let english_end = segs
            .iter()
            .rposition(|g| g.kind == SegKind::En)
            .map_or(0, |i| i + 1);
        let mut before = if english_end > 0 {
            s.context.text().to_owned()
        } else {
            String::new()
        };
        for (i, g) in segs.iter_mut().enumerate() {
            let mut confirmed = 0;
            for p in s
                .picks
                .iter()
                .filter(|p| g.raw.start <= p.span.start && p.span.end <= g.raw.end)
            {
                confirmed += p.raw().len();
                if p.span.end == g.raw.end {
                    g.pending = false;
                }
            }
            if (g.kind == SegKind::En || g.locked)
                && let Some(o) = s.overrides.get(&(g.raw.start, g.raw.end))
            {
                g.text = o.text.clone();
                g.locked = o.locked;
                g.auto_corrected = o.auto;
            } else if g.kind == SegKind::En
                && confirmed == 0
                && let Some(t) = english::auto_case(&g.text, &before)
            {
                g.text = t;
            }
            g.locked |= confirmed == g.raw.len();
            if i + 1 < english_end {
                before.push_str(&s.seg_text(g));
            }
        }
        s.segments = segs;
        s.agreements = s.decoder.agreements().to_vec();

        let n = s.raw.len();
        let mut inside = vec![false; n + 1];
        for sp in spans
            .iter()
            .filter(|sp| matches!(sp.kind, SpanKind::Zhuyin(_)))
        {
            for flag in &mut inside[sp.start + 1..sp.end] {
                *flag = true;
            }
        }
        s.stops = (0..=n).filter(|&i| !inside[i]).collect();
        s.cursor = s.cursor.min(n);
        s.spans = spans;

        if s.cand.as_ref().is_some_and(|mode| mode.palette.is_none()) {
            let items = Self::cands_at_cursor(s, lex, en);
            match &mut s.cand {
                Some(c) if !items.is_empty() => {
                    c.selected = c.selected.min(items.len() - 1);
                    c.items = items;
                }
                _ => s.cand = None,
            }
        }
    }

    fn is_han(c: char) -> bool {
        matches!(c, '\u{3400}'..='\u{9fff}' | '\u{f900}'..='\u{faff}')
    }

    fn wants_prediction(s: &CtxState) -> bool {
        s.at_end()
            && s.segments.last().is_some_and(|g| {
                !g.pending && s.seg_text(g).chars().last().is_some_and(Self::is_han)
            })
    }

    fn word_diffs(s: &CtxState, alts: Vec<WordEdit>) -> Vec<WordEdit> {
        alts.into_iter()
            .filter(|(r, t)| !s.segments.iter().any(|g| g.raw == *r && g.text == *t))
            .filter(|(r, _)| {
                !s.overrides
                    .iter()
                    .any(|(&(b, e), o)| o.locked && overlaps(&(b..e), r))
            })
            .collect()
    }

    fn diff_units(s: &CtxState, diffs: &[WordEdit]) -> Vec<usize> {
        let mut unit: Vec<usize> = (0..diffs.len()).collect();
        for g in &s.segments {
            let mut hits = (0..diffs.len()).filter(|&i| overlaps(&g.raw, &diffs[i].0));
            if let Some(first) = hits.next() {
                for i in hits {
                    let (from, to) = (unit[i], unit[first]);
                    unit.iter_mut()
                        .filter(|u| **u == from)
                        .for_each(|u| *u = to);
                }
            }
        }
        let mut order: Vec<usize> = Vec::new();
        unit.iter()
            .map(|u| match order.iter().position(|o| o == u) {
                Some(p) => p,
                None => {
                    order.push(*u);
                    order.len() - 1
                }
            })
            .collect()
    }

    fn apply_diffs(
        s: &CtxState,
        parts: &[String],
        diffs: &[WordEdit],
        units: &[usize],
        reverted: Option<usize>,
    ) -> String {
        let mut out = String::new();
        let mut done = vec![false; diffs.len()];
        for (g, part) in s.segments.iter().zip(parts) {
            let hits: Vec<usize> = (0..diffs.len())
                .filter(|&i| overlaps(&g.raw, &diffs[i].0))
                .collect();
            let live: Vec<usize> = hits
                .iter()
                .copied()
                .filter(|&i| Some(units[i]) != reverted)
                .collect();
            if live.is_empty() {
                out.push_str(part);
            }
            for i in live {
                if !std::mem::replace(&mut done[i], true) {
                    out.push_str(&diffs[i].1);
                }
            }
        }
        out
    }

    fn split_variants(
        s: &CtxState,
        parts: &[String],
        diffs: &[WordEdit],
        full: &str,
    ) -> Vec<String> {
        let units = Self::diff_units(s, diffs);
        let count = units.iter().max().map_or(0, |m| m + 1);
        if count < 2 || Self::apply_diffs(s, parts, diffs, &units, None) != full {
            return Vec::new();
        }
        (0..count)
            .map(|u| Self::apply_diffs(s, parts, diffs, &units, Some(u)))
            .collect()
    }

    fn make_job(
        ctx: CtxId,
        s: &mut CtxState,
        lex: &dyn Lexicon,
        en: &EnglishLexicon,
        max: usize,
        stale: &dyn Fn() -> bool,
    ) -> Option<LlmJob> {
        let mut candidates = vec![s.text()];
        let mut costs = vec![None];
        let mut job_alts = vec![None];
        let mut splits: Vec<Vec<String>> = vec![Vec::new()];
        if max > 1 {
            let parts: Vec<String> = s.segments.iter().map(|g| s.seg_text(g)).collect();
            costs[0] = Some(0.0);
            let shown: Vec<char> = candidates[0].chars().collect();
            let mut spent = 0;
            for e in window_edits(s, lex, &candidates[0], &parts, stale)? {
                if candidates.len() >= max {
                    break;
                }
                if stale() {
                    return None;
                }
                let chars: Vec<char> = e.text.chars().collect();
                let shared = chars.iter().zip(&shown).take_while(|(a, b)| a == b).count();
                let cost = chars.len() - shared;
                if spent + cost > LLM_TOKEN_BUDGET {
                    continue;
                }
                spent += cost;
                splits.push(Self::split_variants(
                    s,
                    &parts,
                    &Self::word_diffs(s, e.alts.clone()),
                    &e.text,
                ));
                candidates.push(e.text);
                costs.push(Some(e.delta));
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
                        .map(String::as_str)
                        .chain(std::iter::once(alt.as_str()))
                        .chain(parts[i + 1..].iter().map(String::as_str))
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
        s.job_alts = job_alts;
        let typing: String = s
            .segments
            .iter()
            .rev()
            .take_while(|g| g.pending)
            .map(|g| s.seg_text(g))
            .collect::<Vec<_>>()
            .into_iter()
            .rev()
            .collect();
        if !typing.is_empty() {
            for c in candidates.iter_mut().chain(splits.iter_mut().flatten()) {
                if let Some(head) = c.strip_suffix(typing.as_str()) {
                    c.truncate(head.len());
                }
            }
        }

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
            costs,
            splits,
            want_prediction: Self::wants_prediction(s),
            completion: None,
        })
    }

    pub fn apply_llm(&mut self, res: LlmResult) -> Option<Vec<Action>> {
        let s = self.ctxs.get_mut(&res.ctx)?;
        if !Self::can_apply_llm(self.cfg.enable_llm, s, res.generation) {
            return None;
        }
        let mut changed = false;
        let mut edited = false;
        if let Some(Some(chosen)) = res
            .best
            .filter(|&b| b > 0)
            .and_then(|b| s.job_alts.get(b).cloned())
        {
            let mut diffs = Self::word_diffs(s, chosen);
            let units = Self::diff_units(s, &diffs);
            if !res.keep.is_empty() && res.keep.len() == units.iter().max().map_or(0, |m| m + 1) {
                let mut at = 0;
                diffs.retain(|_| {
                    at += 1;
                    res.keep[units[at - 1]]
                });
            }
            let original: Vec<(Range<usize>, String)> = s
                .segments
                .iter()
                .filter(|g| diffs.iter().any(|(r, _)| overlaps(&g.raw, r)))
                .map(|g| (g.raw.clone(), g.text.clone()))
                .collect();
            let before: String = original.iter().map(|(_, t)| t.as_str()).collect();
            let after: String = diffs.iter().map(|(_, t)| t.as_str()).collect();
            if rejected(&self.reverted, &before, &after) {
                s.generation += 1;
                s.job_alts.clear();
                return None;
            }
            if !diffs.is_empty() {
                for (r, text) in &diffs {
                    s.clear_overlapping(r, true);
                    s.overrides.insert(
                        (r.start, r.end),
                        Override {
                            text: text.clone(),
                            locked: false,
                            auto: true,
                        },
                    );
                }
                let mut edit = AutoEdit {
                    added: diffs.into_iter().map(|(r, _)| r).collect(),
                    original,
                };
                if s.refined > 0
                    && let Some(prev) = s.last_auto.take()
                {
                    edit.original
                        .retain(|(r, _)| !prev.added.iter().any(|a| overlaps(a, r)));
                    edit.original.extend(prev.original);
                    edit.original.sort_by_key(|(r, _)| r.start);
                    edit.added.extend(prev.added);
                    edit.added.sort_by_key(|r| r.start);
                    edit.added.dedup();
                }
                s.last_auto = Some(edit);
                changed = true;
                edited = true;
            }
        }
        if edited {
            Self::recompute(s, &*self.keymap, &*self.lex, &self.en, &self.cfg.costs);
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
        }
        // The worker may deliver the correction and continuation separately.
        if self.cfg.ghost_chars > 0
            && !s.local_ghost
            && s.at_end()
            && let Some(raw) = res.ghost
            && let ghost = raw.chars().filter(|c| !c.is_control()).collect::<String>()
            && !ghost.is_empty()
        {
            s.ghost_breaks = if ghost == raw {
                res.ghost_breaks
            } else {
                Vec::new()
            };
            s.ghost = Some(ghost);
            changed = true;
        }
        if !changed {
            return None;
        }
        if edited && s.refined < REFINE_ROUNDS {
            s.job_alts.clear();
            s.refined += 1;
            self.effects.push(Effect::PrepareLlm(LlmRequest {
                ctx: res.ctx,
                generation: s.generation,
                prediction: !s.local_ghost,
                completion: false,
                completed_right: false,
            }));
        }
        Some(self.render(res.ctx))
    }

    fn render(&self, ctx: CtxId) -> Vec<Action> {
        let Some(s) = self.ctxs.get(&ctx) else {
            return vec![];
        };
        let selected = s.cand.as_ref().and_then(|c| c.items.get(c.selected));
        let mut segments = Vec::new();
        let mut cursor = 0usize;
        for g in &s.segments {
            let mut st = style::UNDERLINE;
            if g.auto_corrected {
                st |= style::AUTO_CORRECTED;
            }
            let text = s.seg_text(g);
            if g.raw.end <= s.cursor {
                cursor += text.len();
            } else if g.raw.start < s.cursor {
                let k = s.cursor_chars_in(g, &text);
                cursor += text.chars().take(k).map(char::len_utf8).sum::<usize>();
            }
            if let Some(c) = selected.filter(|c| overlaps(&g.raw, &c.raw)) {
                let start = s.zh_text_offset(g, &text, g.raw.start.max(c.raw.start));
                let end = s.zh_text_offset(g, &text, g.raw.end.min(c.raw.end));
                if let (Some(start), Some(end)) = (start, end)
                    && start < end
                    && (start != 0 || end != text.len())
                {
                    for (text, style) in [
                        (&text[..start], st),
                        (&text[start..end], st | style::HIGHLIGHT),
                        (&text[end..], st),
                    ] {
                        if !text.is_empty() {
                            segments.push(PreeditSeg {
                                text: text.to_owned(),
                                style,
                            });
                        }
                    }
                    continue;
                }
                st |= style::HIGHLIGHT;
            }
            segments.push(PreeditSeg { text, style: st });
        }
        if s.at_end()
            && let Some(gh) = &s.ghost
        {
            segments.push(PreeditSeg {
                text: gh.clone(),
                style: style::GHOST,
            });
        }
        if let Some(PaletteMode { query, .. }) =
            s.cand.as_ref().and_then(|mode| mode.palette.as_ref())
        {
            let hint = if query.is_empty() {
                "搜尋／點選符號".to_owned()
            } else {
                format!("搜尋 {query}")
            };
            cursor += hint.len();
            segments.push(PreeditSeg {
                text: hint,
                style: style::GHOST | style::SYMBOL_PICKER,
            });
        }
        let cands = match &s.cand {
            Some(c) => {
                let page = c.page_size(s.page_size);
                let window = ime_protocol::MAX_ITEMS / page * page;
                let start = c.selected / window * window;
                let end = (start + window).min(c.items.len());
                Action::Candidates {
                    items: c.items[start..end].iter().map(|x| x.text.clone()).collect(),
                    selected: (c.selected - start) as u32,
                }
            }
            None => Action::Candidates {
                items: vec![],
                selected: 0,
            },
        };
        vec![
            Action::Preedit {
                segments,
                cursor: cursor as u32,
            },
            cands,
        ]
    }

    fn commit(&mut self, ctx: CtxId, extra: Option<String>) -> Vec<Action> {
        let s = self.ctxs.get_mut(&ctx).unwrap();
        let mut text = s.text();
        if let Some(e) = extra {
            text.push_str(&e);
        }
        let words = s.words(&s.segments);
        let learned = s.learned_words(&*self.lex);
        s.context.push_committed(&text);
        s.prime_after_commit = true;
        let (program, record) = s.meta();
        Self::clear(s);
        let mut acts = vec![];
        for (zhuyin, word) in learned {
            self.effects.push(Effect::WordLearned {
                ctx,
                program: program.clone(),
                zhuyin,
                text: word,
                record,
            });
        }
        if !text.is_empty() {
            self.effects.push(Effect::Committed {
                ctx,
                program,
                text: text.clone(),
                words,
                record,
            });
            acts.push(Action::Commit(text));
        }
        acts.extend(self.render(ctx));
        acts
    }

    fn accept_ghost(&mut self, ctx: CtxId, one_word: bool) -> Vec<Action> {
        let s = self.ctxs.get_mut(&ctx).unwrap();
        let Some(ghost) = s.ghost.take() else {
            return vec![];
        };
        let cut = if one_word {
            s.ghost_breaks.first().copied()
        } else {
            None
        };
        let Some(cut) = cut.filter(|&c| c > 0 && c < ghost.chars().count()) else {
            return self.commit(ctx, Some(ghost));
        };
        let at = ghost
            .char_indices()
            .nth(cut)
            .map_or(ghost.len(), |(i, _)| i);
        let rest = ghost[at..].to_string();
        let breaks: Vec<usize> = s
            .ghost_breaks
            .iter()
            .filter(|&&b| b > cut)
            .map(|b| b - cut)
            .collect();
        let mut actions = self.commit(ctx, Some(ghost[..at].to_string()));
        actions.retain(|a| matches!(a, Action::Commit(_)));
        let s = self.ctxs.get_mut(&ctx).unwrap();
        s.ghost = Some(rest);
        s.ghost_breaks = breaks;
        actions.extend(self.render(ctx));
        actions
    }

    fn commit_leading(&mut self, ctx: CtxId, n: usize) -> Vec<Action> {
        let s = self.ctxs.get_mut(&ctx).unwrap();
        let n = n.min(s.segments.len());
        let Some(end) = s.segments[..n].last().map(|g| g.raw.end) else {
            return vec![];
        };
        let prefix = &s.segments[..n];
        let text: String = prefix.iter().map(|g| s.seg_text(g)).collect();
        let words = s.words(prefix);
        let learned = s.learned_words_in(prefix, &*self.lex);
        let cut = end;
        s.raw.drain(..cut);
        s.cursor = s.cursor.saturating_sub(cut);
        s.overrides = s
            .overrides
            .drain()
            .filter(|((b, _), _)| *b >= cut)
            .map(|((b, e), o)| ((b - cut, e - cut), o))
            .collect();
        s.picks.retain_mut(|p| {
            if p.span.start < cut {
                return false;
            }
            p.span.start -= cut;
            p.span.end -= cut;
            true
        });
        s.segments.drain(..n);
        for g in &mut s.segments {
            g.raw = g.raw.start - cut..g.raw.end - cut;
        }
        s.last_auto = None;
        s.cand = None;
        s.decoder.invalidate();
        s.context.push_committed(&text);
        s.prime_after_commit = true;
        let (program, record) = s.meta();
        for (zhuyin, word) in learned {
            self.effects.push(Effect::WordLearned {
                ctx,
                program: program.clone(),
                zhuyin,
                text: word,
                record,
            });
        }
        if text.is_empty() {
            return vec![];
        }
        self.effects.push(Effect::Committed {
            ctx,
            program,
            text: text.clone(),
            words,
            record,
        });
        vec![Action::Commit(text)]
    }

    fn clear(s: &mut CtxState) {
        s.raw.clear();
        s.cursor = 0;
        s.stops.clear();
        s.spans.clear();
        s.overrides.clear();
        s.picks.clear();
        s.segments.clear();
        s.cand = None;
        s.surrounding_changed_while_choosing = false;
        s.last_auto = None;
        s.invalidate_prediction(s.generation + 1);
    }
}

#[cfg(test)]
mod tests;
