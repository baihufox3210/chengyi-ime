use crate::lexicon::{Completion, Entry, Lexicon, is_han};
use crate::syllable::Syllable;
use rustc_hash::{FxHashMap, FxHashSet};

const MAX_SPELLING: usize = 4;
// Only exact, fully typed syllables qualify. A rare homophone with a
// fuzzy tone should not set an arbitrarily high cost for a repeated name.
const REPEAT_COST_CAP: f32 = 15.0;
const REPEAT_BONUS: f32 = 3.0;
const PAIR_BONUS: f32 = 2.0;
const OTHER_PRONOUN_COST: f32 = 1.0;
const TOPIC_BONUS: f32 = 3.0;
const PRONOUNS: [&str; 2] = ["他她牠祂它", "你妳"];
const TAI: (char, char) = ('台', '臺');
const ACCEPTED_VARIANTS: [(char, char); 6] = [
    TAI,
    ('份', '分'),
    ('佈', '布'),
    ('周', '週'),
    ('煙', '菸'),
    ('劃', '畫'),
];

#[derive(Debug, Default)]
pub struct Recent {
    text: String,
    chars: FxHashSet<char>,
    pairs: FxHashSet<(char, char)>,
    variants: FxHashMap<String, String>,
    writes_tai: bool,
    singular_it: bool,
    reservation_context: bool,
    mail_context: bool,
    // Only the current field supplies these short exact-tone spellings.
    spellings: FxHashMap<[u32; 3], [char; 3]>,
}

fn han_runs(text: &str) -> impl Iterator<Item = Vec<char>> {
    text.split(|c| !is_han(c))
        .filter(|run| !run.is_empty())
        .map(|run| run.chars().collect())
}

fn accepted(variant: &str, standard: &str) -> bool {
    variant.chars().count() == standard.chars().count()
        && variant
            .chars()
            .zip(standard.chars())
            .all(|pair| pair.0 == pair.1 || ACCEPTED_VARIANTS.contains(&pair))
}

impl Recent {
    pub fn new(text: &str, lex: &dyn Lexicon) -> Self {
        let runs: Vec<Vec<char>> = han_runs(text).collect();
        let recent_clause = text
            .trim_end_matches(['。', '！', '？', '\n'])
            .rsplit(['。', '！', '？', '\n'])
            .next()
            .unwrap_or_default();
        let mut recent = Recent {
            text: text.to_owned(),
            // A plural reference alone ("它們") is weak evidence for a new singular subject.
            singular_it: text.split('它').skip(1).any(|rest| !rest.starts_with('們')),
            reservation_context: ["餐廳", "餐館", "吃晚餐", "吃午餐", "幾人用餐"]
                .iter()
                .any(|word| recent_clause.contains(word))
                && !["手機", "地址", "導航", "地圖", "在哪裡"]
                    .iter()
                    .any(|word| recent_clause.contains(word)),
            mail_context: ["郵局", "郵件", "收件人", "寄出", "郵寄", "寄包裹"]
                .iter()
                .any(|word| recent_clause.contains(word))
                && !["記住", "記錄", "備忘", "筆記"]
                    .iter()
                    .any(|word| recent_clause.contains(word)),
            chars: runs.iter().flatten().copied().collect(),
            pairs: runs
                .iter()
                .flat_map(|run| run.windows(2).map(|p| (p[0], p[1])))
                .collect(),
            ..Recent::default()
        };
        for run in &runs {
            // A name can be absent from the dictionary or split between words.
            // Keep the most recent spelling, without crossing punctuation.
            for (i, pair) in run.windows(2).enumerate() {
                let (Some(a), Some(b)) =
                    (lex.primary_reading(pair[0]), lex.primary_reading(pair[1]))
                else {
                    continue;
                };
                let key = [a.pack(), b.pack(), 0];
                recent.spellings.insert(key, [pair[0], pair[1], '\0']);
                if let Some(&ch) = run.get(i + 2)
                    && let Some(c) = lex.primary_reading(ch)
                {
                    recent
                        .spellings
                        .insert([key[0], key[1], c.pack()], [pair[0], pair[1], ch]);
                }
            }
            for end in 2..=run.len() {
                for start in end.saturating_sub(MAX_SPELLING)..end - 1 {
                    recent.note_spelling(run[start..end].iter().collect(), lex);
                }
            }
        }
        recent
    }

    fn note_spelling(&mut self, word: String, lex: &dyn Lexicon) {
        if let Some(standard) = lex.preferred_spelling(&word) {
            if accepted(&word, standard) {
                self.writes_tai |= word.contains(TAI.0);
                self.variants.insert(word, standard.to_owned());
            }
        } else if lex.is_preferred_spelling(&word) {
            self.writes_tai &= !word.contains(TAI.1);
            self.variants.retain(|_, standard| *standard != word);
        }
    }

    fn standard_of(&self, word: &str) -> Option<String> {
        if self.writes_tai && word.contains(TAI.0) && word.chars().nth(1).is_some() {
            return Some(word.replace(TAI.0, TAI.1.encode_utf8(&mut [0; 4])));
        }
        self.variants
            .get(word)
            .filter(|standard| !standard.contains(TAI.1))
            .cloned()
    }

    pub fn text(&self) -> &str {
        &self.text
    }

    pub fn over<'a>(&'a self, base: &'a dyn Lexicon) -> RecentLexicon<'a> {
        RecentLexicon { base, recent: self }
    }

    fn unused_siblings(&self, pronoun: char) -> impl Iterator<Item = char> {
        PRONOUNS
            .iter()
            .filter(move |group| group.contains(pronoun))
            .flat_map(|group| group.chars())
            .filter(|p| !self.chars.contains(p))
    }

    fn sibling_words(&self, word: &str) -> Vec<String> {
        let mut rest = word.chars();
        match rest.next() {
            Some('它') if !self.singular_it && !rest.as_str().starts_with('們') => Vec::new(),
            Some(c) if self.chars.contains(&c) => self
                .unused_siblings(c)
                .map(|p| format!("{p}{}", rest.as_str()))
                .collect(),
            _ => Vec::new(),
        }
    }
}

pub struct RecentLexicon<'a> {
    base: &'a dyn Lexicon,
    recent: &'a Recent,
}

impl RecentLexicon<'_> {
    fn repeated(&self, syls: &[Syllable]) -> Option<&[char]> {
        let key = match syls {
            [a, b] => [a.pack(), b.pack(), 0],
            [a, b, c] => [a.pack(), b.pack(), c.pack()],
            _ => return None,
        };
        self.recent.spellings.get(&key).map(|cs| &cs[..syls.len()])
    }

    fn keep_spelling(&self, entries: &mut [Entry]) {
        for i in 0..entries.len() {
            let Some(standard) = self.recent.standard_of(&entries[i].text) else {
                continue;
            };
            if let Some(j) = entries.iter().position(|e| e.text == standard)
                && entries[j].cost < entries[i].cost
            {
                let cost = entries[i].cost;
                entries[i].cost = entries[j].cost;
                entries[j].cost = cost;
            }
        }
    }

    fn prefer_used_pronouns(&self, entries: &mut [Entry]) {
        for i in 0..entries.len() {
            for word in self.recent.sibling_words(&entries[i].text) {
                if let Some(j) = entries.iter().position(|e| e.text == word) {
                    let best = entries[i].cost.min(entries[j].cost);
                    entries[i].cost = best;
                    entries[j].cost = entries[j].cost.max(best + OTHER_PRONOUN_COST);
                }
            }
        }
    }

    fn pair_bonus(&self, prev: &str, next: &str) -> f32 {
        match (prev.chars().next_back(), next.chars().next()) {
            (Some(a), Some(b)) if self.recent.pairs.contains(&(a, b)) => PAIR_BONUS,
            _ => 0.0,
        }
    }
}

impl Lexicon for RecentLexicon<'_> {
    fn lookup(&self, syls: &[Syllable]) -> Vec<Entry> {
        let mut entries = self.base.lookup(syls);
        if self.recent.chars.is_empty() {
            return entries;
        }
        if let Some(chars) = self.repeated(syls)
            && !entries
                .first()
                .is_some_and(|e| self.base.is_user_word(&e.text, syls))
        {
            let text: String = chars.iter().collect();
            if self.preferred_spelling(&text).is_none() {
                let cost = entries.first().map_or(REPEAT_COST_CAP, |top| {
                    (top.cost - REPEAT_BONUS).clamp(0.0, REPEAT_COST_CAP)
                });
                if let Some(found) = entries.iter_mut().find(|e| e.text == text) {
                    found.cost = found.cost.min(cost);
                } else {
                    entries.push(Entry { text, cost });
                }
            }
        }
        self.keep_spelling(&mut entries);
        self.prefer_used_pronouns(&mut entries);
        for (use_topic, preferred, rival) in [
            (self.recent.reservation_context, "訂位", "定位"),
            (self.recent.mail_context, "寄", "記"),
        ] {
            if use_topic
                && self.base.reads_as_typed(preferred, syls)
                && let Some(alternative) = entries.iter().find(|e| e.text == rival).map(|e| e.cost)
                && let Some(entry) = entries.iter_mut().find(|e| e.text == preferred)
            {
                entry.cost = entry.cost.min((alternative - TOPIC_BONUS).max(0.0));
            }
        }
        entries.sort_by(|a, b| a.cost.total_cmp(&b.cost).then_with(|| a.text.cmp(&b.text)));
        entries
    }

    fn max_word_len(&self) -> usize {
        self.base
            .max_word_len()
            .max(if self.recent.spellings.is_empty() {
                0
            } else {
                3
            })
    }

    fn has_prefix(&self, syls: &[Syllable]) -> bool {
        self.base.has_prefix(syls) || self.repeated(syls).is_some()
    }

    fn primary_reading(&self, ch: char) -> Option<Syllable> {
        self.base.primary_reading(ch)
    }

    fn is_common_syllable(&self, syl: &Syllable) -> bool {
        self.base.is_common_syllable(syl)
    }

    fn bigram(&self, prev: &str, next: &str) -> f32 {
        let next_twins = self.recent.standard_of(next).into_iter();
        let shared = next_twins
            .chain(self.recent.sibling_words(next))
            .map(|twin| self.base.bigram(prev, &twin));
        let prev_twins = self.recent.sibling_words(prev).into_iter();
        let shared = shared.chain(prev_twins.map(|twin| self.base.bigram(&twin, next)));
        shared.fold(self.base.bigram(prev, next), f32::max) + self.pair_bonus(prev, next)
    }

    fn bigram_cap(&self, prev: &str) -> Option<f32> {
        let twins = self.recent.sibling_words(prev).into_iter();
        let cap = twins
            .filter_map(|twin| self.base.bigram_cap(&twin))
            .chain(self.base.bigram_cap(prev))
            .reduce(f32::max);
        if self.recent.pairs.is_empty() {
            return cap;
        }
        Some(cap.unwrap_or(0.0) + PAIR_BONUS)
    }

    fn backoff(&self, prev: &str) -> f32 {
        self.base.backoff(prev)
    }

    fn completions(&self, typed: &[Syllable], before: &str, n: usize) -> Vec<Completion> {
        self.base.completions(typed, before, n)
    }

    fn reads_as_typed(&self, text: &str, typed: &[Syllable]) -> bool {
        self.base.reads_as_typed(text, typed)
            || self
                .repeated(typed)
                .is_some_and(|cs| text.chars().eq(cs.iter().copied()))
    }

    fn preferred_spelling(&self, text: &str) -> Option<&str> {
        self.base
            .preferred_spelling(text)
            .filter(|&standard| self.recent.standard_of(text).as_deref() != Some(standard))
    }

    fn is_preferred_spelling(&self, text: &str) -> bool {
        self.base.is_preferred_spelling(text)
    }

    fn is_user_word(&self, text: &str, typed: &[Syllable]) -> bool {
        self.base.is_user_word(text, typed)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::lexicon::MemLexicon;

    const LEX: &str = "#! prefer-spelling 台灣 臺灣
#! prefer-spelling 按步就班 按部就班
#! prefer-spelling 身份 身分
#! prefer-spelling 恰如其份 恰如其分
臺灣\tㄊㄞˊ ㄨㄢ\t90
台灣\tㄊㄞˊ ㄨㄢ\t10
臺南\tㄊㄞˊ ㄋㄢˊ\t90
台南\tㄊㄞˊ ㄋㄢˊ\t10
按部就班\tㄢˋ ㄅㄨˋ ㄐㄧㄡˋ ㄅㄢ\t90
按步就班\tㄢˋ ㄅㄨˋ ㄐㄧㄡˋ ㄅㄢ\t10
身分\tㄕㄣ ㄈㄣˋ\t90
身份\tㄕㄣ ㄈㄣˋ\t10
恰如其分\tㄑㄧㄚˋ ㄖㄨˊ ㄑㄧˊ ㄈㄣˋ\t90
恰如其份\tㄑㄧㄚˋ ㄖㄨˊ ㄑㄧˊ ㄈㄣˋ\t10
他\tㄊㄚ\t90
她\tㄊㄚ\t30
它\tㄊㄚ\t20
他們\tㄊㄚ ㄇㄣ˙\t90
她們\tㄊㄚ ㄇㄣ˙\t30
";

    fn first(context: &str, zhuyin: &str) -> String {
        let base = MemLexicon::from_tsv(LEX).unwrap();
        let recent = Recent::new(context, &base);
        let syls: Vec<Syllable> = zhuyin
            .split(' ')
            .map(|s| {
                let y = Syllable::parse(s).unwrap();
                y.with_tone(y.tone.unwrap_or(crate::syllable::Tone::T1))
            })
            .collect();
        recent.over(&base).lookup(&syls)[0].text.clone()
    }

    #[test]
    fn a_pronoun_used_before_is_preferred() {
        assert_eq!(first("", "ㄊㄚ"), "他");
        assert_eq!(first("她出生的日期，", "ㄊㄚ"), "她");
        assert_eq!(first("她出生的日期，", "ㄊㄚ ㄇㄣ˙"), "她們");
        assert_eq!(first("他和她", "ㄊㄚ"), "他");
        assert_eq!(first("它們之間", "ㄊㄚ"), "他");
        assert_eq!(first("我找到它了", "ㄊㄚ"), "它");
    }

    #[test]
    fn the_latest_spelling_of_a_word_is_kept() {
        assert_eq!(first("", "ㄊㄞˊ ㄨㄢ"), "臺灣");
        assert_eq!(first("我住台灣", "ㄊㄞˊ ㄨㄢ"), "台灣");
        assert_eq!(first("我住台灣", "ㄊㄞˊ ㄋㄢˊ"), "台南");
        assert_eq!(first("台灣就是臺灣", "ㄊㄞˊ ㄋㄢˊ"), "臺南");
        assert_eq!(first("臺灣就是台灣", "ㄊㄞˊ ㄋㄢˊ"), "台南");
    }

    #[test]
    fn an_accepted_variant_is_kept_for_the_same_word_only() {
        assert_eq!(first("", "ㄕㄣ ㄈㄣˋ"), "身分");
        assert_eq!(first("他的身份", "ㄕㄣ ㄈㄣˋ"), "身份");
        assert_eq!(first("他的身份就是身分", "ㄕㄣ ㄈㄣˋ"), "身分");
        assert_eq!(first("他的身份", "ㄑㄧㄚˋ ㄖㄨˊ ㄑㄧˊ ㄈㄣˋ"), "恰如其分");
    }

    #[test]
    fn a_misspelling_before_the_cursor_is_not_repeated() {
        let zhuyin = "ㄢˋ ㄅㄨˋ ㄐㄧㄡˋ ㄅㄢ";
        assert_eq!(first("凡事按步就班，", zhuyin), "按部就班");
        assert_eq!(first("去散步，", zhuyin), "按部就班");
    }

    #[test]
    fn a_used_spelling_is_no_longer_replaced() {
        let base = MemLexicon::from_tsv(LEX).unwrap();
        let used = Recent::new("我住台灣，按步就班", &base);
        assert_eq!(used.over(&base).preferred_spelling("台灣"), None);
        assert_eq!(
            used.over(&base).preferred_spelling("按步就班"),
            Some("按部就班")
        );
        let unused = Recent::new("我住這裡", &base);
        assert_eq!(unused.over(&base).preferred_spelling("台灣"), Some("臺灣"));
    }

    #[test]
    fn a_used_pronoun_inherits_the_word_pairs_of_its_siblings() {
        let pair = |a: &str, b: &str| (a.to_string(), b.to_string());
        let base = MemLexicon::from_tsv(LEX)
            .unwrap()
            .with_bigrams([(pair("他", "說"), 3.0), (pair("問", "他"), 2.0)].into());
        let recent = Recent::new("她來了", &base);
        let lex = recent.over(&base);
        assert_eq!(lex.bigram("她", "說"), 3.0);
        assert_eq!(lex.bigram("問", "她"), 2.0);
        assert!(lex.bigram_cap("她").unwrap() >= 3.0);
        assert_eq!(Recent::default().over(&base).bigram("她", "說"), 0.0);
    }

    #[test]
    fn only_adjacent_characters_form_a_pair() {
        let base = MemLexicon::from_tsv(LEX).unwrap();
        let recent = Recent::new("楊洋，林默", &base);
        let lex = recent.over(&base);
        assert_eq!(lex.bigram("楊", "洋"), PAIR_BONUS);
        assert_eq!(lex.bigram("洋", "林"), 0.0);
        assert!(lex.bigram_cap("楊").unwrap() >= lex.bigram("楊", "洋"));
    }

    #[test]
    fn recent_names_require_exact_contiguous_readings() {
        let base =
            MemLexicon::from_tsv("采\tㄘㄞˇ\t1\n青\tㄑㄧㄥ\t1\n採青\tㄘㄞˇ ㄑㄧㄥ\t90\n").unwrap();
        let mut typed = base.readings("采青").unwrap();
        let recent = Recent::new("我問采青", &base);
        let lex = recent.over(&base);
        assert_eq!(lex.lookup(&typed)[0].text, "采青");
        assert_eq!(
            Recent::new("采，青", &base).over(&base).lookup(&typed)[0].text,
            "採青"
        );
        typed[0].tone = None;
        assert!(lex.lookup(&typed).iter().all(|e| e.text != "采青"));
    }

    #[test]
    fn recent_text_does_not_promote_nonstandard_spellings() {
        let base = MemLexicon::from_tsv("#! prefer-spelling 家俱 家具\n家\tㄐㄧㄚ\t1\n俱\tㄐㄩˋ\t1\n家具\tㄐㄧㄚ ㄐㄩˋ\t20\n家俱\tㄐㄧㄚ ㄐㄩˋ\t1\n").unwrap();
        let typed = base.readings("家俱").unwrap();
        assert_eq!(
            Recent::new("家俱", &base).over(&base).lookup(&typed)[0].text,
            "家具"
        );
    }

    #[test]
    fn no_context_leaves_the_lexicon_as_it_was() {
        let base = MemLexicon::from_tsv(LEX).unwrap();
        let recent = Recent::default();
        let syls = [Syllable::parse("ㄊㄚ")
            .unwrap()
            .with_tone(crate::syllable::Tone::T1)];
        assert_eq!(recent.over(&base).lookup(&syls), base.lookup(&syls));
        assert_eq!(recent.over(&base).bigram_cap("他"), base.bigram_cap("他"));
    }
}
