use ime_client_ffi::ImeClient;
use ime_protocol::{Action, KeyEvent, NamedKey, ShellMsg};
use std::time::{Duration, Instant};

const SETTLE: Duration = Duration::from_millis(600);
const LIMIT: Duration = Duration::from_secs(4);

fn preedit(actions: &[(u64, Action)]) -> Option<String> {
    actions.iter().rev().find_map(|(_, a)| match a {
        Action::Preedit { segments, .. } => {
            Some(segments.iter().map(|s| s.text.as_str()).collect())
        }
        _ => None,
    })
}

fn main() {
    let mut args = std::env::args().skip(1);
    let endpoint = args
        .next()
        .unwrap_or_else(ime_platform::paths::ipc_endpoint);
    let rounds: usize = args
        .next()
        .and_then(|s| s.parse().ok())
        .filter(|&n| n > 0)
        .unwrap_or(5);
    let sentences: Vec<String> = if args.len() == 0 {
        ["ji394su3", "rup wu0 wu0 fu4cp3cl3", "qu04su32k7"]
            .map(String::from)
            .to_vec()
    } else {
        args.collect()
    };
    let mut c = ImeClient::new(endpoint);
    let focus = ShellMsg::FocusIn {
        ctx: 1,
        program: "latency".into(),
        caps: 0,
    };
    c.request(focus, 1);
    if !c.is_connected() {
        eprintln!("無法連線到 daemon");
        std::process::exit(1);
    }
    for sentence in &sentences {
        let mut key_ms = Vec::new();
        let mut first_fix = Vec::new();
        let mut last_fix = Vec::new();
        let mut shown = String::new();
        let mut fixed = String::new();
        for _ in 0..rounds {
            let mut last = Instant::now();
            for ch in sentence.chars() {
                last = Instant::now();
                c.request(
                    ShellMsg::Key {
                        ctx: 1,
                        key: KeyEvent::char(ch),
                    },
                    1,
                );
                if !c.is_connected() {
                    eprintln!("按鍵請求逾時或連線中斷");
                    std::process::exit(1);
                }
                key_ms.push(last.elapsed().as_secs_f64() * 1e3);
            }
            let mut text = preedit(&c.take_actions()).unwrap_or_default();
            shown = text.clone();
            let mut changes = Vec::new();
            let mut quiet = Instant::now();
            while quiet.elapsed() < SETTLE && last.elapsed() < LIMIT {
                c.read_ready();
                if let Some(t) = preedit(&c.take_actions())
                    && t != text
                {
                    changes.push(last.elapsed().as_secs_f64() * 1e3);
                    text = t;
                    quiet = Instant::now();
                }
                std::thread::sleep(Duration::from_millis(1));
            }
            fixed = text;
            if let (Some(a), Some(b)) = (changes.first(), changes.last()) {
                first_fix.push(*a);
                last_fix.push(*b);
            }
            c.request(
                ShellMsg::Key {
                    ctx: 1,
                    key: KeyEvent::named(NamedKey::Escape),
                },
                1,
            );
            c.take_actions();
            std::thread::sleep(Duration::from_millis(1500));
        }
        let p95 = |v: &mut Vec<f64>| {
            v.sort_by(f64::total_cmp);
            let index = (v.len() * 95).div_ceil(100).saturating_sub(1);
            v.get(index).copied()
        };
        let Some(key_p95) = p95(&mut key_ms) else {
            continue;
        };
        let key_p99 = key_ms[(key_ms.len() * 99).div_ceil(100) - 1];
        println!(
            "{sentence:?}: 按鍵往返中位 {:.2} ms，p95 {key_p95:.2} ms，p99 {key_p99:.2} ms；{shown} → {fixed}；非同步更新 {}/{} 次，首次 p95 {} ms，最後 p95 {} ms",
            key_ms[key_ms.len() / 2],
            first_fix.len(),
            rounds,
            p95(&mut first_fix).map_or("-".into(), |v| format!("{v:.1}")),
            p95(&mut last_fix).map_or("-".into(), |v| format!("{v:.1}")),
        );
    }
}
