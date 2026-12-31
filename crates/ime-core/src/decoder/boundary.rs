//! Use a dictionary word across the cursor only for its missing character.
use super::Lock;
use crate::grammar::Agreement;
use crate::lexicon::{Lexicon, is_han};
use crate::syllable::{Syllable, Tone};

// A fixed character may have a different tone in a word, e.g. 空 in 空白鍵.
// The typed syllable must still have exactly the supplied reading.
fn valid_reading(lex: &dyn Lexicon, word: &str, key: [Syllable; 3], pos: usize) -> bool {
    lex.reads_as_typed(word, &key)
        || (0..3).filter(|&i| i != pos).any(|i| {
            Tone::ALL.into_iter().any(|tone| {
                let mut variant = key;
                variant[i] = key[i].with_tone(tone);
                lex.reads_as_typed(word, &variant)
            })
        })
}

// A candidate must agree with every fixed character. Reject weak evidence
// here so a rare left pair (留作) cannot hide a useful right pair (座位).
fn complete(
    lex: &dyn Lexicon,
    typed: Syllable,
    left: &[char],
    right: &[char],
    right_cost: Option<f32>,
) -> Option<(char, f32)> {
    let pos = left.len();
    let len = pos + 1 + right.len();
    let mut key = [typed; 3];
    for (slot, &ch) in key.iter_mut().zip(left) {
        *slot = lex.primary_reading(ch)?;
    }
    for (slot, &ch) in key[pos + 1..].iter_mut().zip(right) {
        *slot = lex.primary_reading(ch)?;
    }
    for entry in lex.candidates(&key[..len]) {
        let mut chars = entry.text.chars();
        if !left.iter().all(|&c| chars.next() == Some(c)) {
            continue;
        }
        let Some(ch) = chars.next() else {
            continue;
        };
        if !chars.eq(right.iter().copied()) {
            continue;
        }
        if pos == 0
            && right_cost.is_some_and(|cost| cost < entry.cost || (len == 2 && cost == entry.cost))
        {
            return None;
        }
        let weight = if len == 3 {
            if !valid_reading(lex, &entry.text, key, pos) {
                continue;
            }
            (21.0 - entry.cost).clamp(4.0, 8.0)
        } else {
            if !lex.reads_as_typed(&entry.text, &key[..len]) {
                continue;
            }
            (16.0 - entry.cost).min(6.0)
        };
        if weight <= 0.0
            || matches!(ch, '的' | '得' | '地' | '在' | '再' | '載')
            || !lex.reads_as_typed(ch.encode_utf8(&mut [0; 4]), &[typed])
        {
            return None;
        }
        return Some((ch, weight));
    }
    None
}

pub(super) fn adjacent_word(
    lex: &dyn Lexicon,
    (typed, start, end): (Syllable, usize, usize),
    left: &str,
    right: &str,
) -> Option<Agreement> {
    if typed.is_pending() {
        return None;
    }
    let mut before = left.chars().rev().take_while(|&c| is_han(c));
    let mut after = right.chars().take_while(|&c| is_han(c));
    let (l, r) = (before.next(), after.next());
    let (ll, rr) = (before.next(), after.next());
    // A complete right word such as 標準 should not lend its first character
    // to 座標. A trailing particle can also attach to the crossing word.
    let right_cost = if let (Some(a), Some(b)) = (r, rr)
        && !matches!(b, '的' | '了' | '在')
        && let (Some(x), Some(y)) = (lex.primary_reading(a), lex.primary_reading(b))
    {
        lex.candidates(&[x, y])
            .into_iter()
            .find(|e| e.text.chars().eq([a, b]))
            .map(|e| e.cost)
    } else {
        None
    };
    let (ch, weight) = l
        .zip(r)
        .and_then(|(a, b)| complete(lex, typed, &[a], &[b], None))
        .or_else(|| {
            ll.zip(l)
                .and_then(|(a, b)| complete(lex, typed, &[a, b], &[], None))
        })
        .or_else(|| {
            r.zip(rr)
                .and_then(|(a, b)| complete(lex, typed, &[], &[a, b], right_cost))
        })
        .or_else(|| l.and_then(|a| complete(lex, typed, &[a], &[], None)))
        .or_else(|| r.and_then(|a| complete(lex, typed, &[], &[a], right_cost)))?;
    Some(Agreement {
        picks: vec![Lock {
            raw: start..end,
            text: ch.to_string(),
        }],
        words: std::iter::once(start..end).collect(),
        weight,
    })
}
