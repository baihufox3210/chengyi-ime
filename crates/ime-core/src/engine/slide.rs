//! Keeping the preedit short by committing whole leading words while the user types on.

use super::*;

/// Display width in half characters: ASCII is half as wide as Han text and full-width punctuation.
/// A Chinese word counts one character per syllable, the syllable being typed included, so the
/// width does not jump while Zhuyin keys are still shown in place of the character.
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

/// A segment that can be committed as it stands: not still being typed, and not showing Zhuyin
/// or stray keys where a character should be.
fn settled(s: &CtxState, g: &Segment) -> bool {
    if g.pending {
        return false;
    }
    let text = s.seg_text(g);
    !text.is_empty()
        && !is_zhuyin_text(&text)
        && (g.kind != SegKind::Zh || !text.chars().any(|c| c.is_ascii()))
}

/// Segments that go out together: two locked Chinese segments side by side were picked together
/// (a name built from single characters, say) and stay together like one word, and a space goes
/// out with the word before it.
fn joined(a: &Segment, b: &Segment) -> bool {
    (a.kind == SegKind::Zh && b.kind == SegKind::Zh && a.locked && b.locked)
        || (b.kind == SegKind::En && !b.text.is_empty() && b.text.chars().all(char::is_whitespace))
}

/// How many leading segments to commit: the fewest that leave a tail for which `fits` holds, or,
/// when no cut gets there, the most that can go. Only settled segments go, and cuts fall between
/// words (never inside a run of locked picks or before a space). The last two segments always
/// stay: the word being typed, and the one before it, whose reading the next keys can still change
/// (letters that turn out to start an English word, say).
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
