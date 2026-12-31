//! Match literal text outside the composition without treating it as editable.
use super::{Grammar, WordSet};
use crate::lexicon::is_han;

impl Grammar {
    // A gap must not extract a cue from a compound such as 先生 or 先前.
    fn inside_compound(&self, text: &str, start: usize, end: usize) -> bool {
        let joined = |s: &str| {
            self.ids
                .get(s)
                .is_some_and(|id| self.compounds.contains(id))
        };
        text[..start]
            .char_indices()
            .next_back()
            .is_some_and(|(i, _)| joined(&text[i..end]))
            || text[end..]
                .chars()
                .next()
                .is_some_and(|c| joined(&text[start..end + c.len_utf8()]))
    }

    pub(super) fn matches_left(&self, text: &str, set: &WordSet, gap: usize) -> bool {
        if set.is_empty() {
            return true;
        }
        // Committed digits end the Han text, but a rule may name the last one.
        if text.ends_with(|c: char| c.is_ascii_digit()) {
            return self
                .ids
                .get(&text[text.len() - 1..])
                .is_some_and(|id| set.contains(id));
        }
        let mut end = text.len();
        for _ in 0..=gap {
            let chars = text[..end]
                .char_indices()
                .rev()
                .take_while(|&(_, c)| is_han(c));
            let Some((prev, _)) = chars.clone().next() else {
                break;
            };
            if chars.take(self.longest).any(|(i, _)| {
                self.ids_of(&text[i..end]).any(|(id, _)| set.contains(&id))
                    && (gap == 0 || !self.inside_compound(text, i, end))
            }) {
                return true;
            }
            end = prev;
        }
        false
    }

    pub(super) fn matches_right(&self, text: &str, parts: &[WordSet], gap: usize) -> bool {
        if parts.is_empty() {
            return true;
        }
        if gap == 0 {
            return self.prefix(text, 0, parts, false);
        }
        // $+N requires at least one intervening character. In 他在一次會議中
        // the phrase 一次 immediately follows the insertion.
        text.char_indices()
            .take(gap)
            .take_while(|&(_, c)| is_han(c))
            .any(|(i, c)| self.prefix(text, i + c.len_utf8(), parts, true))
    }

    // Try all matching lengths so 我 does not hide 我們 in a word class.
    fn prefix(&self, text: &str, start: usize, parts: &[WordSet], check_compound: bool) -> bool {
        let [first, rest @ ..] = parts else {
            return true;
        };
        text[start..]
            .char_indices()
            .take(self.longest)
            .take_while(|&(_, c)| is_han(c))
            .any(|(i, c)| {
                let end = start + i + c.len_utf8();
                self.ids_of(&text[start..end])
                    .any(|(id, _)| first.contains(&id))
                    && (!check_compound || !self.inside_compound(text, start, end))
                    && self.prefix(text, end, rest, false)
            })
    }
}
