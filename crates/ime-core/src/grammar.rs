mod context;
mod parse;

use crate::decoder::{Lock, SegKind, Segment};
use crate::lexicon::Lexicon;
use crate::segment::{Span, SpanKind};
use crate::syllable::Syllable;
use rustc_hash::{FxHashMap, FxHashSet};
use std::ops::Range;
use std::sync::{Arc, OnceLock};

const RULES: &str = concat!(
    include_str!("../../../data/zh/grammar.txt"),
    "\n",
    include_str!("../../../data/zh/boundary.txt"),
);
const MATCHES_PER_START: usize = 8;
const CACHED_READINGS: usize = 4096;
const ALLIED_WEIGHT: f32 = 4.0;
const RARE_READING_COST: f32 = 6.5;

type WordSet = FxHashSet<u32>;

#[derive(Debug)]
enum Part {
    Words {
        set: WordSet,
        min: usize,
        max: usize,
        whole: bool,
    },
    Gap(usize),
    Not {
        set: WordSet,
        anywhere: bool,
    },
}

impl Part {
    fn fixed_set(&self) -> Option<&WordSet> {
        match self {
            Self::Words {
                set,
                min: 1,
                max: 1,
                whole: false,
            } => Some(set),
            _ => None,
        }
    }
}

#[derive(Debug, Default)]
struct Rule {
    weight: f32,
    parts: Vec<Part>,
    not_after: WordSet,
    left: WordSet,
    left_gap: usize,
    right_gap: usize,
    right: Vec<WordSet>,
    from_start: bool,
    alone: bool,
    to_end: bool,
    extensions: Vec<usize>,
}

#[derive(Debug, Default)]
pub struct Grammar {
    ids: FxHashMap<String, u32>,
    endings: FxHashMap<char, u32>,
    longest: usize,
    breaks: WordSet,
    compounds: WordSet,
    rules: Vec<Rule>,
    by_head: FxHashMap<u32, Vec<usize>>,
    prefixes: FxHashMap<u32, WordSet>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Agreement {
    pub picks: Vec<Lock>,
    pub words: Vec<Range<usize>>,
    pub weight: f32,
}

type Shown = (Range<usize>, char);

impl Agreement {
    pub(crate) fn met_by(&self, edited: &[Shown], shown: &[Shown]) -> bool {
        self.picks.iter().all(|p| {
            edited
                .iter()
                .chain(shown)
                .find(|(raw, _)| *raw == p.raw)
                .is_some_and(|(_, c)| p.text.starts_with(*c))
        })
    }
}

pub(crate) fn preference(agreements: &[Agreement], shown: &[Shown], edited: &[Shown]) -> f32 {
    let mut sides = [(0.0f32, 0.0f32); 2];
    for a in agreements {
        let (sum, most) = match (a.met_by(&[], shown), a.met_by(edited, shown)) {
            (false, true) => &mut sides[0],
            (true, false) => &mut sides[1],
            _ => continue,
        };
        *sum += a.weight;
        *most = most.max(a.weight);
    }
    let [(gained, for_edit), (lost, against)] = sides;
    // All rules for a lone character describe the same choice. Cap each side
    // by its own strongest rule, so overlapping weak matches cannot outvote
    // a clear one. Across a longer text they can be independent evidence.
    if shown.len() == 1 {
        return gained.min(for_edit + ALLIED_WEIGHT) - lost.min(against + ALLIED_WEIGHT);
    }
    let most = for_edit.max(against) + ALLIED_WEIGHT;
    (gained - lost).clamp(-most, most)
}

#[derive(Debug, Clone)]
struct Found {
    len: usize,
    id: u32,
    cost: f32,
    by_ending: bool,
    text: Arc<str>,
}

#[derive(Debug, Default)]
pub(crate) struct WordCache {
    found: FxHashMap<Vec<Syllable>, Vec<Found>>,
}

pub(crate) struct Reading<'a> {
    raw: Vec<Range<usize>>,
    shown: Vec<char>,
    word_starts: Vec<usize>,
    word_ends: Vec<usize>,
    starts: Vec<Vec<Found>>,
    alone: bool,
    lead: &'a str,
    right: &'a str,
    grammar: &'a Grammar,
}

impl Grammar {
    pub fn builtin() -> &'static Grammar {
        static GRAMMAR: OnceLock<Grammar> = OnceLock::new();
        GRAMMAR.get_or_init(|| Grammar::parse(RULES).expect("built-in grammar"))
    }

    fn ids_of(&self, text: &str) -> impl Iterator<Item = (u32, bool)> {
        let mut chars = text.chars().rev();
        let last = chars.next().filter(|_| chars.next().is_some());
        let ending = last.and_then(|c| self.endings.get(&c));
        let whole = self.ids.get(text).map(|&id| (id, false));
        whole.into_iter().chain(ending.map(|&id| (id, true)))
    }

    pub(crate) fn read<'a>(
        &'a self,
        items: &[(Syllable, usize, usize)],
        syls: &[Syllable],
        lex: &dyn Lexicon,
        (lead, right): (&'a str, &'a str),
        alone: bool,
        cache: &mut WordCache,
    ) -> Reading<'a> {
        if cache.found.len() > CACHED_READINGS {
            cache.found.clear();
        }
        let starts = (0..syls.len())
            .map(|at| {
                let mut found = Vec::new();
                for len in 1..=self.longest.min(syls.len() - at) {
                    let typed = &syls[at..at + len];
                    if typed[len - 1].is_pending() || !lex.has_prefix(typed) {
                        break;
                    }
                    if let Some(known) = cache.found.get(typed) {
                        found.extend_from_slice(known);
                        continue;
                    }
                    let entries = lex.lookup(typed);
                    let usual = entries.iter().map(|e| e.cost).fold(f32::INFINITY, f32::min);
                    let mut known = Vec::new();
                    for entry in entries
                        .into_iter()
                        .filter(|e| e.cost - usual <= RARE_READING_COST)
                    {
                        let mut ids = self.ids_of(&entry.text).peekable();
                        if ids.peek().is_none() || !lex.reads_as_typed(&entry.text, typed) {
                            continue;
                        }
                        let text: Arc<str> = Arc::from(entry.text.as_str());
                        known.extend(ids.map(|(id, by_ending)| Found {
                            len,
                            id,
                            cost: entry.cost,
                            by_ending,
                            text: Arc::clone(&text),
                        }));
                    }
                    found.extend_from_slice(&known);
                    cache.found.insert(typed.to_vec(), known);
                }
                found
            })
            .collect();
        Reading {
            raw: items.iter().map(|x| x.1..x.2).collect(),
            shown: Vec::new(),
            word_starts: Vec::new(),
            word_ends: Vec::new(),
            starts,
            alone,
            lead,
            right,
            grammar: self,
        }
    }
}

type Words = Vec<(usize, usize, usize)>;
type Choice = (Agreement, usize, f32);

impl Reading<'_> {
    fn shows(&self, at: usize, f: &Found) -> bool {
        f.text
            .chars()
            .eq(self.shown[at..at + f.len].iter().copied())
    }

    fn ends_at(&self, end: usize, set: &WordSet) -> bool {
        if set.is_empty() {
            return false;
        }
        // At the start of a composition the preceding word is already
        // committed. Match its literal suffix, without crossing punctuation.
        if end == 0 {
            return self.grammar.matches_left(self.lead, set, 0);
        }
        (end.saturating_sub(self.grammar.longest)..end).any(|at| {
            self.starts[at]
                .iter()
                .any(|f| at + f.len == end && set.contains(&f.id) && self.shows(at, f))
        })
    }

    fn begins_at(&self, at: usize, set: &WordSet) -> bool {
        self.starts.get(at).is_some_and(|found| {
            found
                .iter()
                .any(|f| set.contains(&f.id) && self.shows(at, f))
        })
    }

    fn walk(&self, rule: &Rule, part: usize, at: usize, words: &mut Words, out: &mut Vec<Words>) {
        if out.len() >= MATCHES_PER_START {
            return;
        }
        let Some(p) = rule.parts.get(part) else {
            if !rule.to_end
                || at == self.starts.len()
                || (!rule.extensions.is_empty() && self.right.is_empty())
            {
                out.push(words.clone());
            }
            return;
        };
        match p {
            Part::Gap(max) => {
                for skip in 0..=(*max).min(self.starts.len() - at) {
                    if skip > 0 && self.begins_at(at + skip - 1, &self.grammar.breaks) {
                        break;
                    }
                    self.walk(rule, part + 1, at + skip, words, out);
                }
            }
            Part::Not { set, anywhere } => {
                let last = if *anywhere { self.starts.len() } else { at + 1 };
                // Like a leading exclusion, a trailing exclusion must see the
                // adjacent editor text. Never turn that text into editable picks.
                let excluded_at_cursor = at == self.starts.len()
                    && self
                        .grammar
                        .matches_right(self.right, std::slice::from_ref(set), 0);
                if !excluded_at_cursor && !(at..last).any(|i| self.begins_at(i, set)) {
                    self.walk(rule, part + 1, at, words, out);
                }
            }
            Part::Words { set, min, max, .. } => {
                self.repeat(rule, part, at, words, out, set, *min, *max)
            }
        }
    }

    #[allow(clippy::too_many_arguments)]
    fn repeat(
        &self,
        rule: &Rule,
        part: usize,
        at: usize,
        words: &mut Words,
        out: &mut Vec<Words>,
        set: &WordSet,
        min: usize,
        max: usize,
    ) {
        if max > 0 {
            let mut lens: Vec<usize> = Vec::new();
            for f in self.starts.get(at).into_iter().flatten() {
                if set.contains(&f.id) && !lens.contains(&f.len) {
                    lens.push(f.len);
                }
            }
            lens.sort_unstable_by(|a, b| b.cmp(a));
            for len in lens {
                words.push((at, len, part));
                self.repeat(
                    rule,
                    part,
                    at + len,
                    words,
                    out,
                    set,
                    min.saturating_sub(1),
                    max - 1,
                );
                words.pop();
            }
        }
        if min == 0 {
            self.walk(rule, part + 1, at, words, out);
        }
    }

    // Count complete words beyond the shared head. A prefix of the next
    // word keeps the match alive but contributes no extra evidence. Once
    // the entire pattern matches, the ordinary rule takes over.
    fn unfinished(&self, at: usize, parts: &[Part]) -> Option<usize> {
        let (part, rest) = parts.split_first()?;
        if at == self.starts.len() {
            return Some(0);
        }
        let set = part.fixed_set()?;
        self.starts[at]
            .iter()
            .filter(|f| !f.by_ending)
            .filter_map(|f| {
                if set.contains(&f.id)
                    && let Some(n) = self.unfinished(at + f.len, rest)
                {
                    return Some(n + 1);
                }
                (at + f.len == self.starts.len()
                    && self
                        .grammar
                        .prefixes
                        .get(&f.id)
                        .is_some_and(|ids| !set.is_disjoint(ids)))
                .then_some(0)
            })
            .max()
    }

    // Keep only the already established head. The trailing syllables
    // are evidence, never picks. Don't stack overlapping rule bonuses.
    fn extension_weight(&self, rule: &Rule, head: &[u32], at: usize) -> Option<f32> {
        rule.extensions
            .iter()
            .filter_map(|&i| {
                let longer = &self.grammar.rules[i];
                let (start, rest) = longer.parts.split_at(head.len());
                for (part, id) in start.iter().zip(head) {
                    if !part.fixed_set()?.contains(id) {
                        return None;
                    }
                }
                let complete = self.unfinished(at, rest)?;
                let progress = complete as f32 / rest.len() as f32;
                Some(rule.weight + (longer.weight - rule.weight) * progress)
            })
            .max_by(f32::total_cmp)
    }

    fn choose(&self, rule: &Rule, words: &[(usize, usize, usize)]) -> Option<Choice> {
        let mut head = Vec::new();
        let (mut picks, mut covered) = (Vec::new(), Vec::new());
        let (mut changed, mut cost) = (0, 0.0);
        for (i, &(at, len, part)) in words.iter().enumerate() {
            let Part::Words { set, whole, .. } = &rule.parts[part] else {
                continue;
            };
            let allowed = |f: &&Found| {
                f.len == len && set.contains(&f.id) && (!f.by_ending || self.shows(at, f))
            };
            let options = || self.starts[at].iter().filter(allowed);
            let best = options()
                .find(|f| self.shows(at, f))
                .or_else(|| options().min_by(|a, b| a.cost.total_cmp(&b.cost)))?;
            if !rule.extensions.is_empty() {
                head.push(best.id);
            }
            let kept = self.shows(at, best);
            if *whole && kept {
                let begins = i > 0 || self.word_starts.contains(&self.raw[at].start);
                let ends = self.word_ends.contains(&self.raw[at + len - 1].end)
                    || words.get(i + 1).is_some_and(|next| next.0 == at + len);
                if !begins || !ends {
                    return None;
                }
            }
            changed += usize::from(!kept);
            cost += best.cost;
            covered.push(self.raw[at].start..self.raw[at + len - 1].end);
            for (i, c) in best.text.chars().enumerate() {
                // A pronoun used as a syntactic cue should retain the user's spelling.
                let shown = self.shown[at + i];
                let c = if set.len() > 1 && crate::recent::pronoun_alternatives(shown, c) {
                    shown
                } else {
                    c
                };
                picks.push(Lock {
                    raw: self.raw[at + i].clone(),
                    text: c.to_string(),
                });
            }
        }
        let mut weight = rule.weight;
        if !head.is_empty() {
            let &(at, len, _) = words.last()?;
            if at + len < self.starts.len() {
                weight = self.extension_weight(rule, &head, at + len)?;
            }
        }
        let agreement = Agreement {
            picks,
            words: covered,
            weight,
        };
        Some((agreement, changed, cost))
    }

    pub(crate) fn agreements(
        &mut self,
        shown: &[Shown],
        words: &[Segment],
    ) -> Vec<(Agreement, bool)> {
        if shown.len() != self.starts.len() {
            return Vec::new();
        }
        self.shown = shown.iter().map(|(_, c)| *c).collect();
        self.word_starts = words.iter().map(|g| g.raw.start).collect();
        self.word_ends = words.iter().map(|g| g.raw.end).collect();
        let mut out: Vec<(usize, Agreement, bool)> = Vec::new();
        for (at, found) in self.starts.iter().enumerate() {
            let mut heads: Vec<usize> = found
                .iter()
                .filter_map(|f| self.grammar.by_head.get(&f.id))
                .flatten()
                .copied()
                .collect();
            heads.sort_unstable();
            heads.dedup();
            for index in heads {
                let rule = &self.grammar.rules[index];
                // A rule without a right condition means the end of the text
                // by `$`, not a cursor in the middle of a sentence.
                let interrupted = rule.to_end
                    && rule.right.is_empty()
                    && self.right.starts_with(crate::lexicon::is_han);
                if (rule.from_start && at > 0)
                    || (rule.alone && !self.alone)
                    || interrupted
                    || !self
                        .grammar
                        .matches_left(self.lead, &rule.left, rule.left_gap)
                    || !self
                        .grammar
                        .matches_right(self.right, &rule.right, rule.right_gap)
                {
                    continue;
                }
                let mut matches = Vec::new();
                self.walk(rule, 0, at, &mut Vec::new(), &mut matches);
                if matches.is_empty() || self.ends_at(at, &rule.not_after) {
                    continue;
                }
                let best = matches
                    .iter()
                    .filter_map(|words| self.choose(rule, words))
                    .min_by(|a, b| a.1.cmp(&b.1).then_with(|| a.2.total_cmp(&b.2)));
                if let Some((agreement, changed, _)) = best {
                    out.push((index, agreement, changed == 0));
                }
            }
        }
        out.sort_by(|a, b| {
            let heavier = b.1.weight.total_cmp(&a.1.weight);
            heavier.then_with(|| a.0.cmp(&b.0))
        });
        out.into_iter().map(|(_, a, met)| (a, met)).collect()
    }
}

pub(crate) fn characters(segments: &[Segment], spans: &[Span]) -> Vec<Shown> {
    let mut out = Vec::new();
    for g in segments.iter().filter(|g| g.kind == SegKind::Zh) {
        let from = spans.partition_point(|sp| sp.start < g.raw.start);
        let inside = spans[from..]
            .iter()
            .take_while(|sp| sp.end <= g.raw.end)
            .filter(|sp| matches!(sp.kind, SpanKind::Zhuyin(_)));
        if g.text.chars().count() == g.syllables.len() {
            out.extend(
                inside
                    .zip(g.text.chars())
                    .map(|(sp, c)| (sp.start..sp.end, c)),
            );
        } else {
            out.extend(inside.map(|sp| (sp.start..sp.end, '\0')));
        }
    }
    out
}

#[cfg(test)]
mod tests;
