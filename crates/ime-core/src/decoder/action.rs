//! Back off to verb usage when a directional phrase lacks a reliable word pair.
use super::{Agreement, Lexicon, Lock, Run, Segment};

fn directional(lead: &str, prefix: &[Segment]) -> bool {
    // The two characters can straddle a commit or a dictionary boundary.
    let mut chars = prefix
        .iter()
        .rev()
        .flat_map(|g| g.text.chars().rev())
        .chain(lead.chars().rev());
    matches!(chars.next(), Some('來' | '去'))
        && matches!(
            chars.next(),
            Some('跑' | '過' | '回' | '進' | '出' | '上' | '下' | '走' | '趕' | '衝' | '飛')
        )
}

// Require independent evidence on both sides. A noun that often follows
// a modal alone should not qualify, nor should a common sentence ending.
fn support(lex: &dyn Lexicon, word: &str) -> f32 {
    let left = ["一直", "正在", "不要", "要", "去", "先"]
        .map(|p| (lex.bigram(p, word) - lex.backoff(p)).max(0.0));
    let strongest = left.into_iter().fold(0.0, f32::max);
    if strongest < 1.0 {
        return 0.0;
    }
    let base = lex.backoff(word);
    let right = ["了", "著", "過", "一下", "住", "到", "他", "你"]
        .map(|p| (lex.bigram(word, p) - base).clamp(0.0, 2.0));
    let sum = right.iter().sum::<f32>();
    if sum < 3.0 {
        return 0.0;
    }
    (strongest + 0.25 * sum).min(6.0)
}

pub(super) fn infer(run: &Run<'_>, words: &[Segment]) -> Vec<Agreement> {
    let lex = run.lex;
    let mut out = Vec::new();
    for (i, g) in words.iter().enumerate() {
        if g.locked
            || g.pending
            || g.syllables.len() != 1
            || !directional(run.lead, &words[..i])
            || lex.is_user_word(&g.text, &g.syllables)
        {
            continue;
        }
        // Keep a plausible verb and let the normal decoder resolve verb pairs.
        if support(lex, &g.text) > 0.0 {
            continue;
        }
        let mut best = None;
        let mut score = f32::NEG_INFINITY;
        for e in lex.candidates(&g.syllables) {
            if e.text == g.text || e.text.chars().count() != 1 {
                continue;
            }
            let weight = support(lex, &e.text);
            if weight > 0.0 && weight - e.cost > score && lex.reads_as_typed(&e.text, &g.syllables)
            {
                score = weight - e.cost;
                best = Some((e.text, weight));
            }
        }
        if let Some((text, weight)) = best {
            out.push(Agreement {
                picks: vec![Lock {
                    raw: g.raw.clone(),
                    text: text.into_owned(),
                }],
                words: vec![],
                weight,
            });
        }
    }
    out
}
