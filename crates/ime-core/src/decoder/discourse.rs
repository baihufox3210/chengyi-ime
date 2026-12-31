//! Reuse local evidence only when the new composition supplies the same roles.
use super::{Agreement, Lock, Run, Segment, is_han};
use crate::recent::pronoun_alternatives;

fn personal(c: char) -> bool {
    "我你妳他她".contains(c)
}

fn pick(run: &Run<'_>, index: usize, c: char) -> Option<Lock> {
    let (syl, start, end) = run.items[index];
    let text = c.to_string();
    (!syl.is_pending() && run.lex.reads_as_typed(&text, &[syl])).then_some(Lock {
        raw: start..end,
        text,
    })
}

pub(super) fn infer(run: &Run<'_>, words: &[Segment]) -> Vec<Agreement> {
    let mut out = Vec::new();
    if run.lead.is_empty()
        || words
            .iter()
            .any(|g| g.text.chars().count() != g.syllables.len())
    {
        return out;
    }
    let shown: Vec<_> = words.iter().flat_map(|g| g.text.chars()).collect();
    let lead: Vec<_> = run.lead.chars().collect();
    let free = |index: usize| {
        let (_, start, _) = run.items[index];
        words
            .iter()
            .find(|g| g.raw.contains(&start))
            .is_some_and(|g| {
                !g.locked && !g.pending && !run.lex.is_user_word(&g.text, &g.syllables)
            })
    };
    // A repeated predicate can have a different personal object. Keep the
    // spelling only with a matching continuation and a known object link.
    for (i, window) in shown.windows(3).enumerate() {
        if !personal(window[1]) || !free(i) {
            continue;
        }
        let Some(p) = lead.windows(3).rev().find_map(|prev| {
            if !is_han(prev[0]) || !personal(prev[1]) || prev[2] != window[2] {
                return None;
            }
            let p = pick(run, i, prev[0])?;
            (run.lex.bigram(&p.text, &window[1].to_string()) > 0.0).then_some(p)
        }) else {
            continue;
        };
        out.push(Agreement {
            picks: vec![p],
            words: vec![],
            weight: 8.0,
        });
    }

    // Keep distinct referents in order only when a predicate is repeated.
    // A single prior mention cannot identify two participants.
    let clause = run
        .lead
        .trim_end_matches(|c| !is_han(c))
        .rsplit(|c| !is_han(c))
        .next()
        .unwrap_or("");
    let prior: Vec<_> = clause.chars().collect();
    let roles = |s: &[char]| {
        s.iter()
            .enumerate()
            .filter_map(|(i, &c)| {
                crate::recent::is_referent_pronoun(c.encode_utf8(&mut [0; 4])).then_some(i)
            })
            .collect::<Vec<_>>()
    };
    if let ([a, b], [i, j]) = (roles(&prior).as_slice(), roles(&shown).as_slice())
        && pronoun_alternatives(prior[*a], prior[*b])
        && *b > *a + 1
        && *j > *i + 1
        && free(*i)
        && free(*j)
        && prior[*a + 1..*b].contains(&shown[*j - 1])
        && let Some(first) = pick(run, *i, prior[*a])
        && let Some(second) = pick(run, *j, prior[*b])
    {
        out.push(Agreement {
            picks: vec![first, second],
            words: vec![],
            weight: 5.0,
        });
    }
    out
}
