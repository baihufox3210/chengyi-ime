use std::collections::{HashMap, HashSet};
use std::sync::OnceLock;

use crate::lexicon::EnglishLexicon;

const RULES: &str = include_str!("../../../data/en/rules.txt");
const TERMS: &str = include_str!("../../../data/en/terms.txt");
const EXTRA: &str = include_str!("../../../data/en/extra.txt");

struct Terms {
    /// Lowercase spelling to the usual one, such as `iphone` to `iPhone`.
    spelling: HashMap<String, &'static str>,
    /// Names from the word list that must not turn into another word.
    names: HashSet<&'static str>,
}

fn terms() -> &'static Terms {
    static TERMS_CELL: OnceLock<Terms> = OnceLock::new();
    TERMS_CELL.get_or_init(|| {
        let lines = |src: &'static str| src.lines().filter(|l| !l.starts_with('#'));
        Terms {
            spelling: lines(TERMS)
                .flat_map(str::split_whitespace)
                .map(|w| (w.to_lowercase(), w))
                .collect(),
            names: lines(EXTRA)
                .skip_while(|l| l.trim() != "[names]")
                .skip(1)
                .take_while(|l| !l.starts_with('['))
                .flat_map(str::split_whitespace)
                .collect(),
        }
    })
}

/// Names written more than one way, such as Adobe Illustrator's `Ai` beside `AI`.
const ALSO_SPELLED: &[(&str, &[&str])] = &[("ai", &["AI", "Ai"])];

/// Other ways to write a known name, for the candidate list.
pub fn other_spellings(word: &str) -> Vec<String> {
    let lower = word.to_lowercase();
    let Some(&usual) = terms().spelling.get(&lower) else {
        return Vec::new();
    };
    let also = ALSO_SPELLED
        .iter()
        .find(|(name, _)| *name == lower)
        .map_or(&[][..], |(_, spellings)| spellings);
    // A name typed some other way, such as `GITHUB`, was meant that way.
    if word != usual && word != lower && !also.contains(&word) {
        return Vec::new();
    }
    let mut out: Vec<String> = Vec::new();
    for s in [usual, lower.as_str()].iter().chain(also) {
        if *s != word && !out.iter().any(|o| o == s) {
            out.push((*s).to_string());
        }
    }
    out
}

/// The usual spelling of a known name typed all in lowercase.
pub fn spelling(word: &str) -> Option<&'static str> {
    terms()
        .spelling
        .get(word)
        .copied()
        .filter(|&usual| usual != word)
}

pub fn is_term(word: &str) -> bool {
    terms().spelling.contains_key(word)
}

/// The word meant by a typo that has only one likely reading: two neighboring
/// letters swapped, or a letter doubled or left single. Short strings are too
/// often real words or names, so they are held to more.
pub fn typo_fix(word: &str, en: &EnglishLexicon) -> Option<String> {
    // Three letters: only swapped function words, such as `teh`.
    const SHORT: usize = 3;
    // From here on doubled letters count, and a name can be the word meant.
    const LONG: usize = 5;
    if word.len() < SHORT || !word.bytes().all(|b| b.is_ascii_lowercase()) || is_name(word) {
        return None;
    }
    let long = word.len() >= LONG;
    let mut found = en
        .corrections(word, usize::MAX)
        .into_iter()
        .filter(|meant| {
            swaps_neighbours(word, meant) || long && without_doubles(word) == without_doubles(meant)
        });
    let best = found.next()?;
    let freq = |w: &str| en.freq(w).unwrap_or(0.0);
    let clear = found
        .next()
        .is_none_or(|next| freq(&best) >= 4.0 * freq(&next));
    // The word list holds common typos too, far rarer than what was meant.
    let rare = freq(&best) >= 1000.0 * freq(word);
    let likely = match word.len() {
        SHORT => rules().function.contains(&best),
        LONG.. => en.is_common(&best) || is_term(&best),
        _ => en.is_common(&best) && !is_term(&best),
    };
    (clear && rare && likely).then_some(best)
}

fn swaps_neighbours(a: &str, b: &str) -> bool {
    let (a, b) = (a.as_bytes(), b.as_bytes());
    let differing: Vec<usize> = (0..a.len().min(b.len()))
        .filter(|&i| a[i] != b[i])
        .collect();
    a.len() == b.len()
        && matches!(differing[..], [i, j] if j == i + 1 && a[i] == b[j] && a[j] == b[i])
}

fn is_name(lower: &str) -> bool {
    let terms = terms();
    terms.spelling.contains_key(lower) || terms.names.contains(lower)
}

#[derive(Default)]
struct Rules {
    groups: Vec<Vec<String>>,
    function: HashSet<String>,
    capitalized: HashSet<String>,
}

impl Rules {
    fn parse(src: &str) -> Self {
        let mut rules = Rules::default();
        let mut section = "";
        for line in src.lines().map(str::trim) {
            if line.is_empty() || line.starts_with('#') {
                continue;
            }
            if let Some(name) = line.strip_prefix('[').and_then(|l| l.strip_suffix(']')) {
                section = name;
                continue;
            }
            let words = line.split_whitespace().map(str::to_string);
            match section {
                "forms" | "confusable" => rules.groups.push(words.collect()),
                "function" => rules.function.extend(words),
                "capitalized" => rules.capitalized.extend(words),
                _ => {}
            }
        }
        rules
    }
}

fn rules() -> &'static Rules {
    static RULES_CELL: OnceLock<Rules> = OnceLock::new();
    RULES_CELL.get_or_init(|| Rules::parse(RULES))
}

const MIN_STEM: usize = 3;
const LONG_WORD: usize = 8;

const VOWELS: &str = "aeiou";

fn is_vowel(c: char) -> bool {
    VOWELS.contains(c)
}

fn doubles(stem: &str) -> bool {
    let c: Vec<char> = stem.chars().collect();
    matches!(c.as_slice(), [.., a, b, d] if !is_vowel(*a) && is_vowel(*b) && !is_vowel(*d) && !"wxy".contains(*d))
}

fn lemmas(w: &str) -> Vec<String> {
    let mut out = vec![w.to_string()];
    let strip = |suf: &str| w.strip_suffix(suf).filter(|s| s.len() >= MIN_STEM - 1);
    for suf in ["s", "es", "ed", "d", "ing", "er", "est", "ly"] {
        out.extend(strip(suf).map(str::to_string));
    }
    for suf in ["ies", "ied", "ier", "iest", "ily"] {
        out.extend(strip(suf).map(|s| format!("{s}y")));
    }
    for suf in ["ed", "ing", "er", "est"] {
        let Some(stem) = strip(suf) else { continue };
        out.push(format!("{stem}e"));
        let c: Vec<char> = stem.chars().collect();
        if let [.., a, b] = c.as_slice()
            && a == b
        {
            out.push(c[..c.len() - 1].iter().collect());
        }
    }
    out
}

fn inflect(lemma: &str) -> Vec<String> {
    let mut out = Vec::new();
    for suf in ["s", "es", "ed", "ing", "er", "est", "ly"] {
        out.push(format!("{lemma}{suf}"));
    }
    if let Some(stem) = lemma.strip_suffix('e') {
        for suf in ["d", "r", "st"] {
            out.push(format!("{lemma}{suf}"));
        }
        out.push(format!("{stem}ing"));
    }
    if let Some(stem) = lemma.strip_suffix('y')
        && stem.chars().last().is_some_and(|c| !is_vowel(c))
    {
        for suf in ["ies", "ied", "ier", "iest", "ily"] {
            out.push(format!("{stem}{suf}"));
        }
    }
    if doubles(lemma) {
        let last = lemma.chars().last().unwrap_or_default();
        for suf in ["ed", "ing", "er", "est"] {
            out.push(format!("{lemma}{last}{suf}"));
        }
    }
    out
}

fn groups(w: &str) -> impl Iterator<Item = &'static str> + '_ {
    rules()
        .groups
        .iter()
        .filter(move |g| g.iter().any(|x| x == w))
        .flat_map(|g| g.iter().map(String::as_str))
}

pub fn forms(word: &str, en: &EnglishLexicon) -> Vec<String> {
    let w = word.to_lowercase();
    let mut out: Vec<String> = groups(&w).map(str::to_string).collect();
    let function = &rules().function;
    let inflectable = !function.contains(&w);
    let candidates = if inflectable { lemmas(&w) } else { Vec::new() };
    for lemma in candidates
        .into_iter()
        .filter(|l| l.len() >= MIN_STEM && !function.contains(l) && en.contains(l))
    {
        out.extend(groups(&lemma).map(str::to_string));
        out.push(lemma.clone());
        out.extend(inflect(&lemma));
    }
    let mut seen = std::collections::HashSet::new();
    out.retain(|c| *c != w && en.contains(c) && seen.insert(c.clone()));
    out.sort_by(|a, b| {
        let fa = en.freq(a).unwrap_or(0.0);
        let fb = en.freq(b).unwrap_or(0.0);
        fb.total_cmp(&fa).then_with(|| a.cmp(b))
    });
    out
}

pub fn match_case(template: &str, word: &str) -> String {
    let mut t = template.chars();
    let first_upper = t.next().is_some_and(char::is_uppercase);
    let rest_upper = template.chars().count() > 1 && t.all(|c| !c.is_lowercase());
    if first_upper && rest_upper {
        word.to_uppercase()
    } else if first_upper {
        capitalize(word)
    } else {
        word.to_string()
    }
}

pub fn capitalize(word: &str) -> String {
    let mut c = word.chars();
    c.next()
        .map(|f| f.to_uppercase().chain(c).collect())
        .unwrap_or_default()
}

const SENTENCE_END: &[char] = &['.', '!', '?', '。', '！', '？'];

pub fn auto_case(word: &str, before: &str) -> Option<String> {
    if !word.starts_with(|c: char| c.is_ascii_lowercase()) {
        return None;
    }
    let tail = before.trim_end();
    let sentence_start = tail.ends_with(SENTENCE_END) && tail.len() < before.len()
        || tail.ends_with(['。', '！', '？']);
    (rules().capitalized.contains(word) || sentence_start).then(|| capitalize(word))
}

fn swaps_two_letters(a: &str, b: &str) -> bool {
    let differing: Vec<(char, char)> = a.chars().zip(b.chars()).filter(|(x, y)| x != y).collect();
    a.len() == b.len() && matches!(differing[..], [(p, q), (r, s)] if p == s && q == r)
}

fn without_doubles(word: &str) -> Vec<char> {
    let mut letters: Vec<char> = word.chars().collect();
    letters.dedup();
    letters
}

fn clearly_misspelled(typed: &str, meant: &str) -> bool {
    typed.len() >= LONG_WORD
        || swaps_two_letters(typed, meant)
        || without_doubles(typed) == without_doubles(meant)
}

pub fn contextual(word: &str, en: &EnglishLexicon, n: usize) -> Vec<String> {
    let w = word.to_lowercase();
    let mut out = Vec::new();
    if is_name(&w) {
        return out;
    }
    if w == word && w.len() >= MIN_STEM && !en.contains(&w) {
        out.extend(en.corrections(&w, usize::MAX));
        out.retain(|meant| clearly_misspelled(&w, meant));
        out.truncate(n);
    }
    for f in forms(&w, en) {
        if !out.contains(&f) {
            out.push(f);
        }
    }
    out.truncate(n);
    out.into_iter()
        .map(|c| match spelling(&c).filter(|_| w == word) {
            Some(usual) => usual.to_string(),
            None => match_case(word, &c),
        })
        .collect()
}

/// The rest of the word being typed, when the dictionary clearly favors one.
pub fn completion(word: &str, en: &EnglishLexicon) -> Option<String> {
    const MIN_TYPED: usize = 3;
    const MIN_ADDED: usize = 2;
    if word.len() < MIN_TYPED || !word.bytes().all(|b| b.is_ascii_alphabetic()) {
        return None;
    }
    let w = word.to_ascii_lowercase();
    // A finished word gets no hint, so Tab keeps switching its language.
    if en.contains(&w) {
        return None;
    }
    let mut found = en.completions(&w, 2).into_iter();
    let best = found.next()?;
    let freq = |w: &str| en.freq(w).unwrap_or(0.0);
    let rival = found.next().map_or(0.0, |next| freq(&next));
    if best.len() < w.len() + MIN_ADDED || freq(&best) < 2.0 * rival {
        return None;
    }
    let rest = &best[w.len()..];
    let shouting = !word.bytes().any(|b| b.is_ascii_lowercase());
    Some(if shouting {
        rest.to_uppercase()
    } else {
        rest.to_string()
    })
}

pub fn alternatives(word: &str, en: &EnglishLexicon, n: usize) -> Vec<String> {
    let w = word.to_lowercase();
    let (first, second) = if en.contains(&w) {
        (forms(&w, en), en.corrections(&w, n))
    } else {
        (en.corrections(&w, n), forms(&w, en))
    };
    let mut out: Vec<String> = Vec::new();
    for c in first.into_iter().chain(second).chain(en.completions(&w, n)) {
        if !out.contains(&c) {
            out.push(c);
        }
    }
    out.retain(|c| *c != w);
    out.truncate(n);
    out.into_iter().map(|c| match_case(word, &c)).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn en() -> EnglishLexicon {
        EnglishLexicon::from_list(
            "go\t90\ngoes\t30\nwent\t60\ngone\t20\ngoing\t70\nthe\t100\nthey\t50\n\
             their\t40\nthere\t45\nthey're\t10\nwalk\t30\nwalks\t10\nwalked\t20\n\
             walking\t15\nstop\t30\nstopped\t20\nstopping\t10\nstops\t5\nmake\t50\n\
             making\t30\nmade\t40\ntry\t40\ntried\t20\ntries\t10\nhello\t30\nhelp\t50\n\
             tea\t5\nhappy\t40\nhappier\t10\nhappily\t5\n",
        )
        .unwrap()
    }

    #[test]
    fn rules_file_has_every_section() {
        let r = Rules::parse(RULES);
        assert!(r.groups.len() > 100);
        assert!(r.function.contains("the") && r.function.contains("she"));
        assert!(r.capitalized.contains("i") && r.capitalized.contains("i'm"));
        let all = r
            .groups
            .iter()
            .flatten()
            .chain(&r.function)
            .chain(&r.capitalized);
        for w in all {
            assert_eq!(*w, w.to_lowercase(), "規則檔應全部小寫：{w}");
        }
        assert!(r.groups.iter().all(|g| g.len() >= 2));
    }

    #[test]
    fn parse_skips_comments_blank_lines_and_unknown_sections() {
        let r = Rules::parse("# c\n\n[forms]\ngo went\n[other]\nx y\n[function]\nthe a\n");
        assert_eq!(r.groups, [["go", "went"]]);
        assert_eq!(r.function.len(), 2);
        assert!(r.capitalized.is_empty());
    }

    #[test]
    fn irregular_forms_come_from_the_table() {
        assert_eq!(forms("went", &en()), ["go", "going", "goes", "gone"]);
    }

    #[test]
    fn regular_forms_are_generated_and_filtered_by_the_dictionary() {
        assert_eq!(forms("walked", &en()), ["walk", "walking", "walks"]);
        assert_eq!(forms("stopping", &en()), ["stop", "stopped", "stops"]);
        assert_eq!(forms("tried", &en()), ["try", "tries"]);
        assert_eq!(forms("happy", &en()), ["happier", "happily"]);
    }

    #[test]
    fn function_words_and_short_words_are_not_inflected() {
        let en = EnglishLexicon::from_list(
            "she\t50\nshed\t9\nshes\t3\ni\t90\nied\t2\nto\t80\ntoes\t2\ntoo\t20\n",
        )
        .unwrap();
        assert!(forms("she", &en).is_empty());
        assert!(forms("i", &en).is_empty());
        assert_eq!(forms("to", &en), ["too"]);
    }

    #[test]
    fn confusable_words_are_offered() {
        assert_eq!(forms("there", &en()), ["their", "they're"]);
    }

    #[test]
    fn alternatives_put_forms_before_corrections_and_completions() {
        let alts = alternatives("teh", &en(), 9);
        assert_eq!(alts, ["the", "tea"]);
        let alts = alternatives("hel", &en(), 9);
        assert_eq!(alts, ["help", "hello"]);
        assert_eq!(alternatives("go", &en(), 2), ["going", "went"]);
    }

    #[test]
    fn misspelled_words_put_corrections_first() {
        let en = EnglishLexicon::from_list("program\t50\nprograms\t20\nprogramming\t30\n").unwrap();
        assert_eq!(alternatives("programing", &en, 9)[0], "programming");
    }

    #[test]
    fn alternatives_follow_the_typed_case() {
        assert_eq!(alternatives("Teh", &en(), 1), ["The"]);
        assert_eq!(alternatives("TEH", &en(), 1), ["THE"]);
    }

    #[test]
    fn auto_case_capitalizes_the_pronoun_and_sentence_starts() {
        assert_eq!(auto_case("i", "").as_deref(), Some("I"));
        assert_eq!(auto_case("i'm", "so ").as_deref(), Some("I'm"));
        assert_eq!(auto_case("next", "Done. ").as_deref(), Some("Next"));
        assert_eq!(auto_case("next", "你好。").as_deref(), Some("Next"));
        assert_eq!(auto_case("next", "v1.2").as_deref(), None);
        assert_eq!(auto_case("next", "").as_deref(), None);
        assert_eq!(auto_case("next", "and ").as_deref(), None);
        assert_eq!(auto_case("HTTP", "Done. ").as_deref(), None);
    }

    #[test]
    fn contextual_variants_skip_corrections_for_known_and_proper_words() {
        let en = en();
        assert_eq!(contextual("teh", &en, 3), ["the"]);
        assert!(contextual("Teh", &en, 3).is_empty());
        assert_eq!(contextual("went", &en, 2), ["go", "going"]);
        assert_eq!(contextual("there", &en, 3), ["their", "they're"]);
    }

    #[test]
    fn unlisted_words_are_only_corrected_when_clearly_misspelled() {
        let en = EnglishLexicon::from_list(
            "email\t90\ngit\t80\nhello\t70\ncurl\t60\ndefinitely\t50\nphone\t40\n",
        )
        .unwrap();
        for name in ["gmail", "gif", "ctrl", "iPhone"] {
            assert!(contextual(name, &en, 3).is_empty(), "{name}");
        }
        assert_eq!(contextual("helo", &en, 3), ["hello"]);
        assert_eq!(contextual("ehllo", &en, 3), ["hello"]);
        assert_eq!(contextual("definately", &en, 3), ["definitely"]);
        assert_eq!(alternatives("gmail", &en, 3), ["email"]);
    }

    #[test]
    fn known_names_are_never_swapped_for_another_word() {
        let en = EnglishLexicon::from_list("window\t90\nwindows\t50\nand\t99\n").unwrap();
        for name in ["windows", "Windows", "amd", "AMD"] {
            assert!(contextual(name, &en, 3).is_empty(), "{name}");
        }
    }

    #[test]
    fn real_words_are_not_taken_for_typos() {
        let en =
            EnglishLexicon::from_list("from\t9000000\nform\t300000\nthis\t9000000\nthsi\t100\n")
                .unwrap();
        assert_eq!(typo_fix("form", &en), None);
        assert_eq!(typo_fix("thsi", &en).as_deref(), Some("this"));
    }

    #[test]
    fn ordinary_words_keep_their_case() {
        for word in [
            "rest", "arm", "led", "react", "zip", "dom", "rag", "threads",
        ] {
            assert_eq!(spelling(word), None, "{word}");
        }
    }

    #[test]
    fn capitalize_only_touches_the_first_letter() {
        assert_eq!(capitalize("hello"), "Hello");
        assert_eq!(capitalize("i"), "I");
        assert_eq!(capitalize(""), "");
    }
}
