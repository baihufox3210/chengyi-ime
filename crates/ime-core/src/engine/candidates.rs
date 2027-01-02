use super::*;

const EN_CANDIDATES: usize = 26;

fn with_zhuyin(mut cands: Vec<Candidate>, sp: &Span) -> Vec<Candidate> {
    if let Span {
        start,
        end,
        kind: SpanKind::Zhuyin(y),
    } = sp
    {
        let text = y.to_string();
        if !cands.iter().any(|c| c.text == text) {
            cands.push(Candidate {
                text,
                raw: *start..*end,
                syllables: 1,
                cost: f32::INFINITY,
            });
        }
    }
    cands
}

impl CandMode {
    fn navigate(&mut self, key: NamedKey, page: usize) -> bool {
        let grid = self.palette.as_ref().is_some_and(|p| p.grid);
        let pos = self.selected;
        let column = pos % GRID_COLUMNS;
        let next = match key {
            NamedKey::Down if grid => pos + GRID_COLUMNS,
            NamedKey::Up if grid => pos.checked_sub(GRID_COLUMNS).unwrap_or(pos),
            NamedKey::Left if grid => pos - usize::from(column > 0),
            NamedKey::Right if grid => pos + usize::from(column + 1 < GRID_COLUMNS),
            NamedKey::Down => pos + 1,
            NamedKey::Up => pos.saturating_sub(1),
            NamedKey::Home if self.palette.is_some() => 0,
            NamedKey::End if self.palette.is_some() => self.items.len().saturating_sub(1),
            NamedKey::PageUp | NamedKey::Left => (pos / page).saturating_sub(1) * page,
            NamedKey::PageDown | NamedKey::Right => (pos / page + 1) * page,
            _ => return false,
        };
        if next < self.items.len() {
            self.selected = next;
        }
        true
    }
}

impl Engine {
    fn english_cands(
        raw: Range<usize>,
        items: impl IntoIterator<Item = String>,
    ) -> impl Iterator<Item = Candidate> {
        items.into_iter().map(move |text| Candidate {
            text,
            raw: raw.clone(),
            syllables: 0,
            cost: 0.0,
        })
    }

    fn english_word_cands(s: &CtxState, g: &Segment, en: &EnglishLexicon) -> Vec<Candidate> {
        // A known name keeps its other spellings one choice away.
        let spellings = english::other_spellings(&g.text);
        let others: Vec<_> = english::alternatives(&g.text, en, EN_CANDIDATES)
            .into_iter()
            .filter(|c| !spellings.contains(c))
            .collect();
        let items = std::iter::once(g.text.clone())
            // A fixed typo can be taken back to what was typed.
            .chain(
                Some(
                    s.raw[g.raw.clone()]
                        .iter()
                        .map(|k| k.ch)
                        .collect::<String>(),
                )
                .filter(|keys| !keys.eq_ignore_ascii_case(&g.text)),
            )
            .chain(spellings)
            .chain(others);
        Self::english_cands(g.raw.clone(), items).collect()
    }

    fn rank_by_context(
        s: &CtxState,
        lex: &dyn Lexicon,
        mut cands: Vec<Candidate>,
    ) -> Vec<Candidate> {
        let texts: Vec<(&Segment, Cow<'_, str>)> =
            s.segments.iter().map(|g| (g, s.seg_text(g))).collect();
        let shown = if s.agreements.is_empty() {
            Vec::new()
        } else {
            characters(&s.segments, &s.spans)
        };
        let mut start = 0;
        while start < cands.len() {
            let n = cands[start..]
                .iter()
                .take_while(|c| c.syllables == cands[start].syllables)
                .count();
            if cands[start].syllables > 0 && n > 1 {
                // Candidates with the same syllable count share a raw range at this cursor.
                let raw = &cands[start].raw;
                let first = shown.partition_point(|(span, _)| span.start < raw.start);
                let tail = &shown[first..];
                let count = tail.partition_point(|(span, _)| span.end <= raw.end);
                let replaced = &tail[..count];
                let aligned = replaced.len() == cands[start].syllables
                    && replaced
                        .first()
                        .is_some_and(|(span, _)| span.start == raw.start)
                    && replaced.last().is_some_and(|(span, _)| span.end == raw.end);
                let mut before = s.context.text().to_string();
                let mut after = String::new();
                for (g, text) in &texts {
                    let start = raw.start.clamp(g.raw.start, g.raw.end);
                    if let Some(end) = s.zh_text_offset(g, text, start) {
                        before.push_str(&text[..end]);
                    }
                    let end = raw.end.clamp(g.raw.start, g.raw.end);
                    if let Some(start) = s.zh_text_offset(g, text, end) {
                        after.push_str(&text[start..]);
                    }
                }
                let local_end = after.len();
                after.push_str(s.context.right());
                let mut keyed: Vec<_> = cands[start..start + n]
                    .iter()
                    .map(|c| {
                        let mut bonus = bigram_after(lex, &before, &c.text)
                            + bigram_before(lex, &c.text, &after[..local_end]);
                        if aligned && c.text.chars().count() == replaced.len() {
                            let edited: Vec<_> = replaced
                                .iter()
                                .zip(c.text.chars())
                                .map(|((span, _), ch)| (span.clone(), ch))
                                .collect();
                            bonus += preference(&s.agreements, &shown, &edited);
                        }
                        (c.cost - bonus, c.clone())
                    })
                    .collect();
                keyed.sort_by(|a, b| a.0.total_cmp(&b.0));
                // Apply editor context only to alternatives, keeping the
                // same first shortcut even when surrounding text changes.
                if local_end != after.len() {
                    for (cost, c) in &mut keyed[1..] {
                        *cost -= bigram_before(lex, &c.text, &after)
                            - bigram_before(lex, &c.text, &after[..local_end]);
                    }
                    keyed[1..].sort_by(|a, b| a.0.total_cmp(&b.0));
                }
                // A character mostly typed inside words, such as 試, is rare
                // on its own. Count those uses when listing the others. The
                // first choice stays as it was.
                if cands[start].syllables == 1
                    && let Some(syl) = s
                        .spans
                        .iter()
                        .find(|sp| sp.start == raw.start && sp.end == raw.end)
                        .and_then(|sp| match sp.kind {
                            SpanKind::Zhuyin(syl) => Some(syl),
                            SpanKind::English(_) => None,
                        })
                {
                    for (key, c) in &mut keyed[1..] {
                        let mut chars = c.text.chars();
                        if let (Some(ch), None) = (chars.next(), chars.next()) {
                            *key -= lex.word_usage(ch, &syl);
                        }
                    }
                    keyed[1..].sort_by(|a, b| a.0.total_cmp(&b.0));
                }
                for (slot, (_, c)) in cands[start..start + n].iter_mut().zip(keyed) {
                    *slot = c;
                }
            }
            start += n;
        }
        cands
    }

    fn cands_after_cursor(s: &CtxState, lex: &dyn Lexicon, en: &EnglishLexicon) -> Vec<Candidate> {
        if let Some(sp) = s.zh_spans().find(|sp| sp.start == s.cursor) {
            return Self::zh_cands(s, lex, s.decoder.candidates_at(&s.spans, lex, s.cursor), sp);
        }
        s.en_word(|g| g.raw.start == s.cursor)
            .map(|g| Self::english_word_cands(s, g, en))
            .unwrap_or_default()
    }

    fn cands_before_cursor(s: &CtxState, lex: &dyn Lexicon, en: &EnglishLexicon) -> Vec<Candidate> {
        if let Some(g) = s.en_word(|g| g.raw.end == s.cursor) {
            return Self::english_word_cands(s, g, en);
        }
        let Some(sp) = s.zh_spans().find(|sp| sp.end == s.cursor) else {
            return Vec::new();
        };
        let zh = Self::zh_cands(
            s,
            lex,
            s.decoder.candidates_ending_at(&s.spans, lex, s.cursor),
            sp,
        );
        let Some(run) = s.pending_letter_run() else {
            return zh;
        };
        let word: String = s.raw[run.clone()].iter().map(|k| k.ch).collect();
        Self::english_cands(run, english::alternatives(&word, en, EN_CANDIDATES))
            .chain(zh)
            .collect()
    }

    fn zh_cands(
        s: &CtxState,
        lex: &dyn Lexicon,
        mut cands: Vec<Candidate>,
        sp: &Span,
    ) -> Vec<Candidate> {
        cands.retain(|c| c.syllables == 1 || c.text.chars().count() == c.syllables);
        // The decoder lists longer words first. Keep that order across syllable counts.
        let mut items = with_zhuyin(Self::rank_by_context(s, lex, cands), sp);
        let raw_text: String = s.raw[sp.start..sp.end].iter().map(|key| key.ch).collect();
        // Some architecture names are also complete Dachen syllables.
        if ["x86", "x64"]
            .iter()
            .any(|name| raw_text.eq_ignore_ascii_case(name))
        {
            items.extend(Self::english_cands(sp.start..sp.end, [raw_text]));
        }
        items
    }

    pub(super) fn cands_at_cursor(
        s: &CtxState,
        lex: &dyn Lexicon,
        en: &EnglishLexicon,
    ) -> Vec<Candidate> {
        if !s.at_end() {
            let mut after = Self::cands_after_cursor(s, lex, en);
            if let Some(g) = s
                .segments
                .iter()
                .find(|g| g.kind == SegKind::Zh && g.raw.start < s.cursor && s.cursor < g.raw.end)
            {
                let mut whole = s.decoder.candidates_at(&s.spans, lex, g.raw.start);
                whole.retain(|c| c.raw == g.raw && c.text.chars().count() == c.syllables);
                let mut whole = Self::rank_by_context(s, lex, whole);
                whole.append(&mut after);
                if !whole.is_empty() {
                    return whole;
                }
            }
            if !after.is_empty() {
                return after;
            }
        }
        Self::cands_before_cursor(s, lex, en)
    }

    pub(super) fn open_cands(&mut self, ctx: CtxId) -> Vec<Action> {
        let s = self.ctxs.get_mut(&ctx).unwrap();
        let lex = s.recent.over_with_pronoun(&*self.lex, s.pronoun_hint);
        let mut items = Self::cands_at_cursor(s, &lex, &self.en);
        if let Some(c) = Self::abbrev_cand(s, &self.abbrevs) {
            items.retain(|x| x.text != c.text || x.raw != c.raw);
            items.insert(0, c);
        }
        if !items.is_empty() {
            s.cancel_preparation();
            s.cand = Some(CandMode {
                palette: None,
                items,
                selected: 0,
            });
            s.ghost = None;
        }
        self.render(ctx)
    }

    fn abbrev_cand(s: &CtxState, abbrevs: &AbbrevTable) -> Option<Candidate> {
        if abbrevs.is_empty() || s.raw.is_empty() || !s.at_end() {
            return None;
        }
        let typed: String = s.raw.iter().map(|k| k.ch).collect();
        let expansion = abbrevs.get(&typed)?;
        Some(Candidate {
            text: expansion.to_string(),
            raw: 0..s.raw.len(),
            syllables: 0,
            cost: 0.0,
        })
    }

    pub(super) fn filter_symbols(&mut self, ctx: CtxId) {
        let s = self.ctxs.get_mut(&ctx).unwrap();
        let mode = s.cand.as_mut().unwrap();
        let palette = mode.palette.as_ref().unwrap();
        let items = self.palettes.matches(palette.shortcut, &palette.query);
        mode.items = Self::english_cands(s.raw.len()..s.raw.len(), items).collect();
        mode.selected = 0;
    }

    pub(super) fn cand_key(&mut self, ctx: CtxId, key: KeyEvent) -> Response {
        let s = self.ctxs.get_mut(&ctx).unwrap();
        let Some(cm) = s.cand.as_mut() else {
            return eat(vec![]);
        };
        let page = cm.page_size(s.page_size);
        if let Some(PaletteMode { query, .. }) = &mut cm.palette {
            if key.named == NamedKey::Backspace {
                query.pop();
                self.filter_symbols(ctx);
                return eat(self.render(ctx));
            }
            if key.named == NamedKey::None
                && let Some(ch) = key.ch.filter(|ch| {
                    ch.is_ascii_alphabetic() || *ch == '-' || (*ch == ' ' && !query.is_empty())
                })
            {
                if query.len() < 64 {
                    query.push(ch.to_ascii_lowercase());
                }
                self.filter_symbols(ctx);
                return eat(self.render(ctx));
            }
        }
        if cm.navigate(key.named, page) {
            return eat(self.render(ctx));
        }
        let page_item = |offset: usize| {
            if offset >= page {
                return None;
            }
            cm.items.get(cm.selected / page * page + offset)
        };
        let pick = match (key.named, key.ch) {
            (NamedKey::Escape, _) => {
                s.cand = None;
                let recompute = s.surrounding_changed_while_choosing;
                return eat(self.refresh(ctx, recompute));
            }
            (NamedKey::Enter, _) | (NamedKey::None, Some(' ')) => cm.items.get(cm.selected),
            (NamedKey::None, Some(c @ '\u{e000}'..='\u{e01f}')) if cm.palette.is_some() => {
                page_item(c as usize - 0xe000)
            }
            (NamedKey::None, Some(c @ '1'..='9')) => page_item(c as usize - '1' as usize),
            _ => None,
        }
        .cloned();

        let Some(c) = pick else {
            return eat(vec![]);
        };
        if cm.palette.is_some() {
            return eat(self.commit(ctx, Some(c.text)));
        }
        if !s.pick(&c) {
            return eat(vec![]);
        }
        // A word-sized correction can overlap a pick that only replaces its suffix.
        let auto_prefixes: Vec<_> = s
            .overrides
            .iter()
            .filter(|&(&(b, e), o)| o.auto && !o.locked && b < c.raw.start && c.raw.start < e)
            .flat_map(|(&(b, e), o)| s.split_override(b, e, o, c.raw.start, c.raw.end))
            .filter(|((_, e), _)| *e <= c.raw.start)
            .collect();
        s.clear_overlapping(&c.raw, false);
        s.overrides
            .retain(|&(b, _), o| !(o.auto && !o.locked && b >= c.raw.end));
        s.overrides.extend(auto_prefixes);
        s.cursor = c.raw.end;
        s.cand = None;
        s.last_auto = None;
        let zhuyin = s.zhuyin_of(&c.raw);
        if c.syllables > 0 && !zhuyin.is_empty() && !is_zhuyin_text(&c.text) {
            let (program, record) = s.meta();
            self.effects.push(Effect::CandidateChosen {
                ctx,
                program,
                zhuyin,
                chosen: c.text,
                record,
            });
        }
        eat(self.changed(ctx))
    }
}
