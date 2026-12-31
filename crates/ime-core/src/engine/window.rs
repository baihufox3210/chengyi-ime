use super::*;
use crate::lexicon::BOUNDARY;
use crate::recent::is_referent_pronoun;
use std::collections::HashSet;

const REPEAT_COST: f32 = 4.0;
const WINDOW_SEGMENTS: usize = 3;
const WINDOW_SYLLABLES: usize = 5;
const WINDOW_NBEST: usize = 32;
const NEAR_TIE: f32 = 0.5;
// Keep a third option for a segmentation shape so longer/less frequent
// dictionary spellings survive the later LLM token budget.
const WINDOW_PER_SHAPE: usize = 3;
const WINDOW_MAX_DELTA: f32 = 12.0;
const INTACT_WORD_SPLIT_PENALTY: f32 = 1.5;

pub(super) struct WindowEdit {
    pub(super) extra: bool,
    disconnected: bool,
    pub(super) key: f32,
    pub(super) delta: f32,
    pub(super) text: String,
    pub(super) alts: Vec<WordEdit>,
}

fn text_matches<'a>(expected: &str, mut parts: impl Iterator<Item = &'a str>) -> bool {
    parts
        .try_fold(expected, str::strip_prefix)
        .is_some_and(str::is_empty)
}

fn breaks_faithful_word(old: &Segment, path: &[Segment], lex: &dyn Lexicon) -> bool {
    old.kind == SegKind::Zh
        && old.syllables.len() >= 2
        && path
            .iter()
            .any(|piece| piece.raw.start == old.raw.start && piece.raw.end < old.raw.end)
        && path
            .iter()
            .any(|piece| piece.raw.start > old.raw.start && piece.raw.end == old.raw.end)
        && lex.reads_as_typed(&old.text, &old.syllables)
        && path
            .iter()
            .filter(|piece| piece.raw.start >= old.raw.start && piece.raw.end <= old.raw.end)
            .all(|piece| {
                piece.kind == SegKind::Zh
                    && piece.syllables.len() == 1
                    && lex.reads_as_typed(&piece.text, &piece.syllables)
            })
        && !text_matches(
            &old.text,
            path.iter()
                .filter(|piece| piece.raw.start >= old.raw.start && piece.raw.end <= old.raw.end)
                .map(|piece| piece.text.as_str()),
        )
}

// A correction on the other side of a word boundary can explain why the
// original word was wrong. A distant edit must not waive the split penalty.
fn isolated_split(old: &[Segment], path: &[Segment], lex: &dyn Lexicon) -> bool {
    old.iter().any(|word| {
        breaks_faithful_word(word, path, lex)
            && !old.iter().any(|neighbor| {
                (neighbor.raw.end == word.raw.start || neighbor.raw.start == word.raw.end)
                    && path
                        .iter()
                        .any(|g| g.raw == neighbor.raw && g.text != neighbor.text)
            })
    })
}

fn before_window(s: &CtxState, i: usize) -> Before<'_> {
    match i.checked_sub(1).map(|h| &s.segments[h]) {
        None if s.decoder.lead().is_empty() => Before::Nothing,
        None => Before::Text(s.decoder.lead()),
        Some(g) if g.kind == SegKind::Zh => Before::Word(&g.text),
        Some(_) => Before::Nothing,
    }
}

fn fixed_word(s: &CtxState, g: &Segment) -> bool {
    g.locked
        && (is_zhuyin_text(&g.text)
            || s.overrides
                .get(&(g.raw.start, g.raw.end))
                .is_some_and(|o| o.locked && o.text == g.text))
}

fn after_window(s: &CtxState, j: usize) -> Option<&str> {
    match s.segments.get(j + 1) {
        None => Some(BOUNDARY),
        Some(g) if g.kind != SegKind::Zh => Some(BOUNDARY),
        Some(g) if g.auto_corrected || fixed_word(s, g) => None,
        Some(g) => Some(g.text.as_str()),
    }
}

// Explore a second path before the decoder limits entries per span. The
// selector sees only legal edges and its choice determines the next vertex.
// The normal lattice remains available even if the model cannot continue.
pub(super) fn guided_walk(
    s: &CtxState,
    lex: &dyn Lexicon,
    select: &mut EdgeSelector<'_>,
    stale: &dyn Fn() -> bool,
) -> Option<Vec<Segment>> {
    if s.segments
        .iter()
        .any(|g| g.pending || g.kind != SegKind::Zh)
    {
        return Some(Vec::new());
    }
    let mut walked = Vec::new();
    let mut prefix = String::new();
    let picks = s.character_picks();
    let protected = |g: &Segment| {
        fixed_word(s, g)
            || lex.is_user_word(&g.text, &g.syllables)
            || lex.is_preferred_spelling(&g.text)
            || picks.iter().any(|p| overlaps(&p.raw, &g.raw))
    };
    for run in s.segments.chunk_by(|a, b| protected(a) == protected(b)) {
        if protected(&run[0]) {
            for g in run {
                prefix.push_str(&s.seg_text(g));
            }
            continue;
        }
        let start = s.spans.partition_point(|sp| sp.start < run[0].raw.start);
        let end = s
            .spans
            .partition_point(|sp| sp.end <= run[run.len() - 1].raw.end);
        let spans = &s.spans[start..end];
        let syllables: Vec<_> = run
            .iter()
            .flat_map(|g| g.syllables.iter().copied())
            .collect();
        if spans.len() != syllables.len()
            || spans
                .iter()
                .zip(&syllables)
                .any(|(span, syl)| !matches!(span.kind,SpanKind::Zhuyin(y) if y==*syl))
        {
            return Some(walked);
        }
        let mut k = 0;
        while k < syllables.len() {
            if stale() {
                return None;
            }
            let mut edges = Vec::new();
            for n in 1..=lex.max_word_len().min(syllables.len() - k) {
                let typed = &syllables[k..k + n];
                if !lex.has_prefix(typed) {
                    break;
                }
                for entry in lex.candidates(typed) {
                    if entry.text.chars().count() == n
                        && entry.text.chars().all(Engine::is_han)
                        && lex.reads_as_typed(&entry.text, typed)
                    {
                        edges.push(entry.text.into_owned());
                    }
                }
            }
            let index = match edges.len() {
                0 => return Some(walked),
                1 => 0,
                _ => match select(s.context.text(), &prefix, &edges) {
                    Some(i) if i < edges.len() => i,
                    _ => return Some(walked),
                },
            };
            let text = edges.swap_remove(index);
            let end = k + text.chars().count();
            prefix.push_str(&text);
            walked.push(Segment {
                raw: spans[k].start..spans[end - 1].end,
                text,
                syllables: syllables[k..end].to_vec(),
                kind: SegKind::Zh,
                alternatives: vec![],
                locked: false,
                pending: false,
                auto_corrected: false,
            });
            k = end;
        }
    }
    Some(walked)
}

pub(super) fn window_edits(
    s: &CtxState,
    lex: &dyn Lexicon,
    text: &str,
    parts: &[Cow<'_, str>],
    walked: &[Segment],
    stale: &dyn Fn() -> bool,
) -> Option<Vec<WindowEdit>> {
    let segs = &s.segments;
    let picks = s.character_picks();
    let editable = |g: &Segment| {
        g.kind == SegKind::Zh
            && !g.pending
            && !fixed_word(s, g)
            && !lex.is_user_word(&g.text, &g.syllables)
    };
    let displayed = (!s.agreements.is_empty()).then(|| characters(segs, &s.spans));
    let offsets: Vec<_> = std::iter::once(0)
        .chain(parts.iter().scan(0, |offset, part| {
            *offset += part.len();
            Some(*offset)
        }))
        .collect();
    let mut out: Vec<WindowEdit> = Vec::new();
    let mut ends = Vec::with_capacity(WINDOW_SEGMENTS);
    for i in 0..segs.len() {
        if stale() {
            return None;
        }
        ends.clear();
        let mut syllables = 0;
        for (j, g) in segs.iter().enumerate().take(i + WINDOW_SEGMENTS).skip(i) {
            if !editable(g) {
                break;
            }
            syllables += g.syllables.len();
            if j > i && syllables > WINDOW_SYLLABLES {
                break;
            }
            ends.push((j, syllables));
        }
        let Some(&(last, _)) = ends.last() else {
            continue;
        };
        let raw = segs[i].raw.start..segs[last].raw.end;
        let start = s.spans.partition_point(|sp| sp.start < raw.start);
        let end = s.spans.partition_point(|sp| sp.end <= raw.end);
        let spans = &s.spans[start..end];
        let before = before_window(s, i);
        let prefixes = s.decoder.prefixes_with_picks(spans, lex, before, &picks);
        let (head, rest) = text.split_at(offsets[i]);
        for &(j, syllables) in &ends {
            if stale() {
                return None;
            }
            let next = after_window(s, j);
            let mut paths = prefixes.nbest_with_penalty(syllables, WINDOW_NBEST, next, |path| {
                if isolated_split(&segs[i..=j], path, lex) {
                    INTACT_WORD_SPLIT_PENALTY
                } else {
                    0.0
                }
            });
            if stale() {
                return None;
            }
            let (shown, tail) = rest.split_at(offsets[j + 1] - offsets[i]);
            // Rejoin at existing boundaries. A model token never supplies
            // an override directly: cost, locks and word checks still apply.
            let from = walked.partition_point(|g| g.raw.start < segs[i].raw.start);
            let to = walked.partition_point(|g| g.raw.end <= segs[j].raw.end);
            let guided = walked.get(from..to).filter(|path| {
                path.first()
                    .is_some_and(|g| g.raw.start == segs[i].raw.start)
                    && path.last().is_some_and(|g| g.raw.end == segs[j].raw.end)
                    && path.windows(2).all(|w| w[0].raw.end == w[1].raw.start)
                    && !text_matches(shown, path.iter().map(|g| g.text.as_str()))
            });
            let novel = guided.filter(|path| !paths.iter().any(|(_, p)| p == path));
            if let Some(path) = novel
                && let Some(mut cost) = s.decoder.path_cost(path, lex, before, next)
            {
                if isolated_split(&segs[i..=j], path, lex) {
                    cost += INTACT_WORD_SPLIT_PENALTY;
                }
                paths.push((cost, path.to_vec()));
                paths.sort_by(|a, b| a.0.total_cmp(&b.0));
            }
            let Some(base) = s
                .decoder
                .path_cost(&segs[i..=j], lex, before, next)
                .or_else(|| {
                    paths
                        .iter()
                        .find(|(_, p)| text_matches(shown, p.iter().map(|g| g.text.as_str())))
                        .map(|(c, _)| *c)
                })
                .or_else(|| paths.first().map(|(c, _)| *c))
            else {
                continue;
            };
            let faithful = |p: &[Segment]| {
                p.iter()
                    .all(|g| g.kind != SegKind::Zh || lex.reads_as_typed(&g.text, &g.syllables))
            };
            let displayed_faithful = faithful(&segs[i..=j]);
            let floor = if displayed_faithful {
                None
            } else {
                paths
                    .iter()
                    .filter(|(_, p)| faithful(p))
                    .map(|(c, _)| *c)
                    .reduce(f32::min)
            };
            let preferred: Vec<_> = segs[i..=j]
                .iter()
                .filter(|g| {
                    lex.is_preferred_spelling(&g.text) && lex.reads_as_typed(&g.text, &g.syllables)
                })
                .collect();
            let mut shapes: Vec<(Vec<usize>, f32, usize)> = Vec::new();
            // A frequent character can mask the loss of a strong association
            // with the next character. The LM also sees that frequency prior.
            let neighbor =
                next.filter(|w| syllables == 1 && *w != BOUNDARY && w.chars().count() == 1);
            let link = |word: &str, right: &str| lex.bigram(word, right) - lex.backoff(word);
            let association = neighbor.map(|w| (w, link(shown, w)));
            // Check the individual words even for joint edits. Otherwise a
            // wider window can drop the same spelling at a lower cost.
            let repeated: Vec<_> = segs[i..=j]
                .iter()
                .filter(|g| {
                    (2..=3).contains(&g.syllables.len())
                        && s.recent.text().contains(&g.text)
                        && lex.reads_as_typed(&g.text, &g.syllables)
                })
                .collect();
            let mut ranked: Vec<(f32, Vec<Segment>)> = paths
                .into_iter()
                .map(|(cost, path)| {
                    let delta = match floor {
                        Some(f) if faithful(&path) => cost - f,
                        _ => cost - base,
                    };
                    let adjustment = displayed.as_ref().map_or(0.0, |displayed| {
                        let chars = characters(&path, &s.spans);
                        preference(&s.agreements, displayed, &chars)
                    });
                    let mut delta = delta - adjustment;
                    if repeated.iter().any(|old| {
                        path.iter().any(|new| {
                            old.raw == new.raw
                                && old.text != new.text
                                && !s.recent.text().contains(&new.text)
                        })
                    }) {
                        delta += REPEAT_COST;
                    }
                    if delta > 0.0
                        && let Some((right, original)) = association
                    {
                        // Restore at most one split penalty, never double-count
                        // the association loss already included in the cost.
                        let loss = original - link(&path[0].text, right);
                        delta += (loss - delta).clamp(0.0, INTACT_WORD_SPLIT_PENALTY);
                    }
                    (delta, path)
                })
                .collect();
            if neighbor.is_some()
                || floor.is_some()
                || !s.agreements.is_empty()
                || !repeated.is_empty()
            {
                ranked.sort_by(|a, b| a.0.total_cmp(&b.0));
            }
            for (delta, path) in ranked {
                if delta > WINDOW_MAX_DELTA
                    || preferred
                        .iter()
                        .any(|o| !path.iter().any(|g| g.raw == o.raw && g.text == o.text))
                    || text_matches(shown, path.iter().map(|g| g.text.as_str()))
                {
                    continue;
                }
                let alt: String = path.iter().map(|g| g.text.as_str()).collect();
                if lex.preferred_spelling(&alt) == Some(shown) {
                    continue;
                }
                let retoned = path.iter().any(|g| {
                    (g.syllables.len() == 1 || displayed_faithful)
                        && !segs[i..=j]
                            .iter()
                            .any(|o| o.raw == g.raw && o.text == g.text)
                        && !lex.reads_as_typed(&g.text, &g.syllables)
                });
                if retoned {
                    continue;
                }
                // Distinguish references to people, animals and things without
                // counting those spellings against the segmentation quota.
                let pronoun = i == j
                    && syllables == 1
                    && is_referent_pronoun(shown)
                    && is_referent_pronoun(&alt);
                if i < j
                    && segs[i..j]
                        .iter()
                        .all(|old| path.iter().any(|g| g.raw.end == old.raw.end))
                {
                    // A single replacement with the same cuts already has its own
                    // window. Keep joint substitutions whose words need each other.
                    let changes = segs[i..=j]
                        .iter()
                        .zip(&parts[i..=j])
                        .filter(|(old, text)| {
                            !path.iter().any(|g| g.raw == old.raw && g.text == **text)
                        })
                        .take(2)
                        .count();
                    if changes < 2 {
                        continue;
                    }
                }
                let added = novel == Some(path.as_slice());
                let shape = || path.iter().map(|g| g.syllables.len());
                let (lead, seen) = if added {
                    (delta, 0)
                } else {
                    match shapes
                        .iter_mut()
                        .find(|(sh, _, _)| sh.iter().copied().eq(shape()))
                    {
                        Some((_, lead, n)) => {
                            *n += 1;
                            (*lead, *n - 1)
                        }
                        None => {
                            shapes.push((shape().collect(), delta, 1));
                            (delta, 0)
                        }
                    }
                };
                let tied = delta - lead <= NEAR_TIE;
                let selected = guided == Some(path.as_slice());
                let extra = added || (!pronoun && !tied && seen >= WINDOW_PER_SHAPE);
                if extra && !selected {
                    continue;
                }
                let repeat = if extra || pronoun || tied { 0 } else { seen };
                // Separate changes around an unchanged word already have their
                // own windows. Spend the limited suffix budget on local edits first.
                let disconnected = j >= i + 2
                    && (i + 1..j).any(|k| {
                        path.iter()
                            .any(|g| g.raw == segs[k].raw && g.text == parts[k])
                    });
                out.push(WindowEdit {
                    extra,
                    disconnected,
                    key: delta.max(0.0) + repeat as f32 * REPEAT_COST,
                    delta,
                    text: format!("{head}{alt}{tail}"),
                    alts: path.into_iter().map(|g| (g.raw, g.text)).collect(),
                });
            }
        }
    }
    if stale() {
        return None;
    }
    out.sort_by(|a, b| {
        a.extra
            .cmp(&b.extra)
            .then_with(|| a.disconnected.cmp(&b.disconnected))
            .then_with(|| a.key.total_cmp(&b.key))
    });
    let mut seen = HashSet::new();
    out.retain(|e| seen.insert(e.text.clone()));
    Some(out)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::lexicon::MemLexicon;
    use crate::syllable::Syllable;

    fn segment(text: &str, start: usize, end: usize, readings: &[&str]) -> Segment {
        Segment {
            text: text.into(),
            raw: start..end,
            kind: SegKind::Zh,
            syllables: readings
                .iter()
                .map(|s| Syllable::parse(s).unwrap())
                .collect(),
            alternatives: Vec::new(),
            pending: false,
            locked: false,
            auto_corrected: false,
        }
    }

    #[test]
    fn intact_faithful_words_are_not_broken_into_dictionary_fragments() {
        let lex = MemLexicon::from_tsv(
            "履行\tㄌㄩˇ ㄒㄧㄥˊ\t20\n履\tㄌㄩˇ\t10\n旅\tㄌㄩˇ\t10\n行\tㄒㄧㄥˊ\t10\n旅行\tㄌㄩˇ ㄒㄧㄥˊ\t5\n",
        )
        .unwrap();
        let whole = segment("履行", 0, 2, &["ㄌㄩˇ", "ㄒㄧㄥˊ"]);
        let split = vec![
            segment("旅", 0, 1, &["ㄌㄩˇ"]),
            segment("行", 1, 2, &["ㄒㄧㄥˊ"]),
        ];
        let homophone = vec![segment("旅行", 0, 2, &["ㄌㄩˇ", "ㄒㄧㄥˊ"])];

        assert!(breaks_faithful_word(&whole, &split, &lex));
        assert!(!breaks_faithful_word(&whole, &homophone, &lex));

        let old = [whole, segment("射", 2, 3, &["ㄕㄜˋ"])];
        let mut joint = split;
        joint.push(old[1].clone());
        assert!(isolated_split(&old, &joint, &lex));
        joint[2].text = "社".into();
        assert!(!isolated_split(&old, &joint, &lex));
    }
}
