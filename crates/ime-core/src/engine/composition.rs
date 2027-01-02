use super::*;

const ABSORB_MARGIN: f32 = 4.0;
const GRAMMAR_LEAD_CHARS: usize = 12;

impl Engine {
    // A correction made before the rest of a word was typed gives way when the
    // dictionary strongly prefers a longer word written differently.
    fn drop_absorbed_auto(s: &mut CtxState, spans: &[Span], lex: &dyn Lexicon) {
        let mut autos: Vec<_> = s
            .overrides
            .iter()
            .filter(|(_, o)| o.is_tentative())
            .map(|(&range, _)| range)
            .collect();
        if autos.is_empty() || s.spans == spans {
            return;
        }
        let changed: Vec<_> = spans
            .iter()
            .filter(|span| {
                s.spans
                    .binary_search_by_key(&span.start, |old| old.start)
                    .ok()
                    .is_none_or(|i| s.spans[i] != **span)
            })
            .collect();
        if changed.is_empty() {
            return;
        }
        autos.sort_unstable();
        let manual = s.character_picks();
        let mut dropped = Vec::new();
        for (b, e) in autos {
            let (locks, mut picks) = s.constraints(spans, Some((b, e)));
            let nbest = s.decoder.nbest_scored_cached(
                spans,
                lex,
                Constraints {
                    locks: &locks,
                    picks: &picks,
                },
                1,
            );
            let Some((free_cost, free)) = nbest.first() else {
                continue;
            };
            let absorbed = free.iter().any(|g| {
                !g.pending
                    && g.raw.start <= b
                    && e <= g.raw.end
                    && (g.raw.start, g.raw.end) != (b, e)
                    && changed
                        .iter()
                        .any(|span| g.raw.start <= span.start && span.end <= g.raw.end)
                    // Preserve the earlier correction across a manual suffix choice.
                    && !manual
                        .iter()
                        .any(|pick| e <= pick.raw.start && pick.raw.end <= g.raw.end)
            });
            if !absorbed {
                continue;
            }
            let Some(chars) = s.corrected_characters(spans, (b, e)) else {
                continue;
            };
            picks.extend(chars);
            picks.sort_by_key(|p| p.raw.start);
            let kept = s.decoder.nbest_scored_cached(
                spans,
                lex,
                Constraints {
                    locks: &locks,
                    picks: &picks,
                },
                1,
            );
            if kept
                .first()
                .is_none_or(|(cost, _)| cost - free_cost > ABSORB_MARGIN)
            {
                dropped.push((b, e));
            }
        }
        for range in dropped {
            s.overrides.remove(&range);
        }
    }

    /// Fixes misspelled English words and writes known names the usual way.
    /// Addresses, paths and options keep their spelling, and so does a
    /// terminal line without Chinese.
    fn spell_names(s: &CtxState, en: &EnglishLexicon, segs: &mut [Segment]) {
        const JOINERS: &str = "./\\-_@:=~$";
        let joins = |c: Option<char>| c.is_some_and(|c| JOINERS.contains(c));
        let command_line =
            s.caps & caps::TERMINAL != 0 && segs.iter().all(|g| g.kind != SegKind::Zh);
        if !(s.auto_casing || s.auto_correct) || command_line {
            return;
        }
        for i in 0..segs.len() {
            let g = &segs[i];
            if g.kind != SegKind::En
                || g.locked
                || joins(
                    i.checked_sub(1)
                        .and_then(|p| segs[p].text.chars().next_back()),
                )
                || joins(segs.get(i + 1).and_then(|n| n.text.chars().next()))
                    && segs.get(i + 2).is_some()
                || s.picks
                    .iter()
                    .any(|p| overlaps(&(p.span.start..p.span.end), &g.raw))
                || s.overrides.contains_key(&(g.raw.start, g.raw.end))
            {
                continue;
            }
            // A misspelled word is fixed once something follows it.
            let fixed = (s.auto_correct && i + 1 < segs.len())
                .then(|| english::typo_fix(&g.text, en))
                .flatten();
            let word = fixed.as_deref().unwrap_or(&g.text);
            let usual = english::spelling(word).filter(|_| s.auto_casing);
            if let Some(text) = usual.map(str::to_string).or(fixed) {
                segs[i].text = text;
            }
        }
    }

    // An initial can look like ASCII, and even a whole pending syllable
    // can spell an English word (e.g. up for ㄧㄣ before the tone key).
    fn unfinished_tail(s: &CtxState, km: &dyn Keymap, tail: &Span) -> bool {
        match &tail.kind {
            SpanKind::Zhuyin(y) => y.is_pending(),
            SpanKind::English(_) => {
                let keys = &s.raw[tail.start..tail.end];
                keys.len() <= 3
                    && keys.iter().all(|k| k.hint == LangHint::Auto)
                    && (matches!(keys, [k] if matches!(km.map(k.ch), Some(crate::keymap::ZhuyinKey::Initial(_))))
                        || crate::segment::parse_syllable(keys, 0, km)
                            .is_some_and(|(n, y)| n == keys.len() && y.is_pending()))
            }
        }
    }

    // A first answer may arrive during a pause after the next initial.
    // Only reuse it if the preceding Han text was actually in the scored part.
    pub(super) fn reviewed_prefix(s: &CtxState, km: &dyn Keymap) -> Option<usize> {
        if !s.at_end() {
            return None;
        }
        let (last, before) = s.segments.split_last()?;
        let end = if !last.pending && last.kind == SegKind::Zh {
            last
        } else {
            let tail = s.spans.last()?;
            if last.raw.start != tail.start || !Self::unfinished_tail(s, km, tail) {
                return None;
            }
            before.last()?
        };
        (!end.pending
            && end.kind == SegKind::Zh
            && end.text.chars().last().is_some_and(Self::is_han))
        .then_some(end.raw.end)
    }

    // Keep the completed prefix for this decode only. Changing an earlier
    // span or finishing the syllable reopens every automatic choice.
    fn stable_prefix(s: &CtxState, km: &dyn Keymap, spans: &[Span]) -> Vec<Lock> {
        let Some((tail, prefix)) = spans.split_last() else {
            return Vec::new();
        };
        if s.reviewed_end != Some(tail.start)
            || !s.at_end()
            || prefix.is_empty()
            || !Self::unfinished_tail(s, km, tail)
            || !s.spans.starts_with(prefix)
            || (s.spans != spans && s.spans.last().is_none_or(|old| old.end + 1 != tail.end))
        {
            return Vec::new();
        }
        characters(&s.segments, &s.spans)
            .into_iter()
            .filter(|(raw, c)| raw.end <= tail.start && Self::is_han(*c))
            .map(|(raw, c)| Lock {
                raw,
                text: c.to_string(),
            })
            .collect()
    }

    pub(super) fn recompute(
        s: &mut CtxState,
        km: &dyn Keymap,
        lex: &dyn Lexicon,
        en: &EnglishLexicon,
        costs: &Costs,
    ) {
        s.surrounding_changed_while_choosing = false;
        let costs = &Costs {
            after_space: s.context.from_editor()
                && s.slid.is_none()
                && s.context.text().ends_with(' '),
            fix_typos: s.auto_correct,
            ..costs.clone()
        };
        let mut spans =
            s.segment_cache
                .segment(&s.raw, km, lex, en, costs, s.picks.iter().map(|p| &p.span));
        if costs.typo_fix {
            Self::repair_valid_syllable(s, &mut spans, km, lex);
        } else {
            s.repairs.clear();
        }
        // Grammar can look past intervening words. The bigram scorer keeps
        // its own shorter limit in bigram_after.
        let text = s.context.text();
        let start = text
            .char_indices()
            .rev()
            .nth(GRAMMAR_LEAD_CHARS - 1)
            .map_or(0, |(i, _)| i);
        s.decoder.set_lead(&text[start..]);
        if s.recent.text() != s.context.text() {
            s.recent = Arc::new(Recent::new(s.context.text(), lex));
            s.decoder.invalidate();
        }
        let recent = Arc::clone(&s.recent);
        let pronoun_hint = recent.pronoun_hint(&spans, lex);
        if s.pronoun_hint != pronoun_hint {
            s.pronoun_hint = pronoun_hint;
            s.decoder.invalidate();
        }
        let lex: &dyn Lexicon = &recent.over_with_pronoun(lex, pronoun_hint);
        Self::drop_absorbed_auto(s, &spans, lex);
        let prefix = Self::stable_prefix(s, km, &spans);
        if prefix.is_empty() {
            s.reviewed_end = None;
        }
        Self::resegment_with_picks(s, &spans, lex, en, prefix);

        let n = s.raw.len();
        let mut inside = vec![false; n + 1];
        for sp in spans
            .iter()
            .filter(|sp| matches!(sp.kind, SpanKind::Zhuyin(_)))
        {
            for flag in &mut inside[sp.start + 1..sp.end] {
                *flag = true;
            }
        }
        s.stops = (0..=n).filter(|&i| !inside[i]).collect();
        s.cursor = s.cursor.min(n);
        s.spans = spans;

        if s.cand.as_ref().is_some_and(|mode| mode.palette.is_none()) {
            let items = Self::cands_at_cursor(s, lex, en);
            match &mut s.cand {
                Some(c) if !items.is_empty() => {
                    c.selected = c.selected.min(items.len() - 1);
                    c.items = items;
                }
                _ => s.cand = None,
            }
        }
    }

    /// Decodes the spans with the current choices and corrections in place.
    pub(super) fn resegment(
        s: &mut CtxState,
        spans: &[Span],
        lex: &dyn Lexicon,
        en: &EnglishLexicon,
    ) {
        Self::resegment_with_picks(s, spans, lex, en, Vec::new());
    }

    pub(super) fn resegment_with_picks(
        s: &mut CtxState,
        spans: &[Span],
        lex: &dyn Lexicon,
        en: &EnglishLexicon,
        mut unchanged: Vec<Lock>,
    ) {
        let (locks, mut picks) = s.constraints(spans, None);
        if !unchanged.is_empty() {
            unchanged.retain(|l| !locks.iter().chain(&picks).any(|p| overlaps(&l.raw, &p.raw)));
            picks.extend(unchanged);
            picks.sort_by_key(|p| p.raw.start);
        }
        let mut segs = s.decoder.decode_without_alternatives(
            spans,
            lex,
            Constraints {
                locks: &locks,
                picks: &picks,
            },
            s.context.right(),
        );
        let english_end = segs
            .iter()
            .rposition(|g| g.kind == SegKind::En)
            .map_or(0, |i| i + 1);
        let mut before = if english_end > 0 {
            s.context.text().to_owned()
        } else {
            String::new()
        };
        let mut picks = s.picks.iter().peekable();
        for (i, g) in segs.iter_mut().enumerate() {
            let mut confirmed = 0;
            // Both lists are ordered by raw position. Visit each pick once.
            while let Some(p) = picks.next_if(|p| p.span.start < g.raw.end) {
                if p.span.start < g.raw.start || p.span.end > g.raw.end {
                    continue;
                }
                confirmed += p.raw().len();
                if p.span.end == g.raw.end {
                    g.pending = false;
                }
            }
            if (g.kind == SegKind::En || g.locked)
                && let Some(o) = s.overrides.get(&(g.raw.start, g.raw.end))
            {
                g.text = o.text.clone();
                g.locked = o.locked;
                g.auto_corrected = o.auto;
            } else if g.kind == SegKind::Zh && !g.locked {
                g.auto_corrected = s
                    .overrides
                    .iter()
                    .any(|(&(b, e), o)| o.is_tentative() && overlaps(&(b..e), &g.raw));
            } else if g.kind == SegKind::En
                && confirmed == 0
                && let Some(t) = english::auto_case(&g.text, &before)
            {
                g.text = t;
            }
            g.locked |= confirmed == g.raw.len();
            if i + 1 < english_end {
                before.push_str(&s.seg_text(g));
            }
        }
        Self::spell_names(s, en, &mut segs);
        s.segments = segs;
        s.agreements = s.decoder.agreements().to_vec();
    }
}
