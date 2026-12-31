//! Back off to verb usage when a directional phrase lacks a reliable word pair.
use super::{Agreement, Lexicon, Lock, Run, Segment};
use crate::lexicon::{bigram_before, is_han};
use crate::syllable::Tone;

const MAX_SUPPORT: f32 = 12.0;

fn directional(lead: &str, prefix: &[Segment]) -> bool {
    // The two characters can straddle a commit or a dictionary boundary.
    let mut chars = prefix
        .iter()
        .rev()
        .flat_map(|g| g.text.chars().rev())
        .chain(lead.chars().rev());
    matches!(chars.next(), Some('來' | '去'))
        && chars
            .next()
            .is_some_and(|ch| "跑過回進出上下走趕衝飛敢想要能".contains(ch))
}

// Require independent evidence on both sides. A noun that often follows
// a modal alone should not qualify, nor should a common sentence ending.
fn support(lex: &dyn Lexicon, word: &str) -> f32 {
    let left = [
        "一直", "正在", "不要", "要", "去", "先", "敢", "想", "別", "幫忙", "用力",
    ]
    .map(|p| (lex.bigram(p, word) - lex.backoff(p)).clamp(0.0, 3.0));
    let strongest = left.into_iter().fold(0.0, f32::max);
    if strongest < 1.0 {
        return 0.0;
    }
    let base = lex.backoff(word);
    let link = |p| (lex.bigram(word, p) - base).clamp(0.0, 2.0);
    let objects = ["他", "你", "我"].map(link).iter().sum::<f32>();
    let right = ["了", "著", "過", "一下", "住", "到", "走", "起來", "回去"]
        .map(link)
        .iter()
        .sum::<f32>();
    if right + objects < 2.0 || right < 1.0 {
        return 0.0;
    }
    // Reward usage across different frames, with separate caps so that
    // one exceptional pair cannot stand in for a productive verb.
    let breadth = left.iter().sum::<f32>().min(8.0);
    (strongest + 0.5 * breadth + 0.5 * right.min(6.0) + objects.min(3.0)).min(MAX_SUPPORT)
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
        let next = words.get(i + 1).map(|w| w.text.as_str());
        let has_right = next.is_some() || run.right.starts_with(is_han);
        let following = next.unwrap_or(run.right);
        let object = matches!(
            following.strip_suffix('們').unwrap_or(following),
            "我" | "你" | "他" | "她" | "妳"
        );
        // Leave particles and connectives intact (回來啦, 過去就好).
        if g.syllables[0].tone == Some(Tone::T5)
            || matches!(g.text.as_str(), "是" | "的" | "了")
            || (has_right && g.text == "就")
        {
            continue;
        }
        // Include the displayed verb. The same agreement must protect it
        // from both suffix inference and a later language-model edit.
        let mut best = None;
        let mut score = f32::NEG_INFINITY;
        for e in lex.candidates(&g.syllables) {
            if MAX_SUPPORT - e.cost <= score || e.text.chars().count() != 1 {
                continue;
            }
            let mut weight = support(lex, &e.text);
            if weight == 0.0 {
                continue;
            }
            if has_right && !object {
                // An actual object can distinguish competing verbs (釘木板).
                let link = next.map_or_else(
                    || bigram_before(lex, &e.text, run.right),
                    |n| lex.bigram(&e.text, n),
                );
                if link <= lex.backoff(&e.text) {
                    weight = weight.min(4.0);
                }
            }
            if weight - e.cost > score && lex.reads_as_typed(&e.text, &g.syllables) {
                score = weight - e.cost;
                best = Some((e.text, weight));
            }
        }
        if let Some((text, mut weight)) = best {
            // A pronoun supports the verb reading as a class. Apply the
            // bonus after ranking so the cap cannot tie distinct verbs.
            if object {
                weight = (weight + 3.0).min(MAX_SUPPORT);
            }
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
