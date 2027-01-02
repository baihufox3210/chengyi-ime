//! Link a predicate to its subject across adverbs and aspect markers.
//! Adjacent pairs cannot see 電話 behind 一直在, so the marker alone decides
//! between 響 and 想. Reuse the same pair scores over the longer distance,
//! together with what follows the predicate.
use super::{Agreement, Lexicon, Lock, Run, Segment};
use crate::lexicon::{bigram_before, is_han};

// Closed-class words that may separate a subject from its predicate
// without taking over as the subject or the object.
const MARKERS: [&str; 33] = [
    "一直", "不停", "正在", "還在", "又在", "都在", "仍在", "已經", "突然", "忽然", "終於", "仍然",
    "還是", "可以", "沒有", "在", "正", "還", "又", "也", "都", "就", "才", "仍", "只", "最多",
    "會", "能", "要", "沒", "不", "剛", "常",
];
const MAX_MARKERS: usize = 3;
const SUBJECT_CHARS: std::ops::RangeInclusive<usize> = 2..=4;
// In nats above the chance rate. One relation has to be clear by itself.
// Two independent ones may each be weaker.
const CLEAR: f32 = 1.5;
const SHARED: f32 = 1.0;
const DECISIVE: f32 = 3.0;
const MIN_MARGIN: f32 = 1.5;
const SCALE: f32 = 2.0;
const MAX_WEIGHT: f32 = 10.0;

// The text before the markers, when at least one marker was crossed.
fn governor(mut text: &str) -> Option<&str> {
    let whole = text.len();
    for _ in 0..MAX_MARKERS {
        let Some(rest) = MARKERS.iter().find_map(|m| text.strip_suffix(m)) else {
            break;
        };
        text = rest;
    }
    (text.len() < whole).then_some(text)
}

// A single character is rarely the whole subject (話 in 電話), so its
// pairs describe other words.
fn subjects<'a>(lex: &dyn Lexicon, text: &'a str) -> Vec<(&'a str, f32)> {
    text.char_indices()
        .rev()
        .take_while(|&(_, c)| is_han(c))
        .take(*SUBJECT_CHARS.end())
        .skip(SUBJECT_CHARS.start() - 1)
        .map(|(i, _)| (&text[i..], lex.backoff(&text[i..])))
        .filter(|&(_, backoff)| backoff > 0.0)
        .collect()
}

pub(super) fn infer(run: &Run<'_>, words: &[Segment]) -> Vec<Agreement> {
    let lex = run.lex;
    let mut out = Vec::new();
    let mut before = run.lead.to_owned();
    let mut first = 0;
    for (i, g) in words.iter().enumerate() {
        let count = g.syllables.len();
        let at = first;
        first += count;
        let start = before.len();
        before.push_str(&g.text);
        if g.locked
            || g.pending
            || g.text.chars().count() != count
            || lex.is_user_word(&g.text, &g.syllables)
        {
            continue;
        }
        // The dictionary can join a marker to what follows (在想, 只在).
        let inside = MARKERS
            .iter()
            .find(|m| count == 2 && m.chars().count() == 1 && g.text.starts_with(**m))
            .map_or(0, |m| m.len());
        let Some(subject) = governor(&before[..start + inside]) else {
            continue;
        };
        let subjects = subjects(lex, subject);
        if subjects.is_empty() {
            continue;
        }
        let next = words.get(i + 1).filter(|n| !n.pending);
        let follows = |word: &str| {
            let score = match next {
                Some(n) => lex.bigram(word, &n.text),
                None if run.right.starts_with(is_han) => bigram_before(lex, word, run.right),
                None => return 0.0,
            };
            score - lex.backoff(word)
        };
        let links = |word: &str| {
            let subject = subjects
                .iter()
                .map(|(s, backoff)| lex.bigram(s, word) - backoff)
                .fold(f32::NEG_INFINITY, f32::max);
            (subject, follows(word))
        };
        let skipped = usize::from(inside > 0);
        let typed = &g.syllables[skipped..];
        let shown = &g.text[inside..];
        let (a, b) = links(shown);
        // A copula or particle takes any subject, so its links say nothing.
        if matches!(shown, "是" | "的" | "了" | "不") {
            continue;
        }
        let shared_only = matches!(shown, "在" | "再");
        let current = a + b;
        let mut best: Option<(f32, f32, String)> = None;
        for e in lex.candidates(typed) {
            if e.text == shown
                || e.text.chars().count() != typed.len()
                || !lex.reads_as_typed(&e.text, typed)
            {
                continue;
            }
            let (subject, after) = links(&e.text);
            let shared = subject >= SHARED && after >= SHARED;
            let alone = if shared_only { DECISIVE } else { CLEAR };
            // Keep a word that already fits what follows better (記住).
            if b >= SHARED && after < b {
                continue;
            }
            if !shared && (subject < alone || (!shared_only && after < 0.0)) {
                continue;
            }
            let rank = (subject + after) * SCALE - e.cost;
            if best.as_ref().is_none_or(|b| rank > b.0) {
                best = Some((rank, subject + after, e.text.into_owned()));
            }
        }
        let Some((_, link, text)) = best else {
            continue;
        };
        let margin = link - current;
        if margin < MIN_MARGIN {
            continue;
        }
        out.push(Agreement {
            picks: text
                .chars()
                .zip(&run.items[at + skipped..])
                .map(|(c, item)| Lock {
                    raw: item.1..item.2,
                    text: c.to_string(),
                })
                .collect(),
            words: vec![g.raw.clone()],
            weight: (margin * SCALE).min(MAX_WEIGHT),
        });
    }
    out
}
