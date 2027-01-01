//! Compare a dictionary word with the joint evidence for two independent
//! readings. Use the same prior for decoding and subsequent model review.
use super::*;

// Costs are in nats. Require frequent standalone readings (geometric mean
// probability above exp(-8)) and cap the influence of a rare pronunciation.
const MAX_MEAN_COST: f32 = 8.0;
const RARE_READING_GAP: f32 = 3.0;
const MAX_GAIN: f32 = 10.0;

pub(super) fn infer(run: &Run<'_>, words: &[Segment]) -> Vec<Agreement> {
    if !run.right.is_empty() {
        return Vec::new();
    }
    let mut found = Vec::new();
    let mut prev = run.lead;
    for (i, word) in words.iter().enumerate() {
        let rest = &words[i + 1..];
        if !word.locked && !word.pending {
            let evidence = match word.syllables.as_slice() {
                [_, _] => compare(
                    run,
                    prev,
                    &word.syllables,
                    &word.text,
                    word.raw.clone(),
                    rest,
                ),
                // A model edit elsewhere may re-decode the same pair as
                // singletons. Score the competing word on that pass too.
                [a] if let [next, later @ ..] = rest
                    && let [b] = next.syllables.as_slice()
                    && !next.locked
                    && !next.pending
                    && !run.lex.is_user_word(&word.text, &word.syllables)
                    && !run.lex.is_user_word(&next.text, &next.syllables) =>
                {
                    let pair = [*a, *b];
                    // Preserve an existing split only. A competing dictionary
                    // word is no reason to change two unrelated singletons.
                    run.lex.candidates(&pair).first().and_then(|w| {
                        compare(
                            run,
                            prev,
                            &pair,
                            &w.text,
                            word.raw.start..next.raw.end,
                            later,
                        )
                        .filter(|a| a.picks[0].text == word.text && a.picks[1].text == next.text)
                    })
                }
                _ => None,
            };
            found.extend(evidence);
        }
        prev = &word.text;
    }
    found
}

// Compare costs within the same syllable so dictionary normalization
// cancels out. Missing entries give no evidence either way.
fn reading<'a>(
    lex: &'a dyn Lexicon,
    typed: &[Syllable],
    original: char,
) -> Option<(LookupEntry<'a>, f32)> {
    let entries = lex.candidates(typed);
    let best = entries.first()?;
    let ch = best.text.chars().next()?;
    if best.text.len() != ch.len_utf8() || !is_han(ch) || !lex.reads_as_typed(&best.text, typed) {
        return None;
    }
    let gap = entries
        .iter()
        .find(|e| e.text.len() == original.len_utf8() && e.text.starts_with(original))?
        .cost
        - best.cost;
    Some((entries.into_iter().next()?, gap))
}

fn compare(
    run: &Run<'_>,
    prev: &str,
    pair: &[Syllable],
    text: &str,
    raw: Range<usize>,
    rest: &[Segment],
) -> Option<Agreement> {
    let lex = run.lex;
    let mut chars = text.chars();
    let (a, b) = (chars.next()?, chars.next()?);
    if chars.next().is_some() || !is_han(a) || !is_han(b) || lex.is_user_word(text, pair) {
        return None;
    }
    // A pronunciation mismatch persists across word boundaries. With
    // a matching reading only consider the isolated start of a phrase.
    let secondary = lex.primary_reading(b).is_some_and(|s| s != pair[1]);
    let open = rest.is_empty() || matches!(rest, [w] if w.syllables.len() == 1 && !w.pending);
    if !secondary && (!prev.is_empty() || !open) {
        return None;
    }
    let (head, gap) = reading(lex, &pair[..1], a)?;
    if head.text.starts_with(a) {
        return None;
    }
    let (tail, tail_gap) = reading(lex, &pair[1..], b)?;
    let link = lex.bigram(&head.text, &tail.text) - lex.backoff(&head.text);
    let support = bigram_after(lex, prev, text) - bigram_after(lex, prev, &head.text);
    // Without corpus support, the independent readings may form nonsense.
    if link <= 0.0 {
        return None;
    }
    if head.cost + tail.cost > 2.0 * MAX_MEAN_COST {
        return None;
    }
    if secondary {
        if tail_gap < RARE_READING_GAP {
            return None;
        }
    } else if !tail.text.starts_with(b) || gap < 1.0 {
        return None;
    }
    // Contrast both unigram margins and the change in association with
    // the left context. The lattice still charges for the extra token.
    let weight = ((gap + tail_gap.min(4.0) + link - support) * 2.0).min(MAX_GAIN);
    if weight < 3.0 {
        return None;
    }
    let i = run.items.partition_point(|item| item.1 < raw.start);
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
                text: head.text.into_owned(),
            },
            Lock {
                raw: mid..end,
                text: tail.text.into_owned(),
            },
        ],
        words: vec![raw],
        weight,
    })
}
