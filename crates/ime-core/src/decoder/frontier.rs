//! Compare a dictionary word with the joint evidence for two independent
//! readings. Use the same prior for decoding and subsequent model review.
use super::*;

// Costs are in nats. Require frequent standalone readings (geometric mean
// probability above exp(-8)) and cap the influence of a rare pronunciation.
const MAX_MEAN_COST: f32 = 8.0;
const RARE_READING_GAP: f32 = 3.0;
const MAX_GAIN: f32 = 14.0;

// The lattice filters entries by tentative picks. Cache the unconstrained
// dictionary winner separately so refinement sees the same competitor.
#[derive(Debug, Default)]
pub(super) struct Pairs {
    words: rustc_hash::FxHashMap<[Syllable; 2], Option<String>>,
    evidence: Evidence,
}

pub(super) fn infer(run: &Run<'_>, words: &[Segment], pairs: &mut Pairs) -> Vec<Agreement> {
    if !run.right.is_empty() {
        return Vec::new();
    }
    if pairs.words.len() + pairs.evidence.readings.len() + pairs.evidence.continuations.len() > 1024
    {
        *pairs = Pairs::default();
    }
    let mut found = Vec::new();
    let mut prev = run.lead;
    for (i, word) in words.iter().enumerate() {
        if editable(run.lex, word) {
            if word.syllables.len() == 2 {
                found.extend(compare(
                    run,
                    prev,
                    &word.syllables,
                    &word.text,
                    word.raw.clone(),
                    &mut pairs.evidence,
                ));
            }
            if let Some(next) = words.get(i + 1)
                && editable(run.lex, next)
            {
                found.extend(across_boundary(run, prev, word, next, pairs));
            }
        }
        prev = &word.text;
    }
    found
}

fn editable(lex: &dyn Lexicon, word: &Segment) -> bool {
    !word.locked
        && !word.pending
        && !word.syllables.is_empty()
        && word.text.chars().count() == word.syllables.len()
        && !lex.is_user_word(&word.text, &word.syllables)
}

// A dictionary spelling may be realized by two separate lattice edges.
// Compare the same pair even if a neighboring word absorbed one syllable.
fn across_boundary(
    run: &Run<'_>,
    prev: &str,
    word: &Segment,
    next: &Segment,
    pairs: &mut Pairs,
) -> Option<Agreement> {
    let mid = run.items.partition_point(|item| item.1 < next.raw.start);
    let i = mid.checked_sub(1)?;
    let pair: &[Syllable; 2] = run.syls.get(i..=mid)?.try_into().ok()?;
    let text = pairs
        .words
        .entry(*pair)
        .or_insert_with(|| {
            let best = run.lex.candidates(pair).into_iter().next()?;
            // Fuzzy tone matches do not establish a competing word here.
            run.lex
                .reads_as_typed(&best.text, pair)
                .then(|| best.text.into_owned())
        })
        .as_deref()?;
    let overlap = word.syllables.len() > 1 || next.syllables.len() > 1;
    if overlap
        && run
            .lex
            .primary_reading(text.chars().nth(1)?)
            .is_none_or(|s| s == pair[1])
    {
        return None;
    }
    let (pos, a) = word.text.char_indices().next_back()?;
    let b = next.text.chars().next()?;
    let left = if pos == 0 { prev } else { &word.text[..pos] };
    let raw = run.items[i].1..run.items[mid].2;
    let evidence = compare(run, left, pair, text, raw, &mut pairs.evidence)?;
    let head = evidence.picks[0].text.starts_with(a);
    if !overlap {
        // Preserve either alignment without rewriting unrelated singletons.
        let split = head && evidence.picks[1].text.starts_with(b);
        return (split || text.chars().eq([a, b])).then_some(evidence);
    }
    // Only reopen an overlapping word for a secondary reading with
    // the first character anchored in one of the competing spellings.
    (head || text.starts_with(a)).then_some(evidence)
}

#[derive(Debug, Default)]
struct Evidence {
    readings: rustc_hash::FxHashMap<(Syllable, Option<char>), Option<Reading>>,
    continuations: Continuations,
}

#[derive(Debug, Clone, Copy)]
struct Reading {
    ch: char,
    cost: f32,
    gap: f32,
}

type Continuations = rustc_hash::FxHashMap<([Syllable; 3], char), Option<(char, f32)>>;

impl Reading {
    fn link(self, lex: &dyn Lexicon, next: Reading) -> f32 {
        let mut buf = [0; 4];
        let left = self.ch.encode_utf8(&mut buf);
        lex.bigram(left, next.ch.encode_utf8(&mut [0; 4])) - lex.backoff(left)
    }
}

impl Evidence {
    // Compare costs within one syllable so dictionary normalization cancels
    // out. Cache misses as well as hits across repeated model reviews.
    fn reading(
        &mut self,
        lex: &dyn Lexicon,
        syllable: Syllable,
        original: Option<char>,
    ) -> Option<Reading> {
        *self
            .readings
            .entry((syllable, original))
            .or_insert_with(|| {
                let typed = &[syllable];
                let entries = lex.candidates(typed);
                let best = entries.first()?;
                let ch = best.text.chars().next()?;
                if best.text.len() != ch.len_utf8()
                    || !is_han(ch)
                    || !lex.reads_as_typed(&best.text, typed)
                {
                    return None;
                }
                let gap = match original {
                    Some(c) => {
                        entries
                            .iter()
                            .find(|e| e.text.len() == c.len_utf8() && e.text.starts_with(c))?
                            .cost
                            - best.cost
                    }
                    None => 0.0,
                };
                Some(Reading {
                    ch,
                    cost: best.cost,
                    gap,
                })
            })
    }
}

// At the open edge ABC, BC can hide a word ending at B and another
// starting at C. Require an exact AB entry and a likely continuation of C
// conditioned on B. Never insert the untyped part of the completion.
fn continuation(lex: &dyn Lexicon, typed: &[Syllable; 3], head: &str) -> Option<(char, f32)> {
    let crossing = &typed[..2];
    if !lex.candidates(crossing).iter().any(|e| {
        e.text.ends_with(head)
            && e.text.chars().count() == 2
            && lex.reads_as_typed(&e.text, crossing)
    }) {
        return None;
    }
    let last = &typed[2..];
    let best = lex.completions(last, head, 1).into_iter().next()?;
    let ch = best.text.chars().next()?;
    if best.conf < 0.1 || !is_han(ch) || !lex.reads_as_typed(&ch.to_string(), last) {
        return None;
    }
    Some((ch, lex.bigram(head, &best.text) - lex.backoff(head)))
}

fn compare(
    run: &Run<'_>,
    prev: &str,
    pair: &[Syllable],
    text: &str,
    raw: Range<usize>,
    cache: &mut Evidence,
) -> Option<Agreement> {
    let lex = run.lex;
    let mut chars = text.chars();
    let (a, b) = (chars.next()?, chars.next()?);
    if chars.next().is_some() || !is_han(a) || !is_han(b) || lex.is_user_word(text, pair) {
        return None;
    }
    let secondary = lex.primary_reading(b).is_some_and(|s| s != pair[1]);
    let i = run.items.partition_point(|item| item.1 < raw.start);
    let remaining = run.items.len().checked_sub(i + 2)?;
    let opening = prev.is_empty() && remaining <= 2;
    let edge = i > 0 && remaining == 0;
    if !secondary && !opening && !edge {
        return None;
    }
    let head = cache.reading(lex, pair[0], Some(a))?;
    let gap = head.gap;
    if head.ch == a {
        return None;
    }
    let mut tail = cache.reading(lex, pair[1], Some(b))?;
    // A completion may change the second character, so only use its
    // standalone margin when contrasting a secondary pronunciation.
    let tail_gap = if secondary { tail.gap } else { 0.0 };
    let mut buf = [0; 4];
    let head_text: &str = head.ch.encode_utf8(&mut buf);
    let mut link = head.link(lex, tail);
    let support = bigram_after(lex, prev, text) - bigram_after(lex, prev, head_text);
    if head.cost + tail.cost > 2.0 * MAX_MEAN_COST {
        return None;
    }
    if secondary {
        if tail_gap < RARE_READING_GAP || link <= 0.0 {
            return None;
        }
    } else if edge {
        if gap < 1.5 || link > 0.0 || support >= 0.0 {
            return None;
        }
        let typed = run.syls[i - 1..].try_into().ok()?;
        let key = (typed, head.ch);
        let (ch, gain) = (*cache
            .continuations
            .entry(key)
            .or_insert_with(|| continuation(lex, &typed, head_text)))?;
        if gain <= link {
            return None;
        }
        tail.ch = ch;
        link = gain - link;
    } else {
        if gap < 1.0 || tail.ch != b || link <= 0.0 {
            return None;
        }
        // A second pair can extend the opening only with positive
        // association across the boundary between the two pairs.
        if remaining == 2 {
            let next = cache.reading(lex, run.syls[i + 2], None)?;
            if tail.link(lex, next) <= 0.0 {
                return None;
            }
        }
    }
    // Contrast both unigram margins and the change in association with
    // the left context. The lattice still charges for the extra token.
    let weight = ((gap + tail_gap + link - support) * 2.0).min(MAX_GAIN);
    if weight < 3.0 {
        return None;
    }
    let [(_, start, mid), (_, next, end)] = *run.items.get(i..i + 2)? else {
        return None;
    };
    if start != raw.start || end != raw.end || mid != next {
        return None;
    }
    Some(Agreement {
        picks: vec![
            Lock {
                raw: start..mid,
                text: head.ch.to_string(),
            },
            Lock {
                raw: mid..end,
                text: tail.ch.to_string(),
            },
        ],
        words: vec![raw],
        weight,
    })
}
