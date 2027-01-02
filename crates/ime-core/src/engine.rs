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
use crate::segment::{Costs, SegmentCache, Span, SpanKind};
use crate::{LangHint, RawKey};
use ime_protocol::{
    Action, CtxId, KeyEvent, NamedKey, PreeditSeg, Response, ShellMsg, caps, mods, style,
};
use std::borrow::Cow;
use std::collections::HashMap;
use std::ops::Range;
use std::sync::{Arc, Weak};

mod candidates;
mod composition;
mod prediction;
mod slide;
mod state;
mod typo;
mod window;

pub use prediction::{EdgeBatchRanker, EdgeRanker, EdgeSelector, LlmPreparation, PreparedLlm};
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
    /// Put a space between Chinese and English letters or digits.
    pub auto_space: bool,
    /// Write known names the usual way, such as `GitHub` for `github`.
    pub auto_casing: bool,
    /// Fix clear English typos, and let the model read a name typed as Zhuyin.
    pub auto_correct: bool,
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
            auto_space: false,
            auto_casing: false,
            auto_correct: false,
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

const REFINE_ROUNDS: u8 = 3;
const WORD_COMPLETION_CONF: f32 = 0.15;
const PREEDIT_CHARS: usize = 20;
const KEYS_PER_PREEDIT_CHAR: usize = 5;
// Allow a word to be inserted at the start of a full composition without
// committing through the cursor. Keep a finite bound even for repeated Home.
const INSERT_RESERVE: usize = 32;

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

fn pass() -> Response {
    pass_with(Vec::new())
}

/// State needed to answer key tests without applying them to the engine.
#[derive(Default)]
pub struct KeyPreview {
    pub caps: u32,
    pub composing: bool,
    pub candidates: bool,
    pub ghost: bool,
}

impl KeyPreview {
    pub fn would_handle(&self, keymap: &dyn Keymap, key: &KeyEvent) -> bool {
        if self.caps & caps::PASSWORD != 0 {
            return false;
        }
        if CtxState::ctrl_punct(self.caps, key).is_some() {
            return true;
        }
        if key.mods & (mods::CTRL | mods::ALT | mods::SUPER) != 0 {
            return false;
        }
        if !self.composing && self.ghost && matches!(key.named, NamedKey::Right | NamedKey::Tab) {
            return true;
        }
        if self.candidates {
            return true;
        }
        if key.named != NamedKey::None {
            return self.composing;
        }
        key.ch.is_some_and(|c| {
            c.is_ascii()
                && !c.is_control()
                && (self.composing
                    || (key.mods & mods::KEYPAD == 0 && can_start_preedit(keymap, c)))
        })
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
            s.segment_cache.clear();
            s.repairs.clear();
            s.recent = Arc::default();
            s.decoder.invalidate();
            s.withdraw_prediction(self.tick);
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

    pub fn set_auto_space(&mut self, on: bool) {
        self.cfg.auto_space = on;
    }

    pub fn set_auto_casing(&mut self, on: bool) {
        self.cfg.auto_casing = on;
        for s in self.ctxs.values_mut() {
            s.auto_casing = on;
        }
    }

    pub fn set_auto_correct(&mut self, on: bool) {
        self.cfg.auto_correct = on;
        for s in self.ctxs.values_mut() {
            s.auto_correct = on;
        }
    }

    pub fn set_ghost_chars(&mut self, limit: usize) {
        if self.cfg.ghost_chars == limit {
            return;
        }
        self.cfg.ghost_chars = limit;
        self.tick += 1;
        for s in self.ctxs.values_mut() {
            s.withdraw_prediction(self.tick);
        }
    }

    pub fn set_llm(&mut self, on: bool) {
        if self.cfg.enable_llm == on {
            return;
        }
        self.cfg.enable_llm = on;
        if !on {
            // Invalidate jobs already sent to the worker, even if the model
            // is re-enabled before they return. Local phrases remain usable.
            self.tick += 1;
            for s in self.ctxs.values_mut() {
                if s.local_ghost {
                    s.invalidate_model(self.tick);
                } else {
                    s.withdraw_prediction(self.tick);
                }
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
        let auto_casing = self.cfg.auto_casing;
        let auto_correct = self.cfg.auto_correct;
        self.ctxs.entry(ctx).or_insert_with(|| CtxState {
            auto_casing,
            auto_correct,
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
                let changed = s.context.set_surrounding_bytes(&text, cursor as usize);
                if !s.raw.is_empty() {
                    if changed {
                        let recompute = s.cand.is_none();
                        s.surrounding_changed_while_choosing = !recompute;
                        return pass_with(self.refresh(ctx, recompute));
                    }
                } else if changed || s.prime_after_commit {
                    let dismiss = changed && s.ghost.is_some();
                    if dismiss {
                        s.invalidate_prediction(self.tick);
                    }
                    self.prime(ctx);
                    if dismiss {
                        return pass_with(self.render(ctx));
                    }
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

    /// Predicts whether a key is consumed without changing the composition.
    /// A key that passes through can still produce actions when dispatched.
    pub fn would_handle_key(&self, ctx: CtxId, key: &KeyEvent) -> bool {
        let state = self.ctxs.get(&ctx);
        KeyPreview {
            caps: state.map_or(0, |s| s.caps),
            composing: state.is_some_and(|s| !s.raw.is_empty()),
            candidates: state.is_some_and(|s| s.cand.is_some()),
            ghost: state.is_some_and(|s| s.ghost.is_some()),
        }
        .would_handle(&*self.keymap, key)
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

        if let Some(p) = CtxState::ctrl_punct(s.caps, &key) {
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
                if let Some(reading) = s.last_reading.take() {
                    self.take_back_reading(ctx, reading);
                } else if let Some(edit) = s.last_auto.take() {
                    let from: String = edit.added.iter().map(|(_, t)| t.as_str()).collect();
                    for (r, _) in &edit.added {
                        s.clear_overlapping(r, true);
                    }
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
                } else if s.at_end()
                    && let Some(r) = s.repairs.last().filter(|r| r.word.end == s.cursor)
                {
                    let word = r.word.clone();
                    s.clear_overlapping(&word, true);
                    s.repairs.pop();
                    s.repair_floor = s.cursor;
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
                s.last_reading = None;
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
                s.last_reading = None;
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
        let keypad = key.mods & mods::KEYPAD != 0;
        if empty && (keypad || !can_start_preedit(&*self.keymap, c)) {
            return pass();
        }

        if keypad && let Some(wide) = punct::wide_form(c) {
            // Like half-width punctuation, it never joins the keys around it.
            return self.insert(
                ctx,
                RawKey {
                    ch: wide,
                    hint: LangHint::En,
                },
            );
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
        s.last_reading = None;
        eat(self.typed(ctx, max_keys))
    }

    fn typed(&mut self, ctx: CtxId, max_keys: usize) -> Vec<Action> {
        let s = self.ctxs.get_mut(&ctx).unwrap();
        Self::recompute(s, &*self.keymap, &*self.lex, &self.en, &self.cfg.costs);
        if !s.at_end() {
            return self.refresh(ctx, false);
        }
        let Some(n) = slide_cut(
            s,
            &*self.lex,
            &*self.keymap,
            self.cfg.preedit_chars.saturating_mul(2),
            max_keys,
        ) else {
            return self.refresh(ctx, false);
        };
        if n >= s.segments.len() {
            return self.commit(ctx, None);
        }
        let mut acts = self.commit_leading(ctx, n);
        // Sliding only shifts the retained suffix. Keep its review until
        // the pending syllable finishes, just as for an ordinary append.
        let s = self.ctxs.get_mut(&ctx).unwrap();
        Self::recompute(s, &*self.keymap, &*self.lex, &self.en, &self.cfg.costs);
        acts.extend(self.refresh(ctx, false));
        acts
    }

    fn toggle_lang(&mut self, ctx: CtxId) -> Vec<Action> {
        let s = self.ctxs.get_mut(&ctx).unwrap();
        let Some(i) = s.seg_before_cursor(|g| !g.text.trim().is_empty()) else {
            return vec![];
        };
        s.repairs.clear();
        let target = &s.segments[i];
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
        s.last_reading = None;
        let (program, record) = s.meta();
        self.effects.push(Effect::LangToggled {
            ctx,
            program,
            to_english,
            record,
        });
        self.changed(ctx)
    }

    fn changed(&mut self, ctx: CtxId) -> Vec<Action> {
        self.refresh(ctx, true)
    }

    fn render(&self, ctx: CtxId) -> Vec<Action> {
        let Some(s) = self.ctxs.get(&ctx) else {
            return vec![];
        };
        let selected = s.cand.as_ref().and_then(|c| c.items.get(c.selected));
        let mut segments = Vec::new();
        let mut cursor = 0usize;
        let gaps = s.gaps(&s.segments, self.cfg.auto_space);
        for (g, gap) in s.segments.iter().zip(gaps) {
            if gap {
                segments.push(PreeditSeg {
                    text: " ".to_owned(),
                    style: style::UNDERLINE,
                });
                cursor += usize::from(g.raw.start < s.cursor);
            }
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
            segments.push(PreeditSeg {
                text: text.into_owned(),
                style: st,
            });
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
        let mut actions = self.commit_all(ctx, extra);
        actions.extend(self.render(ctx));
        actions
    }

    fn commit_all(&mut self, ctx: CtxId, extra: Option<String>) -> Vec<Action> {
        let actions = self.commit_segments(ctx, self.ctxs[&ctx].segments.len(), extra);
        Self::clear(self.ctxs.get_mut(&ctx).unwrap());
        actions
    }

    fn commit_segments(&mut self, ctx: CtxId, n: usize, extra: Option<String>) -> Vec<Action> {
        let auto_space = self.cfg.auto_space;
        let s = self.ctxs.get_mut(&ctx).unwrap();
        let prefix = &s.segments[..n];
        let mut text = String::new();
        for (g, gap) in prefix.iter().zip(s.gaps(prefix, auto_space)) {
            if gap {
                text.push(' ');
            }
            text.push_str(&s.seg_text(g));
        }
        let meets = |a: Option<char>, b: Option<char>| {
            auto_space
                && a.zip(b)
                    .is_some_and(|(a, b)| Script::of(a).meets(Script::of(b), b))
        };
        if let Some(extra) = extra {
            if meets(text.chars().next_back(), extra.chars().next()) {
                text.push(' ');
            }
            text.push_str(&extra);
        }
        let words = s.words(prefix);
        let learned = s.learned_words_in(prefix, &*self.lex);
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

    fn accept_ghost(&mut self, ctx: CtxId, one_word: bool) -> Vec<Action> {
        let s = self.ctxs.get_mut(&ctx).unwrap();
        let Some(mut ghost) = s.ghost.take() else {
            return vec![];
        };
        if s.word_ghost {
            return self.finish_word(ctx, &ghost);
        }
        let cut = if one_word {
            s.ghost_breaks.first().copied().unwrap_or(0)
        } else {
            0
        };
        let Some((at, _)) = ghost.char_indices().nth(cut).filter(|(at, _)| *at > 0) else {
            return self.commit(ctx, Some(ghost));
        };
        let rest = ghost.split_off(at);
        let mut breaks = std::mem::take(&mut s.ghost_breaks);
        breaks.retain_mut(|b| {
            if *b <= cut {
                return false;
            }
            *b -= cut;
            true
        });
        let mut actions = self.commit_all(ctx, Some(ghost));
        let s = self.ctxs.get_mut(&ctx).unwrap();
        s.ghost = Some(rest);
        s.ghost_breaks = breaks;
        actions.extend(self.render(ctx));
        actions
    }

    /// Types the rest of an English word, leaving it in the composition.
    fn finish_word(&mut self, ctx: CtxId, rest: &str) -> Vec<Action> {
        let max_keys = self
            .cfg
            .max_raw_keys
            .max(self.cfg.preedit_chars.saturating_mul(KEYS_PER_PREEDIT_CHAR));
        let s = self.ctxs.get_mut(&ctx).unwrap();
        let Some(word) = s.segments.last().map(|g| g.raw.clone()) else {
            return vec![];
        };
        // Keep the finished word from being read as Zhuyin.
        for k in &mut s.raw[word] {
            k.hint = LangHint::En;
        }
        for ch in rest.chars() {
            s.insert_key(RawKey {
                ch,
                hint: LangHint::En,
            });
        }
        s.last_auto = None;
        s.last_reading = None;
        self.typed(ctx, max_keys)
    }

    /// Reads the keys as Zhuyin again after the model read them as a name.
    fn take_back_reading(&mut self, ctx: CtxId, (keys, zh, name): (Range<usize>, String, String)) {
        let s = self.ctxs.get_mut(&ctx).unwrap();
        for k in &mut s.raw[keys] {
            if k.ch != ' ' {
                k.hint = LangHint::Zh;
            }
        }
        let (program, record) = s.meta();
        *self.reverted.entry((zh.clone(), name.clone())).or_default() += 1;
        self.effects.push(Effect::AutoCorrectionReverted {
            ctx,
            program,
            from: name,
            to: zh,
            record,
        });
    }

    fn commit_leading(&mut self, ctx: CtxId, n: usize) -> Vec<Action> {
        let actions = self.commit_segments(ctx, n, None);
        let s = self.ctxs.get_mut(&ctx).unwrap();
        s.slid = s.segments[..n]
            .iter()
            .rev()
            .find_map(|g| s.seg_text(g).chars().next_back());
        let cut = s.segments[n - 1].raw.end;
        s.repairs.retain_mut(|r| r.shift(cut));
        s.repair_floor = s.repair_floor.saturating_sub(cut);
        s.reviewed_end = s.reviewed_end.filter(|&end| end > cut).map(|end| end - cut);
        s.spans.retain_mut(|span| {
            if span.start < cut {
                return false;
            }
            span.start -= cut;
            span.end -= cut;
            true
        });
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
        s.last_reading = None;
        s.cand = None;
        s.decoder.invalidate();
        actions
    }

    fn clear(s: &mut CtxState) {
        s.repairs.clear();
        s.repair_floor = 0;
        s.raw.clear();
        s.segment_cache.clear();
        s.cursor = 0;
        s.stops.clear();
        s.spans.clear();
        s.overrides.clear();
        s.picks.clear();
        s.segments.clear();
        s.slid = None;
        s.cand = None;
        s.surrounding_changed_while_choosing = false;
        s.last_auto = None;
        s.last_reading = None;
        s.invalidate_prediction(s.generation + 1);
    }
}

#[cfg(test)]
mod tests;
