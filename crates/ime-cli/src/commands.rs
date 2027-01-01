use super::*;

pub(super) fn decode(ime: &Ime, args: &[String]) -> CliResult<ExitCode> {
    let mut out = BufWriter::new(io::stdout().lock());
    for keys in inputs(args) {
        let keys = keys?;
        let segs = ime.convert(&keys);
        writeln!(out, "{keys:?} → {}", text(&segs))?;
        for s in &segs {
            let kind = match s.kind {
                SegKind::Zh => "中",
                SegKind::En => "英",
            };
            let zhuyin: Vec<String> = s.syllables.iter().map(ToString::to_string).collect();
            let pending = if s.pending { " 未完成" } else { "" };
            let alts = match s.kind {
                SegKind::Zh => s.alternatives.clone(),
                SegKind::En if s.text.trim().is_empty() => Vec::new(),
                SegKind::En => english::alternatives(&s.text, &ime.en, 5),
            };
            writeln!(
                out,
                "  [{kind}{pending}] {:?} raw={:?} {} 候選={:?}",
                s.text,
                s.raw,
                zhuyin.join(" "),
                &alts[..alts.len().min(5)],
            )?;
        }
    }
    out.flush()?;
    Ok(ExitCode::SUCCESS)
}

pub(super) fn nbest(ime: &Ime, k: usize, args: &[String]) -> CliResult<ExitCode> {
    let mut out = BufWriter::new(io::stdout().lock());
    for keys in inputs(args) {
        let keys = keys?;
        writeln!(out, "{keys:?}")?;
        for (i, (cost, sent)) in ime.nbest(&keys, k).iter().enumerate() {
            let words: Vec<&str> = sent.iter().map(|s| s.text.as_str()).collect();
            writeln!(
                out,
                "  {}. {}  [{}]  {cost:.2}",
                i + 1,
                text(sent),
                words.join(" | ")
            )?;
        }
    }
    out.flush()?;
    Ok(ExitCode::SUCCESS)
}

fn json_str(s: &str) -> String {
    let mut o = String::from("\"");
    for c in s.chars() {
        match c {
            '"' => o.push_str("\\\""),
            '\\' => o.push_str("\\\\"),
            c if (c as u32) < 0x20 => o.push_str(&format!("\\u{:04x}", c as u32)),
            c => o.push(c),
        }
    }
    o.push('"');
    o
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum JobsMode {
    Candidates,
    Scores,
    Gate,
}

pub(super) fn jobs(ime: &Ime, mode: JobsMode) -> CliResult<ExitCode> {
    if mode != JobsMode::Candidates && !cfg!(feature = "llama") {
        return Err("jobs --llm 和 --gate 需要以 llama 功能編譯".into());
    }
    let score = mode == JobsMode::Scores;
    let mut typist = if score {
        Typist::new(ime, true)?
    } else {
        Typist::without_model(ime, true)
    };
    let mut out = BufWriter::new(io::stdout().lock());
    #[cfg(feature = "llama")]
    let mut gate = match mode {
        JobsMode::Candidates => None,
        JobsMode::Scores => None,
        JobsMode::Gate => Some(configure_predictor(|| {
            Ok(Box::new(ime_predictor::NullModel))
        })?),
    };
    #[cfg(feature = "llama")]
    if score && let Some(predictor) = &typist.predictor {
        let cfg = predictor.config();
        if [cfg.cost_weight, cfg.switch_bias, cfg.switch_margin]
            .iter()
            .any(|value| !value.is_finite())
        {
            return Err("jobs --llm 的融合設定必須是有限數字".into());
        }
        writeln!(
            out,
            "{{\"cost_weight\":{},\"switch_bias\":{},\"switch_margin\":{}}}",
            cfg.cost_weight, cfg.switch_bias, cfg.switch_margin
        )?;
    }
    for line in io::stdin().lock().lines() {
        let line = line?;
        let mut f = line.split('\t');
        let keys = f.next().unwrap_or("");
        let context = f.next().unwrap_or("");
        let (default, committed_bytes, job) = typist.job(keys, context);
        #[cfg(feature = "llama")]
        let (scores, skip_rerank) = match (
            job.as_ref(),
            typist.predictor.as_mut().or(gate.as_mut()),
            mode,
        ) {
            (Some(job), Some(predictor), JobsMode::Scores) => {
                (predictor.score_candidates(job), false)
            }
            (Some(job), Some(predictor), JobsMode::Gate) => (None, predictor.skips_rerank(job)),
            _ => (None, false),
        };
        #[cfg(not(feature = "llama"))]
        let (scores, skip_rerank): (Option<Vec<f32>>, bool) = (None, false);
        let (cands, costs) = match job {
            Some(j) => (j.candidates, j.costs),
            None => (vec![default.clone()], vec![None]),
        };
        let cands: Vec<_> = cands.iter().map(|c| json_str(c)).collect();
        let costs: Vec<_> = costs
            .into_iter()
            .map(|c| match c.filter(|v| v.is_finite()) {
                Some(v) if score => v.to_string(),
                Some(v) => format!("{v:.4}"),
                None => "null".to_string(),
            })
            .collect();
        write!(
            out,
            "{{\"default\":{},\"candidates\":[{}],\"costs\":[{}]",
            json_str(&default),
            cands.join(","),
            costs.join(",")
        )?;
        if score {
            let scores = scores.map_or_else(
                || "null".to_string(),
                |values| {
                    let values: Vec<_> = values
                        .into_iter()
                        .map(|v| {
                            if v.is_finite() {
                                v.to_string()
                            } else {
                                "null".to_string()
                            }
                        })
                        .collect();
                    format!("[{}]", values.join(","))
                },
            );
            write!(
                out,
                ",\"committed_bytes\":{committed_bytes},\"scores\":{scores}"
            )?;
        }
        if mode == JobsMode::Gate {
            write!(out, ",\"skip_rerank\":{skip_rerank}")?;
        }
        writeln!(out, "}}")?;
    }
    out.flush()?;
    Ok(ExitCode::SUCCESS)
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum Schedule {
    Burst,
    Every(usize),
    Tone,
    Random,
}

impl Schedule {
    pub(super) fn answers(self, key: usize, ch: char) -> bool {
        match self {
            Self::Burst => false,
            Self::Every(n) => key.is_multiple_of(n),
            Self::Tone => matches!(Dachen.map(ch), Some(ZhuyinKey::Tone(_))),
            Self::Random => {
                // Fixed seed, independent of set order and thread count.
                let x = (key as u32).wrapping_add(0x9e3779b9);
                let x = (x ^ (x >> 16)).wrapping_mul(0x85ebca6b);
                (x ^ (x >> 13)).is_multiple_of(3)
            }
        }
    }
}

pub(super) struct EvalCase<'a> {
    pub keys: &'a str,
    pub want: &'a str,
    pub context: &'a str,
    pub right: &'a str,
    pub alternatives: Vec<&'a str>,
}

pub(super) fn eval_case<'a>(
    line: &'a str,
    path: &str,
    line_no: usize,
    with_right: bool,
) -> CliResult<Option<EvalCase<'a>>> {
    let line = line.trim_end_matches('\r');
    if line.trim().is_empty() || line.trim_start().starts_with('#') {
        return Ok(None);
    }
    let mut fields = line.split('\t');
    let (Some(keys), Some(want)) = (fields.next(), fields.next()) else {
        return Err(format!("{path}:{line_no}：缺少 <TAB> 分隔的期望文字").into());
    };
    let context = fields.next().unwrap_or("");
    let right = if with_right {
        fields
            .next()
            .ok_or_else(|| format!("{path}:{line_no}：需提供前文與後文欄位"))?
    } else {
        ""
    };
    Ok(Some(EvalCase {
        keys,
        want,
        context,
        right,
        alternatives: fields.filter(|text| !text.is_empty()).collect(),
    }))
}

// Minimum single-character insertions, deletions and substitutions.
// This is a reproducible proxy, not a count of physical selection keys.
fn edit_distance(a: &str, b: &str) -> usize {
    let mut row: Vec<_> = (0..=b.chars().count()).collect();
    for (i, x) in a.chars().enumerate() {
        let mut diagonal = row[0];
        row[0] = i + 1;
        for (j, y) in b.chars().enumerate() {
            let old = row[j + 1];
            row[j + 1] = (old + 1)
                .min(row[j] + 1)
                .min(diagonal + usize::from(x != y));
            diagonal = old;
        }
    }
    *row.last().unwrap()
}

#[test]
fn unicode_edit_distance() {
    assert_eq!(edit_distance("我用Rust", "我用Rust"), 0);
    assert_eq!(edit_distance("臺灣", "台灣"), 1);
    assert_eq!(edit_distance("中文", "中英混文"), 2);
    assert_eq!(edit_distance("字", ""), 1);
}

pub(super) fn eval(ime: &Ime, args: &[String]) -> CliResult<ExitCode> {
    const HELP: &str = "用法：ime-cli eval [--llm [--paced | --schedule N|tone|random]] [--right] [--jsonl | --candidates] <cases.tsv>";
    let (path, flags) = args.split_last().ok_or(HELP)?;
    let (mut use_model, mut with_right, mut candidates, mut jsonl) = (false, false, false, false);
    let mut schedule = Schedule::Burst;
    let mut flags = flags.iter();
    while let Some(flag) = flags.next() {
        match flag.as_str() {
            "--llm" if !use_model => use_model = true,
            "--right" if !with_right => with_right = true,
            "--jsonl" if !jsonl => jsonl = true,
            "--candidates" if !candidates => candidates = true,
            "--paced" if schedule == Schedule::Burst => schedule = Schedule::Every(1),
            "--schedule" if schedule == Schedule::Burst => {
                schedule = match flags.next().ok_or(HELP)?.as_str() {
                    "tone" => Schedule::Tone,
                    "random" => Schedule::Random,
                    n => Schedule::Every(n.parse().ok().filter(|n| *n > 0).ok_or(HELP)?),
                }
            }
            _ => return Err(HELP.into()),
        }
    }
    if path.starts_with("--")
        || (candidates && (jsonl || with_right))
        || (schedule != Schedule::Burst && (!use_model || candidates))
    {
        return Err(HELP.into());
    }
    if use_model && !cfg!(feature = "llama") {
        return Err("--llm 需要以 llama 功能編譯：cargo run -p ime-cli --features llama".into());
    }
    let mut typist = if candidates && !use_model {
        Typist::without_model(ime, true)
    } else {
        Typist::new(ime, use_model)?
    };
    let src = std::fs::read_to_string(path).map_err(|e| format!("讀取評估集 {path} 失敗：{e}"))?;
    let mut out = BufWriter::new(io::stdout().lock());
    let (mut total, mut ok) = (0usize, 0usize);
    let (mut covered, mut top3, mut top5) = (0, 0, 0);
    let (mut edits, mut chars) = (0usize, 0usize);

    for (i, line) in src.lines().enumerate() {
        let line_no = i + 1;
        let Some(EvalCase {
            keys,
            want,
            context,
            right,
            alternatives,
        }) = eval_case(line, path, line_no, with_right)?
        else {
            continue;
        };
        let matches = |text: &str| text == want || alternatives.contains(&text);
        total += 1;
        if candidates {
            let (shown, committed_len, job) = typist.job(keys, context);
            let (before, preedit) = shown.split_at(committed_len);
            if matches(&shown) {
                ok += 1;
            } else if let Some(job) = job
                && let Some(base) = job.candidates.first()
                && let Some(pending) = preedit.strip_prefix(base)
                && let Some(index) = job
                    .candidates
                    .iter()
                    .position(|c| matches(&format!("{before}{c}{pending}")))
            {
                covered += 1;
                top3 += usize::from(index < 3);
                top5 += usize::from(index < 5);
            }
            continue;
        }
        let mut screens = Vec::new();
        let got = typist.replay_keys(
            keys,
            context,
            right,
            schedule,
            jsonl.then_some(&mut screens),
            #[cfg(feature = "llama")]
            None,
        );
        let correct = matches(&got);
        let distance = if correct {
            0
        } else {
            std::iter::once(want)
                .chain(alternatives.iter().copied())
                .map(|target| edit_distance(&got, target))
                .min()
                .unwrap()
        };
        ok += usize::from(correct);
        chars += want.chars().count();
        edits += distance;
        if jsonl {
            let frames = screens
                .iter()
                .map(|s| json_str(s))
                .collect::<Vec<_>>()
                .join(",");
            writeln!(
                out,
                r#"{{"line":{line_no},"expected":{},"actual":{},"correct":{correct},"edits":{distance},"screens":[{frames}]}}"#,
                json_str(want),
                json_str(&got)
            )?;
        } else if !correct {
            let expected = std::iter::once(want)
                .chain(alternatives)
                .collect::<Vec<_>>()
                .join("] 或 [");
            writeln!(
                out,
                "✗ {path}:{line_no} {keys:?}\n    期望 {context}[{expected}]{right}\n    得到 {context}[{got}]{right}"
            )?;
        }
    }

    if total == 0 {
        return Err(format!("{path} 沒有任何評估案例").into());
    }
    if candidates {
        let misses = total - ok;
        writeln!(
            out,
            "首輪含正解：前三名 {}/{total}，前五名 {}/{total}",
            ok + top3,
            ok + top5
        )?;
        if misses == 0 {
            writeln!(out, "解碼正確 {ok}/{total}，沒有需要重排的錯句")?;
        } else {
            writeln!(
                out,
                "解碼正確 {ok}/{total}，解碼錯誤中有 {covered}/{misses} 句的正解在首輪候選"
            )?;
        }
        out.flush()?;
        return Ok(ExitCode::SUCCESS);
    }
    if jsonl {
        out.flush()?;
        return Ok(if ok == total {
            ExitCode::SUCCESS
        } else {
            ExitCode::FAILURE
        });
    }
    if chars > 0 {
        writeln!(
            out,
            "每百字最少修正 {:.2} 字（{edits}/{chars}）",
            edits as f64 * 100.0 / chars as f64
        )?;
    }
    let rate = ok as f64 * 100.0 / total as f64;
    writeln!(out, "整句正確 {ok}/{total}（{rate:.1}%）")?;
    out.flush()?;
    Ok(if ok == total {
        ExitCode::SUCCESS
    } else {
        ExitCode::FAILURE
    })
}
