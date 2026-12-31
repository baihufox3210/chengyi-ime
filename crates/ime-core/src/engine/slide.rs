use super::*;
use crate::decoder::{Join, compound_join};

fn width(g: &Segment) -> usize {
    match g.kind {
        SegKind::Zh => 2 * g.syllables.len().max(1),
        SegKind::En => g
            .text
            .chars()
            .map(|c| if c.is_ascii() { 1 } else { 2 })
            .sum(),
    }
}

// A dictionary prefix can be split into several ordinary segments until
// its last syllable arrives. Ignore an unfinished keystroke at the cursor.
fn prefix_start(segs: &[Segment], lex: &dyn Lexicon) -> usize {
    let mut end = segs.len();
    if segs
        .last()
        .is_some_and(|g| g.pending || g.kind == SegKind::En)
    {
        end -= 1;
    }
    let max = lex.max_word_len();
    let mut start = end;
    let mut len = 0;
    while start > 0 {
        let g = &segs[start - 1];
        if g.kind != SegKind::Zh || g.locked || len + g.syllables.len() >= max {
            break;
        }
        len += g.syllables.len();
        start -= 1;
    }
    if end - start < 2 {
        return segs.len();
    }
    let reading: Vec<_> = segs[start..end]
        .iter()
        .flat_map(|g| g.syllables.iter().copied())
        .collect();
    let mut offset = 0;
    for (i, g) in segs.iter().enumerate().take(end - 1).skip(start) {
        if lex.has_prefix(&reading[offset..]) {
            return i;
        }
        offset += g.syllables.len();
    }
    segs.len()
}

// Both limits are soft while the decoder can still revise the beginning
// of a compound. Only search for a boundary after exceeding a limit.
pub(super) fn slide_cut(
    s: &CtxState,
    lex: &dyn Lexicon,
    km: &dyn Keymap,
    limit: usize,
    max_keys: usize,
) -> Option<usize> {
    let mut remaining = limit;
    let mut required = 0;
    if limit != 0 {
        for (i, segment) in s.segments.iter().enumerate().rev() {
            let Some(left) = remaining.checked_sub(width(segment)) else {
                required = i + 1;
                break;
            };
            remaining = left;
        }
    }
    let overflow = s.raw.len().saturating_sub(max_keys);
    if required == 0 && overflow == 0 {
        return None;
    }

    let lex = s.recent.over_with_pronoun(lex, s.pronoun_hint);
    let segs = &s.segments;
    // An isolated initial can still be classified as ASCII until the
    // medial/rime arrives. Do not use it as evidence of a word boundary.
    let lookahead = match segs.as_slice() {
        [rest @ .., last]
            if last.kind == SegKind::En
                && !last.locked
                && last.raw.len() == 1
                && s.raw[last.raw.start].hint == LangHint::Auto
                && matches!(
                    km.map(s.raw[last.raw.start].ch),
                    Some(crate::keymap::ZhuyinKey::Initial(_))
                ) =>
        {
            rest
        }
        _ => segs.as_slice(),
    };
    let mut best = None;
    let prefix = prefix_start(segs, &lex);
    let mut protected = prefix < segs.len();
    for n in 1..segs.len().saturating_sub(1) {
        let (a, b) = (&segs[n - 1], &segs[n]);
        if n > prefix || !settled(s, a) {
            break;
        }
        if joined(a, b) {
            continue;
        }
        match compound_join(&lex, lookahead, n) {
            Join::Pending { .. } => return best,
            Join::Connected => {
                protected = true;
                continue;
            }
            Join::Separate => {}
        }
        best = Some(n);
        if n >= required && b.raw.start >= overflow {
            break;
        }
    }
    if best.is_some() || overflow == 0 || protected {
        return best;
    }
    if segs.len() >= 2 && compound_join(&lex, segs, segs.len() - 1) != Join::Separate {
        return None;
    }
    // Retain the hard fallback for unsegmented input such as a long ASCII
    // token. A cut at the end requests a full commit.
    Some(segs.len().saturating_sub(1).max(1))
}

fn settled(s: &CtxState, g: &Segment) -> bool {
    if g.pending {
        return false;
    }
    let text = s.seg_text(g);
    !text.is_empty()
        && !is_zhuyin_text(&text)
        && (g.kind != SegKind::Zh || !text.chars().any(|c| c.is_ascii()))
}

fn joined(a: &Segment, b: &Segment) -> bool {
    (a.kind == SegKind::Zh && b.kind == SegKind::Zh && a.locked && b.locked)
        || (b.kind == SegKind::En && !b.text.is_empty() && b.text.chars().all(char::is_whitespace))
}
