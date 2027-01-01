//! Infer word boundaries from adjacent character evidence. Word length is
//! determined by the run, not by the longest stored dictionary entry.
use super::*;

const LOCAL_PATHS: usize = 12;
const MAX_GAIN: f32 = 4.0;
const SEARCH_GAIN: f32 = 8.0;

// With few examples, require a more consistent positional preference.
fn characteristic(counts: [u32; 3], role: usize) -> bool {
    let hits = counts[role];
    let others = counts.iter().sum::<u32>() - hits;
    hits >= 3 && hits > others + 2
}

fn pooled(lex: &dyn Lexicon, g: &Segment) -> [u32; 3] {
    g.text
        .chars()
        .next()
        .map_or([0; 3], |ch| lex.compound_counts(ch, 0))
}

// An unseen pair is not a negative observation. An interior character
// can connect both sides, but do not cross a likely end/start boundary.
fn unobserved(lex: &dyn Lexicon, a: &Segment, b: &Segment) -> bool {
    let left = pooled(lex, a);
    let right = pooled(lex, b);
    // A frequency winner in the first position can itself be the
    // wrong homophone. A strong medial may justify revisiting it.
    (!characteristic(left, 2) || characteristic(right, 1))
        && !characteristic(right, 0)
        && (characteristic(right, 1)
            || characteristic(left, 1)
            || (characteristic(left, 0) && characteristic(right, 2)))
}

// Reopening an already recognized final word requires an ending
// that occurs overwhelmingly in suffix position.
fn distinctive_suffix(lex: &dyn Lexicon, text: &str, len: usize) -> bool {
    text.chars().next().is_some_and(|ch| {
        let [head, middle, end] = lex.compound_counts(ch, len);
        end >= 9 * (head + middle + 1)
    })
}

fn suffix(lex: &dyn Lexicon, text: &str, len: usize) -> bool {
    let Some(ch) = text.chars().next() else {
        return false;
    };
    let [first, middle, last] = lex.compound_counts(ch, len);
    // A two-character proposal has only one join; require 75% suffix use.
    last >= 10 && last > (first + middle) * if len == 2 { 3 } else { 1 }
}

// A small suffix sample is usable only with independent support from
// the preceding interior character and no observed pair to contradict it.
fn sparse_ending(lex: &dyn Lexicon, prev: &Segment, last: &Segment, len: usize) -> bool {
    len > 2
        && lex.bigram(&prev.text, &last.text) == 0.0
        && characteristic(pooled(lex, prev), 1)
        && characteristic(pooled(lex, last), 2)
}

fn editable(lex: &dyn Lexicon, g: &Segment) -> bool {
    !g.locked && !g.pending && !lex.is_user_word(&g.text, &g.syllables)
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum Join {
    Separate,
    Connected,
    // One more completed syllable is needed before sliding can commit.
    Pending { connected: bool },
}

fn single(lex: &dyn Lexicon, word: &Segment) -> bool {
    word.kind == SegKind::Zh && word.syllables.len() == 1 && editable(lex, word)
}

fn margin(lex: &dyn Lexicon, a: &Segment, b: &Segment) -> f32 {
    lex.bigram(&a.text, &b.text) - lex.backoff(&a.text)
}

// Compare the link before words[i] to the links on either side. Only
// reconsider marginal pairs; a locked choice always remains a boundary.
pub(crate) fn compound_join(lex: &dyn Lexicon, words: &[Segment], i: usize) -> Join {
    let (a, b) = (&words[i - 1], &words[i]);
    if !single(lex, a) || !single(lex, b) {
        return Join::Separate;
    }
    let pair = lex.bigram(&a.text, &b.text);
    if pair == 0.0 {
        return if unobserved(lex, a, b) {
            Join::Connected
        } else {
            Join::Separate
        };
    }
    let score = pair - lex.backoff(&a.text);
    let ordinary = if score > 0.0 {
        Join::Connected
    } else {
        Join::Separate
    };
    const NEAR: f32 = 0.5;
    if i < 2 || pair <= 0.0 || score.abs() > NEAR {
        return ordinary;
    }
    let prev = &words[i - 2];
    if !single(lex, prev) || margin(lex, prev, a) <= NEAR {
        return ordinary;
    }
    let Some(next) = words.get(i + 1).filter(|w| !w.pending) else {
        return Join::Pending {
            connected: score > 0.0,
        };
    };
    if !single(lex, next) || margin(lex, b, next) <= NEAR {
        return ordinary;
    }
    // A productive ending followed by a productive beginning is better
    // explained by two words. Otherwise the two strong flanks support
    // keeping a weak internal link.
    let dominant = |g: &Segment, role: usize| {
        g.text.chars().next().is_some_and(|ch| {
            let counts = lex.compound_counts(ch, 0);
            counts[role] >= 10 && counts[role] * 2 > counts.iter().sum::<u32>()
        })
    };
    if dominant(a, 2) && dominant(b, 0) {
        Join::Separate
    } else {
        Join::Connected
    }
}

pub(super) fn infer(run: &Run<'_>, words: &[Segment]) -> Vec<Agreement> {
    let lex = run.lex;
    let mut out = Vec::new();
    let mut offset = 0;
    let mut cursor = 0;
    // Search each connected run once, even if every character could be a suffix.
    while cursor < words.len() {
        let start = cursor;
        let first = &words[start];
        let n = offset;
        cursor += 1;
        offset += first.syllables.len();
        if !editable(lex, first) {
            continue;
        }
        let split = first.syllables.len() > 1;
        let mut boundary = None;
        while let Some(last) = words.get(cursor) {
            if last.syllables.is_empty() || !editable(lex, last) {
                break;
            }
            if last.syllables.len() > 1 {
                // A stored word can also straddle the end of an unseen stem.
                let len = offset - n + last.syllables.len();
                if !split
                    && pooled(lex, first).iter().sum::<u32>() > 0
                    && lex.bigram(&words[cursor - 1].text, &last.text) == 0.0
                    && lex
                        .candidates(&last.syllables[last.syllables.len() - 1..])
                        .iter()
                        .any(|e| distinctive_suffix(lex, &e.text, len))
                {
                    boundary = Some((cursor, len));
                }
                break;
            }
            let prev = &words[cursor - 1];

            let len = offset + 1 - n;
            let alternative_suffix = || {
                lex.candidates(&last.syllables)
                    .iter()
                    .any(|e| suffix(lex, &e.text, len))
            };
            if split {
                // Only reopen an intact stem for an unsupported join.
                if lex.bigram(&prev.text, &last.text) <= 0.0 && alternative_suffix() {
                    boundary = Some((cursor, len));
                }
                break;
            }
            // Display the provisional choice immediately. Only sliding waits.
            if matches!(
                compound_join(lex, words, cursor),
                Join::Separate | Join::Pending { connected: false }
            ) {
                break;
            }
            if suffix(lex, &last.text, len)
                || sparse_ending(lex, prev, last, len)
                || (lex.bigram(&prev.text, &last.text) == 0.0
                    && characteristic(pooled(lex, prev), 1)
                    && alternative_suffix())
            {
                boundary = Some((cursor, len));
            }
            offset += 1;
            cursor += 1;
        }
        let Some((j, len)) = boundary else { continue };
        let i = start;
        let before = if i == 0 {
            Before::lead(run.lead)
        } else {
            Before::Word(&words[i - 1].text)
        };
        let next = words.get(j + 1).map_or(BOUNDARY, |w| &w.text);
        if let Some(a) = compare(run, n..n + len, &words[i..=j], before, next) {
            out.push(a);
        }
    }
    out
}

// Require an independent signal before changing both the head and suffix.
// Compare the proposed and displayed heads on the same dictionary graph.
fn partner_gain(lex: &dyn Lexicon, shown: &[Segment], path: &[Segment]) -> Option<f32> {
    let a = path.first()?.text.chars().next()?;
    let b = path.get(1)?.text.chars().next()?;
    let mut old = shown.iter().flat_map(|s| s.text.chars());
    let (x, y) = (old.next()?, old.next()?);
    if a == x || !characteristic(lex.compound_counts(b, path.len()), 1) {
        return Some(0.0);
    }
    let bonus = lex.partner_bonus(a, b);
    // A partner shared by more than 1% of heads is too generic.
    if bonus <= 100.0_f32.ln() {
        return Some(0.0);
    }
    Some((bonus - lex.partner_bonus(x, y)).max(0.0))
}

// Only score characters that change. Shared text cancels, so rare interior
// characters do not veto a long compound or accumulate a length bonus.
fn evidence(
    lex: &dyn Lexicon,
    shown: &[Segment],
    path: &[Segment],
    len: usize,
    next: &str,
) -> Option<f32> {
    // An intact dictionary stem can take an unseen suffix without
    // splitting the stem. Require its final character to be productive
    // inside longer words, otherwise this might be an ordinary word break.
    if let ([old, tail], [stem, ending]) = (shown, path)
        && len > 2
        && stem.text == old.text
        && stem.raw == old.raw
    {
        let head_counts = lex.compound_counts(stem.text.chars().next()?, len);
        // An isolated following character may take this syllable as
        // its own lead. Avoid annexing it to an already complete word.
        if next != BOUNDARY && next.chars().count() == 1 {
            return None;
        }
        let mid_counts = lex.compound_counts(stem.text.chars().last()?, len);
        if !characteristic(head_counts, 0) {
            return None;
        }
        let [first, inside, end] = lex.compound_counts(ending.text.chars().next()?, len);
        let usual = end >= 9 * (first + inside + 1) && characteristic(mid_counts, 1);
        let old_counts = lex.compound_counts(tail.text.chars().next()?, len);
        let [head, inner, last] = head_counts;
        // Outside the usual stem pattern, only replace a character with
        // many examples but no observed suffix uses.
        let exceptional = old_counts[2] == 0
            && old_counts[0] + old_counts[1] >= 10
            && head > 2 * (inner + last)
            && mid_counts[1] >= 5
            && end >= 4 * (first + inside + 1);
        let terminal = next == BOUNDARY
            && mid_counts[1] > 2 * (mid_counts[0] + mid_counts[2])
            && old_counts[2] * 10 < old_counts.iter().sum::<u32>()
            && end >= 2 * (first + inside + 1)
            && end > 3 * inside;
        if (!usual && !exceptional && !terminal)
            || ending.text == tail.text
            || !suffix(lex, &ending.text, len)
            || !lex.reads_as_typed(&ending.text, &ending.syllables)
        {
            return None;
        }
        let probability = |ch| {
            let v = lex.compound_counts(ch, len);
            (v[2] + 1) as f32 / (v.iter().sum::<u32>() + 3) as f32
        };
        let gain = (probability(ending.text.chars().next()?)
            / probability(tail.text.chars().next()?))
        .ln();
        return (gain > 0.5).then_some((1.4 * gain - 0.5).min(MAX_GAIN));
    }
    if path.len() != len {
        return None;
    }
    let split = shown.len() != len;
    if !split && shown.iter().zip(path).all(|(a, b)| a.text == b.text) {
        return None;
    }
    let last = path.last()?;
    let sparse = path
        .windows(2)
        .any(|p| lex.bigram(&p[0].text, &p[1].text) == 0.0);
    if sparse {
        // A sparse pair needs independent suffix evidence. Keep two-character suffixes fixed.
        if (!suffix(lex, &last.text, len) && !sparse_ending(lex, &path[len - 2], last, len))
            || (len == 2 && last.text != shown.last()?.text)
        {
            return None;
        }
    } else if split {
        if !shown[0].text.starts_with(&path[0].text) || !suffix(lex, &last.text, len) {
            return None;
        }
    } else if last.text != shown.last()?.text {
        return None;
    }
    let mut anchored = false;
    let mut original = shown.iter().flat_map(|w| w.text.chars());
    let mut gain = 0.0;
    let mut changed = false;
    let mut previous_role_supported = false;
    for (pos, g) in path.iter().enumerate() {
        let old = original.next()?;
        let mut chars = g.text.chars();
        let ch = chars.next()?;
        // Character position counts cannot identify a referent.
        if chars.next().is_some() || crate::recent::pronoun_alternatives(old, ch) {
            return None;
        }
        let role = if pos == 0 {
            0
        } else if pos + 1 == len {
            2
        } else {
            1
        };
        let counts = lex.compound_counts(ch, len);
        let total = counts.iter().sum::<u32>();
        let supported = characteristic(counts, role)
            || (counts[role] >= 5 && counts[role] * (if len == 2 { 2 } else { 3 }) > total);
        if sparse
            && pos > 0
            && lex.bigram(&path[pos - 1].text, &g.text) == 0.0
            && !(supported && previous_role_supported)
        {
            return None;
        }
        previous_role_supported = supported;
        let different = ch != old;
        if different && changed && !split {
            return None;
        }
        changed = different;
        if !different {
            anchored |= pos + 1 < len;
            continue;
        }
        if !supported {
            return None;
        }
        let probability = |v: [u32; 3]| (v[role] + 1) as f32 / (v.iter().sum::<u32>() + 3) as f32;
        gain += (probability(counts) / probability(lex.compound_counts(old, len))).ln();
    }
    let analogy = if sparse && len >= 3 && !shown.last()?.text.ends_with(&last.text) {
        partner_gain(lex, shown, path)?
    } else {
        0.0
    };
    if shown.last()?.syllables.len() > 1
        && (analogy < MAX_GAIN || !distinctive_suffix(lex, &last.text, len))
    {
        return None;
    }
    if original.next().is_some()
        || gain <= 0.0
        || (sparse && len > 2 && !anchored && analogy <= 0.0)
        || (!sparse && len == 2 && margin(lex, &path[0], &path[1]) <= 0.0)
        || path
            .iter()
            .any(|g| !lex.reads_as_typed(&g.text, &g.syllables))
    {
        return None;
    }
    // Missing links should resolve near ties, not displace a strong
    // decoder choice based on a tiny difference in position counts.
    let weight = 1.4 * gain - if sparse { 0.5 } else { 0.0 };
    (weight > 0.0).then_some((weight.min(MAX_GAIN) + analogy).min(SEARCH_GAIN))
}

fn compare(
    run: &Run<'_>,
    range: Range<usize>,
    shown: &[Segment],
    before: Before<'_>,
    next: &str,
) -> Option<Agreement> {
    let syls = &run.syls[range.clone()];
    let mut lattice = Lattice::default();
    lattice.extend(syls, &[], 0, run.lex, run.cfg, before);
    // Rank during search so low-frequency readings can survive the
    // candidate budget. A constant offset keeps every penalty nonnegative.
    let best = lattice
        .kbest(
            &run.items[range],
            syls,
            run.lex,
            before,
            super::After::Word(next),
            LOCAL_PATHS,
            |path| {
                SEARCH_GAIN - evidence(run.lex, shown, path, syls.len(), next).unwrap_or_default()
            },
        )
        .into_iter()
        .next()?;
    let path = best.segments;
    let weight = evidence(run.lex, shown, &path, syls.len(), next)?;
    let picks = path
        .into_iter()
        .filter(|g| g.syllables.len() == 1)
        .map(|g| Lock {
            raw: g.raw,
            text: g.text,
        })
        .collect();
    Some(Agreement {
        picks,
        words: shown.iter().map(|w| w.raw.clone()).collect(),
        weight,
    })
}
