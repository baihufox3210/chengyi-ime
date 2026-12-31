use ime_client_ffi::ImeClient;
use ime_protocol::{KeyEvent, NamedKey, ShellMsg};
use std::time::{Duration, Instant};
fn main() {
    let mut c = ImeClient::new(std::env::args().nth(1).unwrap());
    c.request(
        ShellMsg::FocusIn {
            ctx: 1,
            program: "memory-test".into(),
            caps: 0,
        },
        1,
    );
    let pauses: Vec<u64> = std::env::args()
        .nth(2)
        .unwrap_or_else(|| "45".to_owned())
        .split(',')
        .map(|s| s.parse().expect("expected comma-separated pauses in ms"))
        .collect();
    let mut times = vec![];
    for (line, &pause) in std::io::stdin().lines().zip(pauses.iter().cycle()) {
        let s = line.unwrap();
        for ch in s.chars() {
            let start = Instant::now();
            c.request(
                ShellMsg::Key {
                    ctx: 1,
                    key: KeyEvent::char(ch),
                },
                1,
            );
            assert!(c.is_connected());
            c.take_actions();
            times.push(start.elapsed().as_micros());
        }
        std::thread::sleep(Duration::from_millis(pause));
        c.read_ready();
        c.take_actions();
        c.request(
            ShellMsg::Key {
                ctx: 1,
                key: KeyEvent::named(NamedKey::Escape),
            },
            1,
        );
        assert!(c.is_connected());
        c.take_actions();
    }
    for us in times {
        println!("{us}");
    }
}
