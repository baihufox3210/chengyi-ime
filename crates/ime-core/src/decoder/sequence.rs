//! Resolve function words whose reading depends on clause structure.
use super::insertion::{clause, first_word, gradable, last_word};
use super::{Agreement, Lexicon, Lock, Run, Segment};
use crate::grammar::Grammar;
use crate::lexicon::is_han;

// A verb complement that closes one action before the next (吃完, 存夠).
const COMPLETED: &str = "完好夠";
const PERSONS: &str = "我你妳您他她它們誰";
// Followed by one of these, the phrase names a time or a state.
const DURATION: [&str; 5] = ["時", "中", "期間", "的", "之"];
const MAX_OBJECT: usize = 3;
const AGAIN_WEIGHT: f32 = 8.0;
const PLACES: [&str; 7] = ["地方", "位置", "地點", "時間", "時候", "日子", "日期"];
// Outweighs a rule that only reads the degree after 再 (再晚一點).
const PLACE_WEIGHT: f32 = super::revision::DECISIVE;
// In nats. 掛, 約 and 放 clearly prefer 在, while 找, 有 and 想 do not.
const SETTLED: f32 = 0.4;
// The pairs alone cannot prove the structure. Let the language model decide
// a close case.
const MAX_PARTICLE: f32 = 2.5;

fn link(lex: &dyn Lexicon, a: &str, b: &str) -> f32 {
    match lex.bigram(a, b) {
        x if x > 0.0 => x - lex.backoff(a),
        _ => -lex.backoff(a),
    }
}

// Does the clause before the cursor finish an action of the same subject?
fn finished(lex: &dyn Lexicon, clause: &str) -> bool {
    let chars: Vec<_> = clause.chars().collect();
    let joined = |i: usize| {
        let pair: String = chars[i..i + 2].iter().collect();
        lex.lists(&pair)
    };
    chars.iter().enumerate().any(|(i, c)| {
        let rest = &chars[i + 1..];
        if rest
            .iter()
            .any(|&c| PERSONS.contains(c) || c == '在' || c == '再')
        {
            return false;
        }
        match c {
            // 先 opens a sequence unless it belongs to 先生 or 領先.
            '先' => {
                let at = clause.char_indices().nth(i).map_or(0, |(at, _)| at);
                rest.len() >= 2 && !Grammar::builtin().joins(clause, at, at + c.len_utf8())
            }
            c if COMPLETED.contains(*c) => {
                i > 0
                    && rest.len() <= MAX_OBJECT
                    && !PERSONS.contains(chars[i - 1])
                    && !"很太最更不真".contains(chars[i - 1])
                    && (rest.is_empty() || !joined(i))
            }
            _ => false,
        }
    })
}

// 在 takes a place, 再 an action. An action also follows modal verbs, but
// not only actions follow 去 (去客廳).
fn action(lex: &dyn Lexicon, word: &str) -> bool {
    let modal = ["想", "要", "先"]
        .map(|m| link(lex, m, word))
        .into_iter()
        .fold(f32::NEG_INFINITY, f32::max);
    modal >= 1.0 || (modal > 0.0 && link(lex, "再", word) > link(lex, "在", word))
}

// 再 raises a degree (再晚一點), unless the phrase describes a place
// (在高一點的地方).
fn raises_degree(lex: &dyn Lexicon, after: &str) -> bool {
    degree(lex, after).is_some_and(|(word, rest)| {
        !rest.starts_with('的') && link(lex, "再", word) > link(lex, "在", word)
    })
}

// An adjective with 一點 and the text behind it.
fn degree<'a>(lex: &dyn Lexicon, after: &'a str) -> Option<(&'a str, &'a str)> {
    let end = after.find(|c| !is_han(c)).unwrap_or(after.len());
    let after = &after[..end];
    ["一點", "一些"]
        .iter()
        .find_map(|m| after.split_once(m))
        .filter(|(word, _)| matches!(word.chars().count(), 1 | 2) && gradable(lex, word))
}

// The degree describes where or when something is settled (掛在高一點的地方).
// Other verbs may still ask for more of it (找再高一點的地方).
fn settles(lex: &dyn Lexicon, before: &str, after: &str) -> bool {
    degree(lex, after)
        .and_then(|(_, rest)| rest.strip_prefix('的'))
        .is_some_and(|noun| PLACES.iter().any(|p| noun.starts_with(p)))
        && last_word(lex, before).is_some_and(|word| {
            // The dictionary can join the verb to its subject (我們約).
            let verb = word
                .char_indices()
                .next_back()
                .map_or(word, |(i, _)| &word[i..]);
            [word, verb]
                .iter()
                .any(|v| link(lex, v, "在") - link(lex, v, "再") >= SETTLED)
        })
}

// A modifier behind a quantity describes a noun (一個安靜的閱讀區).
fn quantified(before: &str) -> bool {
    let mut chars = before.chars().rev();
    chars.next().is_some_and(|c| "個種位名間座段份".contains(c))
        && chars
            .next()
            .is_some_and(|c| "這那哪每某幾一二兩三四五六七八九十".contains(c))
}

pub(super) fn infer(run: &Run<'_>, words: &[Segment]) -> Vec<Agreement> {
    let lex = run.lex;
    let mut out = Vec::new();
    let mut before = run.lead.to_owned();
    let mut first = 0;
    for (k, g) in words.iter().enumerate() {
        first += g.syllables.len();
        let usable = !g.locked
            && !g.pending
            && g.text.chars().count() == g.syllables.len()
            && !lex.is_user_word(&g.text, &g.syllables);
        // The dictionary can join an adverb to the word in question (會在).
        let word = match g.text.char_indices().next_back() {
            Some((i, _)) if i > 0 && super::subject::is_marker(&g.text[..i]) => &g.text[i..],
            _ => g.text.as_str(),
        };
        let after = || {
            let typed: String = words[k + 1..].iter().map(|w| w.text.as_str()).collect();
            typed + run.right
        };
        let choice = match word {
            "在" | "再" | "載"
                if usable && g.syllables.len() == 1 && settles(lex, &before, &after()) =>
            {
                Some(("在", PLACE_WEIGHT))
            }
            "在" if usable && raises_degree(lex, &after()) => Some(("再", AGAIN_WEIGHT)),
            "在" if usable && g.syllables.len() == 1 && finished(lex, clause(&before)) => {
                let after = after();
                first_word(lex, &after).and_then(|word| {
                    let rest = &after[word.len()..];
                    (action(lex, word) && !DURATION.iter().any(|d| rest.starts_with(d)))
                        .then_some(("再", AGAIN_WEIGHT))
                })
            }
            "的" if usable && g.syllables.len() == 1 => {
                let after = after();
                last_word(lex, &before)
                    .filter(|w| w.chars().nth(1).is_some())
                    .filter(|w| !quantified(&before[..before.len() - w.len()]))
                    .zip(first_word(lex, &after).filter(|w| w.chars().nth(1).is_some()))
                    .and_then(|(l, r)| {
                        // Adverbial 地 needs support from the word before it
                        // and from the verb after it.
                        let left = link(lex, l, "地") - link(lex, l, "的");
                        let right = link(lex, "地", r) - link(lex, "的", r);
                        (left >= 1.0 && right >= 1.0 && link(lex, "地", r) >= 1.0)
                            .then_some(("地", (left + right).min(MAX_PARTICLE)))
                    })
            }
            _ => None,
        };
        if let Some((text, weight)) = choice
            && let Some(typed) = g.syllables.last()
            && lex.reads_as_typed(text, &[*typed])
        {
            let (_, start, end) = run.items[first - 1];
            out.push(Agreement {
                picks: vec![Lock {
                    raw: start..end,
                    text: text.to_owned(),
                }],
                words: vec![],
                weight,
            });
        }
        before.push_str(&g.text);
    }
    out
}
