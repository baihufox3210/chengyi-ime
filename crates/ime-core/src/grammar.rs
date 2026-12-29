use crate::decoder::{Lock, SegKind, Segment};
use crate::lexicon::Lexicon;
use crate::segment::{Span, SpanKind};
use crate::syllable::Syllable;
use rustc_hash::{FxHashMap, FxHashSet};
use std::ops::Range;
use std::sync::{Arc, OnceLock};

const VERBS: &str = "@動";
const BREAKS: &str = "@斷";
const RULES: &str = include_str!("../../../data/zh/grammar.txt");
const REPEATS: usize = 3;
const ENDING_WORD_LEN: usize = 4;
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

#[derive(Debug, Default)]
struct Rule {
    weight: f32,
    parts: Vec<Part>,
    not_after: WordSet,
    after: WordSet,
    from_start: bool,
    alone: bool,
    to_end: bool,
}

#[derive(Debug, Default)]
pub struct Grammar {
    ids: FxHashMap<String, u32>,
    endings: FxHashMap<char, u32>,
    longest: usize,
    breaks: WordSet,
    rules: Vec<Rule>,
    by_head: FxHashMap<u32, Vec<usize>>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Agreement {
    pub picks: Vec<Lock>,
    pub words: Vec<Range<usize>>,
    pub weight: f32,
}

type Shown = (Range<usize>, char);

impl Agreement {
    fn met_by(&self, edited: &[Shown], shown: &[Shown]) -> bool {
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
    let (mut net, mut most) = (0.0f32, 0.0f32);
    for a in agreements {
        let gained = match (a.met_by(&[], shown), a.met_by(edited, shown)) {
            (false, true) => a.weight,
            (true, false) => -a.weight,
            _ => continue,
        };
        net += gained;
        most = most.max(a.weight);
    }
    let most = most + ALLIED_WEIGHT;
    net.clamp(-most, most)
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
    grammar: &'a Grammar,
}

fn tokens(text: &str) -> impl Iterator<Item = &str> {
    text.lines()
        .map(str::trim)
        .filter(|line| !line.is_empty() && !line.starts_with('#'))
}

impl Grammar {
    pub fn builtin() -> &'static Grammar {
        static GRAMMAR: OnceLock<Grammar> = OnceLock::new();
        GRAMMAR.get_or_init(|| Grammar::parse(RULES).expect("built-in grammar"))
    }

    pub fn parse(text: &str) -> Result<Self, String> {
        let mut grammar = Grammar::default();
        let mut classes: FxHashMap<&str, WordSet> = FxHashMap::default();
        let mut templates: Vec<(&str, &str)> = Vec::new();
        let mut verbs = WordSet::default();
        for line in tokens(text) {
            if let Some((name, words)) = line.split_once(" = ") {
                let mut set = WordSet::default();
                for word in words.split_whitespace() {
                    grammar.collect(word, &classes, &mut set)?;
                }
                classes.entry(name.trim()).or_default().extend(set);
                continue;
            }
            if let Some(template) = line.strip_prefix("樣板 ") {
                templates.push(
                    template
                        .split_once(' ')
                        .ok_or(format!("樣板缺規則：{line}"))?,
                );
                continue;
            }
            if let Some(verb) = line.strip_prefix("動詞 ") {
                let mut columns = verb.splitn(3, ' ');
                let (Some(group), Some(verb), Some(objects)) =
                    (columns.next(), columns.next(), columns.next())
                else {
                    return Err(format!("動詞缺受詞：{line}"));
                };
                let objects = objects.split_whitespace().collect::<Vec<_>>().join("|");
                for (_, template) in templates.iter().filter(|(name, _)| group.contains(name)) {
                    let expanded = template.replace("$V", verb).replace("$O", &objects);
                    grammar.add(&expanded, &classes)?;
                }
                verbs.extend(grammar.words(verb, &classes)?);
                continue;
            }
            if !classes.contains_key(VERBS)
                && line
                    .split(|c: char| !c.is_alphanumeric() && c != '@')
                    .any(|word| word == VERBS)
            {
                classes.insert(VERBS, std::mem::take(&mut verbs));
            }
            grammar.add(line, &classes)?;
        }
        grammar.breaks = classes.remove(BREAKS).unwrap_or_default();
        Ok(grammar)
    }

    fn collect(
        &mut self,
        word: &str,
        classes: &FxHashMap<&str, WordSet>,
        set: &mut WordSet,
    ) -> Result<(), String> {
        if word.starts_with('@') {
            set.extend(classes.get(word).ok_or(format!("沒有定義 {word}"))?);
            return Ok(());
        }
        let next = (self.ids.len() + self.endings.len()) as u32;
        let id = match word.strip_prefix('*') {
            Some(ending) => {
                let mut chars = ending.chars();
                let (Some(ending), None) = (chars.next(), chars.next()) else {
                    return Err(format!("詞尾只能是一個字：{word}"));
                };
                self.longest = self.longest.max(ENDING_WORD_LEN);
                *self.endings.entry(ending).or_insert(next)
            }
            None => {
                self.longest = self.longest.max(word.chars().count());
                *self.ids.entry(word.to_owned()).or_insert(next)
            }
        };
        set.insert(id);
        Ok(())
    }

    fn add(&mut self, line: &str, classes: &FxHashMap<&str, WordSet>) -> Result<(), String> {
        let rule = self
            .rule(line, classes)
            .map_err(|e| format!("{e}：{line}"))?;
        if let Some(Part::Words { set, .. }) = rule.parts.first() {
            for &id in set {
                self.by_head.entry(id).or_default().push(self.rules.len());
            }
        }
        self.rules.push(rule);
        Ok(())
    }

    fn words(&mut self, body: &str, classes: &FxHashMap<&str, WordSet>) -> Result<WordSet, String> {
        let mut set = WordSet::default();
        for word in body.split('|') {
            self.collect(word, classes, &mut set)?;
        }
        Ok(set)
    }

    fn rule(&mut self, line: &str, classes: &FxHashMap<&str, WordSet>) -> Result<Rule, String> {
        let mut columns = line.split_whitespace();
        let weight = columns
            .next()
            .and_then(|w| w.parse().ok())
            .filter(|w: &f32| w.is_finite() && *w > 0.0)
            .ok_or("規則要以正數的加分開頭")?;
        let mut rule = Rule {
            weight,
            ..Rule::default()
        };
        for token in columns {
            match token {
                "^" => rule.from_start = true,
                "^^" => {
                    rule.from_start = true;
                    rule.alone = true;
                }
                "$" => rule.to_end = true,
                _ => {
                    if let Some(body) = token.strip_prefix('^') {
                        if !rule.parts.is_empty() || body.is_empty() {
                            return Err("前文條件須放在規則開頭".into());
                        }
                        rule.from_start = true;
                        rule.after.extend(self.words(body, classes)?);
                        continue;
                    }
                    if let Some(gap) = token.strip_prefix('~') {
                        let gap = gap.parse().map_err(|_| "間隔不是數字")?;
                        rule.parts.push(Part::Gap(gap));
                        continue;
                    }
                    if let Some(body) = token.strip_prefix('!') {
                        let (body, anywhere) = match body.strip_prefix('~') {
                            Some(body) => (body, true),
                            None => (body, false),
                        };
                        let set = self.words(body, classes)?;
                        if rule.parts.is_empty() {
                            rule.not_after.extend(set);
                        } else {
                            rule.parts.push(Part::Not { set, anywhere });
                        }
                        continue;
                    }
                    let (token, whole) = match token.strip_prefix('=') {
                        Some(token) => (token, true),
                        None => (token, false),
                    };
                    let (body, min, max) = match (token.strip_suffix('?'), token.strip_suffix('*'))
                    {
                        (Some(body), _) => (body, 0, 1),
                        (_, Some(body)) => (body, 0, REPEATS),
                        _ => (token, 1, 1),
                    };
                    let set = self.words(body, classes)?;
                    rule.parts.push(Part::Words {
                        set,
                        min,
                        max,
                        whole,
                    });
                }
            }
        }
        if !matches!(rule.parts.first(), Some(Part::Words { min: 1, .. })) {
            return Err("規則要從一個必要的詞開始".into());
        }
        Ok(rule)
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
        lex: &dyn Lexicon,
        lead: &'a str,
        alone: bool,
        cache: &mut WordCache,
    ) -> Reading<'a> {
        let syls: Vec<Syllable> = items.iter().map(|x| x.0).collect();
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
                    let known: Vec<Found> = entries
                        .into_iter()
                        .filter(|e| e.cost - usual <= RARE_READING_COST)
                        .flat_map(|e| {
                            let ids = self.ids_of(&e.text);
                            let ids = ids.filter(|_| lex.reads_as_typed(&e.text, typed));
                            let text: Arc<str> = Arc::from(e.text.as_str());
                            let found = |(id, by_ending)| Found {
                                len,
                                id,
                                cost: e.cost,
                                by_ending,
                                text: Arc::clone(&text),
                            };
                            ids.map(found).collect::<Vec<_>>()
                        })
                        .collect();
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
            return self
                .lead
                .char_indices()
                .rev()
                .take(self.grammar.longest)
                .any(|(start, _)| {
                    self.grammar
                        .ids_of(&self.lead[start..])
                        .any(|(id, _)| set.contains(&id))
                });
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
            if !rule.to_end || at == self.starts.len() {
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
                if !(at..last).any(|i| self.begins_at(i, set)) {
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

    fn choose(&self, rule: &Rule, words: &[(usize, usize, usize)]) -> Option<Choice> {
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
                picks.push(Lock {
                    raw: self.raw[at + i].clone(),
                    text: c.to_string(),
                });
            }
        }
        let agreement = Agreement {
            picks,
            words: covered,
            weight: rule.weight,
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
                if (rule.from_start && at > 0)
                    || (rule.alone && !self.alone)
                    || (!rule.after.is_empty() && !self.ends_at(at, &rule.after))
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
