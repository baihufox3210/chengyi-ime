use super::*;

pub(super) const REPLAY_CONTEXT_SECS: u64 = 600;

pub(super) fn dachen_keys(syl: &Syllable) -> Option<String> {
    let km = Dachen;
    let find = |want: ZhuyinKey| km.keys().into_iter().find(|&k| km.map(k) == Some(want));
    let mut out = String::new();
    for part in [
        syl.initial.map(ZhuyinKey::Initial),
        syl.medial.map(ZhuyinKey::Medial),
        syl.rime.map(ZhuyinKey::Rime),
    ]
    .into_iter()
    .flatten()
    {
        out.push(find(part)?);
    }
    out.push(find(ZhuyinKey::Tone(syl.tone.unwrap_or(Tone::T1)))?);
    Some(out)
}

pub(super) fn syllable_keys(
    words: &[String],
    readings: &HashMap<String, Vec<Syllable>>,
) -> Option<Vec<String>> {
    let mut keys = Vec::new();
    for w in words {
        let syls: Vec<&Syllable> = match readings.get(w) {
            Some(s) => s.iter().collect(),
            None => w
                .chars()
                .map(|c| readings.get(c.encode_utf8(&mut [0; 4]) as &str)?.first())
                .collect::<Option<_>>()?,
        };
        for syl in syls {
            keys.push(dachen_keys(syl)?);
        }
    }
    Some(keys)
}

pub(super) fn sentence_keys(
    words: &[String],
    readings: &HashMap<String, Vec<Syllable>>,
) -> Option<String> {
    syllable_keys(words, readings).map(|k| k.concat())
}

pub(super) fn char_keys(
    words: &[String],
    readings: &HashMap<String, Vec<Syllable>>,
) -> Option<Vec<usize>> {
    let keys = syllable_keys(words, readings)?;
    (keys.len() == words.iter().map(|w| w.chars().count()).sum::<usize>())
        .then(|| keys.iter().map(String::len).collect())
}

pub(super) fn open_history() -> CliResult<FileStore> {
    let keys = FileKeyStore::new(paths::config_dir().join("keys"));
    let path = paths::data_dir().join(ime_history::FILE_NAME);
    if !keys.has(ime_history::KEY_NAME) || !path.is_file() {
        return Err(format!("找不到輸入紀錄：{}", path.display()).into());
    }
    let key = keys.get_or_create(ime_history::KEY_NAME)?;
    Ok(FileStore::open(path, &key)?)
}

pub(super) struct ReplayOpts {
    pub(super) llm: bool,
    pub(super) show: bool,
    pub(super) first: Option<usize>,
    pub(super) out: Option<String>,
}

pub(super) fn flag_value<'a>(args: &'a [String], name: &str) -> CliResult<Option<&'a str>> {
    let mut hits = args
        .iter()
        .enumerate()
        .filter(|(_, a)| *a == name)
        .map(|(i, _)| i);
    let Some(i) = hits.next() else {
        return Ok(None);
    };
    if hits.next().is_some() {
        return Err(format!("{name} 重複指定").into());
    }
    match args.get(i + 1) {
        Some(v) if !v.starts_with("--") => Ok(Some(v.as_str())),
        _ => Err(format!("{name} 需要一個值").into()),
    }
}

pub(super) fn count_flag(args: &[String], name: &str) -> CliResult<Option<usize>> {
    flag_value(args, name)?
        .map(|v| {
            v.parse::<usize>()
                .ok()
                .filter(|&n| n > 0)
                .ok_or_else(|| format!("{name} 需要正整數").into())
        })
        .transpose()
}

pub(super) fn replay(ime: &Ime, opts: ReplayOpts) -> CliResult<ExitCode> {
    let ReplayOpts {
        llm,
        show,
        first,
        out: out_path,
    } = opts;
    let mut outcomes = String::new();
    if llm && !cfg!(feature = "llama") {
        return Err("--llm 需要以 llama 功能編譯：cargo run -p ime-cli --features llama".into());
    }
    let (history_id, events) = open_history()?.events_with_id()?;
    let readings = ime.lex.word_readings();
    let mut typist = Typist::new(ime, llm)?;
    let mut plain = Typist::new(ime, false)?;
    let mut out = BufWriter::new(io::stdout().lock());
    let (mut total, mut ok, mut skipped) = (0usize, 0usize, 0usize);
    let (mut fixed, mut broken) = (0usize, 0usize);
    let (mut chars, mut right) = (0usize, 0usize);
    let mut last: HashMap<String, (u64, String)> = HashMap::new();

    let (mut choices, mut reverts, mut recorded_chars) = (0usize, 0usize, 0usize);
    for (event_idx, (ts, ev)) in events.into_iter().enumerate() {
        // Count all retained input, including words missing from today's lexicon.
        match &ev {
            HistoryEvent::CandidateChosen { .. } => choices += 1,
            HistoryEvent::AutoCorrectionReverted { .. } => reverts += 1,
            HistoryEvent::Committed { words, .. } => {
                recorded_chars += words.iter().map(|word| word.chars().count()).sum::<usize>();
            }
            _ => {}
        }
        let HistoryEvent::Committed { program, words } = ev else {
            continue;
        };
        let want = words.concat();
        if want.is_empty() {
            continue;
        }
        let Some(keys) = sentence_keys(&words, &readings) else {
            skipped += 1;
            continue;
        };
        let context = last
            .get(&program)
            .filter(|(at, _)| ts.saturating_sub(*at) <= REPLAY_CONTEXT_SECS)
            .map(|(_, t)| t.clone())
            .unwrap_or_default();
        let got = typist.convert(&keys, &context, "");
        if llm {
            let base = plain.convert(&keys, &context, "");
            fixed += usize::from(base != want && got == want);
            broken += usize::from(base == want && got != want);
        }
        total += 1;
        outcomes.push_str(&format!(
            "{history_id}:{event_idx}\t{}\n",
            u8::from(got == want)
        ));
        chars += want.chars().count();
        right += want
            .chars()
            .zip(got.chars())
            .filter(|(a, b)| a == b)
            .count();
        if got == want {
            ok += 1;
        } else if show {
            writeln!(out, "✗ 期望 {want}\n  得到 {got}")?;
        }
        last.insert(program, (ts, want));
        if first.is_some_and(|n| total >= n) {
            break;
        }
    }

    if total == 0 {
        return Err("輸入紀錄裡沒有可重打的句子".into());
    }
    let pct = |a: usize, b: usize| a as f64 * 100.0 / b.max(1) as f64;
    writeln!(
        out,
        "整句正確 {ok}/{total}（{:.1}%），逐字正確 {right}/{chars}（{:.1}%），找不到讀音而略過 {skipped} 句",
        pct(ok, total),
        pct(right, chars)
    )?;
    writeln!(
        out,
        "每百字手動選字 {:.2} 次、撤銷自動修正 {:.2} 次（紀錄 {recorded_chars} 字）",
        pct(choices, recorded_chars),
        pct(reverts, recorded_chars)
    )?;
    if llm {
        writeln!(out, "語言模型改對 {fixed} 句、改錯 {broken} 句")?;
    }
    out.flush()?;
    if let Some(path) = out_path {
        std::fs::write(path, outcomes)?;
    }
    Ok(ExitCode::SUCCESS)
}

#[cfg(test)]
mod flag_tests {
    use super::flag_value;

    fn v(a: &[&str]) -> Vec<String> {
        a.iter().map(|s| s.to_string()).collect()
    }

    #[test]
    fn flag_value_rules() {
        assert_eq!(flag_value(&v(&["--out", "x"]), "--out").unwrap(), Some("x"));
        assert_eq!(flag_value(&v(&["--show"]), "--out").unwrap(), None);
        assert!(flag_value(&v(&["--out", "--show"]), "--out").is_err());
        assert!(flag_value(&v(&["--out"]), "--out").is_err());
        assert!(flag_value(&v(&["--out", "a", "--out", "b"]), "--out").is_err());
    }
}
