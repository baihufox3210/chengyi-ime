use super::*;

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

// Find the longest suffix that fits, then respect word boundaries at the cut.
pub(super) fn width_cut(s: &CtxState, limit: usize) -> Option<usize> {
    if limit == 0 {
        return None;
    }
    let mut remaining = limit;
    for (i, segment) in s.segments.iter().enumerate().rev() {
        let w = width(segment);
        if w > remaining {
            return slide_cut(s, |n| n > i);
        }
        remaining -= w;
    }
    None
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

pub(super) fn slide_cut(s: &CtxState, fits: impl Fn(usize) -> bool) -> Option<usize> {
    let segs = &s.segments;
    let mut best = None;
    for n in 1..segs.len().saturating_sub(1) {
        if !settled(s, &segs[n - 1]) {
            break;
        }
        if joined(&segs[n - 1], &segs[n]) {
            continue;
        }
        best = Some(n);
        if fits(n) {
            break;
        }
    }
    best
}
