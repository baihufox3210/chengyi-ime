use super::*;
use std::collections::HashSet;

const MIN_RUN: usize = 4;
const MAX_RUN: usize = 24;
const MAX_WORD: usize = 6;

fn is_han(c: char) -> bool {
    matches!(c, '\u{4e00}'..='\u{9fff}')
}

fn runs(line: &str) -> impl Iterator<Item = &str> {
    line.split(|c: char| !is_han(c))
        .filter(|r| (MIN_RUN..=MAX_RUN).contains(&r.chars().count()))
}

fn split_words(run: &str, readings: &HashMap<String, Vec<Syllable>>) -> Option<Vec<String>> {
    let chars: Vec<(usize, char)> = run.char_indices().collect();
    let mut words = Vec::new();
    let mut i = 0;
    while i < chars.len() {
        let end_of = |n: usize| chars.get(i + n).map_or(run.len(), |&(b, _)| b);
        let longest = (1..=MAX_WORD.min(chars.len() - i))
            .rev()
            .find(|&n| readings.contains_key(&run[chars[i].0..end_of(n)]))?;
        words.push(run[chars[i].0..end_of(longest)].to_string());
        i += longest;
    }
    Some(words)
}

pub(super) fn corpus_keys(ime: &Ime, every: usize) -> CliResult<ExitCode> {
    let readings = ime.lex.with_exact_tones(true).word_readings();
    let mut out = BufWriter::new(io::stdout().lock());
    let mut seen = HashSet::new();
    let mut n = 0usize;
    for line in io::stdin().lock().lines() {
        for run in runs(&line?) {
            let Some(words) = split_words(run, &readings) else {
                continue;
            };
            let Some(keys) = sentence_keys(&words, &readings) else {
                continue;
            };
            if !seen.insert(run.to_string()) {
                continue;
            }
            n += 1;
            if n.is_multiple_of(every) {
                writeln!(out, "{keys}\t{run}")?;
            }
        }
    }
    out.flush()?;
    Ok(ExitCode::SUCCESS)
}
