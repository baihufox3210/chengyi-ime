mod candidates;
mod insertion;
mod nbest;
use nbest::NbestCache;

mod action;
mod boundary;
mod complement;
mod compound;
mod discourse;
mod frontier;
pub(crate) use compound::{Join, compound_join};
mod revision;
mod sequence;
mod subject;

use crate::grammar::Agreement;
use crate::lexicon::{
    BOUNDARY, Entry, Lexicon, LookupBuffer, LookupEntry, bigram_after, bigram_before, context_tail,
    is_han,
};
use crate::segment::{Span, SpanKind};
use crate::syllable::Syllable;
use revision::Revision;

use std::cmp::Ordering;
use std::collections::{BinaryHeap, HashSet};
use std::ops::Range;

const EPS: f32 = 1e-6;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SegKind {
    Zh,
    En,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Segment {
    pub text: String,
    pub raw: Range<usize>,
    pub kind: SegKind,
    pub syllables: Vec<Syllable>,
    pub alternatives: Vec<String>,
    pub pending: bool,
    pub locked: bool,
    pub auto_corrected: bool,
}

#[derive(Debug, Clone, PartialEq)]
pub struct DecodeConfig {
    pub unknown_syllable_cost: f32,
    pub max_alternatives: usize,
    pub segment_penalty: f32,
    pub grammar: bool,
}

impl Default for DecodeConfig {
    fn default() -> Self {
        DecodeConfig {
            unknown_syllable_cost: 30.0,
            max_alternatives: 9,
            segment_penalty: 0.0,
            grammar: true,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Lock {
    pub raw: Range<usize>,
    pub text: String,
}

#[derive(Clone, Copy)]
pub(crate) struct Constraints<'a> {
    pub(crate) locks: &'a [Lock],
    pub(crate) picks: &'a [Lock],
}

impl<'a> Constraints<'a> {
    fn words(locks: &'a [Lock]) -> Self {
        Self { locks, picks: &[] }
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct Candidate {
    pub text: String,
    pub raw: Range<usize>,
    pub syllables: usize,
    pub cost: f32,
}

pub fn decode(spans: &[Span], lex: &dyn Lexicon) -> Vec<Segment> {
    Decoder::default().decode(spans, lex, &[])
}

pub fn decode_with(spans: &[Span], lex: &dyn Lexicon, cfg: &DecodeConfig) -> Vec<Segment> {
    Decoder::new(cfg.clone()).decode(spans, lex, &[])
}

#[derive(Debug, Default)]
pub struct Decoder {
    cfg: DecodeConfig,
    runs: Vec<RunCache>,
    lead: String,
    nbest_cache: NbestCache,
    revision: Revision,
    agreements: Vec<Agreement>,
}

impl Decoder {
    pub fn new(cfg: DecodeConfig) -> Self {
        Self {
            cfg,
            ..Self::default()
        }
    }

    pub fn set_lead(&mut self, lead: &str) {
        lead.clone_into(&mut self.lead);
    }

    pub fn lead(&self) -> &str {
        &self.lead
    }

    pub fn config(&self) -> &DecodeConfig {
        &self.cfg
    }

    pub fn set_config(&mut self, cfg: DecodeConfig) {
        if cfg != self.cfg {
            self.cfg = cfg;
            self.invalidate();
        }
    }

    pub fn agreements(&self) -> &[Agreement] {
        &self.agreements
    }

    pub fn invalidate(&mut self) {
        self.runs.clear();
        self.revision = Revision::default();
        self.nbest_cache.clear();
    }

    pub fn decode(&mut self, spans: &[Span], lex: &dyn Lexicon, locks: &[Lock]) -> Vec<Segment> {
        self.decode_inner(
            spans,
            lex,
            Constraints::words(locks),
            self.cfg.max_alternatives,
            "",
        )
    }

    pub(crate) fn decode_without_alternatives(
        &mut self,
        spans: &[Span],
        lex: &dyn Lexicon,
        constraints: Constraints<'_>,
        right: &str,
    ) -> Vec<Segment> {
        self.decode_inner(spans, lex, constraints, 0, right)
    }

    fn decode_inner(
        &mut self,
        spans: &[Span],
        lex: &dyn Lexicon,
        constraints: Constraints<'_>,
        max_alts: usize,
        right: &str,
    ) -> Vec<Segment> {
        let mut out = Vec::new();
        let mut run_idx = 0;
        self.agreements.clear();
        let groups: Vec<&[Span]> = spans.chunk_by(|a, b| is_zh(a) == is_zh(b)).collect();
        for (gi, &group) in groups.iter().enumerate() {
            if !is_zh(&group[0]) {
                out.extend(group.iter().filter_map(english_segment));
                continue;
            }
            if self.runs.len() == run_idx {
                self.runs.push(RunCache::default());
            }
            let lead = if gi == 0 { self.lead.as_str() } else { "" };
            let before = match gi {
                0 => self.lead.as_str(),
                _ => groups[gi - 1].last().map_or("", typed_text),
            };
            let suffix = if gi + 1 == groups.len() { right } else { "" };
            let after = groups
                .get(gi + 1)
                .map_or(suffix, |next| typed_text(&next[0]));
            let alone = !before.ends_with(char::is_alphanumeric)
                && !after.starts_with(char::is_alphanumeric);
            let items = run_items(group);
            let run = Run {
                spans: group,
                syls: items.iter().map(|it| it.0).collect(),
                items,
                lex,
                cfg: &self.cfg,
                lead,
                right: suffix,
                alone,
                max_alts,
            };
            let cache = &mut self.runs[run_idx];
            let words = cache.decode(&run, constraints);
            if self.cfg.grammar {
                let (words, agreements) =
                    self.revision.revise(&run, constraints, cache.cost, words);
                out.extend(words);
                self.agreements.extend(agreements);
            } else {
                out.extend(words);
            }
            run_idx += 1;
        }
        self.runs.truncate(run_idx);
        out
    }

    pub fn prefixes<'a>(
        &self,
        spans: &[Span],
        lex: &'a dyn Lexicon,
        before: Before<'a>,
    ) -> Prefixes<'a> {
        self.prefixes_with_picks(spans, lex, before, &[])
    }

    pub(crate) fn prefixes_with_picks<'a>(
        &self,
        spans: &[Span],
        lex: &'a dyn Lexicon,
        before: Before<'a>,
        picks: &[Lock],
    ) -> Prefixes<'a> {
        let items = run_items(spans);
        let syls: Vec<Syllable> = items.iter().map(|x| x.0).collect();
        let mut lattice = Lattice::default();
        let locks = map_locks(&items, Constraints { locks: &[], picks });
        lattice.extend(&syls, &locks, 0, lex, &self.cfg, before);
        Prefixes {
            lattice,
            items,
            syls,
            lex,
            before,
        }
    }

    pub fn path_cost(
        &self,
        segs: &[Segment],
        lex: &dyn Lexicon,
        before: Before,
        next: Option<&str>,
    ) -> Option<f32> {
        self.path_cost_to(segs, lex, before, next.into())
    }

    pub(crate) fn path_cost_to(
        &self,
        segs: &[Segment],
        lex: &dyn Lexicon,
        before: Before,
        after: After,
    ) -> Option<f32> {
        let mut total = 0.0;
        let mut prev: Option<&Segment> = None;
        for g in segs {
            let cost = lex
                .candidates(&g.syllables)
                .into_iter()
                .find(|e| e.text == g.text)?
                .cost;
            let link = match prev {
                Some(p) => {
                    let joined: Vec<_> = p.syllables.iter().chain(&g.syllables).cloned().collect();
                    lex.backoff(&p.text) - lex.bigram(&p.text, &g.text)
                        + split_penalty(lex, &joined, &p.text, &g.text)
                }
                None => -before.bonus(lex, &g.text),
            };
            total += cost + self.cfg.segment_penalty + link;
            prev = Some(g);
        }
        if let Some(p) = prev.map(|g| g.text.as_str()) {
            total -= after.bonus(lex, p) - after.backoff(lex.backoff(p));
        }
        Some(total)
    }
}

// Nats. Heavier weights start to split set phrases the other way.
const SPLIT_PENALTY: f32 = 2.0;

/// Cost of cutting the last character off a long dictionary word, where it
/// can pair with what follows. The corpus segmentation keeps such a word
/// whole, so those pair scores must not outweigh the word itself.
fn split_penalty(lex: &dyn Lexicon, syls: &[Syllable], prev: &str, next: &str) -> f32 {
    let len = syls.len();
    // A leading single character is often a verb before its object, as in
    // 加 一點, even when the dictionary also lists both together.
    if len < 3 || next.chars().nth(1).is_some() || !lex.has_prefix(syls) {
        return 0.0;
    }
    let whole = lex
        .candidates(syls)
        .iter()
        .any(|e| e.text.strip_prefix(prev).is_some_and(|rest| rest == next));
    if whole { SPLIT_PENALTY } else { 0.0 }
}

#[derive(Clone, Copy)]
pub(crate) enum After<'a> {
    Nothing,
    Word(&'a str),
    Text(&'a str),
}

impl<'a> From<Option<&'a str>> for After<'a> {
    fn from(word: Option<&'a str>) -> Self {
        word.map_or(Self::Nothing, Self::Word)
    }
}

impl<'a> After<'a> {
    pub(crate) fn right(text: &'a str, can_resegment: bool) -> Self {
        // Keep the dictionary's prior for a single syllable, where there
        // is no word boundary to move within the composition.
        if can_resegment && text.starts_with(is_han) {
            Self::Text(text)
        } else {
            Self::Word(BOUNDARY)
        }
    }

    fn bonus(self, lex: &dyn Lexicon, prev: &str) -> f32 {
        match self {
            Self::Nothing => 0.0,
            Self::Word(word) => lex.bigram(prev, word),
            Self::Text(text) => bigram_before(lex, prev, text),
        }
    }

    fn backoff(self, cost: f32) -> f32 {
        match self {
            Self::Nothing => 0.0,
            _ => cost,
        }
    }
}

const SPAN_ENTRIES: usize = 16;
// Limit extra predecessor searches on the per-keystroke hot path.
const CONTEXT_PROBES: usize = 4;
const BEAM: f32 = 24.0;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Before<'a> {
    Nothing,
    Word(&'a str),
    Text(&'a str),
}

impl<'a> Before<'a> {
    fn lead(text: &'a str) -> Self {
        if text.is_empty() {
            Before::Nothing
        } else {
            Before::Text(text)
        }
    }

    fn bonus(self, lex: &dyn Lexicon, next: &str) -> f32 {
        match self {
            Before::Nothing => lex.bigram(BOUNDARY, next),
            Before::Word(w) => lex.bigram(w, next),
            Before::Text(t) => bigram_after(lex, t, next),
        }
    }

    fn cap(self, lex: &dyn Lexicon) -> Option<f32> {
        match self {
            Before::Nothing => lex.bigram_cap(BOUNDARY),
            Before::Word(w) => lex.bigram_cap(w),
            Before::Text(t) if t.chars().next_back().is_some_and(is_han) => {
                let tail = context_tail(t);
                tail.char_indices()
                    .filter_map(|(i, _)| lex.bigram_cap(&tail[i..]))
                    .reduce(f32::max)
            }
            Before::Text(_) => lex.bigram_cap(BOUNDARY),
        }
    }
}

pub struct Prefixes<'a> {
    lattice: Lattice,
    items: Vec<(Syllable, usize, usize)>,
    syls: Vec<Syllable>,
    lex: &'a dyn Lexicon,
    before: Before<'a>,
}

impl Prefixes<'_> {
    pub fn nbest(
        &self,
        syllables: usize,
        k: usize,
        next: Option<&str>,
    ) -> Vec<(f32, Vec<Segment>)> {
        self.nbest_with_penalty(syllables, k, next.into(), |_| 0.0)
    }

    // The penalty must be nonnegative so a partial path's decoder cost is
    // still a lower bound. Returned costs include the penalty.
    pub(crate) fn nbest_with_penalty(
        &self,
        syllables: usize,
        k: usize,
        after: After,
        penalty: impl Fn(&[Segment]) -> f32,
    ) -> Vec<(f32, Vec<Segment>)> {
        let n = syllables.min(self.syls.len());
        self.lattice
            .kbest(
                &self.items,
                &self.syls[..n],
                self.lex,
                self.before,
                after,
                k,
                penalty,
            )
            .into_iter()
            .map(|p| (p.cost, p.segments))
            .collect()
    }
}

#[derive(Debug, Clone, PartialEq)]
struct RunLock {
    start: usize,
    end: usize,
    text: String,
    pick: bool,
}

#[derive(Debug, Clone)]
struct Node {
    from: usize,
    entry: usize,
    cost: f32,
    locked: bool,
    span: usize,
    best: f32,
    count: usize,
    back: usize,
    cap: Option<f32>,
    out: f32,
}

impl Node {
    fn exit(&self) -> f32 {
        self.best + self.out
    }

    fn beats(&self, exit: f32, count: usize) -> bool {
        better(self.exit(), self.count, exit, count)
    }
}

fn better(cost: f32, count: usize, best: f32, best_count: usize) -> bool {
    cost < best - EPS || ((cost - best).abs() <= EPS && count < best_count)
}

#[derive(Default)]
struct Order {
    any: usize,
    plain: Option<usize>,
    capped: Vec<usize>,
}

impl Order {
    fn reset(&mut self, nodes: &[Node]) {
        let pick = |it: &mut dyn Iterator<Item = usize>| {
            it.fold(None, |acc: Option<usize>, i| match acc {
                Some(b) if !nodes[i].beats(nodes[b].exit(), nodes[b].count) => Some(b),
                _ => Some(i),
            })
        };
        let any = pick(&mut (0..nodes.len())).unwrap_or(0);
        let plain = pick(&mut (0..nodes.len()).filter(|&i| nodes[i].cap.is_none()));
        self.capped.clear();
        self.capped
            .extend((0..nodes.len()).filter(|&i| nodes[i].cap.is_some()));
        let bound = |i: usize| nodes[i].exit() - nodes[i].cap.unwrap_or(0.0);
        self.capped.sort_by(|&a, &b| bound(a).total_cmp(&bound(b)));
        self.any = any;
        self.plain = plain;
    }

    fn lower_bound(&self, nodes: &[Node]) -> f32 {
        let plain = self.plain.map_or(f32::INFINITY, |i| nodes[i].exit());
        let capped = self.capped.first().map_or(f32::INFINITY, |&i| {
            nodes[i].exit() - nodes[i].cap.unwrap_or(0.0)
        });
        plain.min(capped)
    }
}

// A cached lattice outlives the lookup borrow. Pack the retained UTF-8
// strings together, recording byte ends only at complete word boundaries.
#[derive(Debug, Clone)]
struct SpanWords {
    text: String,
    ends: Vec<(usize, f32)>,
}

impl SpanWords {
    fn new(entries: &[LookupEntry<'_>]) -> Self {
        let mut text = String::with_capacity(entries.iter().map(|e| e.text.len()).sum());
        let mut ends = Vec::with_capacity(entries.len());
        for e in entries {
            text.push_str(&e.text);
            ends.push((text.len(), e.cost));
        }
        Self { text, ends }
    }

    fn word(&self, i: usize) -> &str {
        let start = if i == 0 { 0 } else { self.ends[i - 1].0 };
        &self.text[start..self.ends[i].0]
    }
}

#[derive(Debug, Default)]
struct Lattice {
    nodes: Vec<Vec<Node>>,
    spans: Vec<Vec<SpanWords>>,
}

impl Lattice {
    fn prefix(&self, p: usize) -> Lattice {
        Lattice {
            nodes: self.nodes[..=p].to_vec(),
            spans: self.spans[..=p].to_vec(),
        }
    }

    fn text(&self, pos: usize, node: &Node) -> &str {
        if pos == 0 {
            ""
        } else {
            self.spans[pos][node.span].word(node.entry)
        }
    }

    #[allow(clippy::too_many_arguments)]
    fn link(
        &self,
        lex: &dyn Lexicon,
        syls: &[Syllable],
        before: Before,
        k: usize,
        prev: &Node,
        next: &str,
    ) -> f32 {
        if k == 0 {
            before.bonus(lex, next)
        } else if prev.cap.is_none() {
            0.0
        } else {
            let text = self.text(k, prev);
            let end = (k + next.chars().count()).min(syls.len());
            lex.bigram(text, next) - split_penalty(lex, &syls[prev.from..end], text, next)
        }
    }

    fn tail(&self, lex: &dyn Lexicon, n: usize, node: &Node, after: After) -> f32 {
        let bonus = if n > 0 && node.cap.is_some() {
            after.bonus(lex, self.text(n, node))
        } else {
            0.0
        };
        bonus - after.backoff(node.out)
    }

    fn prune(&mut self, k: usize) {
        let v = &mut self.nodes[k];
        let Some(min) = v.iter().map(|x| x.best).min_by(f32::total_cmp) else {
            return;
        };
        v.retain(|x| x.best <= min + BEAM);
    }

    #[allow(clippy::too_many_arguments)]
    fn best_pred(
        &self,
        order: &Order,
        k: usize,
        lex: &dyn Lexicon,
        before: Before,
        next: &str,
        syls: &[Syllable],
    ) -> (usize, f32, usize) {
        let nodes = &self.nodes[k];
        let mut best = order.plain.map(|i| (i, nodes[i].exit(), nodes[i].count));
        for &i in &order.capped {
            let p = &nodes[i];
            let bound = p.exit() - p.cap.unwrap_or(0.0);
            if let Some((_, v, _)) = best
                && bound > v + EPS
            {
                break;
            }
            let v = p.exit() - self.link(lex, syls, before, k, p, next);
            if best.is_none_or(|(_, bv, bc)| better(v, p.count, bv, bc)) {
                best = Some((i, v, p.count));
            }
        }
        best.unwrap_or((order.any, nodes[order.any].exit(), nodes[order.any].count))
    }

    #[allow(clippy::too_many_arguments)]
    fn extend(
        &mut self,
        syls: &[Syllable],
        locks: &[RunLock],
        p: usize,
        lex: &dyn Lexicon,
        cfg: &DecodeConfig,
        before: Before,
    ) {
        let n = syls.len();
        let max_len = lex.max_word_len();
        self.nodes.resize_with(n + 1, Vec::new);
        self.spans.resize_with(n + 1, Vec::new);
        for row in &mut self.nodes[p + 1..] {
            row.clear();
        }
        for row in &mut self.spans[p + 1..] {
            row.clear();
        }
        if p == n && p > 0 {
            return;
        }
        if p == 0 {
            self.nodes[0].clear();
            self.nodes[0].push(Node {
                from: 0,
                entry: 0,
                cost: 0.0,
                locked: false,
                span: 0,
                best: 0.0,
                count: 0,
                back: usize::MAX,
                cap: before.cap(lex),
                out: 0.0,
            });
            self.spans[0].clear();
        }

        let mut picks = Vec::new();
        for l in locks.iter().filter(|l| l.pick) {
            if picks.is_empty() {
                picks.resize(n, None);
            }
            picks[l.start] = Some(l.text.as_str());
        }
        let lo = locks
            .iter()
            .filter(|l| l.end > p)
            .map(|l| l.start)
            .fold(p.saturating_sub(max_len.saturating_sub(1)), usize::min);

        // Locks are sorted and disjoint, so one forward scan supplies both
        // the lock at k and the next boundary without per-position tables.
        let mut words = locks.iter().filter(|l| !l.pick && l.start >= lo).peekable();
        // Scratch storage is local to this extension, never retained by the prefix cache.
        let mut order = Order::default();
        let mut made = Vec::new();
        let mut lookup = LookupBuffer::default();
        for k in lo..n {
            if k > p {
                self.prune(k);
            }
            let locked = words.next_if(|l| l.start == k);

            if self.nodes[k].is_empty() {
                continue;
            }
            order.reset(&self.nodes[k]);

            if let Some(l) = locked {
                if l.end > p {
                    let pred = &self.nodes[k][order.any];
                    let node = Node {
                        from: k,
                        entry: 0,
                        cost: cfg.segment_penalty,
                        locked: true,
                        span: self.spans[l.end].len(),
                        best: pred.exit() + cfg.segment_penalty,
                        count: pred.count + 1,
                        back: order.any,
                        cap: lex.bigram_cap(&l.text),
                        out: lex.backoff(&l.text),
                    };
                    self.spans[l.end].push(SpanWords {
                        text: l.text.clone(),
                        ends: vec![(l.text.len(), cfg.segment_penalty)],
                    });
                    self.nodes[l.end].push(node);
                }
                continue;
            }

            let next_lock = words.peek().map_or(n, |l| l.start);
            for end in (k.max(p) + 1)..=(k + max_len).min(next_lock) {
                if joins_pending(syls, k, end) && picks.get(end - 1).is_none_or(Option::is_none) {
                    break;
                }
                let seg = &syls[k..end];
                let prefix = lex.has_prefix(seg);
                if prefix {
                    lex.candidates_into(seg, &mut lookup);
                } else {
                    lookup.entries.clear();
                }
                let entries = &mut lookup.entries;
                let required = picks.get(k..end).unwrap_or_default();
                if required.iter().any(Option::is_some) {
                    entries.retain(|e| {
                        e.text.chars().count() == required.len()
                            && e.text.chars().zip(required).all(|(c, pick)| {
                                pick.is_none_or(|text| {
                                    text.len() == c.len_utf8() && text.starts_with(c)
                                })
                            })
                    });
                }
                if entries.is_empty() && seg.len() == 1 {
                    entries.push(Entry {
                        text: picks
                            .get(k)
                            .copied()
                            .flatten()
                            .map_or_else(|| seg[0].to_string().into(), Into::into),
                        cost: cfg.unknown_syllable_cost,
                    });
                }
                if !entries.is_empty() {
                    let span = self.spans[end].len();
                    let make_node = |entry: usize| {
                        let e = &entries[entry];
                        let (back, val, count) =
                            self.best_pred(&order, k, lex, before, &e.text, syls);
                        let cost = e.cost + cfg.segment_penalty;
                        Node {
                            from: k,
                            entry,
                            cost,
                            locked: false,
                            span,
                            best: val + cost,
                            count: count + 1,
                            back,
                            cap: None,
                            out: 0.0,
                        }
                    };
                    let limit = entries.len().min(SPAN_ENTRIES.max(cfg.max_alternatives));
                    made.extend((0..limit).map(make_node));
                    if limit < entries.len() && !order.capped.is_empty() {
                        // Keep the original candidates available for later bigram scoring.
                        let cutoff = made
                            .iter()
                            .map(|node| node.best)
                            .fold(f32::NEG_INFINITY, f32::max);
                        let bound = order.lower_bound(&self.nodes[k]);
                        for (entry, e) in
                            entries.iter().enumerate().skip(limit).take(CONTEXT_PROBES)
                        {
                            if bound + (e.cost + cfg.segment_penalty) >= cutoff - EPS {
                                continue;
                            }
                            let node = make_node(entry);
                            if node.best < cutoff - EPS {
                                made.push(node);
                            }
                        }
                    }
                    for (entry, node) in made.iter_mut().enumerate() {
                        if entry != node.entry {
                            entries.swap(entry, node.entry);
                            node.entry = entry;
                        }
                        node.cap = lex.bigram_cap(&entries[entry].text);
                        node.out = lex.backoff(&entries[entry].text);
                    }
                    let words = SpanWords::new(&entries[..made.len()]);
                    self.nodes[end].append(&mut made);
                    self.spans[end].push(words);
                }
                if !prefix {
                    break;
                }
            }
        }
        self.prune(n);
    }

    #[allow(clippy::too_many_arguments)]
    fn alternatives<'a>(
        &'a self,
        pos: usize,
        node: &Node,
        syls: &[Syllable],
        lex: &dyn Lexicon,
        before: Before,
        max_alts: usize,
        ranked: &mut Vec<(f32, &'a str)>,
    ) -> Vec<String> {
        if max_alts == 0 {
            return Vec::new();
        }
        let prev = &self.nodes[node.from][node.back];
        let text = self.text(pos, node);
        let words = &self.spans[pos][node.span];
        ranked.clear();
        ranked.reserve(words.ends.len() - 1);
        for (i, &(_, cost)) in words.ends.iter().enumerate() {
            let word = words.word(i);
            if word != text {
                let bonus = if node.locked {
                    0.0
                } else {
                    self.link(lex, syls, before, node.from, prev, word)
                };
                ranked.push((cost - bonus, word));
            }
        }
        ranked.sort_unstable_by(|a, b| a.0.total_cmp(&b.0).then_with(|| a.1.cmp(b.1)));
        std::iter::once(text.to_string())
            .chain(ranked.iter().map(|(_, t)| t.to_string()))
            .take(max_alts)
            .collect()
    }

    fn segment(
        &self,
        items: &[(Syllable, usize, usize)],
        syls: &[Syllable],
        end: usize,
        node: &Node,
    ) -> Segment {
        Segment {
            text: self.text(end, node).to_string(),
            raw: items[node.from].1..items[end - 1].2,
            kind: SegKind::Zh,
            syllables: syls[node.from..end].to_vec(),
            alternatives: Vec::new(),
            pending: syls[end - 1].is_pending(),
            locked: node.locked,
            auto_corrected: false,
        }
    }

    fn best_path(
        &self,
        items: &[(Syllable, usize, usize)],
        syls: &[Syllable],
        lex: &dyn Lexicon,
        before: Before,
        max_alts: usize,
        after: After,
    ) -> (f32, Vec<Segment>) {
        let n = syls.len();
        let last = &self.nodes[n];
        let total = |i: usize| last[i].best - self.tail(lex, n, &last[i], after);
        let Some(mut i) = (0..last.len()).reduce(|b, i| {
            if better(total(i), last[i].count, total(b), last[b].count) {
                i
            } else {
                b
            }
        }) else {
            return (f32::INFINITY, Vec::new());
        };
        let cost = total(i);
        let mut words = Vec::with_capacity(last[i].count);
        let mut ranked = Vec::new();
        let mut pos = n;
        while pos > 0 {
            let node = &self.nodes[pos][i];
            let mut seg = self.segment(items, syls, pos, node);
            seg.alternatives =
                self.alternatives(pos, node, syls, lex, before, max_alts, &mut ranked);
            words.push(seg);
            i = node.back;
            pos = node.from;
        }
        words.reverse();
        (cost, words)
    }
}

#[derive(Debug, Default)]
struct RunCache {
    syls: Vec<Syllable>,
    lead: String,
    locks: Vec<RunLock>,
    max_len: usize,
    lattice: Lattice,
    cost: f32,
}

// Immutable input shared by the initial decode and all grammar revisions.
struct Run<'a> {
    spans: &'a [Span],
    items: Vec<(Syllable, usize, usize)>,
    syls: Vec<Syllable>,
    lex: &'a dyn Lexicon,
    cfg: &'a DecodeConfig,
    lead: &'a str,
    right: &'a str,
    alone: bool,
    max_alts: usize,
}

fn first_lock_diff(a: &[RunLock], b: &[RunLock], n: usize) -> Option<usize> {
    let i = a.iter().zip(b).take_while(|(x, y)| x == y).count();
    match (a.get(i), b.get(i)) {
        (None, None) => None,
        (x, y) => Some(x.map_or(n, |l| l.start).min(y.map_or(n, |l| l.start))),
    }
}

impl RunCache {
    fn decode(&mut self, run: &Run<'_>, constraints: Constraints<'_>) -> Vec<Segment> {
        let (lex, lead) = (run.lex, run.lead);
        let (items, syls) = (&run.items, &run.syls);
        let max_len = lex.max_word_len();
        let run_locks = map_locks(items, constraints);

        let p = if self.max_len == max_len && self.lead == lead && !self.lattice.nodes.is_empty() {
            self.syls
                .iter()
                .zip(syls)
                .take_while(|(a, b)| a == b)
                .count()
        } else {
            0
        };

        let p = first_lock_diff(&self.locks, &run_locks, syls.len()).map_or(p, |i| p.min(i));
        let before = Before::lead(lead);
        self.lattice
            .extend(syls, &run_locks, p, lex, run.cfg, before);
        let after = if syls.last().is_some_and(Syllable::is_pending) {
            After::Word(BOUNDARY)
        } else {
            After::right(run.right, syls.len() > 1)
        };
        let (cost, words) = self
            .lattice
            .best_path(items, syls, lex, before, run.max_alts, after);
        self.cost = cost;

        self.syls.clone_from(syls);
        lead.clone_into(&mut self.lead);
        self.locks = run_locks;
        self.max_len = max_len;
        words
    }
}

fn run_items(run: &[Span]) -> Vec<(Syllable, usize, usize)> {
    run.iter()
        .filter_map(|s| zh_syllable(s).map(|y| (y, s.start, s.end)))
        .collect()
}

fn joins_pending(syls: &[Syllable], from: usize, end: usize) -> bool {
    end - from > 1 && syls[end - 1].is_pending()
}

fn map_locks(items: &[(Syllable, usize, usize)], constraints: Constraints<'_>) -> Vec<RunLock> {
    let map = |l: &Lock, pick: bool| {
        let start = items.iter().position(|it| it.1 == l.raw.start)?;
        let last = items.iter().position(|it| it.2 == l.raw.end)?;
        (start <= last && (!pick || start == last)).then(|| RunLock {
            start,
            end: last + 1,
            text: l.text.clone(),
            pick,
        })
    };
    let picks: Vec<_> = constraints
        .picks
        .iter()
        .filter_map(|l| map(l, true))
        .collect();
    let mut mapped: Vec<_> = constraints
        .locks
        .iter()
        .filter_map(|l| map(l, false))
        .filter(|l| {
            picks
                .iter()
                .filter(|p| l.start <= p.start && p.start < l.end)
                .all(|p| {
                    l.text.chars().count() == l.end - l.start
                        && l.text
                            .chars()
                            .nth(p.start - l.start)
                            .is_some_and(|c| p.text.len() == c.len_utf8() && p.text.starts_with(c))
                })
        })
        .collect();
    mapped.sort_by_key(|l| l.start);

    let mut kept: Vec<RunLock> = Vec::with_capacity(mapped.len() + picks.len());
    for l in mapped {
        if kept.last().is_none_or(|prev| l.start >= prev.end) {
            kept.push(l);
        }
    }
    for pick in picks {
        if !kept
            .iter()
            .any(|l| l.start <= pick.start && pick.start < l.end)
        {
            kept.push(pick);
        }
    }
    kept.sort_by_key(|l| l.start);
    kept
}

fn is_zh(s: &Span) -> bool {
    matches!(s.kind, SpanKind::Zhuyin(_))
}

fn zh_syllable(s: &Span) -> Option<Syllable> {
    match s.kind {
        SpanKind::Zhuyin(y) => Some(y),
        SpanKind::English(_) => None,
    }
}

fn typed_text(s: &Span) -> &str {
    match &s.kind {
        SpanKind::English(w) => w,
        SpanKind::Zhuyin(_) => "",
    }
}

fn english_segment(s: &Span) -> Option<Segment> {
    match &s.kind {
        SpanKind::English(w) => Some(Segment {
            text: w.clone(),
            raw: s.start..s.end,
            kind: SegKind::En,
            syllables: Vec::new(),
            alternatives: Vec::new(),
            pending: false,
            locked: false,
            auto_corrected: false,
        }),
        SpanKind::Zhuyin(_) => None,
    }
}

#[cfg(test)]
mod tests;
