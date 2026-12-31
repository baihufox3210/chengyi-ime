// cargo run --release -p ime-core --example lookup -- english.txt bigram.bin bigram.tsv
use ime_core::lexicon::{EnglishLexicon, PairTable};
use std::{
    fs::File,
    hint::black_box,
    io::{BufRead, BufReader},
    sync::Arc,
    time::Instant,
};

fn measure<T>(label: &str, words: &[String], f: impl Fn(&str) -> T) {
    let mut times = Vec::new();
    for _ in 0..11 {
        let start = Instant::now();
        for word in words {
            black_box(f(black_box(word)));
        }
        times.push(start.elapsed().as_nanos() as f64 / words.len() as f64);
    }
    times.sort_by(f64::total_cmp);
    println!("{label} {:.2} ns", times[5]);
}

fn shuffle(words: &mut [String]) {
    let mut seed = 42u64;
    for i in 1..words.len() {
        seed = seed.wrapping_mul(6364136223846793005).wrapping_add(1);
        words.swap(i, (seed >> 32) as usize % (i + 1));
    }
}

fn main() {
    let mut args = std::env::args().skip(1);
    let src = std::fs::read_to_string(args.next().unwrap()).unwrap();
    let lex = EnglishLexicon::from_list(&src).unwrap();
    let mut words: Vec<_> = src
        .lines()
        .filter(|s| !s.starts_with('#') && !s.trim().is_empty())
        .map(|s| s.split('\t').next().unwrap().trim().to_lowercase())
        .collect();
    shuffle(&mut words);
    let missing: Vec<_> = words.iter().map(|w| format!("{w}~")).collect();
    assert!(words.iter().all(|w| lex.contains(w)));
    assert!(missing.iter().all(|w| !lex.contains(w)));
    measure("english-hit", &words, |w| lex.freq(w));
    measure("english-miss", &missing, |w| lex.freq(w));
    let sample = &words[..words.len().min(256)];
    measure("completion", sample, |w| {
        lex.completions(&w.chars().take(2).collect::<String>(), 8)
    });
    measure("correction", sample, |w| lex.corrections(w, 8));
    let table = PairTable::load(Arc::new(std::fs::read(args.next().unwrap()).unwrap())).unwrap();
    let mut sources: Vec<_> = BufReader::new(File::open(args.next().unwrap()).unwrap())
        .lines()
        .map(Result::unwrap)
        .filter(|line| !line.starts_with('#') && !line.is_empty())
        .take_while(|line| line.split('\t').nth(1) == Some(""))
        .map(|line| line.split('\t').next().unwrap().to_owned())
        .collect();
    assert!(!sources.is_empty(), "expected initial backoff rows");
    shuffle(&mut sources);
    let absent: Vec<_> = sources.iter().map(|w| format!("{w}~")).collect();
    println!(
        "{} English words, {} bigram sources",
        words.len(),
        sources.len()
    );
    measure("bigram-id-hit", &sources, |w| table.backoff(w));
    measure("bigram-id-miss", &absent, |w| table.backoff(w));
}
