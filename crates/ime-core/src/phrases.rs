use std::collections::HashMap;
use std::collections::hash_map::Entry;
use std::ops::Range;

const KEY_CHARS: usize = 2;
const MAX_MATCH_CHARS: usize = 4;
const MIN_SEEN: usize = 3;
const AGREE: f32 = 0.7;
const MIN_GHOST_CHARS: usize = 2;
const MAX_GHOST_CHARS: usize = 8;
const BREAK: char = '\n';

#[derive(Debug, Default)]
pub struct PhraseBook {
    text: Vec<char>,
    index: HashMap<[char; KEY_CHARS], Vec<u32>>,
    repeated: Vec<(Range<usize>, usize)>,
}

fn phrase_char(c: char) -> bool {
    c.is_alphanumeric()
}

impl PhraseBook {
    pub fn new<S: AsRef<str>>(sentences: &[S]) -> Self {
        Self::from_sentences(sentences.iter().map(AsRef::as_ref))
    }

    pub fn from_sentences<'a>(sentences: impl IntoIterator<Item = &'a str>) -> Self {
        let mut ids: HashMap<_, usize> = HashMap::new();
        let mut parts: Vec<(_, usize)> = Vec::new();
        let mut preceding = None;
        let mut has_break = false;
        for sentence in sentences {
            for part in sentence.split(BREAK) {
                if !part.is_empty() {
                    // A four-character context can reach two characters before
                    // this part. Keep that context when merging identical text.
                    let key = (part, preceding, has_break);
                    match ids.entry(key) {
                        Entry::Occupied(entry) => {
                            parts[*entry.get()].1 += 1;
                        }
                        Entry::Vacant(entry) => {
                            entry.insert(parts.len());
                            parts.push((key, 1));
                        }
                    }
                }
                preceding = part
                    .chars()
                    .next_back()
                    .or_else(|| has_break.then_some(BREAK));
                has_break = true;
            }
        }
        drop(ids);

        let mut text = Vec::new();
        let mut index: HashMap<[char; KEY_CHARS], Vec<u32>> = HashMap::new();
        let mut repeated = Vec::new();
        for ((part, preceding, has_break), count) in parts {
            if let Some(c) = preceding {
                text.push(c);
            }
            if has_break {
                text.push(BREAK);
            }
            let start = text.len();
            text.extend(part.chars());
            let end = text.len();
            text.push(BREAK);
            if count > 1 && start + KEY_CHARS < end {
                repeated.push((start + KEY_CHARS..end, count));
            }
            for at in start + KEY_CHARS..end {
                let key = [text[at - 2], text[at - 1]];
                if key.iter().all(|&c| phrase_char(c)) && phrase_char(text[at]) {
                    let Ok(at) = u32::try_from(at) else { break };
                    index.entry(key).or_default().push(at);
                }
            }
        }
        index.shrink_to_fit();
        PhraseBook {
            text,
            index,
            repeated,
        }
    }

    pub fn is_empty(&self) -> bool {
        self.index.is_empty()
    }

    fn matched(&self, at: usize, tail: &[char]) -> usize {
        tail.iter()
            .rev()
            .zip(self.text[..at].iter().rev())
            .take_while(|(a, b)| a == b)
            .count()
    }

    fn occurrences(&self, at: usize) -> usize {
        let start = self.repeated.partition_point(|(range, _)| range.end <= at);
        self.repeated
            .get(start)
            .filter(|(range, _)| range.contains(&at))
            .map_or(1, |(_, count)| *count)
    }

    pub fn predict(&self, typed: &str) -> Option<String> {
        self.predict_limited(typed, MAX_GHOST_CHARS)
    }

    pub(crate) fn predict_limited(&self, typed: &str, limit: usize) -> Option<String> {
        self.predict_with_limits(typed, MIN_SEEN, MIN_GHOST_CHARS.min(limit), limit)
    }

    pub(crate) fn predict_authored(&self, typed: &str, limit: usize) -> Option<String> {
        self.predict_with_limits(typed, 1, 1, limit)
    }

    fn predict_with_limits(
        &self,
        typed: &str,
        min_seen: usize,
        min_chars: usize,
        limit: usize,
    ) -> Option<String> {
        if limit == 0 {
            return None;
        }
        let mut tail: Vec<char> = typed.chars().rev().take(MAX_MATCH_CHARS).collect();
        tail.reverse();
        let [.., a, b] = tail[..] else {
            return None;
        };
        let hits = self.index.get(&[a, b])?;
        let mut matches = [0; MAX_MATCH_CHARS + 1];
        let scored: Vec<_> = hits
            .iter()
            .map(|&p| {
                let p = p as usize;
                let len = self.matched(p, &tail);
                let count = self.occurrences(p);
                matches[len] += count;
                ((p, count), len)
            })
            .collect();
        let mut count = 0;
        let len = (KEY_CHARS..=tail.len()).rev().find(|&len| {
            count += matches[len];
            count >= min_seen
        })?;
        let starts = scored
            .into_iter()
            .filter_map(|(p, matched)| (matched >= len).then_some(p))
            .collect();
        self.extend(starts, min_seen, min_chars, limit)
    }

    fn extend(
        &self,
        mut alive: Vec<(usize, usize)>,
        min_seen: usize,
        min_chars: usize,
        limit: usize,
    ) -> Option<String> {
        let total: usize = alive.iter().map(|(_, count)| count).sum();
        let need = ((total as f32 * AGREE).ceil() as usize).max(min_seen);
        let mut out = String::new();
        for step in 0..limit {
            let mut votes: HashMap<char, usize> = HashMap::new();
            for &(p, count) in &alive {
                if let Some(&c) = self.text.get(p + step) {
                    *votes.entry(c).or_default() += count;
                }
            }
            let Some((c, n)) = votes.into_iter().max_by_key(|&(c, n)| (n, c)) else {
                break;
            };
            if n < need || !phrase_char(c) {
                break;
            }
            alive.retain(|&(p, _)| self.text.get(p + step) == Some(&c));
            out.push(c);
        }
        (out.chars().count() >= min_chars).then_some(out)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_phrase_typed_often_is_predicted() {
        let book = PhraseBook::new(&["麻煩您協助處理", "麻煩您協助處理", "麻煩您協助確認"]);
        assert_eq!(book.predict("你好，麻煩您").as_deref(), Some("協助"));
        let book = PhraseBook::new(&["麻煩您協助處理"; 3]);
        assert_eq!(book.predict("麻煩您").as_deref(), Some("協助處理"));
    }

    #[test]
    fn rare_or_split_continuations_are_not_predicted() {
        let book = PhraseBook::new(&["我們去吃飯", "我們去吃飯"]);
        assert_eq!(book.predict("我們"), None);
        let book = PhraseBook::new(&["我們去吃飯", "我們來看看", "我們走吧", "我們去玩"]);
        assert_eq!(book.predict("我們"), None);
    }

    #[test]
    fn the_longest_matching_context_decides() {
        let mut sentences = vec!["明天見面吧好嗎"; 3];
        sentences.extend(["後天見面談一下"; 3]);
        let book = PhraseBook::new(&sentences);
        assert_eq!(book.predict("後天見面").as_deref(), Some("談一下"));
        assert_eq!(book.predict("明天見面").as_deref(), Some("吧好嗎"));
        assert_eq!(book.predict("見面"), None);
    }

    #[test]
    fn continuations_stop_at_sentence_ends_and_punctuation() {
        let book = PhraseBook::new(&["謝謝你的幫忙", "謝謝你的幫忙", "謝謝你的，好"]);
        assert_eq!(book.predict("謝謝").as_deref(), Some("你的"));
        let book = PhraseBook::new(&["收到謝謝"; 3]);
        assert_eq!(book.predict("收到謝謝"), None);
    }

    #[test]
    fn short_or_empty_input_predicts_nothing() {
        let book = PhraseBook::new(&["麻煩您協助處理"; 3]);
        assert_eq!(book.predict("您"), None);
        assert_eq!(book.predict(""), None);
        assert!(PhraseBook::new::<&str>(&[]).is_empty());
    }

    #[test]
    fn newlines_inside_a_sentence_split_it_instead_of_joining() {
        let book = PhraseBook::new(&["麻煩您\n協助處理"; 3]);
        assert_eq!(book.predict("麻煩您"), None);
        let book = PhraseBook::new(&["麻煩您協助處理"; 3]);
        assert_eq!(book.predict("麻煩您").as_deref(), Some("協助處理"));
    }

    #[test]
    fn repeated_parts_match_expanded_votes_and_line_boundaries() {
        let sentences = [
            "",
            "甲\n我們走出去",
            "乙\n我們去吃飯",
            "甲\n我們走出去",
            "乙\n我們去吃飯",
            "甲\n我們走出去",
            "乙\n我們去吃飯",
            "我們走出去",
            "我們走出去",
            "我們走出去",
        ];
        let book = PhraseBook::new(&sentences);
        let mut expanded = PhraseBook::default();
        for sentence in sentences {
            expanded.text.extend(sentence.chars());
            expanded.text.push(BREAK);
        }
        for at in KEY_CHARS..expanded.text.len() {
            let key = [expanded.text[at - 2], expanded.text[at - 1]];
            if key.iter().all(|&c| phrase_char(c)) && phrase_char(expanded.text[at]) {
                expanded.index.entry(key).or_default().push(at as u32);
            }
        }
        assert!(book.index[&['我', '們']].len() < expanded.index[&['我', '們']].len());
        for at in 0..expanded.text.len() {
            for start in at.saturating_sub(MAX_MATCH_CHARS)..at {
                let context: String = expanded.text[start..at].iter().collect();
                assert_eq!(
                    book.predict(&context),
                    expanded.predict(&context),
                    "{context:?}"
                );
                assert_eq!(
                    book.predict_authored(&context, MAX_GHOST_CHARS),
                    expanded.predict_authored(&context, MAX_GHOST_CHARS),
                    "{context:?}"
                );
            }
        }
        assert_eq!(book.predict("甲\n我們").as_deref(), Some("走出去"));
        assert_eq!(book.predict("乙\n我們").as_deref(), Some("去吃飯"));
        assert_eq!(book.predict("我們"), None);
    }
}
