use super::*;
use std::sync::OnceLock;

const LEARN_MIN_CHARS: usize = 2;
const LEARN_MAX_CHARS: usize = 6;

#[derive(Debug, Clone)]
pub(super) struct Override {
    pub(super) text: String,
    pub(super) locked: bool,
    pub(super) auto: bool,
}

impl Override {
    /// Chosen by the model rather than the user, so later input may change it.
    pub(super) fn is_tentative(&self) -> bool {
        self.auto && !self.locked
    }
}

#[derive(Debug, Clone)]
pub(super) struct Pick {
    pub(super) span: Span,
    pub(super) text: String,
    corrected: bool,
}

impl Pick {
    pub(super) fn raw(&self) -> Range<usize> {
        self.span.start..self.span.end
    }
}

#[derive(Debug, Clone)]
pub(super) struct CandMode {
    pub(super) palette: Option<PaletteMode>,
    pub(super) items: Vec<Candidate>,
    pub(super) selected: usize,
}

impl CandMode {
    pub(super) fn page_size(&self, configured: usize) -> usize {
        if self.palette.as_ref().is_some_and(|palette| palette.grid) {
            GRID_PAGE_SIZE
        } else {
            configured
        }
    }
}

pub(super) type WordEdit = (Range<usize>, String);

#[derive(Debug, Clone)]
pub(super) struct AutoEdit {
    pub(super) added: Vec<WordEdit>,
    pub(super) original: Vec<WordEdit>,
}

pub(super) fn overlaps(a: &Range<usize>, b: &Range<usize>) -> bool {
    a.start < b.end && b.start < a.end
}

#[derive(Default)]
pub(super) struct CtxState {
    pub(super) program: String,
    pub(super) caps: u32,
    pub(super) auto_casing: bool,
    pub(super) auto_correct: bool,
    /// Keys of a syllable the model may read as an English name.
    pub(super) job_reading: Option<(Range<usize>, String, String)>,
    /// The name the model just read, for Backspace to take back.
    pub(super) last_reading: Option<(Range<usize>, String, String)>,
    pub(super) raw: Vec<RawKey>,
    pub(super) cursor: usize,
    pub(super) stops: Vec<usize>,
    pub(super) spans: Vec<Span>,
    pub(super) picks: Vec<Pick>,
    pub(super) overrides: HashMap<(usize, usize), Override>,
    pub(super) segments: Vec<Segment>,
    pub(super) agreements: Vec<Agreement>,
    pub(super) generation: u64,
    pub(super) preparation: OnceLock<Arc<()>>,
    pub(super) ghost: Option<String>,
    pub(super) local_ghost: bool,
    /// The ghost finishes the English word being typed.
    pub(super) word_ghost: bool,
    /// Last character of text slid out of the composition still being typed.
    pub(super) slid: Option<char>,
    pub(super) ghost_withdrawn: bool,
    pub(super) ghost_breaks: Vec<usize>,
    pub(super) cand: Option<CandMode>,
    pub(super) page_size: usize,
    pub(super) context: ContextBuffer,
    pub(super) surrounding_changed_while_choosing: bool,
    pub(super) prime_after_commit: bool,
    pub(super) recent: Arc<Recent>,
    pub(super) pronoun_hint: Option<&'static str>,
    pub(super) repairs: Vec<typo::Repair>,
    // A rejected correction freezes only the prefix through the undo
    // point. A later, disjoint word may still be repaired.
    pub(super) repair_floor: usize,
    pub(super) last_auto: Option<AutoEdit>,
    pub(super) job_alts: Vec<Option<Vec<WordEdit>>>,
    /// What `job_alts` changes, when that is not the composition on screen.
    pub(super) job_base: Option<Vec<Segment>>,
    /// End of the completed prefix already considered by the model.
    pub(super) reviewed_end: Option<usize>,
    pub(super) refined: u8,
    pub(super) decoder: Decoder,
    pub(super) segment_cache: SegmentCache,
    pub(super) last_used: u64,
}

impl CtxState {
    pub(super) fn preparation_token(&self) -> Weak<()> {
        // Only the live context holds a strong reference. Its removal also
        // cancels any snapshot, without locking the engine from the worker.
        Arc::downgrade(self.preparation.get_or_init(|| Arc::new(())))
    }

    pub(super) fn cancel_preparation(&mut self) {
        self.preparation.take();
    }

    pub(super) fn invalidate_model(&mut self, generation: u64) {
        self.cancel_preparation();
        self.generation = generation;
        self.job_alts.clear();
        self.job_base = None;
        self.job_reading = None;
        self.reviewed_end = None;
        self.refined = 0;
    }

    pub(super) fn withdraw_prediction(&mut self, generation: u64) {
        self.ghost_withdrawn |= self.ghost.is_some() && self.at_end();
        self.invalidate_prediction(generation);
    }

    pub(super) fn invalidate_prediction(&mut self, generation: u64) {
        self.invalidate_model(generation);
        self.ghost = None;
        self.local_ghost = false;
        self.word_ghost = false;
        self.ghost_breaks.clear();
    }

    pub(super) fn disabled(&self) -> bool {
        self.caps & caps::PASSWORD != 0
    }

    pub(super) fn ctrl_punct(caps: u32, key: &KeyEvent) -> Option<char> {
        let ch = key.ch?;
        if key.mods & mods::CTRL == 0 || key.mods & (mods::ALT | mods::SUPER) != 0 {
            return None;
        }
        if ch == '[' && caps & caps::TERMINAL != 0 {
            return None;
        }
        punct::fullwidth(ch)
    }

    pub(super) fn record(&self) -> bool {
        self.caps & (caps::PASSWORD | caps::SENSITIVE | caps::TERMINAL) == 0
    }

    pub(super) fn words(&self, segments: &[Segment]) -> Vec<String> {
        segments
            .iter()
            .filter(|g| g.kind == SegKind::Zh && !g.pending)
            .map(|g| self.seg_text(g))
            .filter(|t| !t.is_empty() && !t.chars().any(|c| c.is_ascii()) && !is_zhuyin_text(t))
            .map(Cow::into_owned)
            .collect()
    }

    pub(super) fn learned_words_in(
        &self,
        segments: &[Segment],
        lex: &dyn Lexicon,
    ) -> Vec<(String, String)> {
        let mut out = Vec::new();
        let mut flush = |run: &mut Vec<&Segment>| {
            let text: String = run.iter().map(|g| g.text.as_str()).collect();
            let syls: Vec<_> = run
                .iter()
                .flat_map(|g| g.syllables.iter().copied())
                .collect();
            let n = text.chars().count();
            run.clear();
            if !(LEARN_MIN_CHARS..=LEARN_MAX_CHARS).contains(&n)
                || n != syls.len()
                || lex.lookup(&syls).iter().any(|e| e.text == text)
            {
                return;
            }
            let zhuyin: Vec<String> = syls.iter().map(ToString::to_string).collect();
            out.push((zhuyin.join(" "), text));
        };
        let mut run = Vec::new();
        for g in segments {
            if g.kind == SegKind::Zh && !g.pending && g.locked && !is_zhuyin_text(&g.text) {
                run.push(g);
            } else {
                flush(&mut run);
            }
        }
        flush(&mut run);
        // Learn the committed context of a correction. Boosting 「在」 alone,
        // for example, also boosts it when the next sentence calls for 「再」.
        let eligible = |g: &Segment| {
            g.kind == SegKind::Zh
                && !g.pending
                && g.text.chars().all(crate::lexicon::is_han)
                && g.text.chars().count() == g.syllables.len()
                && g.syllables.iter().all(|y| !y.is_pending())
        };
        for run in segments.split(|g| !eligible(g)) {
            let (Some(first), Some(last)) = (run.first(), run.last()) else {
                continue;
            };
            let syls: Vec<_> = run
                .iter()
                .flat_map(|g| g.syllables.iter().copied())
                .collect();
            if !(LEARN_MIN_CHARS..=PREEDIT_CHARS).contains(&syls.len())
                || !self.picks.iter().any(|p| {
                    p.corrected && first.raw.start <= p.span.start && p.span.end <= last.raw.end
                })
            {
                continue;
            }
            let text: String = run.iter().map(|g| g.text.as_str()).collect();
            if !out.iter().any(|(_, word)| word == &text) {
                let zhuyin: Vec<_> = syls.iter().map(ToString::to_string).collect();
                out.push((zhuyin.join(" "), text));
            }
        }
        out
    }

    pub(super) fn meta(&self) -> (String, bool) {
        (self.program.clone(), self.record())
    }

    pub(super) fn at_end(&self) -> bool {
        self.cursor == self.raw.len()
    }

    /// The character in the editor that the composition continues from.
    fn lead(&self) -> Option<char> {
        self.slid.or_else(|| {
            let known = self.context.from_editor();
            self.context.text().chars().next_back().filter(|_| known)
        })
    }

    /// Whether automatic spacing puts a space before each segment.
    pub(super) fn gaps(&self, segments: &[Segment], enabled: bool) -> Vec<bool> {
        let mut gaps = vec![false; segments.len()];
        if !enabled {
            return gaps;
        }
        let mut prev = self.lead().map_or(Script::Other, Script::of);
        for (gap, g) in gaps.iter_mut().zip(segments) {
            let text = self.seg_text(g);
            let script = |c: char| match g.kind {
                // Unfinished syllables show their keys, which are not English.
                SegKind::Zh if Script::of(c) != Script::Han => Script::Other,
                _ => Script::of(c),
            };
            let mut chars = text.chars();
            let Some(first) = chars.next() else { continue };
            *gap = prev.meets(script(first), first);
            prev = script(chars.next_back().unwrap_or(first));
        }
        gaps
    }

    pub(super) fn text(&self) -> String {
        self.segments.iter().map(|g| self.seg_text(g)).collect()
    }

    pub(super) fn seg_text<'a>(&self, g: &'a Segment) -> Cow<'a, str> {
        if g.locked || g.kind != SegKind::Zh {
            return Cow::Borrowed(&g.text);
        }
        if let [y] = g.syllables.as_slice()
            && g.text == y.to_string()
        {
            return Cow::Owned(self.raw[g.raw.clone()].iter().map(|k| k.ch).collect());
        }
        if !g.pending {
            return Cow::Borrowed(&g.text);
        }
        let n = g.syllables.last().map_or(0, |y| y.base().chars().count());
        let tail = g.raw.end.saturating_sub(n).max(g.raw.start);
        let mut t: String = g
            .text
            .chars()
            .take(g.syllables.len().saturating_sub(1))
            .collect();
        t.extend(self.raw[tail..g.raw.end].iter().map(|k| k.ch));
        Cow::Owned(t)
    }

    pub(super) fn insert_key(&mut self, key: RawKey) {
        let at = self.cursor;
        self.repairs.retain(|fix| fix.word.end <= at);
        self.reshape_choices(at, at, 1);
        if at < self.repair_floor {
            self.repair_floor += 1;
        }
        self.raw.insert(at, key);
        self.cursor += 1;
    }

    pub(super) fn remove_keys(&mut self, r: Range<usize>) {
        self.repairs.retain(|fix| fix.word.end <= r.start);
        let n = r.len();
        self.reshape_choices(r.start, r.end, -(n as isize));
        self.repair_floor -= r.end.min(self.repair_floor) - r.start.min(self.repair_floor);
        self.raw.drain(r.clone());
        if self.cursor >= r.end {
            self.cursor -= n;
        } else if self.cursor > r.start {
            self.cursor = r.start;
        }
    }

    pub(super) fn shows_char(&self, sp: &Span) -> bool {
        let SpanKind::Zhuyin(y) = &sp.kind else {
            return false;
        };
        let Some(g) = self
            .segments
            .iter()
            .find(|g| g.raw.start <= sp.start && sp.end <= g.raw.end)
        else {
            return false;
        };
        if g.locked {
            return true;
        }
        if g.kind != SegKind::Zh || (g.syllables.len() == 1 && g.text == y.to_string()) {
            return false;
        }
        !(g.pending && sp.end == g.raw.end)
    }

    pub(super) fn deletion(&self, at: usize, before: bool) -> Range<usize> {
        self.zh_spans()
            .find(|sp| if before { sp.end == at } else { sp.start == at })
            .filter(|sp| self.shows_char(sp))
            .map_or(if before { at - 1..at } else { at..at + 1 }, |sp| {
                sp.start..sp.end
            })
    }

    fn reshape_choices(&mut self, lo: usize, hi: usize, delta: isize) {
        let shift = |(b, e): (usize, usize)| {
            (
                b.checked_add_signed(delta).unwrap(),
                e.checked_add_signed(delta).unwrap(),
            )
        };
        self.picks.retain_mut(|pick| {
            if pick.span.end <= lo {
                true
            } else if pick.span.start >= hi {
                (pick.span.start, pick.span.end) = shift((pick.span.start, pick.span.end));
                true
            } else {
                false
            }
        });
        for ((b, e), o) in std::mem::take(&mut self.overrides) {
            if e <= lo {
                self.overrides.insert((b, e), o);
            } else if b >= hi {
                self.overrides.insert(shift((b, e)), o);
            } else {
                for (r, part) in self.split_override(b, e, &o, lo, hi) {
                    let r = if r.0 >= hi { shift(r) } else { r };
                    self.overrides.insert(r, part);
                }
            }
        }
    }

    pub(super) fn split_override(
        &self,
        b: usize,
        e: usize,
        o: &Override,
        lo: usize,
        hi: usize,
    ) -> Vec<((usize, usize), Override)> {
        let parts: Vec<&Span> = self
            .spans
            .iter()
            .filter(|sp| sp.start >= b && sp.end <= e)
            .collect();
        let chars: Vec<char> = o.text.chars().collect();
        let tiles = parts.first().is_some_and(|p| p.start == b)
            && parts.last().is_some_and(|p| p.end == e)
            && parts
                .iter()
                .all(|sp| matches!(sp.kind, SpanKind::Zhuyin(_)));
        if !tiles || chars.len() != parts.len() {
            return Vec::new();
        }
        let left = parts.iter().take_while(|sp| sp.end <= lo).count();
        let right = parts
            .iter()
            .position(|sp| sp.start >= hi)
            .unwrap_or(parts.len());
        let piece = |text: &[char]| Override {
            text: text.iter().collect(),
            locked: o.locked,
            auto: o.auto,
        };
        let mut out = Vec::new();
        if left > 0 {
            out.push(((b, parts[left - 1].end), piece(&chars[..left])));
        }
        if right < parts.len() {
            out.push(((parts[right].start, e), piece(&chars[right..])));
        }
        out
    }

    pub(super) fn prev_stop(&self) -> usize {
        let i = self.stops.partition_point(|&p| p < self.cursor);
        self.stops[..i].last().copied().unwrap_or(0)
    }

    pub(super) fn next_stop(&self) -> usize {
        let i = self.stops.partition_point(|&p| p <= self.cursor);
        self.stops.get(i).copied().unwrap_or(self.raw.len())
    }

    /// Fixed words and characters for the decoder, apart from the correction
    /// at `skip`. The model settles characters. Where words begin and end
    /// stays open, because a correction cannot know what will follow it.
    pub(super) fn constraints(
        &self,
        spans: &[Span],
        skip: Option<(usize, usize)>,
    ) -> (Vec<Lock>, Vec<Lock>) {
        let mut locks: Vec<_> = self.literal_picks().collect();
        let mut picks = self.character_picks();
        for (&(b, e), o) in self.overrides.iter().filter(|(r, _)| Some(**r) != skip) {
            match self.corrected_characters(spans, (b, e)) {
                Some(chars) => picks.extend(
                    chars
                        .into_iter()
                        .filter(|c| !self.picks.iter().any(|p| overlaps(&p.raw(), &c.raw))),
                ),
                None => locks.push(Lock {
                    raw: b..e,
                    text: o.text.clone(),
                }),
            }
        }
        picks.sort_by_key(|p| p.raw.start);
        (locks, picks)
    }

    /// One lock per syllable of a Chinese correction by the model.
    pub(super) fn corrected_characters(
        &self,
        spans: &[Span],
        range: (usize, usize),
    ) -> Option<Vec<Lock>> {
        let o = self.overrides.get(&range).filter(|o| o.is_tentative())?;
        let from = spans.partition_point(|sp| sp.start < range.0);
        let to = spans.partition_point(|sp| sp.end <= range.1);
        let inside = spans.get(from..to)?;
        let tiles = inside.first()?.start == range.0
            && inside.last()?.end == range.1
            && inside.len() == o.text.chars().count()
            && inside
                .iter()
                .zip(o.text.chars())
                .all(|(sp, c)| matches!(sp.kind, SpanKind::Zhuyin(_)) && crate::lexicon::is_han(c));
        tiles.then(|| {
            inside
                .iter()
                .zip(o.text.chars())
                .map(|(sp, c)| Lock {
                    raw: sp.start..sp.end,
                    text: c.to_string(),
                })
                .collect()
        })
    }

    pub(super) fn literal_picks(&self) -> impl Iterator<Item = Lock> + '_ {
        self.picks
            .iter()
            .filter(|p| matches!(p.span.kind, SpanKind::Zhuyin(_)) && is_zhuyin_text(&p.text))
            .map(|p| Lock {
                raw: p.raw(),
                text: p.text.clone(),
            })
    }

    pub(super) fn clear_overlapping(&mut self, r: &Range<usize>, keep_locked: bool) {
        self.overrides
            .retain(|&(b, e), o| !overlaps(&(b..e), r) || (keep_locked && o.locked));
    }

    pub(super) fn zh_spans(&self) -> impl Iterator<Item = &Span> {
        self.spans
            .iter()
            .filter(|sp| matches!(sp.kind, SpanKind::Zhuyin(_)))
    }

    pub(super) fn en_word(&self, at: impl Fn(&Segment) -> bool) -> Option<&Segment> {
        self.segments.iter().find(|g| {
            // Macros share the English segment representation but may contain
            // entire paragraphs. Only run spelling edits on individual words.
            g.kind == SegKind::En
                && at(g)
                && g.text.len() <= Costs::default().max_en_word
                && g.text.chars().all(|c| c.is_ascii_alphabetic() || c == '\'')
                && g.text.chars().any(|c| c.is_ascii_alphabetic())
        })
    }

    pub(super) fn pending_letter_run(&self) -> Option<Range<usize>> {
        let g = self.segments.iter().find(|g| g.raw.end == self.cursor)?;
        if g.kind != SegKind::Zh || !g.pending || g.locked {
            return None;
        }
        let letter = |k: &RawKey| k.ch.is_ascii_alphabetic() && k.hint != LangHint::Zh;
        let start = self.raw[..self.cursor]
            .iter()
            .rposition(|k| !letter(k))
            .map_or(0, |p| p + 1);
        (start < self.cursor).then_some(start..self.cursor)
    }

    pub(super) fn zhuyin_of(&self, r: &Range<usize>) -> String {
        self.spans
            .iter()
            .filter(|sp| sp.start >= r.start && sp.end <= r.end)
            .filter_map(|sp| match &sp.kind {
                SpanKind::Zhuyin(y) => Some(y.to_string()),
                SpanKind::English(_) => None,
            })
            .collect::<Vec<_>>()
            .join(" ")
    }

    pub(super) fn pick(&mut self, candidate: &Candidate) -> bool {
        let picks = if candidate.syllables == 0 {
            vec![Pick {
                span: Span {
                    start: candidate.raw.start,
                    end: candidate.raw.end,
                    kind: SpanKind::English(candidate.text.clone()),
                },
                text: candidate.text.clone(),
                corrected: false,
            }]
        } else {
            let start = self
                .spans
                .partition_point(|sp| sp.start < candidate.raw.start);
            let Some(spans) = self.spans.get(start..start + candidate.syllables) else {
                return false;
            };
            if spans
                .first()
                .is_none_or(|sp| sp.start != candidate.raw.start)
                || spans.last().is_none_or(|sp| sp.end != candidate.raw.end)
                || !spans
                    .iter()
                    .all(|sp| matches!(sp.kind, SpanKind::Zhuyin(_)))
            {
                return false;
            }
            if let [span] = spans {
                vec![Pick {
                    span: span.clone(),
                    text: candidate.text.clone(),
                    corrected: self.is_correction(span, &candidate.text),
                }]
            } else {
                if candidate.text.chars().count() != spans.len() {
                    return false;
                }
                spans
                    .iter()
                    .cloned()
                    .zip(candidate.text.chars())
                    .map(|(span, c)| {
                        let text = c.to_string();
                        let corrected = self.is_correction(&span, &text);
                        Pick {
                            span,
                            text,
                            corrected,
                        }
                    })
                    .collect()
            }
        };
        self.clear_picks(&candidate.raw);
        let at = self
            .picks
            .partition_point(|p| p.span.start < candidate.raw.start);
        self.picks.splice(at..at, picks);
        true
    }

    fn is_correction(&self, span: &Span, text: &str) -> bool {
        let Some(new) = text.chars().next().filter(|&c| crate::lexicon::is_han(c)) else {
            return false;
        };
        if self.picks.iter().any(|p| {
            p.corrected && p.span.start == span.start && p.span.end == span.end && p.text == text
        }) {
            return true;
        }
        self.segments
            .iter()
            .find(|g| {
                g.kind == SegKind::Zh
                    && !g.pending
                    && g.raw.start <= span.start
                    && span.end <= g.raw.end
                    && g.text.chars().count() == g.syllables.len()
            })
            .and_then(|g| {
                let i = self
                    .zh_spans()
                    .filter(|p| g.raw.start <= p.start && p.end <= span.start)
                    .count();
                g.text.chars().nth(i)
            })
            .is_some_and(|old| old != new && crate::lexicon::is_han(old))
    }

    pub(super) fn clear_picks(&mut self, range: &Range<usize>) {
        self.picks.retain(|p| !overlaps(&p.raw(), range));
    }

    pub(super) fn character_picks(&self) -> Vec<Lock> {
        self.picks
            .iter()
            .filter(|p| matches!(p.span.kind, SpanKind::Zhuyin(_)) && !is_zhuyin_text(&p.text))
            .map(|p| Lock {
                raw: p.raw(),
                text: p.text.clone(),
            })
            .collect()
    }

    pub(super) fn seg_before_cursor(&self, pred: impl Fn(&Segment) -> bool) -> Option<usize> {
        self.segments
            .iter()
            .rposition(|g| g.raw.start < self.cursor && pred(g))
    }

    pub(super) fn zh_text_offset(&self, g: &Segment, text: &str, raw: usize) -> Option<usize> {
        if raw == g.raw.start {
            return Some(0);
        }
        if raw == g.raw.end {
            return Some(text.len());
        }
        if !g.raw.contains(&raw)
            || g.kind != SegKind::Zh
            || g.pending
            || text.chars().count() != g.syllables.len()
        {
            return None;
        }
        let first = self.spans.partition_point(|sp| sp.start < g.raw.start);
        let at = self.spans.binary_search_by_key(&raw, |sp| sp.start).ok()?;
        text.char_indices()
            .nth(at - first)
            .map(|(offset, _)| offset)
    }

    pub(super) fn cursor_chars_in(&self, g: &Segment, text: &str) -> usize {
        let len = text.chars().count();
        let rel = self.cursor - g.raw.start;
        if g.kind != SegKind::Zh || len == g.raw.len() {
            return rel.min(len);
        }
        let start = self.stops.partition_point(|&p| p <= g.raw.start);
        let end = self.stops.partition_point(|&p| p < g.raw.end);
        let inner = &self.stops[start..end];
        let done = inner.partition_point(|&p| p <= self.cursor);
        let partial = if g.pending && !g.locked && done == inner.len() {
            self.cursor - inner.last().copied().unwrap_or(g.raw.start)
        } else {
            0
        };
        (done + partial).min(len)
    }
}

#[derive(Debug, Clone)]
pub(super) struct PaletteMode {
    pub shortcut: char,
    pub query: String,
    pub grid: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Script {
    Han,
    Latin,
    Other,
}

impl Script {
    pub(super) fn of(c: char) -> Self {
        match c {
            '\u{3400}'..='\u{9fff}' | '\u{f900}'..='\u{faff}' => Script::Han,
            c if c.is_ascii_alphanumeric() || "%+#".contains(c) => Script::Latin,
            _ => Script::Other,
        }
    }

    /// Whether a space belongs between this and the character after it.
    pub(super) fn meets(self, next: Script, first: char) -> bool {
        matches!(
            (self, next),
            (Script::Han, Script::Latin) | (Script::Latin, Script::Han)
        ) && (next == Script::Han || first.is_ascii_alphanumeric())
    }
}
