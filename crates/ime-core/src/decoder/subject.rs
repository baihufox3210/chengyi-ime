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

pub(super) fn is_marker(word: &str) -> bool {
    MARKERS.contains(&word)
}

// The text after any markers.
pub(super) fn predicate(mut text: &str) -> &str {
    while let Some(rest) = MARKERS.iter().find_map(|m| text.strip_prefix(m)) {
        text = rest;
    }
    text
}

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
        // The decoder may have taken the marker for a homophone (止 for 只).
        let marker = i
            .checked_sub(1)
            .map(|p| &words[p])
            .filter(|p| inside == 0 && p.syllables.len() == 1 && !p.locked && !p.pending)
            .filter(|p| !is_marker(&p.text))
            .and_then(|p| {
                let m = MARKERS
                    .iter()
                    .find(|m| m.chars().count() == 1 && lex.reads_as_typed(m, &p.syllables))?;
                Some((p, *m))
            });
        let repaired = marker.map(|(p, m)| format!("{}{m}", &before[..start - p.text.len()]));
        let lead = repaired.as_deref().unwrap_or(&before[..start + inside]);
        let Some(subject) = governor(lead) else {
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
        // Compounds are named by their last character (末班車). Too common
        // to decide alone, so it only counts with support on both sides.
        let head = subject.chars().next_back().map(String::from);
        let head = head.map(|h| (lex.backoff(&h), h));
        let headed = |word: &str| {
            head.as_ref()
                .map_or(f32::NEG_INFINITY, |(b, h)| lex.bigram(h, word) - b)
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
            let (mut subject, after) = links(&e.text);
            if after >= SHARED && headed(&e.text) >= DECISIVE {
                subject = subject.max(headed(&e.text));
            }
            let shared = subject >= SHARED && after >= SHARED;
            let alone = if shared_only { DECISIVE } else { CLEAR };
            if marker.is_some() && !shared {
                continue;
            }
            // Keep a word that already fits what follows better (記住).
            if !shared && b >= SHARED && after < b {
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
        let mut picks: Vec<_> = text
            .chars()
            .zip(&run.items[at + skipped..])
            .map(|(c, item)| Lock {
                raw: item.1..item.2,
                text: c.to_string(),
            })
            .collect();
        let mut covered = vec![g.raw.clone()];
        if let Some((p, m)) = marker {
            picks.insert(
                0,
                Lock {
                    raw: p.raw.clone(),
                    text: m.to_owned(),
                },
            );
            covered.push(p.raw.clone());
        }
        out.push(Agreement {
            picks,
            words: covered,
            weight: (margin * SCALE).min(MAX_WEIGHT),
        });
    }
    out
}
