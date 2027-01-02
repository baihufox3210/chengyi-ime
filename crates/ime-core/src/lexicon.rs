use crate::syllable::{Syllable, Tone};
use rustc_hash::FxHashMap;
use std::collections::{HashMap, HashSet};
use std::fmt;
use std::sync::{Arc, OnceLock};

pub use pairs::PairTable;

mod complements;
mod index;
mod pairs;
mod serial;

use index::{Index, Rows};
use serial::{Reader, Writer};

/// A missing preference leaves the original dictionary ranking intact.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct SpellingStyle {
    pub short_tai: bool,
    pub inner: Option<char>,
    pub understand: Option<&'static str>,
}

impl SpellingStyle {
    pub(crate) fn twin(self, word: &str) -> Option<String> {
        if self.short_tai && word.contains('台') && word.chars().nth(1).is_some() {
            return Some(word.replace('台', "臺"));
        }
        if let Some(preferred) = self.inner
            && word.contains(preferred)
        {
            return Some(word.replace(preferred, if preferred == '裏' { "裡" } else { "裏" }));
        }
        match (self.understand, word) {
            (Some("瞭解"), "瞭解") => Some("了解".into()),
            (Some("了解"), "了解") => Some("瞭解".into()),
            _ => None,
        }
    }
}

pub const BOUNDARY: &str = "。";

const PENDING_PENALTY: f32 = 0.3;
const FUZZY_TONE_PENALTY: f32 = 8.0;
const LONE_TONE_PENALTY: f32 = 14.0;
const NEUTRAL_TONE_PENALTY: f32 = 2.0;
const PARTICLE_TONE_PENALTY: f32 = 4.0;
const PARTICLES: &[&str] = &[
    "嗎", "呢", "吧", "啊", "啦", "呀", "喔", "哦", "嘛", "囉", "耶", "欸", "唷", "咧", "唄",
];
const USER_WORD_FREQ: f64 = 1000.0;
const NEW_USER_WORD_FREQ: f64 = 600.0;
const CONFIRMED_USER_WORD_COUNT: u32 = 2;
const COMMON_CHAR_FREQ: f64 = 100.0;
const WORD_PENALTY: &str = "word-penalty";
const SPELLING_PENALTY: f32 = 2.5;
// ln 50: a reading with under about 2% of the usual one's frequency.
const RARE_READING_GAP: f32 = 3.9;
const CHAR_PRIOR_WEIGHT: f32 = 0.05;
const CHAR_PRIOR_CAP: f32 = 4.0;
const CONTEXT_WORD_CHARS: usize = 4;
const COMPLETION_CONTEXT_WEIGHT: f32 = 0.6;
const FREQ_ERR: &str = "頻率必須是大於 0 的有限數字";
const BIN_MAGIC: &[u8; 8] = b"CYLEXBIN";
const BIN_VERSION: u32 = 2;

#[derive(Debug, Clone, PartialEq)]
pub struct Entry<T = String> {
    pub text: T,
    pub cost: f32,
}

pub type LookupEntry<'a> = Entry<std::borrow::Cow<'a, str>>;

/// Temporary storage for a sequence of lookups against the same dictionary.
#[derive(Default)]
pub struct LookupBuffer<'a> {
    pub entries: Vec<LookupEntry<'a>>,
    best: FxHashMap<&'a str, f32>,
}

pub(crate) fn owned_entries(entries: Vec<LookupEntry<'_>>) -> Vec<Entry> {
    entries
        .into_iter()
        .map(|e| Entry {
            text: e.text.into_owned(),
            cost: e.cost,
        })
        .collect()
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LexiconError {
    pub line: usize,
    pub reason: &'static str,
}

impl fmt::Display for LexiconError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "字典第 {} 行：{}", self.line, self.reason)
    }
}

impl std::error::Error for LexiconError {}

fn char_participation(rows: &Rows) -> HashMap<(char, Syllable), f64> {
    let mut out: HashMap<(char, Syllable), f64> = HashMap::new();
    for (syls, text, freq) in rows.iter() {
        if syls.len() < 2 || text.chars().count() != syls.len() {
            continue;
        }
        for (c, y) in text.chars().zip(syls.iter()) {
            *out.entry((c, *y)).or_insert(0.0) += freq;
        }
    }
    out
}

fn apply_char_prior(
    syl: Syllable,
    entries: &mut [(&str, f32)],
    participation: &HashMap<(char, Syllable), f64>,
) {
    let score = |text: &str| {
        let mut cs = text.chars();
        match (cs.next(), cs.next()) {
            (Some(c), None) => {
                Some((participation.get(&(c, syl)).copied().unwrap_or(0.0) + 1.0).ln() as f32)
            }
            _ => None,
        }
    };
    let Some(best) = entries.iter().filter_map(|e| score(e.0)).reduce(f32::max) else {
        return;
    };
    for e in entries.iter_mut() {
        if let Some(s) = score(e.0) {
            e.1 += CHAR_PRIOR_WEIGHT * (best - s).min(CHAR_PRIOR_CAP);
        }
    }
}

fn bad(line: usize, reason: &'static str) -> LexiconError {
    LexiconError { line, reason }
}

fn parse_freq(s: &str) -> Option<f64> {
    s.parse::<f64>().ok().filter(|f| f.is_finite() && *f > 0.0)
}

fn parse_reading(zhuyin: &str) -> Option<Vec<Syllable>> {
    zhuyin
        .split_whitespace()
        .map(|s| Syllable::parse(s).map(|y| y.with_tone(y.tone.unwrap_or(Tone::T1))))
        .collect()
}

fn data_lines(src: &str) -> impl Iterator<Item = (usize, &str)> {
    src.lines()
        .enumerate()
        .map(|(i, raw)| (i + 1, raw.trim_end_matches('\r')))
        .filter(|(_, l)| {
            let t = l.trim();
            !t.is_empty() && !t.starts_with('#')
        })
}

fn lexicon_directives(src: &str) -> Result<(f64, PreferredSpellings), LexiconError> {
    let mut penalty = 0.0;
    let mut variants: FxHashMap<Box<str>, Box<str>> = FxHashMap::default();
    for (i, raw) in src.lines().enumerate() {
        let Some(rest) = raw.trim().strip_prefix("#!") else {
            continue;
        };
        let mut parts = rest.split_whitespace();
        match parts.next() {
            Some(WORD_PENALTY) => {
                penalty = parts
                    .next()
                    .and_then(|v| v.parse::<f64>().ok())
                    .filter(|v| v.is_finite() && *v >= 0.0 && parts.next().is_none())
                    .ok_or_else(|| bad(i + 1, "word-penalty 需要一個不小於 0 的數字"))?;
            }
            Some("prefer-spelling") => {
                let (Some(variant), Some(standard), None) =
                    (parts.next(), parts.next(), parts.next())
                else {
                    return Err(bad(i + 1, "prefer-spelling 需要異體寫法與優先詞形"));
                };
                if variant == standard {
                    return Err(bad(i + 1, "prefer-spelling 的兩種寫法不能相同"));
                }
                variants.insert(variant.into(), standard.into());
            }
            _ => {}
        }
    }
    Ok((penalty, PreferredSpellings::new(variants)))
}

#[derive(Debug, Default)]
struct PreferredSpellings {
    variants: FxHashMap<Box<str>, Box<str>>,
    standard: FxHashMap<Box<str>, Vec<Box<str>>>,
}

impl PreferredSpellings {
    fn new(variants: FxHashMap<Box<str>, Box<str>>) -> Self {
        let mut standard: FxHashMap<Box<str>, Vec<Box<str>>> = FxHashMap::default();
        for (variant, word) in &variants {
            standard
                .entry(word.clone())
                .or_default()
                .push(variant.clone());
        }
        PreferredSpellings { variants, standard }
    }

    fn variants_of(&self, word: &str) -> &[Box<str>] {
        self.standard.get(word).map_or(&[], Vec::as_slice)
    }
}

fn parse_row(line_no: usize, line: &str) -> Result<(&str, Vec<Syllable>, f64), LexiconError> {
    let mut cols = line.split('\t');
    let word = cols
        .next()
        .map(str::trim)
        .filter(|w| !w.is_empty())
        .ok_or_else(|| bad(line_no, "詞不可為空"))?;
    let zhuyin = cols.next().ok_or_else(|| bad(line_no, "缺少注音欄"))?;
    let syls = parse_reading(zhuyin)
        .filter(|v| !v.is_empty())
        .ok_or_else(|| bad(line_no, "注音音節無效"))?;
    let freq = match cols.next() {
        None => 1.0,
        Some(f) => parse_freq(f.trim()).ok_or_else(|| bad(line_no, FREQ_ERR))?,
    };
    if cols.next().is_some() {
        return Err(bad(line_no, "欄位過多"));
    }
    Ok((word, syls, freq))
}

pub trait Lexicon: Send + Sync {
    fn lookup(&self, syls: &[Syllable]) -> Vec<Entry>;

    /// Let the decoder rank dictionary slices before copying the surviving words.
    fn candidates(&self, syls: &[Syllable]) -> Vec<LookupEntry<'_>> {
        let mut buf = LookupBuffer::default();
        self.candidates_into(syls, &mut buf);
        buf.entries
    }

    /// Replace the previous results, retaining storage where possible.
    fn candidates_into<'a>(&'a self, syls: &[Syllable], buf: &mut LookupBuffer<'a>) {
        buf.entries.clear();
        buf.entries
            .extend(self.lookup(syls).into_iter().map(|e| Entry {
                text: e.text.into(),
                cost: e.cost,
            }));
    }

    fn max_word_len(&self) -> usize;

    fn has_prefix(&self, _syls: &[Syllable]) -> bool {
        true
    }

    /// How much more a character is used at this reading, counting the words
    /// that contain it, than as a word of its own. In nats, never negative.
    fn word_usage(&self, _ch: char, _syl: &Syllable) -> f32 {
        0.0
    }

    /// Counts at the beginning, interior and end of words of similar length.
    fn compound_counts(&self, _ch: char, _len: usize) -> [u32; 3] {
        [0; 3]
    }

    /// Evidence that two characters share a productive, reversible partner.
    fn partner_bonus(&self, _a: char, _b: char) -> f32 {
        0.0
    }

    fn primary_reading(&self, _ch: char) -> Option<Syllable> {
        None
    }

    /// Whether the dictionary lists the word at its characters' usual
    /// readings. Phrases remembered from recent text do not count.
    fn lists(&self, text: &str) -> bool {
        let syls: Option<Vec<_>> = text.chars().map(|c| self.primary_reading(c)).collect();
        syls.is_some_and(|syls| self.candidates(&syls).iter().any(|e| e.text == text))
    }

    fn is_common_syllable(&self, _syl: &Syllable) -> bool {
        false
    }

    fn bigram(&self, _prev: &str, _next: &str) -> f32 {
        0.0
    }

    fn bigram_cap(&self, _prev: &str) -> Option<f32> {
        Some(f32::INFINITY)
    }

    fn backoff(&self, _prev: &str) -> f32 {
        0.0
    }

    /// How many different words are known to follow this one.
    fn followers(&self, _prev: &str) -> usize {
        0
    }

    fn completions(&self, _typed: &[Syllable], _before: &str, _n: usize) -> Vec<Completion> {
        Vec::new()
    }

    fn reads_as_typed(&self, _text: &str, _typed: &[Syllable]) -> bool {
        true
    }

    /// A lone character at a reading it seldom has, such as 我 at ㄜˇ, unless
    /// it is still the first choice for that reading.
    /// The model judges only the text, so it must not pick these.
    fn is_rare_reading(&self, _text: &str, _typed: &[Syllable]) -> bool {
        false
    }

    fn spelling_style(&self) -> SpellingStyle {
        SpellingStyle::default()
    }

    fn preferred_spelling(&self, _text: &str) -> Option<&str> {
        None
    }

    fn is_preferred_spelling(&self, _text: &str) -> bool {
        false
    }

    fn is_user_word(&self, _text: &str, _typed: &[Syllable]) -> bool {
        false
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct Completion {
    pub text: String,
    pub extra: usize,
    pub conf: f32,
}

pub(crate) fn is_han(c: char) -> bool {
    matches!(c, '\u{4e00}'..='\u{9fff}' | '\u{3400}'..='\u{4dbf}' | '\u{f900}'..='\u{faff}')
}

pub fn context_tail(text: &str) -> &str {
    let start = text
        .char_indices()
        .rev()
        .nth(CONTEXT_WORD_CHARS - 1)
        .map_or(0, |(i, _)| i);
    &text[start..]
}

pub fn bigram_after(lex: &dyn Lexicon, before: &str, next: &str) -> f32 {
    if before.chars().last().is_none_or(|c| !is_han(c)) {
        return lex.bigram(BOUNDARY, next);
    }
    before
        .char_indices()
        .rev()
        .take(CONTEXT_WORD_CHARS)
        .map(|(i, _)| lex.bigram(&before[i..], next))
        .fold(0.0, f32::max)
}

pub fn bigram_before(lex: &dyn Lexicon, prev: &str, after: &str) -> f32 {
    after
        .char_indices()
        .take(CONTEXT_WORD_CHARS)
        .map(|(i, c)| lex.bigram(prev, &after[..i + c.len_utf8()]))
        .fold(0.0, f32::max)
}

#[derive(Debug, Default, Clone)]
pub struct MemLexicon {
    index: Arc<Index>,
    complements: Arc<Index>,
    common: Arc<HashSet<Syllable>>,
    followers: Arc<FxHashMap<char, Vec<char>>>,
    positions: Arc<FxHashMap<(char, usize), [u32; 3]>>,
    primary: Arc<FxHashMap<char, (Syllable, f32)>>,
    style: SpellingStyle,
    boost: HashMap<String, f32>,
    weights: Arc<HashMap<String, f32>>,
    corpus_unigrams: Arc<FxHashMap<Box<str>, f32>>,
    preferred_spellings: Arc<PreferredSpellings>,
    bigrams: Arc<FxHashMap<String, FxHashMap<String, f32>>>,
    corpus_bigrams: Arc<PairTable>,
    total: f64,
    // Built when a candidate list first needs it. Typing never does.
    usage: Arc<OnceLock<FxHashMap<(char, u32), f32>>>,
    user: Arc<Index>,
    plugins: Arc<Index>,
    exact_tones: bool,
}

impl MemLexicon {
    pub fn from_tsv(src: &str) -> Result<Self, LexiconError> {
        let mut rows = Rows::default();
        for (line_no, line) in data_lines(src) {
            let (word, syls, freq) = parse_row(line_no, line)?;
            if !rows.push(&syls, word, freq) {
                return Err(bad(line_no, "詞或讀音太長"));
            }
        }
        let (penalty, preferred_spellings) = lexicon_directives(src)?;
        let mut lexicon = Self::build(rows, penalty);
        lexicon.preferred_spellings = Arc::new(preferred_spellings);
        Ok(lexicon)
    }

    pub fn to_bytes(&self) -> Vec<u8> {
        let mut w = Writer::new();
        w.raw(BIN_MAGIC);
        w.u32(BIN_VERSION);
        self.index.write(&mut w);
        self.complements.write(&mut w);
        let mut common: Vec<u32> = self.common.iter().map(Syllable::pack).collect();
        common.sort_unstable();
        w.slice_u32(&common);
        let mut variants: Vec<(&str, &str)> = self
            .preferred_spellings
            .variants
            .iter()
            .map(|(k, v)| (&**k, &**v))
            .collect();
        variants.sort_unstable();
        w.len(variants.len());
        for (k, v) in variants {
            w.string(k);
            w.string(v);
        }
        w.f64(self.total);
        w.into_bytes()
    }

    pub fn from_bytes(bytes: &[u8]) -> Result<Self, String> {
        Self::read_binary(bytes, None)
    }

    /// Retain the file mapping for aligned V2 index sections.
    pub fn from_mapped(data: Arc<dyn AsRef<[u8]> + Send + Sync>) -> Result<Self, String> {
        Self::read_binary((*data).as_ref(), Some(&data))
    }

    fn read_binary(bytes: &[u8], backing: Option<&pairs::Bytes>) -> Result<Self, String> {
        let mut r = Reader::new(bytes);
        if r.take(BIN_MAGIC.len())? != BIN_MAGIC {
            return Err("不是詞庫編譯檔".to_string());
        }
        let version = r.u32()?;
        if version != 1 && version != BIN_VERSION {
            return Err(format!(
                "詞庫編譯檔版本是 {version}，但這個程式需要 {BIN_VERSION}，請重新編譯"
            ));
        }
        let index = Index::read(&mut r, version, backing)?;
        let complements = Index::read(&mut r, version, backing)?;
        let common: HashSet<Syllable> = r.vec_u32()?.into_iter().map(Syllable::unpack).collect();
        let variant_count = r.len(16)?;
        let mut variants: FxHashMap<Box<str>, Box<str>> = FxHashMap::default();
        for _ in 0..variant_count {
            let k = r.string()?.into_boxed_str();
            let v = r.string()?.into_boxed_str();
            variants.insert(k, v);
        }
        let total = r.f64()?;
        r.finish()?;
        Ok(MemLexicon {
            followers: Arc::new(Self::followers(&index)),
            positions: Arc::new(Self::positions(&index)),
            primary: Arc::new(Self::primary_readings(&index)),
            index: Arc::new(index),
            complements: Arc::new(complements),
            common: Arc::new(common),
            style: SpellingStyle::default(),
            boost: HashMap::new(),
            weights: Arc::default(),
            corpus_unigrams: Arc::default(),
            preferred_spellings: Arc::new(PreferredSpellings::new(variants)),
            bigrams: Arc::default(),
            corpus_bigrams: Arc::default(),
            total,
            usage: Default::default(),
            user: Arc::default(),
            plugins: Arc::default(),
            exact_tones: false,
        })
    }

    fn build(mut rows: Rows, penalty: f64) -> Self {
        rows.merge(|a, b| a + b);
        let total: f64 = rows.total() * penalty.exp();
        let complements =
            complements::expand(&rows).into_index(|freq| (total / freq).ln() as f32, |_, _| {});
        let participation = char_participation(&rows);
        let mut common = HashSet::new();
        for (syls, text, freq) in rows.iter() {
            if let [y] = syls[..]
                && freq >= COMMON_CHAR_FREQ
                && text.chars().count() == 1
            {
                common.insert(y);
            }
        }
        let index = rows.into_index(
            |freq| (total / freq).ln() as f32,
            |key, entries| {
                if let [code] = *key {
                    apply_char_prior(Syllable::unpack(code), entries, &participation);
                }
            },
        );
        MemLexicon {
            followers: Arc::new(Self::followers(&index)),
            positions: Arc::new(Self::positions(&index)),
            primary: Arc::new(Self::primary_readings(&index)),
            index: Arc::new(index),
            complements: Arc::new(complements),
            common: Arc::new(common),
            style: SpellingStyle::default(),
            boost: HashMap::new(),
            weights: Arc::default(),
            corpus_unigrams: Arc::default(),
            preferred_spellings: Arc::default(),
            bigrams: Arc::default(),
            corpus_bigrams: Arc::default(),
            total,
            usage: Default::default(),
            user: Arc::default(),
            plugins: Arc::default(),
            exact_tones: false,
        }
    }

    pub fn with_exact_tones(&self, tones: bool) -> Self {
        MemLexicon {
            exact_tones: tones,
            ..self.clone()
        }
    }

    fn tone_penalty(&self, typed: &[Syllable], key: &[u32]) -> Option<f32> {
        let mut total = 0.0;
        let mut wrong = 0;
        for (q, &k) in typed.iter().zip(key.iter()) {
            let key_tone = index::tone_of(k);
            let typed_tone = q.tone.map_or(0, |t| t as u32 + 1);
            total += match () {
                _ if typed_tone == key_tone => 0.0,
                _ if q.is_pending() => PENDING_PENALTY,
                _ if key.len() > 1 && key_tone == Tone::T5 as u32 + 1 => NEUTRAL_TONE_PENALTY,
                _ if self.exact_tones || wrong > 0 => return None,
                _ if key.len() == 1 => LONE_TONE_PENALTY,
                _ => {
                    wrong += 1;
                    FUZZY_TONE_PENALTY
                }
            };
        }
        Some(total)
    }

    pub fn len(&self) -> usize {
        self.index.len()
    }

    pub fn word_readings(&self) -> HashMap<String, Vec<Syllable>> {
        let mut best: HashMap<&str, (f32, &[u32])> = HashMap::new();
        for g in 0..self.index.group_count() {
            let key = self.index.key(g);
            for (text, cost) in self.index.entries(g) {
                if text.chars().count() == key.len()
                    && best.get(text).is_none_or(|&(c, k)| (cost, key) < (c, k))
                {
                    best.insert(text, (cost, key));
                }
            }
        }
        best.into_iter()
            .map(|(text, (_, key))| {
                (
                    text.to_string(),
                    key.iter().map(|&c| Syllable::unpack(c)).collect(),
                )
            })
            .collect()
    }

    fn followers(index: &Index) -> FxHashMap<char, Vec<char>> {
        let mut graph = FxHashMap::default();
        for g in 0..index.group_count() {
            if index.key(g).len() != 2 {
                continue;
            }
            for (text, _) in index.entries(g) {
                let mut chars = text.chars();
                if let (Some(a), Some(b), None) = (chars.next(), chars.next(), chars.next())
                    && a != b
                    && is_han(a)
                    && is_han(b)
                {
                    graph.entry(a).or_insert_with(Vec::new).push(b);
                }
            }
        }
        for row in graph.values_mut() {
            row.sort_unstable();
            row.dedup();
        }
        graph
    }

    fn positions(index: &Index) -> FxHashMap<(char, usize), [u32; 3]> {
        let mut counts = FxHashMap::default();
        for g in 0..index.group_count() {
            let len = index.key(g).len();
            if len < 2 {
                continue;
            }
            for (word, _) in index.entries(g) {
                if word.chars().count() == len {
                    for (pos, ch) in word.chars().enumerate() {
                        let role = if pos == 0 {
                            0
                        } else if pos + 1 == len {
                            2
                        } else {
                            1
                        };
                        counts.entry((ch, len)).or_insert([0; 3])[role] += 1;
                        if len > 2 {
                            // Pool evidence for lengths unseen in the dictionary.
                            counts.entry((ch, 0)).or_insert([0; 3])[role] += 1;
                        }
                    }
                }
            }
        }
        counts
    }

    fn usage(index: &Index) -> FxHashMap<(char, u32), f32> {
        // (probability as its own word, probability across all words)
        let mut mass: FxHashMap<(char, u32), (f64, f64)> = FxHashMap::default();
        for g in 0..index.group_count() {
            let key = index.key(g);
            for (word, cost) in index.entries(g) {
                if word.chars().count() != key.len() {
                    continue;
                }
                let p = f64::from(-cost).exp();
                for (ch, &code) in word.chars().zip(key) {
                    let slot = mass.entry((ch, code)).or_default();
                    slot.1 += p;
                    if key.len() == 1 {
                        slot.0 += p;
                    }
                }
            }
        }
        mass.into_iter()
            .filter(|&(_, (alone, all))| alone > 0.0 && all > alone)
            .map(|(k, (alone, all))| (k, (all / alone).ln() as f32))
            .collect()
    }

    fn primary_readings(index: &Index) -> FxHashMap<char, (Syllable, f32)> {
        let mut best: HashMap<char, (f32, u32)> = HashMap::new();
        for g in 0..index.group_count() {
            let &[syl] = index.key(g) else {
                continue;
            };
            for (word, cost) in index.entries(g) {
                let mut cs = word.chars();
                let (Some(c), None) = (cs.next(), cs.next()) else {
                    continue;
                };
                if best.get(&c).is_none_or(|(best, _)| cost < *best) {
                    best.insert(c, (cost, syl));
                }
            }
        }
        best.into_iter()
            .map(|(c, (cost, code))| (c, (Syllable::unpack(code), cost)))
            .collect()
    }

    pub fn readings(&self, text: &str) -> Option<Vec<Syllable>> {
        text.chars().map(|c| self.primary_reading(c)).collect()
    }

    pub fn is_empty(&self) -> bool {
        self.index.is_empty()
    }

    /// Require repeated deliberate choices. Ignore unrelated words containing 台.
    pub fn learn_spelling_style(&mut self, choices: &HashMap<String, f32>) {
        let mut short = 0.0;
        let mut long = 0.0;
        let (mut inner, mut alternate) = (0.0, 0.0);
        for (word, n) in choices {
            if word.contains('裡') {
                inner += n;
            } else if word.contains('裏') {
                alternate += n;
            }
            if word == "台"
                || (word.contains('台')
                    && self.preferred_spelling(word) == Some(&word.replace('台', "臺")))
            {
                short += n;
            } else if word == "臺"
                || (word.contains('臺')
                    && self.preferred_spelling(&word.replace('臺', "台")) == Some(word))
            {
                long += n;
            }
        }
        fn preference<T>(a: T, b: T, x: f32, y: f32) -> Option<T> {
            if x >= 2.5 && x >= 2.0 * y {
                Some(a)
            } else if y >= 2.5 && y >= 2.0 * x {
                Some(b)
            } else {
                None
            }
        }
        self.style = SpellingStyle {
            short_tai: preference(true, false, short, long).unwrap_or_default(),
            inner: preference('裡', '裏', inner, alternate),
            understand: preference(
                "了解",
                "瞭解",
                choices.get("了解").copied().unwrap_or_default(),
                choices.get("瞭解").copied().unwrap_or_default(),
            ),
        };
    }

    pub fn set_boost(&mut self, boost: HashMap<String, f32>) {
        self.boost = boost;
    }

    pub fn with_weights(&self, weights: HashMap<String, f32>) -> Self {
        MemLexicon {
            weights: Arc::new(weights),
            ..self.clone()
        }
    }

    pub fn with_boost(&self, boost: HashMap<String, f32>) -> Self {
        MemLexicon {
            boost,
            ..self.clone()
        }
    }

    pub fn with_bigrams(&self, pairs: HashMap<(String, String), f32>) -> Self {
        let mut bigrams: FxHashMap<String, FxHashMap<String, f32>> = FxHashMap::default();
        for ((prev, next), w) in pairs {
            bigrams.entry(prev).or_default().insert(next, w);
        }
        MemLexicon {
            bigrams: Arc::new(bigrams),
            ..self.clone()
        }
    }

    pub fn with_corpus_unigrams_tsv(&self, text: &str) -> Result<Self, String> {
        let mut table: FxHashMap<Box<str>, f32> = FxHashMap::default();
        for (i, line) in text.lines().enumerate() {
            if line.starts_with('#') || line.trim().is_empty() {
                continue;
            }
            let mut cols = line.split('\t');
            let (Some(word), Some(w)) = (cols.next(), cols.next()) else {
                return Err(format!("詞頻修正第 {} 行欄位不足", i + 1));
            };
            let w: f32 = w
                .trim()
                .parse()
                .map_err(|_| format!("詞頻修正第 {} 行加分不是數字", i + 1))?;
            table.insert(word.into(), w);
        }
        table.shrink_to_fit();
        Ok(MemLexicon {
            corpus_unigrams: Arc::new(table),
            ..self.clone()
        })
    }

    pub fn with_corpus_bigrams_tsv(&self, text: &str) -> Result<Self, String> {
        Ok(self.with_corpus_bigrams(PairTable::from_tsv(text)?))
    }

    pub fn with_corpus_bigrams(&self, table: PairTable) -> Self {
        MemLexicon {
            corpus_bigrams: Arc::new(table),
            ..self.clone()
        }
    }

    pub fn with_user_words(&self, words: &[(String, String, u32)]) -> Self {
        MemLexicon {
            user: Arc::new(
                self.index_custom_words(words, |count| count >= CONFIRMED_USER_WORD_COUNT),
            ),
            ..self.clone()
        }
    }

    pub fn with_plugin_words(&self, words: &[(String, String, u32)]) -> Self {
        MemLexicon {
            plugins: Arc::new(self.index_custom_words(words, |_| true)),
            ..self.clone()
        }
    }

    fn index_custom_words(
        &self,
        words: &[(String, String, u32)],
        preferred: impl Fn(u32) -> bool,
    ) -> Index {
        let mut rows = Rows::default();
        for (zhuyin, text, n) in words {
            let Some(key) = parse_reading(zhuyin) else {
                continue;
            };
            if key.is_empty() || key.len() != text.chars().count() {
                continue;
            }
            let total = self.total.max(1.0);
            let cost = if preferred(*n) {
                let own = (total / (USER_WORD_FREQ * f64::from(*n))).ln();
                self.index
                    .get(&index::pack(&key))
                    .and_then(|g| self.index.entries(g).next())
                    .map_or(own, |(_, top)| (f64::from(top) - 0.1).min(own))
            } else if *n > 0 {
                // Keep the first learned spelling available at an ordinary frequency.
                (total / NEW_USER_WORD_FREQ).ln()
            } else {
                continue;
            };
            rows.push(&key, text, cost);
        }
        rows.merge(f64::min);
        rows.into_index(|cost| cost as f32, |_, _| {})
    }

    fn accumulate<'a>(
        &self,
        entries: impl Iterator<Item = (&'a str, f32)>,
        penalty: f32,
        best: &mut FxHashMap<&'a str, f32>,
    ) {
        for (text, entry_cost) in entries {
            let boost = self.boost.get(text).copied().unwrap_or(0.0);
            let weight = self.weights.get(text).copied().unwrap_or(0.0)
                + self.corpus_unigrams.get(text).copied().unwrap_or(0.0);
            let spelling = if self.preferred_spelling(text).is_some() {
                SPELLING_PENALTY
            } else {
                0.0
            };
            let cost = entry_cost + penalty + spelling - boost - weight;
            best.entry(text)
                .and_modify(|c| *c = c.min(cost))
                .or_insert(cost);
        }
    }

    fn word_indexes(&self) -> [&Index; 3] {
        [&self.index, &self.user, &self.plugins]
    }

    fn candidate_indexes(&self) -> [&Index; 4] {
        let [base, user, plugins] = self.word_indexes();
        [base, user, plugins, &self.complements]
    }
}

impl Lexicon for MemLexicon {
    fn partner_bonus(&self, a: char, b: char) -> f32 {
        let (Some(left), Some(right)) = (self.followers.get(&a), self.followers.get(&b)) else {
            return 0.0;
        };
        if a == b {
            return 0.0;
        }
        // AX, BX and XB supply two distinct links from A to B. Weight the
        // most specific partner by inverse document frequency.
        left.iter()
            .filter(|x| right.binary_search(x).is_ok())
            .filter_map(|x| {
                let row = self.followers.get(x)?;
                if row.binary_search(&b).is_err() {
                    return None;
                }
                let degree = self.positions.get(&(*x, 2))?[2];
                Some((self.followers.len() as f32 / (1 + degree) as f32).ln())
            })
            .fold(0.0, f32::max)
    }

    fn word_usage(&self, ch: char, syl: &Syllable) -> f32 {
        let usage = self.usage.get_or_init(|| Self::usage(&self.index));
        usage
            .get(&(ch, index::pack(std::slice::from_ref(syl))[0]))
            .copied()
            .unwrap_or(0.0)
    }

    fn compound_counts(&self, ch: char, len: usize) -> [u32; 3] {
        self.positions
            .get(&(ch, len))
            .filter(|v| v.iter().sum::<u32>() >= 5)
            .or_else(|| self.positions.get(&(ch, 0)))
            .copied()
            .unwrap_or_default()
    }

    fn primary_reading(&self, ch: char) -> Option<Syllable> {
        self.primary.get(&ch).map(|&(syl, _)| syl)
    }

    fn is_rare_reading(&self, text: &str, typed: &[Syllable]) -> bool {
        let mut chars = text.chars();
        let (Some(ch), None, [_]) = (chars.next(), chars.next(), typed) else {
            return false;
        };
        let Some(&(_, usual)) = self.primary.get(&ch) else {
            return false;
        };
        !self.is_user_word(text, typed)
            && self.index.get(&index::pack(typed)).is_some_and(|g| {
                self.index
                    .entries(g)
                    .skip(1)
                    .any(|(word, cost)| word == text && cost - usual > RARE_READING_GAP)
            })
    }

    fn is_user_word(&self, text: &str, typed: &[Syllable]) -> bool {
        !self.user.is_empty()
            && self
                .user
                .get(&index::pack(typed))
                .is_some_and(|g| self.user.entries(g).any(|(word, _)| word == text))
    }

    fn spelling_style(&self) -> SpellingStyle {
        self.style
    }

    fn preferred_spelling(&self, text: &str) -> Option<&str> {
        self.preferred_spellings
            .variants
            .get(text)
            .map(AsRef::as_ref)
    }

    fn is_preferred_spelling(&self, text: &str) -> bool {
        !self.preferred_spellings.variants_of(text).is_empty()
    }

    fn reads_as_typed(&self, text: &str, typed: &[Syllable]) -> bool {
        let key = index::pack(typed);
        typed.iter().any(Syllable::is_pending)
            || self.candidate_indexes().into_iter().any(|index| {
                index
                    .get(&key)
                    .is_some_and(|g| index.entries(g).any(|(t, _)| t == text))
            })
    }

    fn lookup(&self, syls: &[Syllable]) -> Vec<Entry> {
        owned_entries(self.candidates(syls))
    }

    fn candidates_into<'a>(&'a self, syls: &[Syllable], buf: &mut LookupBuffer<'a>) {
        let LookupBuffer { entries: out, best } = buf;
        out.clear();
        let typed = index::pack(syls);
        for index in self.candidate_indexes() {
            for g in index.sounding(&typed) {
                let Some(penalty) = self.tone_penalty(syls, index.key(g)) else {
                    continue;
                };
                self.accumulate(index.entries(g), penalty, best);
            }
        }
        if let [typed] = syls
            && !typed.is_pending()
            && typed.tone != Some(Tone::T5)
            && !self.exact_tones
        {
            let neutral = [Syllable {
                tone: Some(Tone::T5),
                ..*typed
            }];
            let key = index::pack(&neutral);
            for index in self.word_indexes() {
                if let Some(g) = index.get(&key) {
                    let particles = index
                        .entries(g)
                        .filter(|(text, _)| PARTICLES.contains(text));
                    self.accumulate(particles, PARTICLE_TONE_PENALTY, best);
                }
            }
        }

        out.extend(best.drain().map(|(text, cost)| Entry {
            text: text.into(),
            cost,
        }));
        out.sort_unstable_by(|a, b| a.cost.total_cmp(&b.cost).then_with(|| a.text.cmp(&b.text)));
    }

    fn max_word_len(&self) -> usize {
        self.candidate_indexes()
            .map(Index::max_len)
            .into_iter()
            .fold(1, usize::max)
    }

    fn has_prefix(&self, syls: &[Syllable]) -> bool {
        let base = index::pack(syls);
        syls.is_empty()
            || self
                .candidate_indexes()
                .into_iter()
                .any(|index| index.has_prefix(&base))
    }

    fn is_common_syllable(&self, syl: &Syllable) -> bool {
        self.common.contains(syl)
    }

    fn completions(&self, typed: &[Syllable], before: &str, n: usize) -> Vec<Completion> {
        if typed.is_empty() {
            return Vec::new();
        }
        let base = index::pack(typed);
        let mut best: HashMap<&str, (f32, usize)> = HashMap::new();
        for index in self.word_indexes() {
            for g in index.longer(&base) {
                let key = index.key(g);
                let Some(penalty) = self.tone_penalty(typed, key) else {
                    continue;
                };
                let mut costs: FxHashMap<&str, f32> = FxHashMap::default();
                self.accumulate(index.entries(g), penalty, &mut costs);
                for (text, cost) in costs {
                    if text.chars().count() == key.len()
                        && best.get(text).is_none_or(|&(c, _)| cost < c)
                    {
                        best.insert(text, (cost, key.len() - typed.len()));
                    }
                }
            }
        }
        let mass = |text: &str, cost: f32| {
            f64::from(COMPLETION_CONTEXT_WEIGHT * bigram_after(self, before, text) - cost).exp()
        };
        let exact: f64 = self
            .lookup(typed)
            .iter()
            .map(|e| mass(&e.text, e.cost))
            .sum();
        let total = exact + best.iter().map(|(t, &(c, _))| mass(t, c)).sum::<f64>();
        let mut out: Vec<Completion> = best
            .into_iter()
            .map(|(text, (cost, extra))| Completion {
                text: text.to_string(),
                extra,
                conf: (mass(text, cost) / total) as f32,
            })
            .collect();
        out.sort_by(|a, b| b.conf.total_cmp(&a.conf).then_with(|| a.text.cmp(&b.text)));
        out.truncate(n);
        out
    }

    fn bigram(&self, prev: &str, next: &str) -> f32 {
        let user = self
            .bigrams
            .get(prev)
            .and_then(|m| m.get(next))
            .copied()
            .unwrap_or(0.0);
        let corpus = self
            .preferred_spellings
            .variants_of(next)
            .iter()
            .map(|variant| self.corpus_bigrams.get(prev, variant))
            .fold(self.corpus_bigrams.get(prev, next), f32::max);
        user + corpus
    }

    fn bigram_cap(&self, prev: &str) -> Option<f32> {
        let user = self
            .bigrams
            .get(prev)
            .map(|m| m.values().fold(0.0, |a: f32, &w| a.max(w)));
        match (user, self.corpus_bigrams.cap(prev)) {
            (None, None) => None,
            (u, c) => Some(u.unwrap_or(0.0) + c.unwrap_or(0.0)),
        }
    }

    fn backoff(&self, prev: &str) -> f32 {
        self.corpus_bigrams.backoff(prev)
    }

    fn followers(&self, prev: &str) -> usize {
        self.corpus_bigrams.followers(prev)
    }
}

// Linear probing requires an empty slot. Limit occupancy to two thirds.
fn hash_capacity(words: usize) -> usize {
    (words + words.div_ceil(2)).next_power_of_two()
}

const COMMON_RANK: usize = 2000;
const EDIT_ALPHABET: &str = "abcdefghijklmnopqrstuvwxyz'";

#[derive(Debug, Default)]
pub struct EnglishLexicon {
    // Sorted UTF-8 spellings share a buffer. Word IDs are in lexical order.
    text: String,
    ends: Vec<usize>,
    frequencies: Vec<f32>,
    id_mask: u32,
    slots: Vec<u32>,
    common: f32,
}

impl EnglishLexicon {
    pub fn from_list(src: &str) -> Result<Self, LexiconError> {
        let mut words = Vec::new();
        for (line_no, line) in data_lines(src) {
            let mut cols = line.split('\t');
            let word = cols
                .next()
                .map(str::trim)
                .filter(|w| !w.is_empty())
                .ok_or_else(|| bad(line_no, "詞不可為空"))?;
            let word = if word.is_ascii() && !word.bytes().any(|b| b.is_ascii_uppercase()) {
                std::borrow::Cow::Borrowed(word)
            } else {
                std::borrow::Cow::Owned(word.to_lowercase())
            };
            let freq = match cols.next() {
                None => 1.0,
                Some(f) => parse_freq(f.trim()).ok_or_else(|| bad(line_no, FREQ_ERR))? as f32,
            };
            if cols.next().is_some() {
                return Err(bad(line_no, "欄位過多"));
            }
            words.push((word, freq));
        }
        words.sort_unstable_by(|a, b| a.0.cmp(&b.0));
        words.dedup_by(|later, earlier| {
            if later.0 != earlier.0 {
                return false;
            }
            earlier.1 = earlier.1.max(later.1);
            true
        });
        let mut lex = EnglishLexicon {
            text: String::with_capacity(words.iter().map(|(word, _)| word.len()).sum()),
            ends: Vec::with_capacity(words.len()),
            frequencies: Vec::with_capacity(words.len()),
            ..Default::default()
        };
        for (word, freq) in words {
            lex.text.push_str(&word);
            lex.ends.push(lex.text.len());
            lex.frequencies.push(freq);
        }
        lex.reindex();
        Ok(lex)
    }

    fn start(&self, id: usize) -> usize {
        if id == 0 { 0 } else { self.ends[id - 1] }
    }

    fn word(&self, id: usize) -> &str {
        &self.text[self.start(id)..self.ends[id]]
    }

    fn reindex(&mut self) {
        let count = self.ends.len();
        self.slots.clear();
        if let Ok(n) = u32::try_from(count)
            && n > 0
        {
            let size = hash_capacity(count);
            self.slots.resize(size, 0);
            self.id_mask = u32::MAX >> n.leading_zeros();
            for i in 0..count {
                let hash = Self::hash(self.word(i));
                let mut slot = hash as usize & (size - 1);
                while self.slots[slot] != 0 {
                    slot = (slot + 1) & (size - 1);
                }
                self.slots[slot] = ((hash >> 32) as u32 & !self.id_mask) | (i as u32 + 1);
            }
        }
        self.common = if count <= COMMON_RANK {
            0.0
        } else {
            let mut f = self.frequencies.clone();
            let (_, nth, _) = f.select_nth_unstable_by(COMMON_RANK - 1, |a, b| b.total_cmp(a));
            *nth
        };
    }

    fn position(&self, w: &str) -> Result<usize, usize> {
        let mut lo = 0;
        let mut hi = self.ends.len();
        while lo < hi {
            let mid = lo + (hi - lo) / 2;
            match self.word(mid).cmp(w) {
                std::cmp::Ordering::Less => lo = mid + 1,
                std::cmp::Ordering::Greater => hi = mid,
                std::cmp::Ordering::Equal => return Ok(mid),
            }
        }
        Err(lo)
    }

    fn hash(word: &str) -> u64 {
        use std::hash::BuildHasher;
        rustc_hash::FxBuildHasher.hash_one(word)
    }

    fn find(&self, w: &str) -> Option<usize> {
        if self.slots.is_empty() {
            return self.position(w).ok();
        }
        let mask = self.slots.len() - 1;
        let h = Self::hash(w);
        let tag = (h >> 32) as u32 & !self.id_mask;
        let mut slot = h as usize & mask;
        loop {
            let v = self.slots[slot];
            if v == 0 {
                return None;
            }
            if v & !self.id_mask == tag {
                let id = ((v & self.id_mask) - 1) as usize;
                if self.word(id) == w {
                    return Some(id);
                }
            }
            slot = (slot + 1) & mask;
        }
    }

    pub fn freq(&self, w: &str) -> Option<f32> {
        let found = if w.chars().any(char::is_uppercase) {
            self.find(&w.to_lowercase())
        } else {
            self.find(w)
        };
        found.map(|i| self.frequencies[i])
    }

    pub fn contains(&self, w: &str) -> bool {
        self.freq(w).is_some()
    }

    pub fn is_common(&self, w: &str) -> bool {
        self.common_status(w) == Some(true)
    }

    pub(crate) fn common_status(&self, w: &str) -> Option<bool> {
        self.freq(w).map(|f| f >= self.common)
    }

    fn by_freq(&self, mut hits: Vec<usize>, n: usize) -> Vec<String> {
        let rank = |&a: &usize, &b: &usize| {
            self.frequencies[b]
                .total_cmp(&self.frequencies[a])
                .then_with(|| a.cmp(&b))
        };
        if hits.len() > n {
            hits.select_nth_unstable_by(n, rank);
            hits.truncate(n);
        }
        hits.sort_unstable_by(rank);
        hits.into_iter().map(|i| self.word(i).to_owned()).collect()
    }

    pub fn completions(&self, prefix: &str, n: usize) -> Vec<String> {
        if prefix.is_empty() || n == 0 {
            return Vec::new();
        }
        let prefix = prefix.to_lowercase();
        let from = match self.position(&prefix) {
            Ok(i) => i + 1,
            Err(i) => i,
        };
        let hits = (from..self.ends.len())
            .take_while(|&i| self.word(i).starts_with(&prefix))
            .collect();
        self.by_freq(hits, n)
    }

    pub fn corrections(&self, word: &str, n: usize) -> Vec<String> {
        let word = word.to_lowercase();
        let chars: Vec<char> = word.chars().collect();
        let mut hits = Vec::new();
        let mut keep = |cand: String| {
            if cand != word
                && let Some(found) = self.find(&cand)
            {
                hits.push(found);
            }
        };
        for i in 0..=chars.len() {
            let (l, r) = chars.split_at(i);
            let l: String = l.iter().collect();
            if let Some((_, rest)) = r.split_first() {
                let rest: String = rest.iter().collect();
                keep(format!("{l}{rest}"));
                for c in EDIT_ALPHABET.chars() {
                    keep(format!("{l}{c}{rest}"));
                }
            }
            if let [a, b, rest @ ..] = r {
                let rest: String = rest.iter().collect();
                keep(format!("{l}{b}{a}{rest}"));
            }
            let r: String = r.iter().collect();
            for c in EDIT_ALPHABET.chars() {
                keep(format!("{l}{c}{r}"));
            }
        }
        // Different single edits may produce the same word.
        hits.sort_unstable();
        hits.dedup();
        self.by_freq(hits, n)
    }

    pub fn add(&mut self, w: &str) {
        let w = w.trim();
        if w.is_empty() {
            return;
        }
        let w = w.to_lowercase();
        if let Err(i) = self.position(&w) {
            let start = self.start(i);
            self.text.insert_str(start, &w);
            for end in &mut self.ends[i..] {
                *end += w.len();
            }
            self.ends.insert(i, start + w.len());
            self.frequencies.insert(i, 1.0);
            self.reindex();
        }
    }
}

#[cfg(test)]
mod tests;
