//! Exercise an installed daemon on an isolated upgrade-test profile.
use ime_history::{FileStore, HistoryEvent, HistoryStore};
use ime_platform::{FileKeyStore, paths, transport};
use ime_protocol::*;
use std::time::Duration;

const ITEMS: [(&str, &str); 4] = [
    ("松鹿", "ㄙㄨㄥ ㄌㄨˋ"),
    ("雲岬", "ㄩㄣˊ ㄐㄧㄚˇ"),
    ("青嶼", "ㄑㄧㄥ ㄩˇ"),
    ("晴灣", "ㄑㄧㄥˊ ㄨㄢ"),
];

fn admin(req: AdminReq) -> AdminReply {
    let mut stream = transport::connect(&paths::ipc_endpoint()).unwrap();
    write_frame(&mut stream, &Frame::Admin { id: 1, req }).unwrap();
    match read_frame(&mut stream).unwrap() {
        Frame::AdminReply { id: 1, reply } => reply,
        _ => panic!("Expected admin reply"),
    }
}

fn commit(n: usize) {
    let mut stream = transport::connect(&paths::ipc_endpoint()).unwrap();
    let focus = ShellMsg::FocusIn {
        ctx: 1,
        program: format!("upgrade-test-{n}"),
        caps: 0,
    };
    let keys = "su3cl3"
        .chars()
        .map(KeyEvent::char)
        .chain([KeyEvent::named(NamedKey::Enter)]);
    let mut text = String::new();
    for (i, msg) in std::iter::once(focus)
        .chain(keys.map(|key| ShellMsg::Key { ctx: 1, key }))
        .enumerate()
    {
        let id = i as u32 + 1;
        write_frame(&mut stream, &Frame::Request { id, msg }).unwrap();
        loop {
            match read_frame(&mut stream).unwrap() {
                Frame::Push { .. } => continue,
                Frame::Response { id: reply, resp } if reply == id => {
                    for action in resp.actions {
                        if let Action::Commit(s) = action {
                            text += &s;
                        }
                    }
                    break;
                }
                _ => panic!("Expected input response"),
            }
        }
    }
    assert_eq!(text, "你好");
}

fn verify(n: usize) {
    let keys = FileKeyStore::new(paths::config_dir().join("keys"));
    let path = paths::data_dir().join(ime_history::FILE_NAME);
    assert!(path.is_file() && keys.has(ime_history::KEY_NAME));
    let key = keys.get_or_create(ime_history::KEY_NAME).unwrap();
    let store = FileStore::open(path.clone(), &key).unwrap();
    // Commits are persisted by the background recorder.
    for _ in 0..100 {
        let events = store.events().unwrap();
        if (1..=n).all(|i|events.iter().any(|(_,e)|matches!(e,HistoryEvent::Committed{program,words} if program==&format!("upgrade-test-{i}") && words.concat()=="你好"))) {
            let integrity=store.verify().unwrap();
            assert!(integrity.is_intact());
            let bytes=std::fs::read(&path).unwrap();
            for &(text,reading) in &ITEMS[..n] {
                assert!(events.iter().any(|(_,e)|matches!(e, HistoryEvent::WordAdded{text:t,zhuyin:z} if t==text && z==reading)));
                assert!(!bytes.windows(text.len()).any(|b|b==text.as_bytes()));
            }
            assert!(!bytes.windows(6).any(|b|b=="你好".as_bytes()));
            println!("Verified {n} dictionary entries and {n} committed inputs, {} intact records",integrity.records);
            return;
        }
        std::thread::sleep(Duration::from_millis(100));
    }
    panic!("Expected committed input missing from history");
}

fn main() {
    let args: Vec<_> = std::env::args().collect();
    assert!(
        paths::config_dir().join(".upgrade-test").is_file(),
        "Disposable test profile required"
    );
    let n: usize = args[2].parse().unwrap();
    assert!((1..=ITEMS.len()).contains(&n));
    assert_eq!(
        admin(AdminReq::Version),
        AdminReply::Version(args[1].clone())
    );
    let write = args[3] == "write";
    let before = n - usize::from(write);
    let AdminReply::Words { words, .. } = admin(AdminReq::ListWords) else {
        panic!("Cannot read dictionary")
    };
    for &(text, reading) in &ITEMS[..before] {
        assert!(
            words
                .iter()
                .any(|w| w.manual && w.text == text && w.zhuyin == reading)
        );
    }
    if write {
        let (text, zhuyin) = ITEMS[n - 1];
        assert!(!words.iter().any(|w| w.text == text));
        assert_eq!(
            admin(AdminReq::AddWord {
                text: text.into(),
                zhuyin: zhuyin.into()
            }),
            AdminReply::Done
        );
        commit(n);
    }
    verify(n);
}
