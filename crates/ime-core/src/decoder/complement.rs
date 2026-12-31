//! Recover dependencies obscured by segmentation around a directional complement.
//! Only compare exact homophones. The ordinary decoder still prices the full path.
use super::{Agreement, Lexicon, Lock, Run, Segment};

fn link(lex: &dyn Lexicon, a: &str, b: &str) -> f32 {
    (lex.bigram(a, b) - lex.backoff(a)).max(0.0)
}

fn motion(lex: &dyn Lexicon, verb: &str) -> f32 {
    // A single highly specific combination is not evidence of free movement.
    let directions = ["往上", "往下", "往前", "往後", "往外", "往裡"]
        .into_iter()
        .filter(|p| link(lex, p, verb) > 1.0)
        .count();
    if directions < 3 {
        return 0.0;
    }
    directions as f32
}

// In a disposal construction the object precedes the verb. Look up the
// ordinary order too, including shortened and resultative verb forms.
fn transitive(lex: &dyn Lexicon, verb: &str, object: &str, direction: char, joined: f32) -> f32 {
    let direct = link(lex, verb, object);
    let short = link(lex, &format!("{verb}{direction}"), object);
    let completed = ["好", "了"]
        .map(|c| link(lex, &format!("{verb}{c}"), object))
        .into_iter()
        .fold(0.0, f32::max);
    let passive = link(lex, "被", verb).min(link(lex, verb, "掉"));
    // Prefer agreement across independent forms over a single frequent pair.
    let mut forms = [short, completed, joined];
    forms.sort_by(f32::total_cmp);
    direct.max(passive).max(forms[2] + 0.5 * forms[1])
}

fn choose(
    run: &Run<'_>,
    index: usize,
    g: &Segment,
    score: impl Fn(&str) -> f32,
) -> Option<Agreement> {
    if g.locked || g.pending || run.lex.is_user_word(&g.text, &g.syllables) {
        return None;
    }
    let (syl, start, end) = run.items[index];
    if syl.is_pending() {
        return None;
    }
    let mut best = (0.0, String::new());
    let mut second = 0.0f32;
    for entry in run.lex.candidates(&[syl]) {
        if entry.text.chars().count() != 1 || !run.lex.reads_as_typed(&entry.text, &[syl]) {
            continue;
        }
        let value = score(&entry.text);
        if value > best.0 {
            second = best.0;
            best = (value, entry.text.into_owned());
        } else {
            second = second.max(value);
        }
    }
    let margin = best.0 - second;
    if best.0 < 2.0 || margin < 0.5 {
        return None;
    }
    let whole = g.syllables.len() > 1;
    Some(Agreement {
        picks: vec![Lock {
            raw: start..end,
            text: best.1,
        }],
        words: if whole {
            std::iter::once(g.raw.clone()).collect()
        } else {
            vec![]
        },
        weight: (margin * 1.6).min(5.0),
    })
}

// A dictionary word between a disposal marker and a complement may span
// both the object and the verb. Score the two positions together, so that
// changing the verb cannot strand an unrelated first character.
fn split_object(run: &Run<'_>, index: usize, word: &Segment) -> Option<Agreement> {
    let lex = run.lex;
    let (noun, start, end) = run.items[index - 1];
    let objects = lex.candidates(&[noun]);
    let pair = |v: &str| {
        let passive = link(lex, "被", v);
        if passive < 2.0 {
            return None;
        }
        objects
            .iter()
            .take(4)
            .filter(|e| e.text.chars().count() == 1 && lex.reads_as_typed(&e.text, &[noun]))
            .map(|e| (link(lex, v, &e.text), e.text.as_ref()))
            .filter(|(score, _)| *score >= 2.0)
            .max_by(|a, b| a.0.total_cmp(&b.0))
            .map(|(score, n)| (score.min(passive), score + passive, n))
    };
    let mut agreement = choose(run, index, word, |v| pair(v).map_or(0.0, |p| p.0))?;
    let (_, strength, n) = pair(&agreement.picks[0].text)?;
    agreement.picks.insert(
        0,
        Lock {
            raw: start..end,
            text: n.to_owned(),
        },
    );
    // Two independent observations support this split: the passive form
    // and the reversed verb-object pair.
    agreement.weight = (agreement.weight + strength).min(12.0);
    Some(agreement)
}

fn disposal(
    run: &Run<'_>,
    index: usize,
    verb: &Segment,
    object: &str,
    direction: char,
) -> Option<Agreement> {
    let lex = run.lex;
    let syl = run.syls[index];
    // Joined homophones sometimes form a verb themselves. Require it
    // in the dictionary before borrowing its object distribution.
    let pairs = lex.candidates(&[syl, syl]);
    choose(run, index, verb, |v| {
        let joined = pairs
            .iter()
            .filter(|e| {
                e.text.starts_with(v)
                    && e.text.chars().count() == 2
                    && lex.reads_as_typed(&e.text, &[syl, syl])
            })
            .map(|e| link(lex, &e.text, object))
            .fold(0.0, f32::max);
        transitive(lex, v, object, direction, joined)
    })
}

pub(super) fn infer(run: &Run<'_>, words: &[Segment]) -> Vec<Agreement> {
    let mut out = Vec::new();
    let mut end = 0;
    for (i, g) in words.iter().enumerate() {
        end += g.syllables.len();
        if end < 3 || g.pending || !g.text.ends_with(['來', '去']) {
            continue;
        }
        let Some(direction @ ('上' | '下' | '進' | '出' | '回' | '過')) =
            g.text.chars().rev().nth(1)
        else {
            continue;
        };
        let j = match g.syllables.len() {
            3 => i,
            2 if i > 0 => i - 1,
            _ => continue,
        };
        let verb = &words[j];
        let index = end - 3;
        let before = &words[..j];
        if let Some(object) = before.last()
            && before.iter().rev().take(3).any(|w| w.text.ends_with('把'))
        {
            if object.text.ends_with('把') {
                if j != i && verb.syllables.len() == 2 {
                    out.extend(split_object(run, index, verb));
                }
            } else if j == i || verb.syllables.len() == 1 {
                out.extend(disposal(run, index, verb, &object.text, direction));
            }
        } else if verb.syllables.len() == 1 {
            out.extend(choose(run, index, verb, |v| motion(run.lex, v)));
            if let Some(noun) = before.last().filter(|w| w.syllables.len() == 1) {
                // Fronted patient: both 把 + noun and verb + noun should be
                // attested. Neither alone rules out a second verb.
                out.extend(choose(run, index - 1, noun, |n| {
                    let object = link(run.lex, "把", n);
                    let predicate = link(run.lex, &verb.text, n);
                    if object.min(predicate) >= 1.0 {
                        object + predicate
                    } else {
                        0.0
                    }
                }));
            }
        }
    }
    out
}
