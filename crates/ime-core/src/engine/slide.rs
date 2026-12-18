use super::*;

pub(super) fn width(s: &CtxState, segs: &[Segment]) -> usize {
    segs.iter()
        .map(|g| match g.kind {
            SegKind::Zh => 2 * g.syllables.len().max(1),
            SegKind::En => s
                .seg_text(g)
                .chars()
                .map(|c| if c.is_ascii() { 1 } else { 2 })
                .sum(),
        })
        .sum()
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

pub(super) fn slide_cut(s: &CtxState, fits: impl Fn(&[Segment]) -> bool) -> Option<usize> {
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
        if fits(&segs[n..]) {
            break;
        }
    }
    best
}
