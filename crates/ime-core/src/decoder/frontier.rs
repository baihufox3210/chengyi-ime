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
pub(super) type Pairs = rustc_hash::FxHashMap<[Syllable; 2], Option<String>>;

pub(super) fn infer(run: &Run<'_>, words: &[Segment], pairs: &mut Pairs) -> Vec<Agreement> {
    if !run.right.is_empty() {
        return Vec::new();
    }
    if pairs.len() > 1024 {
        pairs.clear();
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
    let evidence = compare(run, left, pair, text, raw)?;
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

    if !secondary && !prev.is_empty() {
        return None;
    }
    let i = run.items.partition_point(|item| item.1 < raw.start);
    if !secondary && run.items.len() > i + 3 {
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
