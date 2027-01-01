use crate::english;
use crate::keymap::{Keymap, ZhuyinKey};
use crate::lexicon::{EnglishLexicon, Lexicon};
use crate::punct;
use crate::syllable::{Syllable, Tone};
use crate::{LangHint, RawKey};

const EPS: f32 = 1e-6;
// Contextual typo repair reads up to two more syllables, four keys each.
const REPAIR_LOOKAHEAD: usize = 2 * 4;

#[derive(Debug, Clone, PartialEq)]
pub enum SpanKind {
    Zhuyin(Syllable),
    English(String),
}

#[derive(Debug, Clone, PartialEq)]
pub struct Span {
    pub start: usize,
    pub end: usize,
    pub kind: SpanKind,
}

#[derive(Debug, Clone)]
pub struct Costs {
    pub zh_syllable: f32,
    pub zh_common: f32,
    pub zh_typo: f32,
    pub typo_fix: bool,
    pub zh_pending: f32,
    pub zh_unmapped: f32,
    pub en_dict_word: f32,
    pub en_rare_word: f32,
    pub en_unknown_base: f32,
    pub en_unknown_per_char: f32,
    pub en_number_base: f32,
    pub en_number_per_char: f32,
    pub space: f32,
    pub punct: f32,
    pub en_glue: f32,
    pub zhuyin_number: f32,
    pub max_en_word: usize,
    /// The text before the cursor ends with a space.
    pub after_space: bool,
    /// Keep a typo that will be fixed from being read as Zhuyin.
    pub fix_typos: bool,
}

impl Default for Costs {
    fn default() -> Self {
        Costs {
            zh_syllable: 1.0,
            zh_common: 0.8,
            zh_typo: 2.5,
            typo_fix: false,
            zh_pending: 1.2,
            zh_unmapped: 50.0,
            en_dict_word: 0.9,
            en_rare_word: 1.5,
            en_unknown_base: 2.0,
            en_unknown_per_char: 0.9,
            en_number_base: 0.8,
            en_number_per_char: 0.1,
            space: 0.5,
            punct: 0.5,
            en_glue: 10.0,
            zhuyin_number: 3.0,
            max_en_word: 32,
            after_space: false,
            fix_typos: false,
        }
    }
}

impl Costs {
    fn english(&self, word: &str, all_digit: bool, en: &EnglishLexicon) -> f32 {
        let n = word.len() as f32;
        if all_digit {
            return self.en_number_base + self.en_number_per_char * n;
        }
        match en.common_status(word) {
            Some(true) => self.en_dict_word,
            Some(false) => self.en_rare_word,
            None => self.en_unknown_base + self.en_unknown_per_char * n,
        }
    }
}

#[derive(Debug, Clone, Copy)]
struct State {
    cost: f32,
    count: usize,
    prev: usize,
}

#[derive(Default)]
struct Lattice {
    stable: usize,
    best: Vec<Option<State>>,
    back: Vec<Option<SpanKind>>,
}

impl Lattice {
    fn reset_suffix(&mut self, n: usize) {
        self.best.truncate(self.stable + 1);
        self.back.truncate(self.stable + 1);
        self.best.resize(n + 1, None);
        self.back.resize(n + 1, None);
        self.best[0] = Some(State {
            cost: 0.0,
            count: 0,
            prev: 0,
        });
    }

    fn relax(
        &mut self,
        base: State,
        from: usize,
        end: usize,
        cost: f32,
        kind: impl FnOnce() -> SpanKind,
    ) {
        if end <= self.stable {
            return;
        }
        let cand = State {
            cost: base.cost + cost,
            count: base.count + 1,
            prev: from,
        };
        if is_better(&cand, self.best[end].as_ref()) {
            self.best[end] = Some(cand);
            self.back[end] = Some(kind());
        }
    }

    fn backtrack(&mut self, n: usize) -> Vec<Span> {
        let mut out = Vec::new();
        let mut pos = n;
        while pos > 0 {
            // The next edit will always rebuild the lookahead suffix.
            let kind = if pos > n.saturating_sub(REPAIR_LOOKAHEAD) {
                self.back[pos].take()
            } else {
                self.back[pos].clone()
            };
            let (Some(s), Some(kind)) = (self.best[pos], kind) else {
                debug_assert!(false, "位置 {pos} 不可達");
                break;
            };
            match kind {
                SpanKind::English(mut word) if word.len() > 1 && word.ends_with(' ') => {
                    word.pop();
                    out.push(Span {
                        start: pos - 1,
                        end: pos,
                        kind: SpanKind::English(" ".into()),
                    });
                    out.push(Span {
                        start: s.prev,
                        end: pos - 1,
                        kind: SpanKind::English(word),
                    });
                }
                kind => out.push(Span {
                    start: s.prev,
                    end: pos,
                    kind,
                }),
            }
            pos = s.prev;
        }
        out.reverse();
        out
    }
}

fn english_neighbour(
    raw: &[RawKey],
    km: &dyn Keymap,
    zh: &dyn Lexicon,
    en: &EnglishLexicon,
    before: &Option<SpanKind>,
    end: usize,
) -> bool {
    if matches!(before, Some(SpanKind::English(w)) if w.chars().any(|c| c.is_ascii_alphabetic())) {
        return true;
    }
    let len = raw[end..]
        .iter()
        .take_while(|k| k.ch.is_ascii_alphabetic() || k.ch == '\'')
        .count();
    if len == 0 {
        return false;
    }
    let word: String = raw[end..end + len].iter().map(|k| k.ch).collect();
    let common = |syl: Syllable| {
        let tones: &[Tone] = if syl.is_pending() { &Tone::ALL } else { &[] };
        zh.is_common_syllable(&syl)
            || tones
                .iter()
                .any(|&t| zh.is_common_syllable(&syl.with_tone(t)))
    };
    let chinese =
        parse_syllable(raw, end, km).is_some_and(|(e, syl)| e >= end + len && common(syl));
    en.contains(&word) && !chinese
}

const MAX_TYPO_KEYS: usize = 4;
type Repair = (usize, Syllable, f32);

fn typo_fix(
    raw: &[RawKey],
    i: usize,
    km: &dyn Keymap,
    zh: &dyn Lexicon,
    en: &EnglishLexicon,
) -> Option<(usize, Syllable)> {
    typo_fixes(raw, i, km, zh, en, false)
        .into_iter()
        .min_by(|a, b| a.2.total_cmp(&b.2))
        .map(|(end, syl, _)| (end, syl))
}

fn typo_fixes(
    raw: &[RawKey],
    i: usize,
    km: &dyn Keymap,
    zh: &dyn Lexicon,
    en: &EnglishLexicon,
    contextual_only: bool,
) -> Vec<Repair> {
    if !contextual_only
        && i > 0
        && raw[i - 1].ch.is_ascii_alphabetic()
        && raw[i - 1].hint != LangHint::Zh
    {
        return Vec::new();
    }
    let sound = |c: char| matches!(km.map(c), Some(k) if !matches!(k, ZhuyinKey::Tone(_)));
    let len = raw[i..]
        .iter()
        .take(MAX_TYPO_KEYS)
        .take_while(|k| k.hint != LangHint::En && sound(k.ch))
        .count();
    let Some(tone) = raw.get(i + len) else {
        return Vec::new();
    };
    if len == 0
        || (!contextual_only && tone.ch == ' ')
        || tone.hint == LangHint::En
        || !matches!(km.map(tone.ch), Some(ZhuyinKey::Tone(_)))
    {
        return Vec::new();
    }
    let end = i + len + 1;
    if parse_syllable(raw, i, km).is_some_and(|(e, _)| e == end) {
        return Vec::new();
    }
    let mut keys = Vec::with_capacity(MAX_TYPO_KEYS + 1);
    keys.extend(raw[i..end].iter().map(|k| RawKey::new(k.ch)));
    if (!contextual_only || tone.ch == ' ')
        && en.contains(&keys[..len].iter().map(|k| k.ch).collect::<String>())
    {
        return Vec::new();
    }

    // Score each edit in place, keeping the tone at the end and preserving tie order.
    let mut repairs = Vec::new();
    let mut score = |keys: &[RawKey], edit: f32| {
        if let Some((e, syl)) = parse_syllable(keys, 0, km)
            && e == keys.len()
            && !syl.is_pending()
            && let Some(best) = zh.lookup(&[syl]).first()
        {
            repairs.push((end, syl, edit + best.cost));
        }
    };
    for p in 0..len {
        if !contextual_only {
            let original = keys[p];
            for c in km.neighbours(original.ch).into_iter().filter(|&c| sound(c)) {
                keys[p].ch = c;
                score(&keys, 1.0);
            }
            keys[p] = original;
            if len > 1 {
                keys.remove(p);
                score(&keys, 1.0);
                keys.insert(p, original);
            }
        }
        if p + 1 < len {
            keys.swap(p, p + 1);
            score(&keys, 0.5);
            keys.swap(p, p + 1);
        }
    }
    if len < MAX_TYPO_KEYS - 1 {
        let mut sounds = km.keys();
        sounds.retain(|&c| sound(c));
        for p in 0..=len {
            keys.insert(p, RawKey::new(' '));
            for &c in &sounds {
                keys[p].ch = c;
                score(&keys, 1.0);
            }
            keys.remove(p);
        }
    }
    repairs
}

// Only exact, reasonably common readings can support an automatic repair.
fn context_word_cost(lex: &dyn Lexicon, reading: &[Syllable]) -> Option<f32> {
    const MAX_CONTEXT_WORD_COST: f32 = 20.0;
    lex.lookup(reading)
        .into_iter()
        .find(|entry| {
            entry.cost <= MAX_CONTEXT_WORD_COST && lex.reads_as_typed(&entry.text, reading)
        })
        .map(|entry| entry.cost)
}

fn contextual_typo(
    raw: &[RawKey],
    i: usize,
    km: &dyn Keymap,
    zh: &dyn Lexicon,
    lat: &Lattice,
    repairs: &[Repair],
) -> Option<(usize, Syllable)> {
    let &(end, _, _) = repairs.first()?;

    let previous = |pos: usize| match (lat.best.get(pos).copied().flatten(), lat.back.get(pos)) {
        (Some(state), Some(Some(SpanKind::Zhuyin(syl)))) if !syl.is_pending() => {
            Some((state.prev, *syl))
        }
        _ => None,
    };
    let left = previous(i);
    let far_left = left.and_then(|(pos, _)| previous(pos).map(|(_, syl)| syl));
    let right = parse_syllable(raw, end, km).filter(|(_, syl)| !syl.is_pending());
    let far_right = right
        .and_then(|(pos, _)| parse_syllable(raw, pos, km))
        .filter(|(_, syl)| !syl.is_pending())
        .map(|(_, syl)| syl);

    let left = left.map(|(_, syl)| syl);
    let right = right.map(|(_, syl)| syl);
    let preceding_word = far_left
        .zip(left)
        .is_some_and(|(a, b)| context_word_cost(zh, &[a, b]).is_some());
    // A space may separate mixed-language tokens. Require both neighbours to
    // confirm one exact word without taking a syllable from the preceding word.
    let ambiguous_space = raw[end - 1].ch == ' ';
    if ambiguous_space && (left.is_none() || right.is_none() || preceding_word) {
        return None;
    }

    repairs
        .iter()
        .copied()
        .filter_map(|(_, fixed, edit_cost)| {
            let word = |reading: &[Syllable]| context_word_cost(zh, reading);
            let left_pair = left
                .filter(|_| !preceding_word)
                .and_then(|a| word(&[a, fixed]));
            let middle = left.zip(right).and_then(|(a, b)| word(&[a, fixed, b]));
            let cost = if ambiguous_space {
                middle?
            } else {
                [
                    left_pair,
                    right.and_then(|b| word(&[fixed, b])),
                    far_left.zip(left).and_then(|(a, b)| word(&[a, b, fixed])),
                    middle,
                    right.zip(far_right).and_then(|(a, b)| word(&[fixed, a, b])),
                ]
                .into_iter()
                .flatten()
                .min_by(f32::total_cmp)?
            };
            Some((edit_cost + cost, fixed))
        })
        .min_by(|(a, _), (b, _)| a.total_cmp(b))
        .map(|(_, syl)| (end, syl))
}

fn toned_reach(raw: &[RawKey], start: usize, limit: usize, km: &dyn Keymap, reach: &mut Vec<bool>) {
    reach.clear();
    reach.resize(limit - start + 1, false);
    reach[0] = true;
    let mut p = start;
    while p < limit {
        if let Some((end, syl)) = parse_syllable(raw, p, km)
            && !syl.is_pending()
            && end <= limit
        {
            reach[end - start] = true;
            p = end;
        } else {
            break;
        }
    }
}

fn is_better(cand: &State, cur: Option<&State>) -> bool {
    match cur {
        None => true,
        Some(b) => {
            cand.cost < b.cost - EPS || ((cand.cost - b.cost).abs() <= EPS && cand.count < b.count)
        }
    }
}

pub(crate) fn parse_syllable(
    raw: &[RawKey],
    start: usize,
    km: &dyn Keymap,
) -> Option<(usize, Syllable)> {
    let key_at = |j: usize| -> Option<ZhuyinKey> {
        let k = raw.get(j)?;
        if k.hint == LangHint::En {
            None
        } else {
            km.map(k.ch)
        }
    };

    let mut j = start;
    let mut syl = Syllable::default();
    if let Some(ZhuyinKey::Initial(c)) = key_at(j) {
        syl.initial = Some(c);
        j += 1;
    }
    if let Some(ZhuyinKey::Medial(c)) = key_at(j) {
        syl.medial = Some(c);
        j += 1;
    }
    if let Some(ZhuyinKey::Rime(c)) = key_at(j) {
        syl.rime = Some(c);
        j += 1;
    }
    if !syl.is_valid() {
        return None;
    }

    match key_at(j) {
        Some(ZhuyinKey::Tone(t)) => Some((j + 1, syl.with_tone(t))),
        _ if j < raw.len() => None,
        _ => Some((j, syl)),
    }
}

fn missing_first_tone(
    raw: &[RawKey],
    start: usize,
    km: &dyn Keymap,
    zh: &dyn Lexicon,
    en: &EnglishLexicon,
) -> Option<(usize, Syllable)> {
    for end in start + 1..=(start + 3).min(raw.len().saturating_sub(1)) {
        let Some((parsed, first)) = parse_syllable(&raw[..end], start, km) else {
            continue;
        };
        if parsed != end || !first.is_pending() {
            continue;
        }
        let first = first.with_tone(Tone::T1);
        let Some((next, second)) = parse_syllable(raw, end, km) else {
            continue;
        };
        if second.is_pending() || !zh.is_common_syllable(&first) {
            continue;
        }
        let typed: String = raw[start..next].iter().map(|key| key.ch).collect();
        if !en.contains(typed.trim_end())
            && zh
                .lookup(&[first, second])
                .iter()
                .any(|entry| entry.cost <= 9.0 && zh.reads_as_typed(&entry.text, &[first, second]))
        {
            return Some((end, first));
        }
    }
    None
}

fn digits(part: &str) -> bool {
    !part.is_empty() && part.bytes().all(|byte| byte.is_ascii_digit())
}

fn version_token(word: &str) -> bool {
    let alpha_prefix = word.bytes().take_while(u8::is_ascii_alphabetic).count();
    let body = &word[alpha_prefix..];
    let numeric = body.split(['-', '+']).next().unwrap_or_default();
    alpha_prefix > 0
        && numeric.contains('.')
        && numeric.split('.').all(digits)
        && body[numeric.len()..]
            .split(['-', '+'])
            .skip(1)
            .all(|suffix| {
                suffix
                    .split('.')
                    .all(|part| !part.is_empty() && part.bytes().all(|b| b.is_ascii_alphanumeric()))
            })
}

fn hyphenated_model(word: &str) -> bool {
    word.rsplit_once('-').is_some_and(|(name, suffix)| {
        let letters = name.bytes().filter(|&b| b != b'-');
        let named = letters.clone().count() >= 2
            && letters.clone().all(|b| b.is_ascii_alphabetic())
            || name.eq_ignore_ascii_case("x86");
        let digits = suffix.bytes().take_while(u8::is_ascii_digit).count();
        named
            && digits > 0
            && (suffix[digits..].is_empty()
                || suffix[digits..].len() == 1
                    && suffix[digits..].bytes().all(|b| b.is_ascii_alphabetic())
                || suffix[digits..].strip_prefix('.').is_some_and(|tail| {
                    !tail.is_empty() && tail.bytes().all(|b| b.is_ascii_digit())
                }))
    })
}

fn numeric_token(word: &str, toned: bool) -> bool {
    if let Some((hours, tail)) = word.split_once(':') {
        return (1..=2).contains(&hours.len())
            && digits(hours)
            && match tail.split_once(':') {
                Some((minutes, seconds)) => {
                    minutes.len() == 2 && seconds.len() == 2 && digits(minutes) && digits(seconds)
                }
                None => (1..=2).contains(&tail.len()) && digits(tail),
            };
    }
    if let Some((left, right)) = word.split_once('/') {
        return left.len() == 2 && (1..=2).contains(&right.len()) && digits(left) && digits(right);
    }
    let unsigned = word.strip_prefix(['-', '+']).unwrap_or(word);
    let decimal = |value: &str| {
        value
            .split_once('.')
            .is_some_and(|(left, right)| digits(left) && digits(right))
    };
    if let Some((mantissa, exponent)) = unsigned.split_once(['e', 'E']) {
        return (decimal(mantissa) || digits(mantissa))
            && exponent.starts_with(['+', '-'])
            && digits(&exponent[1..]);
    }
    // The decimal point is also a Zhuyin rime. Keep a complete toned reading.
    !toned && decimal(unsigned)
}

fn structured_ascii(word: &str, toned: bool) -> bool {
    if word
        .as_bytes()
        .first()
        .is_some_and(|b| b.is_ascii_digit() || matches!(*b, b'+' | b'-'))
        && numeric_token(word, toned)
    {
        return true;
    }
    let acronym_code = word.bytes().any(|b| b.is_ascii_uppercase())
        && word.bytes().any(|b| b.is_ascii_digit())
        && word
            .bytes()
            .all(|b| b.is_ascii_uppercase() || b.is_ascii_digit());
    let wifi = word
        .get(..5)
        .is_some_and(|prefix| prefix.eq_ignore_ascii_case("wi-fi"))
        && word[5..].bytes().all(|b| b.is_ascii_digit());
    acronym_code || wifi || version_token(word) || hyphenated_model(word)
}

pub fn segment(
    raw: &[RawKey],
    km: &dyn Keymap,
    zh: &dyn Lexicon,
    en: &EnglishLexicon,
    costs: &Costs,
) -> Vec<Span> {
    SegmentCache::default().solve(raw, km, zh, en, costs, std::iter::empty())
}

struct Analysis {
    key: RawKey,
    parsed: Option<(usize, Syllable)>,
    repairs: Vec<Repair>,
}

impl Analysis {
    fn new(
        raw: &[RawKey],
        i: usize,
        km: &dyn Keymap,
        zh: &dyn Lexicon,
        en: &EnglishLexicon,
    ) -> Self {
        let key = raw[i];
        let parsed = parse_syllable(raw, i, km);
        let repairs = if key.hint != LangHint::En && parsed.is_none() {
            typo_fixes(raw, i, km, zh, en, true)
        } else {
            Vec::new()
        };
        Self {
            key,
            parsed,
            repairs,
        }
    }
}

#[derive(Default)]
pub(crate) struct SegmentCache {
    rows: Vec<Analysis>,
    lattice: Lattice,
    typo_fix: bool,
    after_space: bool,
    fix_typos: bool,
}

impl SegmentCache {
    pub(crate) fn clear(&mut self) {
        self.rows.clear();
        self.lattice.best.clear();
        self.lattice.back.clear();
        self.lattice.stable = 0;
    }

    // Local analysis reads at most four sound keys and a tone. Keep only
    // windows wholly inside the unchanged prefix. A pin cuts the input short,
    // so use the uncached path whenever the user has pinned a selection.
    pub(crate) fn segment<'a>(
        &mut self,
        raw: &[RawKey],
        km: &dyn Keymap,
        zh: &dyn Lexicon,
        en: &EnglishLexicon,
        costs: &Costs,
        pins: impl Iterator<Item = &'a Span>,
    ) -> Vec<Span> {
        let mut pins = pins.peekable();
        if pins.peek().is_some() {
            self.clear();
        } else {
            let shared = self
                .rows
                .iter()
                .zip(raw)
                .take_while(|(row, key)| row.key == **key)
                .count();
            // English neighbour scoring can also see the entire trailing word.
            let letters = raw[..shared]
                .iter()
                .rev()
                .take_while(|k| k.ch.is_ascii_alphabetic() || k.ch == '\'')
                .count();
            let costs_changed = self.typo_fix != costs.typo_fix
                || self.after_space != costs.after_space
                || self.fix_typos != costs.fix_typos;
            self.lattice.stable = if costs_changed {
                0
            } else {
                shared.saturating_sub(REPAIR_LOOKAHEAD.max(letters + 1))
            };
            self.typo_fix = costs.typo_fix;
            self.after_space = costs.after_space;
            self.fix_typos = costs.fix_typos;
            // A tone terminates both parsing and typo search. Nothing before
            // that boundary can depend on newly typed keys.
            let mut keep = shared;
            if shared != raw.len() || shared != self.rows.len() {
                while keep > shared.saturating_sub(MAX_TYPO_KEYS) {
                    if matches!(km.map(raw[keep - 1].ch), Some(ZhuyinKey::Tone(_))) {
                        break;
                    }
                    keep -= 1;
                }
            }
            self.rows.truncate(keep);
            self.rows.reserve(raw.len() - keep);
            for i in keep..raw.len() {
                self.rows.push(Analysis::new(raw, i, km, zh, en));
            }
        }
        self.solve(raw, km, zh, en, costs, pins)
    }

    fn solve<'a>(
        &mut self,
        raw: &[RawKey],
        km: &dyn Keymap,
        zh: &dyn Lexicon,
        en: &EnglishLexicon,
        costs: &Costs,
        pins: impl Iterator<Item = &'a Span>,
    ) -> Vec<Span> {
        let mut pins = pins.peekable();
        let n = raw.len();
        let lat = &mut self.lattice;
        let rows = &self.rows;
        lat.reset_suffix(n);
        let mut toned = Vec::new();
        let mut word = String::new();

        // Replay all edges crossing the frozen prefix, including a trailing space.
        let start = lat
            .stable
            .saturating_sub(costs.max_en_word.max(MAX_TYPO_KEYS));
        for i in start..n {
            let Some(base) = lat.best[i] else {
                continue;
            };
            if let Some(pin) = pins.peek()
                && pin.start == i
            {
                lat.relax(base, i, pin.end, 0.0, || pin.kind.clone());
                pins.next();
                continue;
            }
            let raw = &raw[..pins.peek().map_or(n, |pin| pin.start)];
            let k = raw[i];

            if i + MAX_TYPO_KEYS >= lat.stable {
                let uncached;
                let row = if let Some(row) = rows.get(i) {
                    row
                } else {
                    uncached = Analysis::new(raw, i, km, zh, en);
                    &uncached
                };
                if let Some((end, syl)) = row.parsed {
                    let cost = if syl.is_pending() {
                        costs.zh_pending
                    } else if zh.is_common_syllable(&syl)
                        && !english_neighbour(raw, km, zh, en, &lat.back[i], end)
                    {
                        costs.zh_common
                    } else {
                        costs.zh_syllable
                    };
                    lat.relax(base, i, end, cost, || SpanKind::Zhuyin(syl));
                } else if k.hint != LangHint::En
                    && !matches!(&lat.back[i], Some(SpanKind::English(w)) if w.chars().any(char::is_alphabetic))
                    && let Some((end, syl)) = missing_first_tone(raw, i, km, zh, en)
                {
                    lat.relax(base, i, end, costs.zh_pending + costs.space, || {
                        SpanKind::Zhuyin(syl)
                    });
                }

                if k.hint != LangHint::En
                    && row.parsed.is_none()
                    && let Some((end, syl)) = contextual_typo(raw, i, km, zh, lat, &row.repairs)
                        .or_else(|| {
                            costs
                                .typo_fix
                                .then(|| typo_fix(raw, i, km, zh, en))
                                .flatten()
                        })
                {
                    lat.relax(base, i, end, costs.zh_typo, || SpanKind::Zhuyin(syl));
                }
            }
            if k.ch == ' ' {
                lat.relax(base, i, i + 1, costs.space, || {
                    SpanKind::English(" ".into())
                });
                continue;
            }

            if !k.ch.is_ascii() {
                let shown = match k.hint {
                    LangHint::En => punct::halfwidth(k.ch).unwrap_or(k.ch),
                    _ => k.ch,
                };
                lat.relax(base, i, i + 1, costs.punct, || {
                    SpanKind::English(shown.to_string())
                });
                continue;
            }

            if k.hint == LangHint::Zh {
                lat.relax(base, i, i + 1, costs.zh_unmapped, || {
                    SpanKind::English(k.ch.to_string())
                });
                continue;
            }

            let glue = match &lat.back[i] {
                Some(SpanKind::English(w)) if w.ends_with(|c: char| c.is_ascii_alphanumeric()) => {
                    costs.en_glue
                }
                _ => 0.0,
            };
            if k.ch.is_ascii_digit() {
                let limit = i
                    .saturating_add(costs.max_en_word)
                    .saturating_add(1)
                    .min(raw.len());
                toned_reach(raw, i, limit, km, &mut toned);
            }
            let whole_token = i == 0
                || raw[i - 1].ch == ' '
                || !raw[i - 1].ch.is_ascii()
                || raw[i - 1].hint == LangHint::Zh;
            word.clear();
            let mut all_digit = true;
            for j in i..raw.len() {
                let kj = raw[j];
                if kj.ch == ' '
                    || !kj.ch.is_ascii()
                    || kj.hint == LangHint::Zh
                    || word.len() == costs.max_en_word
                {
                    break;
                }
                word.push(kj.ch);
                all_digit &= kj.ch.is_ascii_digit();
                let space_next = raw
                    .get(j + 1)
                    .is_some_and(|nx| nx.ch == ' ' && nx.hint != LangHint::Zh);
                if j + 1 + usize::from(space_next) <= lat.stable {
                    continue;
                }
                let zhuyin = if all_digit && (toned[j + 1 - i] || (space_next && toned[j + 2 - i]))
                {
                    costs.zhuyin_number
                } else {
                    0.0
                };
                let cut = if all_digit
                    && raw.get(j + 1).is_some_and(|nx| {
                        nx.hint != LangHint::En
                            && (nx.ch.is_ascii_digit()
                                || matches!(
                                    km.map(nx.ch),
                                    Some(
                                        ZhuyinKey::Medial(_)
                                            | ZhuyinKey::Rime(_)
                                            | ZhuyinKey::Tone(_)
                                    )
                                ))
                    }) {
                    costs.zhuyin_number
                } else {
                    0.0
                };
                let at_boundary = space_next
                    || raw
                        .get(j + 1)
                        .is_none_or(|next| !next.ch.is_ascii() || next.hint == LangHint::Zh);
                // Some names, such as `ai`, are also Zhuyin. After a space or an
                // English word they are meant as the name.
                let spaced_off = match &lat.back[i] {
                    Some(SpanKind::English(w)) => {
                        w.ends_with(' ') || w.chars().any(char::is_alphabetic)
                    }
                    _ => i == 0 && costs.after_space,
                };
                let name = at_boundary && spaced_off && english::is_term(&word);
                let cost = if name {
                    // Just under a common syllable, which covers the same keys.
                    costs.zh_common - 0.1 + glue
                } else if costs.fix_typos
                    && whole_token
                    && space_next
                    && english::typo_fix(&word, en).is_some()
                {
                    // It replaces the word and its space, however they read as Zhuyin.
                    costs.en_dict_word + glue
                } else if whole_token
                    && at_boundary
                    && structured_ascii(&word, k.ch.is_ascii_digit() && toned[j + 1 - i])
                {
                    costs.en_number_base
                } else {
                    costs.english(&word, all_digit, en) + glue + zhuyin + cut
                };

                lat.relax(base, i, j + 1, cost, || SpanKind::English(word.clone()));

                if space_next {
                    let spaced = if all_digit { cost + costs.space } else { cost };
                    lat.relax(base, i, j + 2, spaced, || {
                        SpanKind::English(format!("{word} "))
                    });
                }
            }
        }

        lat.backtrack(n)
    }
}

#[cfg(test)]
mod tests;
