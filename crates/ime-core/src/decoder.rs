use crate::grammar::{self, Agreement, Grammar, WordCache};
use crate::lexicon::{BOUNDARY, Entry, Lexicon, bigram_after, context_tail, is_han};
use crate::segment::{Span, SpanKind};
use crate::syllable::Syllable;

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

#[derive(Debug, Default)]
struct Revision {
    words: WordCache,
    run: RunCache,
}

impl Decoder {
    pub fn new(cfg: DecodeConfig) -> Self {
        Decoder {
            cfg,
            runs: Vec::new(),
            lead: String::new(),
            nbest_cache: NbestCache::default(),
            revision: Revision::default(),
            agreements: Vec::new(),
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
        self.nbest_cache.runs.clear();
    }

    pub fn decode(&mut self, spans: &[Span], lex: &dyn Lexicon, locks: &[Lock]) -> Vec<Segment> {
        self.decode_inner(
            spans,
            lex,
            Constraints::words(locks),
            self.cfg.max_alternatives,
        )
    }

    pub(crate) fn decode_without_alternatives(
        &mut self,
        spans: &[Span],
        lex: &dyn Lexicon,
        constraints: Constraints<'_>,
    ) -> Vec<Segment> {
        self.decode_inner(spans, lex, constraints, 0)
    }

    fn decode_inner(
        &mut self,
        spans: &[Span],
        lex: &dyn Lexicon,
        constraints: Constraints<'_>,
        max_alts: usize,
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
            let after = groups.get(gi + 1).map_or("", |next| typed_text(&next[0]));
            let alone = !before.ends_with(char::is_alphanumeric)
                && !after.starts_with(char::is_alphanumeric);
            let run = &mut self.runs[run_idx];
            let words = run.decode(group, lex, &self.cfg, constraints, lead, max_alts);
            if self.cfg.grammar {
                let first = (run.cost, words);
                let (words, agreements) = revise(
                    &mut self.revision,
                    group,
                    lex,
                    &self.cfg,
                    constraints,
                    lead,
                    alone,
                    first,
                    max_alts,
                );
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

    pub fn candidates_at(
        &self,
        spans: &[Span],
        lex: &dyn Lexicon,
        raw_pos: usize,
    ) -> Vec<Candidate> {
        let Some(i) = spans.iter().position(|s| s.start == raw_pos && is_zh(s)) else {
            return Vec::new();
        };
        let syls: Vec<Syllable> = spans[i..].iter().map_while(zh_syllable).collect();
        let max_len = lex.max_word_len().min(syls.len());

        let mut out: Vec<Candidate> = Vec::new();
        let mut seen: HashSet<String> = HashSet::new();
        for len in (1..=max_len).rev() {
            let seg = &syls[..len];
            if !lex.has_prefix(seg) {
                continue;
            }
            let raw = spans[i].start..spans[i + len - 1].end;
            for e in lex.lookup(seg) {
                if seen.insert(e.text.clone()) {
                    out.push(Candidate {
                        text: e.text,
                        raw: raw.clone(),
                        syllables: len,
                        cost: e.cost,
                    });
                }
            }
        }

        if out.is_empty() && self.cfg.max_alternatives > 0 {
            out.push(Candidate {
                text: syls[0].to_string(),
                raw: spans[i].start..spans[i].end,
                syllables: 1,
                cost: self.cfg.unknown_syllable_cost,
            });
        }
        out
    }

    pub fn candidates_ending_at(
        &self,
        spans: &[Span],
        lex: &dyn Lexicon,
        raw_end: usize,
    ) -> Vec<Candidate> {
        let Some(j) = spans.iter().position(|s| s.end == raw_end && is_zh(s)) else {
            return Vec::new();
        };
        let first = spans[..j]
            .iter()
            .rposition(|s| !is_zh(s))
            .map_or(0, |p| p + 1);
        let syls: Vec<Syllable> = spans[first..=j].iter().filter_map(zh_syllable).collect();
        let m = syls.len();
        let max_len = lex.max_word_len().min(m);

        let mut out: Vec<Candidate> = Vec::new();
        let mut seen: HashSet<String> = HashSet::new();
        for len in (1..=max_len).rev() {
            let raw = spans[j + 1 - len].start..spans[j].end;
            for e in lex.lookup(&syls[m - len..]) {
                if seen.insert(e.text.clone()) {
                    out.push(Candidate {
                        text: e.text,
                        raw: raw.clone(),
                        syllables: len,
                        cost: e.cost,
                    });
                }
            }
        }

        if out.is_empty() && self.cfg.max_alternatives > 0 {
            out.push(Candidate {
                text: syls[m - 1].to_string(),
                raw: spans[j].start..spans[j].end,
                syllables: 1,
                cost: self.cfg.unknown_syllable_cost,
            });
        }
        out
    }

    pub fn nbest(
        &self,
        spans: &[Span],
        lex: &dyn Lexicon,
        locks: &[Lock],
        k: usize,
    ) -> Vec<Vec<Segment>> {
        self.nbest_scored(spans, lex, locks, k)
            .into_iter()
            .map(|(_, sent)| sent)
            .collect()
    }

    pub fn nbest_scored(
        &self,
        spans: &[Span],
        lex: &dyn Lexicon,
        locks: &[Lock],
        k: usize,
    ) -> Vec<(f32, Vec<Segment>)> {
        self.nbest_between(
            spans,
            lex,
            locks,
            k,
            Before::lead(&self.lead),
            Some(BOUNDARY),
        )
    }

    pub(crate) fn nbest_scored_cached(
        &mut self,
        spans: &[Span],
        lex: &dyn Lexicon,
        constraints: Constraints<'_>,
        k: usize,
    ) -> Vec<(f32, Vec<Segment>)> {
        let mut cache = std::mem::take(&mut self.nbest_cache);
        if cache.lead != self.lead {
            cache.lead.clone_from(&self.lead);
            cache.runs.clear();
        }
        let out = self.nbest_inner(
            spans,
            lex,
            constraints,
            k,
            Before::lead(&self.lead),
            Some(BOUNDARY),
            Some(&mut cache.runs),
        );
        self.nbest_cache = cache;
        out
    }

    pub fn nbest_between(
        &self,
        spans: &[Span],
        lex: &dyn Lexicon,
        locks: &[Lock],
        k: usize,
        before: Before,
        next: Option<&str>,
    ) -> Vec<(f32, Vec<Segment>)> {
        self.nbest_inner(spans, lex, Constraints::words(locks), k, before, next, None)
    }

    #[allow(clippy::too_many_arguments)]
    fn nbest_inner(
        &self,
        spans: &[Span],
        lex: &dyn Lexicon,
        constraints: Constraints<'_>,
        k: usize,
        before: Before,
        next: Option<&str>,
        mut cache: Option<&mut Vec<Vec<NbestRun>>>,
    ) -> Vec<(f32, Vec<Segment>)> {
        if k == 0 {
            return Vec::new();
        }
        let groups: Vec<&[Span]> = spans.chunk_by(|a, b| is_zh(a) == is_zh(b)).collect();
        let last = groups.len().saturating_sub(1);
        let mut parts: Vec<Vec<Path>> = Vec::new();
        for (gi, group) in groups.into_iter().enumerate() {
            if is_zh(&group[0]) {
                let before = if gi == 0 { before } else { Before::Nothing };
                let next = if gi == last { next } else { Some(BOUNDARY) };
                let slot = cache.as_deref_mut().map(|runs| {
                    if runs.len() <= gi {
                        runs.resize_with(gi + 1, Vec::new);
                    }
                    &mut runs[gi]
                });
                parts.push(run_nbest(
                    group,
                    lex,
                    &self.cfg,
                    constraints,
                    k,
                    before,
                    next,
                    slot,
                ));
            } else {
                parts.push(vec![Path {
                    cost: 0.0,
                    segments: group.iter().filter_map(english_segment).collect(),
                }]);
            }
        }
        combine(&parts, k)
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
        let mut total = 0.0;
        let mut prev: Option<&str> = None;
        for g in segs {
            let cost = lex
                .lookup(&g.syllables)
                .into_iter()
                .find(|e| e.text == g.text)?
                .cost;
            let link = match prev {
                Some(p) => lex.backoff(p) - lex.bigram(p, &g.text),
                None => -before.bonus(lex, &g.text),
            };
            total += cost + self.cfg.segment_penalty + link;
            prev = Some(&g.text);
        }
        if let (Some(p), Some(w)) = (prev, next) {
            total += lex.backoff(p) - lex.bigram(p, w);
        }
        Some(total)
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
        self.nbest_with_penalty(syllables, k, next, |_| 0.0)
    }

    // The penalty must be nonnegative so a partial path's decoder cost is
    // still a lower bound. Returned costs include the penalty.
    pub(crate) fn nbest_with_penalty(
        &self,
        syllables: usize,
        k: usize,
        next: Option<&str>,
        penalty: impl Fn(&[Segment]) -> f32,
    ) -> Vec<(f32, Vec<Segment>)> {
        let n = syllables.min(self.syls.len());
        self.lattice
            .kbest(
                &self.items,
                &self.syls[..n],
                self.lex,
                self.before,
                next,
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

struct Order {
    any: usize,
    plain: Option<usize>,
    capped: Vec<usize>,
}

impl Order {
    fn new(nodes: &[Node]) -> Order {
        let pick = |it: &mut dyn Iterator<Item = usize>| {
            it.fold(None, |acc: Option<usize>, i| match acc {
                Some(b) if !nodes[i].beats(nodes[b].exit(), nodes[b].count) => Some(b),
                _ => Some(i),
            })
        };
        let any = pick(&mut (0..nodes.len())).unwrap_or(0);
        let plain = pick(&mut (0..nodes.len()).filter(|&i| nodes[i].cap.is_none()));
        let mut capped: Vec<usize> = (0..nodes.len())
            .filter(|&i| nodes[i].cap.is_some())
            .collect();
        let bound = |i: usize| nodes[i].exit() - nodes[i].cap.unwrap_or(0.0);
        capped.sort_by(|&a, &b| bound(a).total_cmp(&bound(b)));
        Order { any, plain, capped }
    }

    fn lower_bound(&self, nodes: &[Node]) -> f32 {
        let plain = self.plain.map_or(f32::INFINITY, |i| nodes[i].exit());
        let capped = self.capped.first().map_or(f32::INFINITY, |&i| {
            nodes[i].exit() - nodes[i].cap.unwrap_or(0.0)
        });
        plain.min(capped)
    }
}

#[derive(Debug, Default)]
struct Lattice {
    nodes: Vec<Vec<Node>>,
    spans: Vec<Vec<Vec<Entry>>>,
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
            &self.spans[pos][node.span][node.entry].text
        }
    }

    fn link(&self, lex: &dyn Lexicon, before: Before, k: usize, prev: &Node, next: &str) -> f32 {
        if k == 0 {
            before.bonus(lex, next)
        } else if prev.cap.is_none() {
            0.0
        } else {
            lex.bigram(self.text(k, prev), next)
        }
    }

    fn tail(&self, lex: &dyn Lexicon, n: usize, node: &Node, next: Option<&str>) -> f32 {
        match next {
            Some(w) if n > 0 && node.cap.is_some() => lex.bigram(self.text(n, node), w) - node.out,
            Some(_) if n > 0 => -node.out,
            _ => 0.0,
        }
    }

    fn prune(&mut self, k: usize) {
        let v = &mut self.nodes[k];
        let Some(min) = v.iter().map(|x| x.best).min_by(f32::total_cmp) else {
            return;
        };
        v.retain(|x| x.best <= min + BEAM);
    }

    fn best_pred(
        &self,
        order: &Order,
        k: usize,
        lex: &dyn Lexicon,
        before: Before,
        next: &str,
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
            let v = p.exit() - self.link(lex, before, k, p, next);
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
        self.nodes.truncate(p + 1);
        self.spans.truncate(p + 1);
        self.nodes.resize_with(n + 1, Vec::new);
        self.spans.resize_with(n + 1, Vec::new);
        if p == 0 {
            self.nodes[0] = vec![Node {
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
            }];
            self.spans[0].clear();
        }

        let mut lock_at: Vec<Option<usize>> = vec![None; n];
        let mut picks = vec![None; n];
        for (li, l) in locks.iter().enumerate() {
            if l.pick {
                picks[l.start] = Some(l.text.as_str());
            } else {
                lock_at[l.start] = Some(li);
            }
        }
        let mut next_lock = vec![n; n + 1];
        for k in (0..n).rev() {
            next_lock[k] = if k + 1 < n && lock_at[k + 1].is_some() {
                k + 1
            } else {
                next_lock[k + 1]
            };
        }
        let lo = locks
            .iter()
            .filter(|l| l.end > p)
            .map(|l| l.start)
            .fold(p.saturating_sub(max_len.saturating_sub(1)), usize::min);

        for k in lo..n {
            self.prune(k);
            if self.nodes[k].is_empty() {
                continue;
            }
            let order = Order::new(&self.nodes[k]);

            if let Some(li) = lock_at[k] {
                let l = &locks[li];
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
                    self.spans[l.end].push(vec![Entry {
                        text: l.text.clone(),
                        cost: cfg.segment_penalty,
                    }]);
                    self.nodes[l.end].push(node);
                }
                continue;
            }

            for end in (k + 1)..=(k + max_len).min(next_lock[k]) {
                if end <= p {
                    continue;
                }
                if joins_pending(syls, k, end) && picks[end - 1].is_none() {
                    break;
                }
                let seg = &syls[k..end];
                let prefix = lex.has_prefix(seg);
                let mut entries = if prefix { lex.lookup(seg) } else { Vec::new() };
                let required = &picks[k..end];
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
                        text: picks[k].map_or_else(|| seg[0].to_string(), str::to_owned),
                        cost: cfg.unknown_syllable_cost,
                    });
                }
                if !entries.is_empty() {
                    let span = self.spans[end].len();
                    let make_node = |entry: usize| {
                        let e = &entries[entry];
                        let (back, val, count) = self.best_pred(&order, k, lex, before, &e.text);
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
                    let mut made: Vec<_> = (0..limit).map(make_node).collect();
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
                    entries.truncate(made.len());
                    self.nodes[end].extend(made);
                    self.spans[end].push(entries);
                }
                if !prefix {
                    break;
                }
            }
        }
        self.prune(n);
    }

    fn alternatives(
        &self,
        pos: usize,
        node: &Node,
        lex: &dyn Lexicon,
        before: Before,
        max_alts: usize,
    ) -> Vec<String> {
        if max_alts == 0 {
            return Vec::new();
        }
        let prev = &self.nodes[node.from][node.back];
        let text = self.text(pos, node);
        let mut ranked: Vec<(f32, &str)> = self.spans[pos][node.span]
            .iter()
            .filter(|e| e.text != text)
            .map(|e| {
                let bonus = if node.locked {
                    0.0
                } else {
                    self.link(lex, before, node.from, prev, &e.text)
                };
                (e.cost - bonus, e.text.as_str())
            })
            .collect();
        ranked.sort_by(|a, b| a.0.total_cmp(&b.0).then_with(|| a.1.cmp(b.1)));
        std::iter::once(text.to_string())
            .chain(ranked.into_iter().map(|(_, t)| t.to_string()))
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
    ) -> (f32, Vec<Segment>) {
        let n = syls.len();
        let last = &self.nodes[n];
        let total = |i: usize| last[i].best - self.tail(lex, n, &last[i], Some(BOUNDARY));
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
        let mut words = Vec::new();
        let mut pos = n;
        while pos > 0 {
            let node = &self.nodes[pos][i];
            let mut seg = self.segment(items, syls, pos, node);
            seg.alternatives = self.alternatives(pos, node, lex, before, max_alts);
            words.push(seg);
            i = node.back;
            pos = node.from;
        }
        words.reverse();
        (cost, words)
    }

    #[allow(clippy::too_many_arguments)]
    fn kbest(
        &self,
        items: &[(Syllable, usize, usize)],
        syls: &[Syllable],
        lex: &dyn Lexicon,
        before: Before,
        next: Option<&str>,
        k: usize,
        penalty: impl Fn(&[Segment]) -> f32,
    ) -> Vec<Path> {
        let n = syls.len();
        let mut arena: Vec<(usize, usize, usize)> = Vec::new();
        let mut heap = BinaryHeap::new();
        for (i, node) in self.nodes[n].iter().enumerate() {
            let tail = self.tail(lex, n, node, next);
            arena.push((usize::MAX, n, i));
            heap.push(Ranked {
                cost: node.best - tail,
                count: node.count,
                item: (n, i, -tail, 0usize, arena.len() - 1, true),
            });
        }
        let mut seen: HashSet<String> = HashSet::new();
        let mut out = Vec::new();
        let mut deferred = Vec::new();
        let mut pops = 0;

        while let Some(Ranked { count, item, .. }) = heap.pop() {
            let (pos, i, g, depth, ptr, exact) = item;
            if pos > 0 && !exact {
                let p = &self.nodes[pos][i];
                let (_, end, idx) = arena[arena[ptr].0];
                let next = self.text(end, &self.nodes[end][idx]);
                let g = g + p.cap.unwrap_or(0.0) - self.link(lex, before, pos, p, next);
                heap.push(Ranked {
                    cost: p.best + g,
                    count: p.count + depth,
                    item: (pos, i, g, depth, ptr, true),
                });
                continue;
            }
            if exact {
                pops += 1;
                if pops > k * NBEST_POP_FACTOR {
                    break;
                }
            }
            if pos == 0 {
                let segments = if exact {
                    let mut segments = Vec::new();
                    let mut cur = arena[ptr].0;
                    while cur != usize::MAX {
                        let (parent, end, idx) = arena[cur];
                        segments.push(self.segment(items, syls, end, &self.nodes[end][idx]));
                        cur = parent;
                    }
                    let extra = penalty(&segments);
                    if extra > 0.0 {
                        // Requeue under the adjusted cost before keeping the text.
                        // Lazy links never reach position 0, so this item can
                        // point into the deferred paths instead of the arena.
                        let cost = g + extra;
                        let deferred_index = deferred.len();
                        deferred.push(segments);
                        heap.push(Ranked {
                            cost,
                            count,
                            item: (pos, i, cost, depth, deferred_index, false),
                        });
                        continue;
                    }
                    segments
                } else {
                    std::mem::take(&mut deferred[ptr])
                };
                let text: String = segments.iter().map(|g| g.text.as_str()).collect();
                if seen.insert(text) {
                    out.push(Path { cost: g, segments });
                    if out.len() == k {
                        break;
                    }
                }
                continue;
            }
            let node = &self.nodes[pos][i];
            let text = self.text(pos, node);
            for (j, p) in self.nodes[node.from].iter().enumerate() {
                let lazy = !node.locked && node.from > 0 && p.cap.is_some();
                let bonus = match () {
                    _ if node.locked => 0.0,
                    _ if lazy => p.cap.unwrap_or(0.0),
                    _ => self.link(lex, before, node.from, p, text),
                };
                let g2 = g + node.cost - bonus + p.out;
                arena.push((ptr, node.from, j));
                heap.push(Ranked {
                    cost: p.best + g2,
                    count: p.count + depth + 1,
                    item: (node.from, j, g2, depth + 1, arena.len() - 1, !lazy),
                });
            }
        }
        out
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

impl RunCache {
    fn decode(
        &mut self,
        run: &[Span],
        lex: &dyn Lexicon,
        cfg: &DecodeConfig,
        constraints: Constraints<'_>,
        lead: &str,
        max_alts: usize,
    ) -> Vec<Segment> {
        let items = run_items(run);
        let syls: Vec<Syllable> = items.iter().map(|x| x.0).collect();
        let max_len = lex.max_word_len();
        let run_locks = map_locks(&items, constraints);

        let p = if self.max_len == max_len
            && self.locks == run_locks
            && self.lead == lead
            && !self.lattice.nodes.is_empty()
        {
            self.syls
                .iter()
                .zip(&syls)
                .take_while(|(a, b)| a == b)
                .count()
        } else {
            0
        };

        let before = Before::lead(lead);
        self.lattice.extend(&syls, &run_locks, p, lex, cfg, before);
        let (cost, words) = self.lattice.best_path(&items, &syls, lex, before, max_alts);
        self.cost = cost;

        self.syls = syls;
        lead.clone_into(&mut self.lead);
        self.locks = run_locks;
        self.max_len = max_len;
        words
    }
}

const REVISIONS: usize = 6;
const SPLIT_WORD_COST: f32 = 3.0;

#[allow(clippy::too_many_arguments)]
fn revise(
    scratch: &mut Revision,
    run: &[Span],
    lex: &dyn Lexicon,
    cfg: &DecodeConfig,
    constraints: Constraints<'_>,
    lead: &str,
    alone: bool,
    first: (f32, Vec<Segment>),
    max_alts: usize,
) -> (Vec<Segment>, Vec<Agreement>) {
    let (mut cost, mut words) = first;
    let items = run_items(run);
    let mut reading = Grammar::builtin().read(&items, lex, lead, alone, &mut scratch.words);
    let fixed = fixed_characters(&items, constraints);
    let decided = |p: &Lock| fixed.iter().find(|(raw, _)| *raw == p.raw).map(|(_, c)| *c);
    let allowed = |a: &Agreement| {
        let mut picks = a.picks.iter();
        picks.all(|p| decided(p).is_none_or(|c| c.is_some_and(|c| p.text.starts_with(c))))
    };
    let mut found: Vec<Agreement> = Vec::new();
    let mut tried: Vec<Vec<Lock>> = Vec::new();
    for round in 0..=REVISIONS {
        let shown = grammar::characters(&words, run);
        let (met, unmet): (Vec<_>, Vec<_>) = reading
            .agreements(&shown, &words)
            .into_iter()
            .partition(|(_, met)| *met);
        let met: Vec<_> = met.into_iter().map(|(a, _)| a).collect();
        let unmet: Vec<_> = unmet.into_iter().map(|(a, _)| a).collect();
        let next = unmet
            .iter()
            .find(|a| round < REVISIONS && allowed(a) && !tried.contains(&a.picks))
            .cloned();
        found = met;
        let kept = found.len();
        found.extend(unmet);
        let Some(next) = next else {
            break;
        };
        let mut picks = constraints.picks.to_vec();
        let kept = found[..kept]
            .iter()
            .filter(|a| allowed(a) && !a.picks.iter().any(|p| conflicts(p, &next.picks)));
        for a in kept.chain([&next]) {
            picks.extend(a.picks.iter().filter(|p| decided(p).is_none()).cloned());
        }
        picks.sort_by_key(|p| p.raw.start);
        picks.dedup();
        let revised = scratch.run.decode(
            run,
            lex,
            cfg,
            Constraints {
                locks: constraints.locks,
                picks: &picks,
            },
            lead,
            max_alts,
        );
        let gain = grammar::preference(&found, &shown, &grammar::characters(&revised, run));
        let split = SPLIT_WORD_COST * split_words(&words, &next) as f32;
        if scratch.run.cost + split - gain < cost {
            cost = scratch.run.cost;
            words = revised;
        }
        tried.push(next.picks);
    }
    (words, found)
}

type FixedCharacter = (Range<usize>, Option<char>);

fn fixed_characters(
    items: &[(Syllable, usize, usize)],
    constraints: Constraints<'_>,
) -> Vec<FixedCharacter> {
    let mut out = Vec::new();
    for l in constraints.locks.iter().chain(constraints.picks) {
        let inside: Vec<_> = items
            .iter()
            .filter(|it| it.1 < l.raw.end && l.raw.start < it.2)
            .collect();
        let known = inside.len() == l.text.chars().count();
        let mut chars = l.text.chars();
        for it in inside {
            out.push((it.1..it.2, chars.next().filter(|_| known)));
        }
    }
    out
}

fn split_words(words: &[Segment], change: &Agreement) -> usize {
    words
        .iter()
        .filter(|g| g.syllables.len() > 1 && !change.words.contains(&g.raw))
        .filter(|g| {
            change.picks.iter().any(|p| {
                g.raw.start <= p.raw.start && p.raw.end <= g.raw.end && !g.text.contains(&p.text)
            })
        })
        .count()
}

fn conflicts(pick: &Lock, others: &[Lock]) -> bool {
    others
        .iter()
        .any(|o| o.raw == pick.raw && o.text != pick.text)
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

struct Path {
    cost: f32,
    segments: Vec<Segment>,
}

struct Ranked<T> {
    cost: f32,
    count: usize,
    item: T,
}

impl<T> PartialEq for Ranked<T> {
    fn eq(&self, other: &Self) -> bool {
        self.cmp(other) == Ordering::Equal
    }
}

impl<T> Eq for Ranked<T> {}

impl<T> PartialOrd for Ranked<T> {
    fn partial_cmp(&self, other: &Self) -> Option<Ordering> {
        Some(self.cmp(other))
    }
}

impl<T> Ord for Ranked<T> {
    fn cmp(&self, other: &Self) -> Ordering {
        other
            .cost
            .total_cmp(&self.cost)
            .then_with(|| other.count.cmp(&self.count))
    }
}

const NBEST_POP_FACTOR: usize = 64;

#[derive(Debug, Default)]
struct NbestCache {
    lead: String,
    runs: Vec<Vec<NbestRun>>,
}

const NBEST_SLOTS: usize = 8;

#[derive(Debug, Default)]
struct NbestRun {
    syls: Vec<Syllable>,
    locks: Vec<RunLock>,
    max_len: usize,
    lattice: Lattice,
}

fn first_lock_diff(a: &[RunLock], b: &[RunLock], n: usize) -> Option<usize> {
    let i = a.iter().zip(b).take_while(|(x, y)| x == y).count();
    match (a.get(i), b.get(i)) {
        (None, None) => None,
        (x, y) => Some(x.map_or(n, |l| l.start).min(y.map_or(n, |l| l.start))),
    }
}

#[allow(clippy::too_many_arguments)]
fn run_nbest(
    run: &[Span],
    lex: &dyn Lexicon,
    cfg: &DecodeConfig,
    constraints: Constraints<'_>,
    k: usize,
    before: Before,
    next: Option<&str>,
    slots: Option<&mut Vec<NbestRun>>,
) -> Vec<Path> {
    let items = run_items(run);
    let syls: Vec<Syllable> = items.iter().map(|x| x.0).collect();
    let run_locks = map_locks(&items, constraints);
    let Some(slots) = slots else {
        let mut lattice = Lattice::default();
        lattice.extend(&syls, &run_locks, 0, lex, cfg, before);
        return lattice.kbest(&items, &syls, lex, before, next, k, |_| 0.0);
    };
    let max_len = lex.max_word_len();
    let n = syls.len();
    let mut best: Option<(usize, bool, usize)> = None;
    for (i, slot) in slots.iter().enumerate() {
        if slot.max_len != max_len || slot.lattice.nodes.is_empty() {
            continue;
        }
        let same = slot
            .syls
            .iter()
            .zip(&syls)
            .take_while(|(a, b)| a == b)
            .count();
        let diff = first_lock_diff(&slot.locks, &run_locks, n);
        let p = diff.map_or(same, |d| d.min(same));
        let key = (diff.is_none(), p);
        if best.is_none_or(|(_, eq, bp)| key > (eq, bp)) {
            best = Some((i, diff.is_none(), p));
        }
    }
    let (mut slot, p) = match best {
        Some((i, false, p)) if i != 0 || slots.len() < NBEST_SLOTS => {
            let lattice = slots[i].lattice.prefix(p);
            (
                NbestRun {
                    lattice,
                    ..NbestRun::default()
                },
                p,
            )
        }
        Some((i, _, p)) => (slots.remove(i), p),
        None => (NbestRun::default(), 0),
    };
    if p < n || slot.lattice.nodes.len() != n + 1 {
        slot.lattice.extend(&syls, &run_locks, p, lex, cfg, before);
    }
    slot.locks = run_locks;
    slot.max_len = max_len;
    let out = slot
        .lattice
        .kbest(&items, &syls, lex, before, next, k, |_| 0.0);
    slot.syls = syls;
    if slots.len() >= NBEST_SLOTS {
        slots.remove(0);
    }
    slots.push(slot);
    out
}

fn combine(parts: &[Vec<Path>], k: usize) -> Vec<(f32, Vec<Segment>)> {
    if parts.iter().any(Vec::is_empty) {
        return Vec::new();
    }
    let total = |idx: &[usize]| -> (f32, usize) {
        parts.iter().zip(idx).fold((0.0, 0), |(c, n), (p, &i)| {
            (c + p[i].cost, n + p[i].segments.len())
        })
    };
    let start = vec![0; parts.len()];
    let (cost, count) = total(&start);
    let mut heap = BinaryHeap::from([Ranked {
        cost,
        count,
        item: start.clone(),
    }]);
    let mut seen: HashSet<Vec<usize>> = HashSet::from([start]);
    let mut out = Vec::new();

    while let Some(Ranked {
        item: idx, cost, ..
    }) = heap.pop()
    {
        out.push((
            cost,
            parts
                .iter()
                .zip(&idx)
                .flat_map(|(p, &i)| p[i].segments.iter().cloned())
                .collect(),
        ));
        if out.len() == k {
            break;
        }
        for r in 0..parts.len() {
            if idx[r] + 1 < parts[r].len() {
                let mut next = idx.clone();
                next[r] += 1;
                if seen.insert(next.clone()) {
                    let (cost, count) = total(&next);
                    heap.push(Ranked {
                        cost,
                        count,
                        item: next,
                    });
                }
            }
        }
    }
    out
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
