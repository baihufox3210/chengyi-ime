//! Re-score a decoded run with grammar and dictionary evidence at the cursor.
use super::boundary::adjacent_word;
use super::{Constraints, Lock, Run, RunCache, Segment};
use crate::grammar::{self, Agreement, Grammar, WordCache};
use crate::syllable::Syllable;
use std::ops::Range;

#[derive(Debug, Default)]
pub(super) struct Revision {
    words: WordCache,
    pairs: super::frontier::Pairs,
    homophones: super::insertion::Homophones,
    run: RunCache,
}

const REVISIONS: usize = 6;
const SPLIT_WORD_COST: f32 = 3.0;
// Grammar rules take priority over inferred actions, except over one that has
// read more of the sentence than the rule.
pub(super) const DECISIVE: f32 = 20.0;

impl Revision {
    pub(super) fn revise(
        &mut self,
        run: &Run<'_>,
        constraints: Constraints<'_>,
        mut cost: f32,
        mut words: Vec<Segment>,
    ) -> (Vec<Segment>, Vec<Agreement>) {
        let items = &run.items;
        let mut reading = Grammar::builtin().read(
            items,
            &run.syls,
            run.lex,
            (run.lead, run.right),
            run.alone,
            &mut self.words,
        );
        let fixed = fixed_characters(items, constraints);
        let decided = |p: &Lock| fixed.iter().find(|(raw, _)| *raw == p.raw).map(|(_, c)| *c);
        let allowed = |a: &Agreement| {
            let mut picks = a.picks.iter();
            picks.all(|p| decided(p).is_none_or(|c| c.is_some_and(|c| p.text.starts_with(c))))
        };
        let single = items.len() == 1;
        let edges = [
            (items[0], run.lead, if single { run.right } else { "" }),
            (
                items[items.len() - 1],
                "",
                if single { "" } else { run.right },
            ),
        ];
        let adjacent = edges.map(|_| std::cell::OnceCell::new());
        let mut actions = super::discourse::infer(run, &words);
        actions.extend(super::frontier::infer(run, &words, &mut self.pairs));
        actions.extend(super::action::infer(run, &words));
        actions.extend(super::complement::infer(run, &words));
        actions.extend(super::subject::infer(run, &words));
        actions.extend(super::insertion::infer(run, &words, &mut self.homophones));
        actions.extend(super::sequence::infer(run, &words));
        let compounds = super::compound::infer(run, &words);
        let mut found = Vec::new();
        let mut unmet = Vec::new();
        let mut tried: Vec<Vec<Lock>> = Vec::new();
        for round in 0..=REVISIONS {
            let shown = grammar::characters(&words, run.spans);
            let mut agreements = reading.agreements(&shown, &words);
            // Explicit choices and grammar take priority. Look up a crossing
            // word only if the boundary is still undecided, at most once per run.
            for ((item, left, right), cached) in edges.into_iter().zip(&adjacent) {
                let raw = item.1..item.2;
                if (left.is_empty() && right.is_empty())
                    || agreements
                        .iter()
                        .any(|(a, _)| a.picks.iter().any(|p| p.raw == raw))
                {
                    continue;
                }
                if let Some(a) = cached.get_or_init(|| adjacent_word(run.lex, item, left, right))
                    && allowed(a)
                    // A weak suffix of the committed text (來福 in 跑來 + ㄈㄨˊ)
                    // must not veto stronger evidence from the entire phrase.
                    // Neither may a particle on the right (想了).
                    && !(actions.iter().any(|verb| {
                        verb.weight > a.weight && allowed(verb)
                            && verb.picks.iter().any(|p| p.raw == raw)
                    }))
                {
                    agreements.push((a.clone(), a.met_by(&[], &shown)));
                }
            }
            // Resolve action context before reopening an intact directional word.
            for a in actions.iter().chain(&compounds) {
                if !allowed(a)
                    || agreements.iter().any(|(other, _)| {
                        (a.weight < DECISIVE || other.weight >= a.weight)
                            && other.picks.iter().any(|p| conflicts(p, &a.picks))
                    })
                {
                    continue;
                }
                agreements.push((a.clone(), a.met_by(&[], &shown)));
            }
            found.clear();
            for (agreement, met) in agreements {
                if met {
                    found.push(agreement);
                } else {
                    unmet.push(agreement);
                }
            }
            let kept = found.len();
            found.append(&mut unmet);
            if round == REVISIONS {
                break;
            }
            let Some(next) = found[kept..]
                .iter()
                .find(|a| allowed(a) && !tried.contains(&a.picks))
            else {
                break;
            };
            let mut picks = constraints.picks.to_vec();
            let kept = found[..kept]
                .iter()
                .filter(|a| allowed(a) && !a.picks.iter().any(|p| conflicts(p, &next.picks)));
            for a in kept.chain([next]) {
                picks.extend(a.picks.iter().filter(|p| decided(p).is_none()).cloned());
            }
            picks.sort_by_key(|p| p.raw.start);
            picks.dedup();
            let revised = self.run.decode(
                run,
                Constraints {
                    locks: constraints.locks,
                    picks: &picks,
                },
            );
            let gain =
                grammar::preference(&found, &shown, &grammar::characters(&revised, run.spans));
            let split = SPLIT_WORD_COST * split_words(&words, next) as f32;
            if self.run.cost + split - gain < cost {
                cost = self.run.cost;
                words = revised;
            }
            tried.push(next.picks.clone());
        }
        (words, found)
    }
}

type FixedCharacter = (Range<usize>, Option<char>);

fn fixed_characters(
    items: &[(Syllable, usize, usize)],
    constraints: Constraints<'_>,
) -> Vec<FixedCharacter> {
    let mut out = Vec::new();
    for l in constraints.locks.iter().chain(constraints.picks) {
        let inside: Vec<_> = items
            .iter()
            .filter(|it| it.1 < l.raw.end && l.raw.start < it.2)
            .collect();
        let known = inside.len() == l.text.chars().count();
        let mut chars = l.text.chars();
        for it in inside {
            out.push((it.1..it.2, chars.next().filter(|_| known)));
        }
    }
    out
}

fn split_words(words: &[Segment], change: &Agreement) -> usize {
    words
        .iter()
        .filter(|g| g.syllables.len() > 1 && !change.words.contains(&g.raw))
        .filter(|g| {
            change.picks.iter().any(|p| {
                g.raw.start <= p.raw.start && p.raw.end <= g.raw.end && !g.text.contains(&p.text)
            })
        })
        .count()
}

fn conflicts(pick: &Lock, others: &[Lock]) -> bool {
    others
        .iter()
        .any(|o| o.raw == pick.raw && o.text != pick.text)
}
