//! Use the words around a lone character, in the composition or the editor.
//! The ordinary decoder prices a character at the cursor without its right
//! neighbor, because a pair score can also match half of an unrelated word.
use super::{Agreement, Lexicon, Lock, Run, Segment};
use crate::lexicon::is_han;
use crate::recent::pronoun_alternatives;
use crate::syllable::Syllable;

const DEMONSTRATIVES: &str = "這那哪每某";
const PARTICLES: &str = "了的著過嗎吧";
const DEGREE: [&str; 6] = ["很", "太", "非常", "更", "最", "比較"];
const MAX_WORD: usize = 3;
const MAX_TOPIC: usize = 3;
// In nats above chance: a link this clear names a real relation.
const CLEAR: f32 = 1.5;
const MIN_MARGIN: f32 = 2.0;
const SCALE: f32 = 1.75;
const MAX_WEIGHT: f32 = 14.0;

pub(super) fn clause(text: &str) -> &str {
    text.rsplit(|c| !is_han(c)).next().unwrap_or("")
}

/// The longest dictionary word the text begins with.
pub(super) fn first_word<'a>(lex: &dyn Lexicon, text: &'a str) -> Option<&'a str> {
    text.char_indices()
        .take_while(|&(_, c)| is_han(c))
        .take(MAX_WORD)
        .map(|(i, c)| &text[..i + c.len_utf8()])
        .enumerate()
        .filter(|&(i, word)| i == 0 || lex.lists(word))
        .last()
        .map(|(_, word)| word)
}

/// The longest dictionary word the text ends with.
pub(super) fn last_word<'a>(lex: &dyn Lexicon, text: &'a str) -> Option<&'a str> {
    text.char_indices()
        .rev()
        .take_while(|&(_, c)| is_han(c))
        .take(MAX_WORD)
        .map(|(i, _)| &text[i..])
        .enumerate()
        .filter(|&(i, word)| i == 0 || lex.lists(word))
        .last()
        .map(|(_, word)| word)
}

// An object behind 這張 is still the object of the verb before it.
fn object<'a>(lex: &dyn Lexicon, text: &'a str) -> Option<&'a str> {
    let mut chars = text.char_indices();
    let (_, first) = chars.next()?;
    let (_, measure) = chars.next()?;
    let (at, _) = chars.next()?;
    if !DEMONSTRATIVES.contains(first) || !is_han(measure) {
        return None;
    }
    first_word(lex, &text[at..]).filter(|w| w.chars().nth(1).is_some())
}

struct Choice {
    text: String,
    weight: f32,
}

/// Single characters by exact usual reading, kept across keystrokes.
#[derive(Debug, Default)]
pub(super) struct Homophones(rustc_hash::FxHashMap<Syllable, Vec<(String, f32)>>);

const CACHED_SYLLABLES: usize = 256;

impl Homophones {
    fn of(&mut self, lex: &dyn Lexicon, typed: Syllable) -> &[(String, f32)] {
        if self.0.len() > CACHED_SYLLABLES {
            self.0.clear();
        }
        self.0.entry(typed).or_insert_with(|| {
            lex.candidates(&[typed])
                .into_iter()
                .filter(|e| {
                    let mut chars = e.text.chars();
                    chars.next().and_then(|c| lex.primary_reading(c)) == Some(typed)
                        && chars.next().is_none()
                        && lex.reads_as_typed(&e.text, &[typed])
                })
                .map(|e| (e.text.into_owned(), e.cost))
                .collect()
        })
    }
}

// Rank exact homophones by evidence and require a clear lead over the
// displayed character.
fn choose(
    run: &Run<'_>,
    known: &mut Homophones,
    i: usize,
    shown: &str,
    (least, margin): (f32, f32),
    score: impl Fn(&str) -> f32,
) -> Option<Choice> {
    let mut best: Option<(f32, f32, &str)> = None;
    for (text, cost) in known.of(run.lex, run.items[i].0) {
        let pronoun = text
            .chars()
            .any(|c| shown.chars().any(|old| pronoun_alternatives(old, c)));
        if text == shown || pronoun {
            continue;
        }
        let value = score(text);
        let rank = value * SCALE - cost;
        if value >= least && best.is_none_or(|b| rank > b.0) {
            best = Some((rank, value, text));
        }
    }
    let (_, value, text) = best?;
    let lead = value - score(shown);
    (lead >= margin).then(|| Choice {
        text: text.to_owned(),
        weight: (lead * SCALE).min(MAX_WEIGHT),
    })
}

// A word seen before thousands of others but never before this one is
// stronger counterevidence than a word with few known followers.
fn link(lex: &dyn Lexicon, word: &str, next: &str) -> f32 {
    let bonus = lex.bigram(word, next);
    let absent = if bonus > 0.0 {
        0.0
    } else {
        (lex.followers(word) as f32 / 1000.0).max(1.0).ln()
    };
    bonus - lex.backoff(word) - absent
}

// Some homophone completes a word with the character before the cursor
// (綜合, 結構), so the typed one is probably not a word of its own.
fn closes_word(run: &Run<'_>) -> bool {
    let typed = &[run.items[0].0];
    run.lead
        .chars()
        .next_back()
        .filter(|&c| is_han(c))
        .is_some_and(|c| {
            run.lex
                .candidates(typed)
                .iter()
                .take(16)
                .any(|e| run.lex.lists(&format!("{c}{}", e.text)))
        })
}

// The same contrast inside the composition, where the lattice has priced
// the pair once. Only reopen a choice the pairs have never seen.
fn verb_object(
    run: &Run<'_>,
    known: &mut Homophones,
    i: usize,
    shown: &str,
    next: &str,
) -> Option<Choice> {
    // A copula takes any predicate.
    if next.chars().nth(1).is_none()
        || run.lex.bigram(shown, next) > 0.0
        || "是的了不".contains(shown)
        || i == 0 && closes_word(run)
    {
        return None;
    }
    choose(run, known, i, shown, (2.0 * CLEAR, 2.0 * MIN_MARGIN), |w| {
        link(run.lex, w, next)
    })
}

// The character and its right neighbor: a verb and its object.
fn following(run: &Run<'_>, known: &mut Homophones, shown: &str) -> Option<Choice> {
    let lex = run.lex;
    // 的 and 地 depend on the structure, which `sequence` examines.
    if shown == "的" {
        return None;
    }
    let next = first_word(lex, run.right)?;
    let object = object(lex, run.right);
    let link = |word: &str| {
        [Some(next), object]
            .into_iter()
            .flatten()
            .map(|n| link(lex, word, n))
            .fold(f32::NEG_INFINITY, f32::max)
    };
    let choice = choose(run, known, 0, shown, (CLEAR, MIN_MARGIN), link)?;
    // Another homophone may complete a word with either neighbor (公司,
    // 面試). Its pairs with the following word then say nothing. 為了 is
    // a word as well, even though 了 usually only closes a clause.
    let after = run.right.chars().next()?;
    let typed = &[run.items[0].0];
    let inside = closes_word(run)
        || lex.lists(&format!("{shown}{after}"))
        || !PARTICLES.contains(after)
            && lex
                .candidates(typed)
                .iter()
                .take(16)
                .any(|e| e.text != choice.text && lex.lists(&format!("{}{after}", e.text)));
    (!inside).then_some(choice)
}

// Two words can share the character before the cursor (吹襲, 吹熄). Let an
// earlier noun in the clause decide which one it goes with.
fn completed_word(run: &Run<'_>, known: &mut Homophones, shown: &str) -> Option<Choice> {
    let lex = run.lex;
    let clause = clause(run.lead);
    let (at, first) = clause.char_indices().next_back()?;
    let head: Vec<_> = clause[..at].char_indices().collect();
    let mut topics = Vec::new();
    for (k, &(start, _)) in head.iter().enumerate() {
        for len in 2..=MAX_TOPIC {
            let Some(end) =
                (k + len <= head.len()).then(|| head.get(k + len).map_or(at, |&(end, _)| end))
            else {
                break;
            };
            topics.push(&clause[start..end]);
        }
    }
    let score = |c: &str| {
        let word = format!("{first}{c}");
        if !lex.lists(&word) {
            return f32::NEG_INFINITY;
        }
        topics
            .iter()
            .map(|topic| match lex.bigram(topic, &word) {
                x if x > 0.0 => x - lex.backoff(topic),
                _ => 0.0,
            })
            .fold(0.0, f32::max)
    };
    // Only compare two words. A character outside any word has no score.
    (score(shown) > f32::NEG_INFINITY)
        .then(|| choose(run, known, 0, shown, (2.0 * CLEAR, MIN_MARGIN), score))?
}

/// Whether degree adverbs are known to modify the word, as with an adjective.
pub(super) fn gradable(lex: &dyn Lexicon, word: &str) -> bool {
    DEGREE.iter().filter(|d| lex.bigram(d, word) > 0.0).count() >= 3
}

// A lone subject opens the clause, with its predicate behind adverbs
// (雨一直在下). Both of them have to support the same homophone.
fn subject(
    run: &Run<'_>,
    known: &mut Homophones,
    at: usize,
    before: &str,
    words: &[Segment],
) -> Option<Choice> {
    let (shown, rest) = words.split_first()?;
    if !clause(before).is_empty() {
        return None;
    }
    let after: String = rest
        .iter()
        .filter(|w| !w.pending)
        .map(|w| w.text.as_str())
        .collect();
    // The dictionary can join markers to each other or to the predicate
    // (一直在, 在下), so look for them in the text.
    let next = super::subject::predicate(&after);
    let marker = rest.first().filter(|_| next.len() < after.len())?;
    let predicate = first_word(run.lex, next)?;
    let score = |w: &str| {
        let links = [marker.text.as_str(), predicate].map(|next| link(run.lex, w, next));
        if links[0].min(links[1]) < 1.0 {
            return links[0].min(links[1]).min(0.0);
        }
        links[0] + links[1]
    };
    let thresholds = (MIN_MARGIN, 2.0 * MIN_MARGIN);
    choose(run, known, at, &shown.text, thresholds, score)
}

// An adjective combines with many degree adverbs, a noun homophone with few.
fn graded(
    run: &Run<'_>,
    known: &mut Homophones,
    i: usize,
    before: &str,
    shown: &str,
) -> Option<Choice> {
    if !DEGREE.iter().any(|d| before.ends_with(d)) {
        return None;
    }
    let score = |c: &str| {
        if !gradable(run.lex, c) {
            return 0.0;
        }
        DEGREE.iter().map(|d| run.lex.bigram(d, c)).sum::<f32>()
    };
    // Breadth already rules out chance, so a modest total is enough.
    choose(run, known, i, shown, (MIN_MARGIN, MIN_MARGIN), score)
}

pub(super) fn infer(run: &Run<'_>, words: &[Segment], known: &mut Homophones) -> Vec<Agreement> {
    let mut out = Vec::new();
    let mut before = run.lead.to_owned();
    let mut i = 0;
    for (k, g) in words.iter().enumerate() {
        let at = i;
        i += g.syllables.len();
        let lone = g.syllables.len() == 1
            && !g.locked
            && !g.pending
            && g.text.chars().count() == 1
            && !run.lex.is_user_word(&g.text, &g.syllables);
        if lone {
            let ends = match words.get(k + 1) {
                Some(next) => next.text.starts_with(|c| PARTICLES.contains(c)),
                None => {
                    !run.right.starts_with(is_han)
                        || run.right.starts_with(|c| PARTICLES.contains(c))
                }
            };
            let mut choice = ends
                .then(|| graded(run, known, at, &before, &g.text))
                .flatten();
            if choice.is_none() && words.len() == 1 && run.right.starts_with(is_han) {
                choice =
                    completed_word(run, known, &g.text).or_else(|| following(run, known, &g.text));
            }
            if choice.is_none() {
                choice = subject(run, known, at, &before, &words[k..]);
            }
            if choice.is_none()
                && let Some(next) = words.get(k + 1).filter(|n| !n.pending)
            {
                choice = verb_object(run, known, at, &g.text, &next.text);
            }
            if let Some(c) = choice {
                let (_, start, end) = run.items[at];
                out.push(Agreement {
                    picks: vec![Lock {
                        raw: start..end,
                        text: c.text,
                    }],
                    words: vec![],
                    weight: c.weight,
                });
            }
        }
        before.push_str(&g.text);
    }
    out
}
