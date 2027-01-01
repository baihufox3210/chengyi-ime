use super::*;
use crate::decoder::After;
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
    pub(super) disconnected: bool,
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

fn after_window(s: &CtxState, j: usize) -> After<'_> {
    match s.segments.get(j + 1) {
        None => After::right(
            s.context.right(),
            s.segments[j].syllables.len() > 1
                || j.checked_sub(1)
                    .is_some_and(|i| s.segments[i].kind == SegKind::Zh),
        ),
        Some(g) if g.kind != SegKind::Zh => After::Word(BOUNDARY),
        Some(g) if g.auto_corrected || fixed_word(s, g) => After::Nothing,
        Some(g) => After::Word(&g.text),
    }
}

struct Walk {
    path: Vec<Segment>,
    prefix: String,
    pos: usize,
    limit: usize,
}

impl Walk {
    fn advance(&mut self, word: Segment) {
        self.pos += word.syllables.len();
        self.prefix.push_str(&word.text);
        self.path.push(word);
    }
}

// Keep the greedy walk intact. Each fork can contribute two alternatives
// from the same logits. Bound extra model calls across the entire snapshot.
const SIDE_CALLS: usize = 2;
pub(super) fn guided_walk(
    s: &CtxState,
    lex: &dyn Lexicon,
    select: &mut EdgeBatchRanker<'_>,
    stale: &dyn Fn() -> bool,
) -> Option<Vec<Vec<Segment>>> {
    if s.segments
        .iter()
        .any(|g| g.pending || g.kind != SegKind::Zh)
    {
        return Some(Vec::new());
    }
    let mut walked = Vec::new();
    let mut remaining = SIDE_CALLS;
    let mut prefix = String::new();
    let picks = s.character_picks();
    let protected = |g: &Segment| {
        fixed_word(s, g)
            || lex.is_user_word(&g.text, &g.syllables)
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
        // The outgoing dictionary depends only on position, while model
        // decisions depend on the full text prefix of each branch.
        let mut graph = vec![None; syllables.len()];
        let outgoing = |k: usize| {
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
                        && !lex.is_rare_reading(&entry.text, typed)
                    {
                        edges.push(entry.text.into_owned());
                    }
                }
            }
            edges
        };
        let segment = |k: usize, text: &str| {
            let end = k + text.chars().count();
            Segment {
                raw: spans[k].start..spans[end - 1].end,
                text: text.to_owned(),
                syllables: syllables[k..end].to_vec(),
                kind: SegKind::Zh,
                alternatives: vec![],
                locked: false,
                pending: false,
                auto_corrected: false,
            }
        };
        // Slot zero follows the greedy path. Advance unambiguous words
        // locally, then send all independent decisions in one model call.
        let mut walks = vec![Walk {
            path: Vec::new(),
            prefix,
            pos: 0,
            limit: syllables.len(),
        }];
        loop {
            let mut pending = Vec::new();
            for (i, walk) in walks.iter_mut().enumerate() {
                while walk.pos < walk.limit {
                    if stale() {
                        return None;
                    }
                    let k = walk.pos;
                    match graph[k].get_or_insert_with(|| outgoing(k)).as_slice() {
                        [only] => walk.advance(segment(k, only)),
                        [] => {
                            walk.limit = k;
                            break;
                        }
                        _ if i != 0 && remaining == 0 => {
                            walk.limit = k;
                            break;
                        }
                        _ => {
                            if i != 0 {
                                remaining -= 1;
                            }
                            pending.push(i);
                            break;
                        }
                    }
                }
            }
            if pending.is_empty() {
                break;
            }
            let requests: Vec<_> = pending
                .iter()
                .map(|&i| {
                    let walk = &walks[i];
                    (walk.prefix.as_str(), graph[walk.pos].as_deref().unwrap())
                })
                .collect();
            let rows = select(s.context.text(), &requests, stale);
            if stale() {
                return None;
            }
            for (row, i) in pending.into_iter().enumerate() {
                let k = walks[i].pos;
                let edges = graph[k].as_ref().unwrap();
                let mut choices = rows
                    .get(row)
                    .into_iter()
                    .flatten()
                    .filter_map(|&idx| edges.get(idx));
                let Some(first) = choices.next() else {
                    walks[i].limit = k;
                    continue;
                };
                if i == 0 {
                    let mut second = None;
                    for alt in choices {
                        if alt == first || second == Some(alt) {
                            continue;
                        }
                        let main = &walks[0];
                        let from = main.path.len().saturating_sub(WINDOW_SYLLABLES - 1);
                        let mut side = Walk {
                            path: main.path[from..].to_vec(),
                            prefix: if remaining == 0 {
                                String::new()
                            } else {
                                main.prefix.clone()
                            },
                            pos: k,
                            limit: syllables.len().min(k + WINDOW_SYLLABLES),
                        };
                        side.advance(segment(k, alt));
                        walks.push(side);
                        if second.is_some() {
                            break;
                        }
                        second = Some(alt);
                    }
                }
                walks[i].advance(segment(k, first));
            }
            // Keep the main path even if its ranking failed.
            let mut index = 1;
            while index < walks.len() {
                if walks[index].pos >= walks[index].limit {
                    walked.push(walks.remove(index).path);
                } else {
                    index += 1;
                }
            }
        }
        let mut iter = walks.into_iter();
        let main = iter.next().unwrap();
        let complete = main.pos == syllables.len();
        prefix = main.prefix;
        walked.extend(iter.map(|w| w.path));
        walked.push(main.path);
        if !complete {
            break;
        }
    }
    Some(walked)
}

pub(super) fn window_edits(
    s: &CtxState,
    lex: &dyn Lexicon,
    text: &str,
    parts: &[Cow<'_, str>],
    walked: &[Vec<Segment>],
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
    // Index suffixes once, so each window only visits branches starting
    // at its left boundary. Every walk stays inside a single unlocked run.
    let mut starts = HashMap::<usize, Vec<&[Segment]>>::new();
    for walk in walked {
        for (k, g) in walk.iter().enumerate() {
            starts.entry(g.raw.start).or_default().push(&walk[k..]);
        }
    }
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
            let mut guided = Vec::new();
            for &walk in starts.get(&raw.start).into_iter().flatten() {
                let to = walk.partition_point(|g| g.raw.end <= segs[j].raw.end);
                let path = &walk[..to];
                if path.last().is_some_and(|g| g.raw.end == segs[j].raw.end)
                    && !text_matches(shown, path.iter().map(|g| g.text.as_str()))
                    && !guided.contains(&path)
                {
                    guided.push(path);
                }
            }
            let Some(base) = s
                .decoder
                .path_cost_to(&segs[i..=j], lex, before, next)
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
            // Freeze the ordinary cost origin before adding guided paths.
            let ordinary = paths.len();
            for &path in &guided {
                if !paths.iter().any(|(_, p)| p == path)
                    && let Some(mut cost) = s.decoder.path_cost_to(path, lex, before, next)
                {
                    if isolated_split(&segs[i..=j], path, lex) {
                        cost += INTACT_WORD_SPLIT_PENALTY;
                    }
                    paths.push((cost, path.to_vec()));
                }
            }
            let preferred: Vec<_> = segs[i..=j]
                .iter()
                .filter(|g| {
                    lex.is_preferred_spelling(&g.text) && lex.reads_as_typed(&g.text, &g.syllables)
                })
                .collect();
            let mut shapes: Vec<(Vec<usize>, f32, usize)> = Vec::new();
            // A frequent character can mask the loss of a strong association
            // with the next character. The LM also sees that frequency prior.
            let neighbor = match next {
                After::Word(w) if syllables == 1 && w != BOUNDARY && w.chars().count() == 1 => {
                    Some(w)
                }
                _ => None,
            };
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
            let mut ranked: Vec<_> = paths
                .into_iter()
                .enumerate()
                .map(|(index, (cost, path))| {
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
                    (delta, path, index >= ordinary)
                })
                .collect();
            if neighbor.is_some()
                || floor.is_some()
                || !s.agreements.is_empty()
                || !repeated.is_empty()
            {
                ranked.sort_by(|a, b| a.0.total_cmp(&b.0));
            }
            for (delta, path, added) in ranked {
                if delta > WINDOW_MAX_DELTA
                    || preferred.iter().any(|old| {
                        // A spelling preference protects the word, not its
                        // segmentation. Only reopen it for a dictionary word
                        // spanning an old boundary (只是 | 用 -> 只 | 適用).
                        !path.iter().any(|new| {
                            new.raw == old.raw && new.text == old.text
                                || overlaps(&new.raw, &old.raw)
                                    && (new.raw.start < old.raw.start || new.raw.end > old.raw.end)
                        })
                    })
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
                let rare = path.iter().any(|g| {
                    !segs[i..=j]
                        .iter()
                        .any(|o| o.raw == g.raw && o.text == g.text)
                        && lex.is_rare_reading(&g.text, &g.syllables)
                });
                if retoned || rare {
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
                let extra = added || (!pronoun && !tied && seen >= WINDOW_PER_SHAPE);
                if extra && !added && !guided.contains(&path.as_slice()) {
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

/// The whole composition on screen as one edit of the current segments. It
/// can combine corrections from windows that no single edit covers.
pub(super) fn whole_edit(
    s: &CtxState,
    lex: &dyn Lexicon,
    shown: &[Segment],
    text: &str,
) -> WindowEdit {
    // Without a comparable cost the model has to prefer it by a fixed margin.
    let delta = path_delta(s, lex, shown).unwrap_or(f32::INFINITY);
    WindowEdit {
        extra: false,
        disconnected: false,
        key: 0.0,
        delta,
        text: text.to_owned(),
        alts: shown
            .iter()
            .filter(|g| {
                !s.segments
                    .iter()
                    .any(|o| o.raw == g.raw && o.text == g.text)
            })
            .map(|g| (g.raw.clone(), g.text.clone()))
            .collect(),
    }
}

fn path_delta(s: &CtxState, lex: &dyn Lexicon, shown: &[Segment]) -> Option<f32> {
    let base = &s.segments;
    let adjustment = preference(
        &s.agreements,
        &characters(base, &s.spans),
        &characters(shown, &s.spans),
    );
    let mut delta = -adjustment;
    let (mut i, mut j) = (0, 0);
    while let (Some(a), Some(b)) = (base.get(i), shown.get(j)) {
        if a.raw == b.raw && a.text == b.text {
            (i, j) = (i + 1, j + 1);
            continue;
        }
        // Words that both paths share separate the stretches that differ, so
        // the links across each stretch cost the same as in a full decode.
        let (from, other) = (i, j);
        while let (Some(a), Some(b)) = (base.get(i), shown.get(j))
            && !(a.raw == b.raw && a.text == b.text)
        {
            let (left, right) = (a.raw.end, b.raw.end);
            i += usize::from(left <= right);
            j += usize::from(right <= left);
        }
        let (old, new) = (&base[from..i], &shown[other..j]);
        if old.iter().chain(new).any(|g| g.kind != SegKind::Zh) {
            return None;
        }
        let (before, next) = (before_window(s, from), after_window(s, i.checked_sub(1)?));
        let cost = |path: &[Segment]| s.decoder.path_cost_to(path, lex, before, next);
        delta += cost(new)? - cost(old)?;
        if isolated_split(old, new, lex) {
            delta += INTACT_WORD_SPLIT_PENALTY;
        }
    }
    Some(delta)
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
