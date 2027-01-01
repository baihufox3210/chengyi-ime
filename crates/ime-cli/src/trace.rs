use super::*;
use crate::commands::{EvalCase, eval_case};
use ime_core::llm::{LlmJob, LlmResult};
use ime_predictor::RankingTrace;

pub(super) struct TypingStep {
    pub key: char,
    pub before: String,
    pub committed: String,
    pub rounds: Vec<TypingRound>,
    pub ghost: Option<String>,
}

pub(super) struct TypingRound {
    pub job: LlmJob,
    pub ranking: RankingTrace,
    pub result: LlmResult,
    pub before: String,
    pub after: String,
    pub committed: String,
    pub committed_after: String,
}

pub(super) fn run(ime: &Ime, args: &[String]) -> CliResult<ExitCode> {
    const HELP: &str = "用法：ime-cli trace [--burst] [--right] <cases.tsv>";
    let mut paced = true;
    let mut with_right = false;
    let mut path = None;
    for arg in args {
        match arg.as_str() {
            "--burst" if paced => paced = false,
            "--right" if !with_right => with_right = true,
            path_arg if !path_arg.starts_with('-') && path.is_none() => path = Some(path_arg),
            _ => return Err(HELP.into()),
        }
    }
    let path = path.ok_or(HELP)?;
    let src = std::fs::read_to_string(path).map_err(|e| format!("讀取評估集 {path} 失敗：{e}"))?;
    let mut typist = Typist::new(ime, true)?;
    let mut out = BufWriter::new(io::stdout().lock());
    let mut seen = false;
    for (i, line) in src.lines().enumerate() {
        let line_no = i + 1;
        let Some(case) = eval_case(line, path, line_no, with_right)? else {
            continue;
        };
        if case.keys.is_empty() || case.want.is_empty() {
            return Err(format!("{path}:{line_no}：需提供按鍵與期望文字").into());
        }
        seen = true;
        let mode = if paced {
            "逐鍵等待"
        } else {
            "輸入完才評分"
        };
        writeln!(
            out,
            "{path}:{line_no} {mode} 按鍵={:?} 期望={:?} 前文={:?} 後文={:?}",
            case.keys, case.want, case.context, case.right,
        )?;
        let mut steps = Vec::new();
        let final_text = typist.replay_keys(
            case.keys,
            case.context,
            case.right,
            if paced {
                Schedule::Every(1)
            } else {
                Schedule::Burst
            },
            None,
            Some(&mut steps),
        );
        for (i, step) in steps.iter().enumerate() {
            writeln!(
                out,
                "  鍵 {} {:?} 已送出={:?} 組字={:?}",
                i + 1,
                step.key,
                step.committed,
                step.before,
            )?;
            if step.rounds.is_empty() {
                writeln!(out, "    無模型評分輪次")?;
            }
            for (j, round) in step.rounds.iter().enumerate() {
                write_round(&mut out, j + 1, round, &case)?;
            }
        }
        let matches =
            final_text == case.want || case.alternatives.iter().any(|&alt| final_text == alt);
        writeln!(
            out,
            "  最終 {:?}（{}）",
            final_text,
            if matches {
                "符合期望"
            } else {
                "與期望不同"
            },
        )?;
    }
    if !seen {
        return Err(format!("{path} 沒有任何評估案例").into());
    }
    out.flush()?;
    Ok(ExitCode::SUCCESS)
}

fn write_round(
    out: &mut impl Write,
    number: usize,
    round: &TypingRound,
    case: &EvalCase<'_>,
) -> io::Result<()> {
    let job = &round.job;
    let ranking = &round.ranking;
    let result = &round.result;
    let rank = |index: Option<usize>| index.map(|i| i + 1);
    let score_state = if ranking.skipped_rerank {
        "略過重排"
    } else if ranking.scores.is_some() {
        "已取得首輪評分"
    } else {
        "無候選評分"
    };
    let before = &round.before;
    writeln!(
        out,
        "    輪次 {number}（{score_state}）評分前組字={before:?} 模型後文={:?}",
        job.right_context,
    )?;
    let expected = expected_ranks(case, job, &round.committed);
    match &expected {
        Some(ranks) if ranks.is_empty() => writeln!(out, "      期望前綴未進候選")?,
        Some(ranks) => writeln!(out, "      期望前綴候選={ranks:?}")?,
        None => writeln!(out, "      此輪無法比對期望前綴")?,
    }
    writeln!(
        out,
        "      原畫面候選={:?} 首輪選擇={:?} 最終提案={:?} {:?} 保留部分={:?} 英文讀法={}",
        rank(job.shown.index().filter(|&i| i < job.candidates.len())),
        rank(ranking.first_pick),
        rank(result.best),
        result.best_in(job),
        result.keep,
        result.english,
    )?;
    for (i, candidate) in job.candidates.iter().enumerate() {
        let score = ranking
            .scores
            .as_deref()
            .and_then(|values| values.get(i))
            .copied();
        let clause = ranking
            .clause_margins
            .iter()
            .find(|(index, _)| *index == i)
            .map(|(_, margin)| *margin);
        writeln!(
            out,
            "      #{} {candidate:?} 成本={} 整句評分={} 語境淨分={}{}{}",
            i + 1,
            number_or_dash(job.cost(i)),
            number_or_dash(score),
            number_or_dash(clause),
            if job.resegmented.contains(&i) {
                " 分詞改變"
            } else {
                ""
            },
            if i >= job.ordinary_len() {
                " 模型擴展"
            } else {
                ""
            },
        )?;
    }
    writeln!(
        out,
        "      套用後 已送出={:?} 組字={:?}",
        round.committed_after, round.after,
    )
}

fn number_or_dash(value: Option<f32>) -> String {
    value
        .filter(|v| v.is_finite())
        .map_or_else(|| "—".to_owned(), |v| format!("{v:.3}"))
}

fn is_han(c: char) -> bool {
    matches!(c, '\u{3400}'..='\u{4dbf}' | '\u{4e00}'..='\u{9fff}' | '\u{f900}'..='\u{faff}')
}

/// Compare only the number of characters covered by this model job. Mixed
/// scripts can change length during conversion, so they have no prefix rank.
fn expected_ranks(case: &EvalCase<'_>, job: &LlmJob, committed: &str) -> Option<Vec<usize>> {
    let base = job.candidates.first()?;
    if base.is_empty() || !base.chars().all(is_han) {
        return None;
    }
    let len = base.chars().count();
    let prefixes: Vec<_> = std::iter::once(case.want)
        .chain(case.alternatives.iter().copied())
        .filter_map(|text| {
            let rest = text.strip_prefix(committed)?;
            let prefix: String = rest.chars().take(len).collect();
            (prefix.chars().count() == len && prefix.chars().all(is_han)).then_some(prefix)
        })
        .collect();
    (!prefixes.is_empty()).then(|| {
        job.candidates
            .iter()
            .enumerate()
            .filter_map(|(i, candidate)| prefixes.contains(candidate).then_some(i + 1))
            .collect()
    })
}

#[cfg(test)]
#[test]
fn expected_prefix_rank_uses_the_scored_span_after_committed_text() {
    let case = EvalCase {
        keys: "",
        want: "去工廠見面",
        context: "",
        right: "",
        alternatives: vec!["去工廠見人"],
    };
    let mut job = LlmJob::priming(0, 0, String::new());
    job.candidates = vec!["廠件".into(), "廠見".into()];
    assert_eq!(expected_ranks(&case, &job, "去工"), Some(vec![2]));
    job.candidates.pop();
    assert_eq!(expected_ranks(&case, &job, "去工"), Some(vec![]));
    assert_eq!(expected_ranks(&case, &job, "去功"), None);
    job.candidates[0] = "廠x".into();
    assert_eq!(expected_ranks(&case, &job, "去工"), None);
}

pub(super) fn type_sim(ime: &Ime) -> CliResult<ExitCode> {
    let mut typist = Typist::new(ime, true)?;
    let mut out = BufWriter::new(io::stdout().lock());
    for line in io::stdin().lock().lines() {
        let line = line?;
        let mut f = line.split('\t');
        let keys = f.next().unwrap_or("");
        let context = f.next().unwrap_or("");
        let mut steps = Vec::new();
        typist.replay_keys(
            keys,
            context,
            "",
            Schedule::Every(1),
            None,
            Some(&mut steps),
        );
        writeln!(out, "{keys:?} 前文={context:?}")?;
        for step in steps {
            let (done, text, candidates, best) = step.rounds.last().map_or(
                (step.committed.as_str(), step.before.as_str(), &[][..], None),
                |r| {
                    (
                        r.committed_after.as_str(),
                        r.after.as_str(),
                        r.job.candidates.as_slice(),
                        r.result.best,
                    )
                },
            );
            let ghost = step
                .ghost
                .map_or(String::new(), |g| format!("   幽靈={g:?}"));
            writeln!(
                out,
                "  +{:?} → {done}{text}   LLM候選={candidates:?} 選={best:?}{ghost}",
                step.key,
            )?;
        }
    }
    out.flush()?;
    Ok(ExitCode::SUCCESS)
}
