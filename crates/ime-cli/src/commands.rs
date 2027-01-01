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

#[cfg(feature = "llama")]
pub(super) fn type_sim(ime: &Ime) -> CliResult<ExitCode> {
    let mut typist = Typist::new(ime, true)?;
    let mut out = BufWriter::new(io::stdout().lock());
    for line in io::stdin().lock().lines() {
        let line = line?;
        let mut f = line.split('\t');
        let keys = f.next().unwrap_or("");
        let context = f.next().unwrap_or("");
        let steps = typist.type_steps(keys, context);
        writeln!(out, "{keys:?} 前文={context:?}")?;
        for TypingStep {
            key,
            composition,
            candidates,
            best,
            ghost,
        } in steps
        {
            let ghost = ghost.map_or(String::new(), |g| format!("   幽靈={g:?}"));
            writeln!(
                out,
                "  +{key:?} → {composition}   LLM候選={candidates:?} 選={best:?}{ghost}"
            )?;
        }
    }
    out.flush()?;
    Ok(ExitCode::SUCCESS)
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum EvalMode {
    Decoder,
    Model,
    ModelRight,
    ModelPaced,
    ModelPacedRight,
    DecoderRight,
    Candidates,
    ModelCandidates,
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

pub(super) fn eval(ime: &Ime, path: &str, mode: EvalMode) -> CliResult<ExitCode> {
    let paced = matches!(mode, EvalMode::ModelPaced | EvalMode::ModelPacedRight);
    let use_model = paced
        || matches!(
            mode,
            EvalMode::Model | EvalMode::ModelRight | EvalMode::ModelCandidates
        );
    if use_model && !cfg!(feature = "llama") {
        return Err("--llm 需要以 llama 功能編譯：cargo run -p ime-cli --features llama".into());
    }
    let mut typist = match mode {
        EvalMode::Candidates => Typist::without_model(ime, true),
        _ => Typist::new(ime, use_model)?,
    };
    let src = std::fs::read_to_string(path).map_err(|e| format!("讀取評估集 {path} 失敗：{e}"))?;
    let mut out = BufWriter::new(io::stdout().lock());
    let (mut total, mut ok) = (0usize, 0usize);
    let (mut covered, mut top3, mut top5) = (0, 0, 0);
    let (mut edits, mut chars) = (0usize, 0usize);

    for (i, line) in src.lines().enumerate() {
        let line_no = i + 1;
        let line = line.trim_end_matches('\r');
        if line.trim().is_empty() || line.trim_start().starts_with('#') {
            continue;
        }
        let mut fields = line.split('\t');
        let (Some(keys), Some(want)) = (fields.next(), fields.next()) else {
            return Err(format!("{path}:{line_no}：缺少 <TAB> 分隔的期望文字").into());
        };
        let context = fields.next().unwrap_or("");
        let right = if matches!(
            mode,
            EvalMode::DecoderRight | EvalMode::ModelRight | EvalMode::ModelPacedRight
        ) {
            fields
                .next()
                .ok_or_else(|| format!("{path}:{line_no}：需提供前文與後文欄位"))?
        } else {
            ""
        };
        let alternatives: Vec<&str> = fields.filter(|text| !text.is_empty()).collect();
        let matches = |text: &str| text == want || alternatives.contains(&text);
        total += 1;
        if matches!(mode, EvalMode::Candidates | EvalMode::ModelCandidates) {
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
        let got = typist.type_out(keys, context, right, paced);
        chars += want.chars().count();
        if matches(&got) {
            ok += 1;
        } else {
            edits += std::iter::once(want)
                .chain(alternatives.iter().copied())
                .map(|target| edit_distance(&got, target))
                .min()
                .unwrap();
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
    if matches!(mode, EvalMode::Candidates | EvalMode::ModelCandidates) {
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
