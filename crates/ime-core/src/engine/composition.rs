use super::*;

const ABSORB_MARGIN: f32 = 4.0;
const ABSORB_NBEST: usize = 16;
const GRAMMAR_LEAD_CHARS: usize = 12;

impl Engine {
    fn drop_absorbed_auto(s: &mut CtxState, spans: &[Span], lex: &dyn Lexicon, picks: &[Lock]) {
        let mut autos: Vec<_> = s
            .overrides
            .iter()
            .filter(|(_, o)| o.auto && !o.locked)
            .map(|(&k, _)| k)
            .enumerate()
            .collect();
        if autos.is_empty() {
            return;
        }
        autos.sort_unstable_by(|(_, a), (_, b)| b.cmp(a));
        let syllables = |from: usize, to: usize| {
            spans
                .iter()
                .filter(|sp| {
                    matches!(sp.kind, SpanKind::Zhuyin(_)) && from <= sp.start && sp.end <= to
                })
                .count()
        };
        let mut moves = Vec::new();
        for (order, (b, e)) in autos {
            let o = &s.overrides[&(b, e)];
            let mut base: Vec<Lock> = s
                .overrides
                .iter()
                .filter(|&(&k, x)| x.locked || (x.auto && k != (b, e)))
                .map(|(&(lb, le), x)| Lock {
                    raw: lb..le,
                    text: x.text.clone(),
                })
                .collect();
            base.extend(s.literal_picks());
            let nbest = s.decoder.nbest_scored_cached(
                spans,
                lex,
                Constraints {
                    locks: &base,
                    picks,
                },
                ABSORB_NBEST,
            );
            let Some((free_cost, free)) = nbest.first() else {
                continue;
            };
            let absorbed = free.iter().any(|g| {
                !g.pending
                    && g.raw.start <= b
                    && e <= g.raw.end
                    && (g.raw.start, g.raw.end) != (b, e)
                    // Preserve the earlier correction across a manual suffix choice.
                    && !picks
                        .iter()
                        .any(|pick| e <= pick.raw.start && pick.raw.end <= g.raw.end)
            });
            if !absorbed {
                continue;
            }
            let keep = nbest.iter().find_map(|(cost, sent)| {
                let g = sent.iter().find(|g| g.raw.start <= b && e <= g.raw.end)?;
                let skip = syllables(g.raw.start, b);
                let take = syllables(b, e);
                let shown: String = g.text.chars().skip(skip).take(take).collect();
                (shown == o.text).then(|| (*cost, g.raw.clone(), g.text.clone()))
            });
            let keep = keep.or_else(|| {
                let mut locks = base.clone();
                locks.push(Lock {
                    raw: b..e,
                    text: o.text.clone(),
                });
                let (cost, _) = s
                    .decoder
                    .nbest_scored_cached(
                        spans,
                        lex,
                        Constraints {
                            locks: &locks,
                            picks,
                        },
                        1,
                    )
                    .into_iter()
                    .next()?;
                Some((cost, b..e, o.text.clone()))
            });
            let target = keep
                .filter(|(cost, _, _)| cost - free_cost <= ABSORB_MARGIN)
                .map(|(_, raw, text)| (raw, text));
            moves.push((order, (b, e), target));
        }
        moves.sort_unstable_by_key(|&(order, _, _)| order);
        for (_, key, target) in moves {
            s.overrides.remove(&key);
            if let Some((raw, text)) = target {
                s.overrides.insert(
                    (raw.start, raw.end),
                    Override {
                        text,
                        locked: false,
                        auto: true,
                    },
                );
            }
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
        let spans =
            s.segment_cache
                .segment(&s.raw, km, lex, en, costs, s.picks.iter().map(|p| &p.span));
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
        let picks = s.character_picks();
        Self::drop_absorbed_auto(s, &spans, lex, &picks);
        let locks = s.locks();
        let mut segs = s.decoder.decode_without_alternatives(
            &spans,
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
}
