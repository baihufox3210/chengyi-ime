use super::*;

const SAMPLE: &str =
    "# c\n他\t\t0.7\n他\t在\t0.5\n他\t是\t1.2345\n。\t再\t18.0426\n好\t再\t-0.25\n的\t。\t0.05\n";

fn binary(text: &str) -> PairTable {
    PairTable::load(Arc::new(PairTable::compile(text).unwrap())).unwrap()
}

#[test]
fn binary_tables_answer_like_the_text_they_came_from() {
    let t = binary(SAMPLE);
    assert_eq!(t.len(), 5);
    assert_eq!(t.get("他", "在"), 0.5);
    assert_eq!(t.get("他", "是"), "1.2345".parse::<f32>().unwrap());
    assert_eq!(t.get("。", "再"), "18.0426".parse::<f32>().unwrap());
    assert_eq!(t.get("好", "再"), -0.25);
    assert_eq!(t.get("的", "。"), 0.05);
    assert_eq!(t.get("他", "再"), 0.0);
    assert_eq!(t.get("沒有", "在"), 0.0);
    assert_eq!(t.cap("他"), Some("1.2345".parse::<f32>().unwrap()));
    assert_eq!(t.cap("好"), Some(0.0));
    assert_eq!(t.cap("在"), None);
    assert_eq!(t.cap("沒有"), None);
    assert_eq!(t.backoff("他"), 0.7);
    assert_eq!(t.backoff("好"), 0.0);
}

#[test]
fn load_reads_both_text_and_binary() {
    let text = PairTable::load(Arc::new(SAMPLE.as_bytes().to_vec())).unwrap();
    let bin = binary(SAMPLE);
    for (a, b) in [
        ("他", "在"),
        ("他", "是"),
        ("。", "再"),
        ("好", "再"),
        ("他", "再"),
    ] {
        assert_eq!(text.get(a, b).to_bits(), bin.get(a, b).to_bits());
    }
    assert!(PairTable::load(Arc::new(vec![0xff, 0xfe])).is_err());
}

#[test]
fn tables_without_back_off_rows_cost_nothing_to_back_off() {
    let t = binary("他\t在\t0.5\n");
    assert_eq!(t.backoff("他"), 0.0);
    assert_eq!(t.get("他", "在"), 0.5);
}

#[test]
fn values_with_more_than_four_decimals_are_rejected() {
    let err = PairTable::compile("他\t在\t0.12345\n").unwrap_err();
    assert!(err.contains("第 1 行"), "{err}");
    assert!(PairTable::compile("他\t在\n").is_err());
    assert!(PairTable::compile("他\t\t-1\n").is_err());
    assert!(PairTable::compile("他\t在\tx\n").is_err());
}

#[test]
fn empty_tables_find_nothing() {
    let t = binary("# 空\n");
    assert!(t.is_empty());
    assert_eq!(t.get("他", "在"), 0.0);
    assert_eq!(t.cap("他"), None);
    assert!(PairTable::default().is_empty());
    assert_eq!(PairTable::default().get("他", "在"), 0.0);
}

#[test]
fn damaged_binaries_are_rejected() {
    let good = PairTable::compile(SAMPLE).unwrap();
    let mut short = good.clone();
    short.pop();
    assert!(PairTable::from_bytes(Arc::new(short)).is_err());
    let mut magic = good.clone();
    magic[0] = b'X';
    assert!(PairTable::from_bytes(Arc::new(magic)).is_err());
    let mut offsets = good.clone();
    offsets[HEADER] = 1;
    assert!(PairTable::from_bytes(Arc::new(offsets)).is_err());
    let mut flags = good;
    flags[17] = 7;
    assert!(PairTable::from_bytes(Arc::new(flags)).is_err());
}

#[test]
fn large_vocabularies_keep_every_pair_exact() {
    let mut text = String::new();
    let mut want = Vec::new();
    for i in 0..70_000u32 {
        let q = (i * 7919) % 180_000 + 500;
        let w = format!("{}.{:04}", q / 10_000, q % 10_000);
        text.push_str(&format!("p{}\tn{i}\t{w}\n", i % 300));
        want.push((
            format!("p{}", i % 300),
            format!("n{i}"),
            w.parse::<f32>().unwrap(),
        ));
    }
    let t = binary(&text);
    assert!(t.layout.id_bits > 16);
    for (a, b, w) in &want {
        assert_eq!(t.get(a, b).to_bits(), w.to_bits(), "{a} {b}");
    }
}

#[test]
fn corrupt_binary_is_rejected_not_panicking() {
    let bin = PairTable::compile("甲\t乙\t1.5\n乙\t丙\t0.5\n").unwrap();
    assert!(PairTable::from_bytes(std::sync::Arc::new(bin.clone())).is_ok());
    for n in 0..bin.len() {
        let _ = PairTable::from_bytes(std::sync::Arc::new(bin[..n].to_vec()));
    }
    let mut bad = bin.clone();
    let last = bad.len() - 5;
    bad[last] |= 0b11; // entry id 3 >= 3 words
    assert!(PairTable::from_bytes(std::sync::Arc::new(bad)).is_err());
    let mut huge = bin;
    huge[8..12].copy_from_slice(&u32::MAX.to_le_bytes());
    assert!(PairTable::from_bytes(std::sync::Arc::new(huge)).is_err());
}
