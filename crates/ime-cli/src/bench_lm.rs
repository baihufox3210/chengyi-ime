use super::*;

#[cfg(not(feature = "llama"))]
pub(super) fn bench_lm(_: &Ime, _: &[String]) -> CliResult<ExitCode> {
    Err("bench-lm 需要以 llama 功能編譯：cargo run -p ime-cli --features llama".into())
}

#[cfg(feature = "llama")]
fn split_sentences(text: &str) -> Vec<String> {
    let mut out = Vec::new();
    for line in text
        .lines()
        .map(str::trim)
        .filter(|l| !l.is_empty() && !l.starts_with('#'))
    {
        for piece in line.split_inclusive(['。', '！', '？', '；', '!', '?', ';']) {
            let piece = piece.trim();
            if piece.chars().count() >= 4 {
                out.push(piece.to_string());
            }
        }
    }
    out
}

#[cfg(feature = "llama")]
pub(super) fn bench_lm(ime: &Ime, args: &[String]) -> CliResult<ExitCode> {
    use ime_predictor::LanguageModel;
    const BPC_CHARS: usize = 100;
    let history = args.iter().any(|a| a == "--history");
    let corpus = flag_value(args, "--corpus")?;
    let mut id_prefix = String::new();
    let mut sentences = match (history, corpus) {
        (true, None) => {
            let (history_id, events) = open_history()?.events_with_id()?;
            id_prefix = format!("{history_id}:");
            events
                .into_iter()
                .filter_map(|(_, ev)| match ev {
                    HistoryEvent::Committed { words, .. } => Some(words.concat()),
                    _ => None,
                })
                .filter(|s| s.chars().count() >= 4)
                .collect()
        }
        (false, Some(path)) => split_sentences(&std::fs::read_to_string(path)?),
        _ => return Err("bench-lm 需要 --corpus 檔案 或 --history 其中一個".into()),
    };
    if let Some(n) = count_flag(args, "--limit")? {
        sentences.truncate(n);
    }
    if sentences.is_empty() {
        return Err("沒有可用的句子".into());
    }
    let exact = ime.lex.with_exact_tones(true);
    let readings = exact.word_readings();
    let mut model = load_model()?;

    let mut nats = 0.0f64;
    let mut chars = 0usize;
    let mut rows = String::new();
    let mut unscored = 0usize;
    for (i, s) in sentences.iter().enumerate() {
        let s: String = s.chars().take(BPC_CHARS).collect();
        let Some(lp) = model
            .score("", std::slice::from_ref(&s))
            .and_then(|v| v.first().copied())
        else {
            unscored += 1;
            continue;
        };
        nats += f64::from(-lp);
        chars += s.chars().count();
        rows.push_str(&format!("b\t{id_prefix}{i}\t{:.4}\n", -lp));
    }

    let (mut n, mut top1, mut recip, mut margin) = (0usize, 0usize, 0.0f64, 0.0f64);
    let mut by_len = [(0usize, 0usize); 2];
    let mut candidates = 0usize;
    for (i, s) in sentences.iter().enumerate() {
        for (k, case) in bench::homophone_cases(s, &exact, &readings)
            .into_iter()
            .enumerate()
        {
            let Some(scores) = model.score(&case.prefix, &case.cands) else {
                continue;
            };
            let Some(o) = bench::judge(&scores) else {
                continue;
            };
            n += 1;
            candidates += case.cands.len();
            top1 += usize::from(o.rank == 0);
            recip += 1.0 / (o.rank + 1) as f64;
            margin += f64::from(o.margin.clamp(-20.0, 20.0));
            let slot = &mut by_len[usize::from(case.word_chars > 1)];
            slot.0 += 1;
            slot.1 += usize::from(o.rank == 0);
            rows.push_str(&format!(
                "h\t{id_prefix}{i}.{k}\t{}\n",
                u8::from(o.rank == 0)
            ));
        }
    }
    if n == 0 {
        return Err("沒有產生任何同音詞題目".into());
    }
    let pct = |a: usize, b: usize| a as f64 * 100.0 / b.max(1) as f64;
    let (lo, hi) = bench::wilson(top1, n);
    println!(
        "句子 {}（無法評分 {unscored}），評分字數 {chars}",
        sentences.len()
    );
    println!(
        "每字位元數 {:.4} bits/char（每字困惑度 {:.2}）",
        nats / std::f64::consts::LN_2 / chars as f64,
        (nats / chars as f64).exp()
    );
    println!(
        "同音詞判別 {n} 題（平均 {:.1} 個候選）：首選正確 {:.1}%（95% 信賴區間 {lo:.1}–{hi:.1}），MRR {:.3}，平均分差 {:.2} nats",
        candidates as f64 / n as f64,
        pct(top1, n),
        recip / n as f64,
        margin / n as f64
    );
    for (label, (t, ok)) in ["單字詞", "多字詞"].iter().zip(by_len) {
        println!("  {label} {t} 題：{:.1}%", pct(ok, t));
    }
    if let Some(path) = flag_value(args, "--out")? {
        std::fs::write(path, rows)?;
    }
    Ok(ExitCode::SUCCESS)
}
