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
    let last = bad.len() - 4;
    bad[last] |= 0b11; // entry id 3 >= 3 words
    assert!(PairTable::from_bytes(std::sync::Arc::new(bad)).is_err());
    let mut huge = bin;
    huge[8..12].copy_from_slice(&u32::MAX.to_le_bytes());
    assert!(PairTable::from_bytes(std::sync::Arc::new(huge)).is_err());
}

#[test]
fn sparse_or_wide_tables_keep_v1() {
    let wide = binary("甲\t乙\t-20\n乙\t甲\t20\n");
    assert!(!wide.layout.packed);
    assert_eq!(wide.get("乙", "甲"), 20.0);
    let mut text = String::from("甲\t乙\t1\n");
    for i in 0..GROUP_SIZE {
        text.push_str(&format!("{i}\t\t0.5\n"));
    }
    let sparse = binary(&text);
    assert!(!sparse.layout.packed);
    assert_eq!(sparse.get("甲", "乙"), 1.0);
}

#[test]
fn packed_groups_separate_equal_low_ids() {
    let mut text = String::new();
    for source in [0, 2, 3, 4, 5] {
        for i in 0..=GROUP_SIZE {
            text.push_str(&format!("{source}\t{i}\t{}\n", i % 3 + 1));
        }
    }
    let t = binary(&text);
    assert!(t.layout.packed);
    assert_eq!(t.get("0", "0"), 1.0);
    assert_eq!(t.get("0", "16383"), 1.0);
    assert_eq!(t.get("0", "16384"), 2.0);
    assert_eq!(t.get("1", "16384"), 0.0);
    let mut bad = t.bytes().to_vec();
    bad[t.layout.entries + 4 * (t.len() - 1)] |= 1;
    assert!(PairTable::load(Arc::new(bad)).is_err());
}

#[test]
fn cached_ids_and_misses_are_local_to_the_table() {
    let first = binary("甲\t乙\t1\n甲\t\t0.5\n");
    let second = binary("乙\t甲\t2\n甲\t丙丁\t3\n甲\t\t0.75\n");
    for _ in 0..3 {
        assert_eq!(first.get("甲", "乙"), 1.0);
        assert_eq!(first.cap("甲"), Some(1.0));
        assert_eq!(first.backoff("甲"), 0.5);
        assert_eq!(first.id("丙丁"), None);
        assert_eq!(first.id("丙丁"), None);
        assert_eq!(second.get("甲", "丙丁"), 3.0);
        assert_eq!(second.cap("甲"), Some(3.0));
        assert_eq!(second.backoff("甲"), 0.75);
        assert_eq!(second.get("乙", "甲"), 2.0);
    }
}

#[test]
fn cache_collisions_preserve_exact_word_ids() {
    let text: String = (0..1000).map(|i| format!("{i:03}\t甲\t1\n")).collect();
    let t = binary(&text);
    for _ in 0..2 {
        for i in 0..1000 {
            let word = format!("{i:03}");
            assert_eq!(t.id(&word), t.lookup_id(&word));
            assert_eq!(t.id(&word), t.lookup_id(&word));
        }
    }
}

#[test]
fn compact_slots_resolve_hits_and_misses_at_high_occupancy() {
    let text: String = (0..2700).map(|i| format!("word{i}\tword0\t1\n")).collect();
    let t = binary(&text);
    assert_eq!(t.slots.len(), 4096);
    for i in 0..2700 {
        assert_eq!(t.get(&format!("word{i}"), "word0"), 1.0);
        assert_eq!(t.get(&format!("word{i}x"), "word0"), 0.0);
    }
}
