use super::*;

impl Decoder {
    pub fn candidates_at(
        &self,
        spans: &[Span],
        lex: &dyn Lexicon,
        raw_pos: usize,
    ) -> Vec<Candidate> {
        let Some(i) = spans.iter().position(|s| s.start == raw_pos && is_zh(s)) else {
            return Vec::new();
        };
        let syls: Vec<Syllable> = spans[i..].iter().map_while(zh_syllable).collect();
        let max_len = lex.max_word_len().min(syls.len());

        let mut out: Vec<Candidate> = Vec::new();
        let mut seen = HashSet::new();
        for len in (1..=max_len).rev() {
            let seg = &syls[..len];
            if !lex.has_prefix(seg) {
                continue;
            }
            let raw = spans[i].start..spans[i + len - 1].end;
            for e in lex.candidates(seg) {
                if seen.insert(e.text.clone()) {
                    out.push(Candidate {
                        text: e.text.into_owned(),
                        raw: raw.clone(),
                        syllables: len,
                        cost: e.cost,
                    });
                }
            }
        }

        if out.is_empty() && self.cfg.max_alternatives > 0 {
            out.push(Candidate {
                text: syls[0].to_string(),
                raw: spans[i].start..spans[i].end,
                syllables: 1,
                cost: self.cfg.unknown_syllable_cost,
            });
        }
        out
    }

    pub fn candidates_ending_at(
        &self,
        spans: &[Span],
        lex: &dyn Lexicon,
        raw_end: usize,
    ) -> Vec<Candidate> {
        let Some(j) = spans.iter().position(|s| s.end == raw_end && is_zh(s)) else {
            return Vec::new();
        };
        let first = spans[..j]
            .iter()
            .rposition(|s| !is_zh(s))
            .map_or(0, |p| p + 1);
        let syls: Vec<Syllable> = spans[first..=j].iter().filter_map(zh_syllable).collect();
        let m = syls.len();
        let max_len = lex.max_word_len().min(m);

        let mut out: Vec<Candidate> = Vec::new();
        let mut seen = HashSet::new();
        for len in (1..=max_len).rev() {
            let raw = spans[j + 1 - len].start..spans[j].end;
            for e in lex.candidates(&syls[m - len..]) {
                if seen.insert(e.text.clone()) {
                    out.push(Candidate {
                        text: e.text.into_owned(),
                        raw: raw.clone(),
                        syllables: len,
                        cost: e.cost,
                    });
                }
            }
        }

        if out.is_empty() && self.cfg.max_alternatives > 0 {
            out.push(Candidate {
                text: syls[m - 1].to_string(),
                raw: spans[j].start..spans[j].end,
                syllables: 1,
                cost: self.cfg.unknown_syllable_cost,
            });
        }
        out
    }
}
