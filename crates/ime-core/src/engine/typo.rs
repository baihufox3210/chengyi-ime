//! A neighbouring sound key may itself form a valid syllable. Consider a
//! replacement only inside an unambiguous exact three- or four-syllable word.
use super::*;
use crate::lexicon::LookupEntry;
use crate::segment::parse_syllable;
use crate::syllable::Syllable;

#[derive(Debug)]
pub(super) struct Repair {
    pub word: Range<usize>,
    span: Span,
    original: Vec<Span>,
}

impl Repair {
    pub(super) fn shift(&mut self, cut: usize) -> bool {
        if self.word.start < cut {
            return false;
        }
        self.word.start -= cut;
        self.word.end -= cut;
        self.span.start -= cut;
        self.span.end -= cut;
        for sp in &mut self.original {
            sp.start -= cut;
            sp.end -= cut;
        }
        true
    }
}

// Even after a correction, a later tone can complete an exact word across
// the old boundary. The original keys always take precedence in that case.
fn protected(spans: &[Span], i: usize, lex: &dyn Lexicon) -> bool {
    let max = lex.max_word_len();
    for start in (i + 1).saturating_sub(max)..=i {
        let mut reading = Vec::new();
        for (offset, sp) in spans[start..].iter().take(max).enumerate() {
            let SpanKind::Zhuyin(syl) = sp.kind else {
                break;
            };
            if syl.is_pending() {
                break;
            }
            reading.push(syl);
            if offset > 0 && start + offset >= i && exact(lex, &reading).is_some() {
                return true;
            }
            if !lex.has_prefix(&reading) {
                break;
            }
        }
    }
    false
}

fn exact<'a>(lex: &'a dyn Lexicon, reading: &[Syllable]) -> Option<LookupEntry<'a>> {
    lex.candidates(reading)
        .into_iter()
        .find(|e| lex.reads_as_typed(&e.text, reading))
}

fn repair_word(
    raw: &[RawKey],
    all: &[Span],
    len: usize,
    km: &dyn Keymap,
    lex: &dyn Lexicon,
) -> Option<Repair> {
    let spans = &all[all.len() - len..];
    let mut reading = [Syllable::default(); 4];
    let reading = &mut reading[..spans.len()];
    for (sp, slot) in spans.iter().zip(reading.iter_mut()) {
        let SpanKind::Zhuyin(syl) = sp.kind else {
            return None;
        };
        if syl.is_pending() || parse_syllable(raw, sp.start, km) != Some((sp.end, syl)) {
            return None;
        }
        *slot = syl;
    }
    if exact(lex, reading).is_some() {
        return None;
    }
    let mut found = None;
    let mut fallback = None;
    let mut ambiguous = false;
    for (i, sp) in spans.iter().enumerate() {
        // Do not break an existing exact word to create a different one.
        if protected(all, all.len() - len + i, lex) {
            continue;
        }
        let original = reading[i];
        // Only a whole-composition match may use the wider odds.
        // A weaker alternative must never displace a stronger repair.
        let prior = exact(lex, &[original]).map_or(16.0, |c| c.cost);
        let strict = prior + 6.0_f32.ln();
        let ceiling = if all.len() == len {
            prior + 24.0_f32.ln()
        } else {
            strict
        };
        let mut keys = raw[sp.start..sp.end].to_vec();
        for pos in 0..keys.len() - 1 {
            let key = keys[pos];
            for neighbor in km.neighbours(key.ch) {
                keys[pos].ch = neighbor;
                let Some((end, alt)) = parse_syllable(&keys, 0, km) else {
                    continue;
                };
                if end != keys.len() || alt == original || alt.tone != original.tone {
                    continue;
                }
                reading[i] = alt;
                let candidate = exact(lex, reading);
                reading[i] = original;
                // Never introduce a different quantity by guessing a number.
                if let Some(e) = candidate.filter(|e| {
                    e.cost <= ceiling.min(16.0)
                        && !e
                            .text
                            .chars()
                            .all(|ch| "零〇一二三四五六七八九十百千萬億兩".contains(ch))
                }) {
                    let span = Span {
                        kind: SpanKind::Zhuyin(alt),
                        ..sp.clone()
                    };
                    let repair = Repair {
                        word: spans[0].start..spans.last()?.end,
                        span,
                        original: spans.to_vec(),
                    };
                    if e.cost <= strict {
                        if found
                            .as_ref()
                            .is_some_and(|r: &Repair| r.span != repair.span)
                        {
                            return None;
                        }
                        found = Some(repair);
                    } else {
                        ambiguous |= fallback
                            .as_ref()
                            .is_some_and(|r: &Repair| r.span != repair.span);
                        fallback = Some(repair);
                    }
                }
            }
            keys[pos] = key;
        }
    }
    found.or(if ambiguous { None } else { fallback })
}

impl Engine {
    pub(super) fn repair_valid_syllable(
        s: &mut CtxState,
        spans: &mut [Span],
        km: &dyn Keymap,
        lex: &dyn Lexicon,
    ) {
        if !s.record() {
            s.repairs.clear();
            return;
        }
        // Only search at a newly completed suffix. Appending more input
        // keeps the previous repair without rescanning the whole sentence.
        s.repairs.retain(|r| {
            let start = spans.partition_point(|sp| sp.start < r.word.start);
            if spans[start..].starts_with(&r.original)
                && let Some(i) = spans.iter().position(|sp| sp.start == r.span.start)
                && !protected(spans, i, lex)
                && !s
                    .picks
                    .iter()
                    .any(|p| p.span.start < r.word.end && p.span.end > r.word.start)
            {
                spans[i].kind = r.span.kind.clone();
                true
            } else {
                false
            }
        });
        if !s.picks.is_empty()
            || !s.overrides.is_empty()
            || !s.at_end()
            || !matches!(spans.last().map(|s| &s.kind), Some(SpanKind::Zhuyin(y)) if !y.is_pending())
        {
            return;
        }
        for len in (3..=4.min(spans.len())).rev() {
            let word = &spans[spans.len() - len..];
            if word[0].start < s.repair_floor
                || s.repairs.last().is_some_and(|r| r.word.end > word[0].start)
            {
                continue;
            }
            if s.raw[word[0].start..]
                .iter()
                .any(|k| k.hint != LangHint::Auto)
            {
                continue;
            }
            if let Some(r) = repair_word(&s.raw, spans, len, km, lex) {
                let sp = spans
                    .iter_mut()
                    .find(|sp| sp.start == r.span.start)
                    .unwrap();
                sp.kind = r.span.kind.clone();
                s.repairs.push(r);
                return;
            }
        }
    }
}
