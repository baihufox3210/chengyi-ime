// rustc -O --edition=2021 scripts/bench_pair_layout.rs -o /tmp/layout
// /tmp/layout path/to/bigram.bin  (trusted SNTPAIR v1, 18-bit IDs)
use std::{hint::black_box, time::Instant};
fn read(b: &[u8], i: usize) -> usize {
    u32::from_le_bytes(b[i..i + 4].try_into().unwrap()) as usize
}
fn lookup<const PACKED: bool>(
    data: &[u8],
    starts: &[u32],
    groups: usize,
    a: usize,
    b: usize,
) -> usize {
    let (row, key) = if PACKED {
        (a * groups + (b >> 14), b & 16383)
    } else {
        (a, b)
    };
    let (mut l, mut h) = (starts[row] as usize, starts[row + 1] as usize);
    while l < h {
        let i = l + (h - l) / 2;
        let (id, q) = if PACKED {
            let x = read(data, i * 4);
            (x & 16383, x >> 14)
        } else {
            let x = read(data, i * 5);
            (x & 262143, (x >> 18) | ((data[i * 5 + 4] as usize) << 14))
        };
        match id.cmp(&key) {
            std::cmp::Ordering::Equal => return q + 1,
            std::cmp::Ordering::Less => l = i + 1,
            _ => h = i,
        }
    }
    0
}
fn main() {
    let file = std::fs::read(std::env::args().nth(1).unwrap()).unwrap();
    assert_eq!(&file[..8], b"SNTPAIR\x01");
    assert_eq!(file[16], 18);
    let n = read(&file, 8);
    let m = read(&file, 12);
    let groups = n.div_ceil(16384);
    let data = &file[file.len() - 5 * m..];
    let starts: Vec<_> = (0..=n)
        .map(|i| read(&file, 32 + 4 * (n + 1 + i)) as u32)
        .collect();
    let mut packed = Vec::with_capacity(m * 4);
    let mut index = vec![0u32; n * groups + 1];
    let entry = |i: usize| {
        let x = read(data, 5 * i);
        (x & 262143, (x >> 18) | ((data[5 * i + 4] as usize) << 14))
    };
    for a in 0..n {
        for i in starts[a]..starts[a + 1] {
            let (b, q) = entry(i as usize);
            assert!(q < 1 << 18 && b < n);
            index[a * groups + (b >> 14) + 1] += 1;
            packed.extend_from_slice(&(((q << 14) | (b & 16383)) as u32).to_le_bytes());
        }
    }
    for i in 1..index.len() {
        index[i] += index[i - 1]
    }
    println!(
        "{} words, {} pairs, {} -> {} bytes",
        n,
        m,
        file.len(),
        file.len() - m + 4 * (index.len() - starts.len())
    );
    for a in 0..n {
        for i in starts[a]..starts[a + 1] {
            let (b, q) = entry(i as usize);
            assert_eq!(lookup::<true>(&packed, &index, groups, a, b), q + 1);
        }
    }
    let mut seed = 42u64;
    let mut rand = |limit: usize| {
        seed = seed.wrapping_mul(6364136223846793005).wrapping_add(1);
        (seed >> 32) as usize % limit
    };
    for hits in [true, false] {
        let queries: Vec<_> = (0..500000)
            .map(|_| {
                let i = rand(m);
                let a = starts.partition_point(|&s| s as usize <= i) - 1;
                (a, if hits { entry(i).0 } else { rand(n) })
            })
            .collect();
        let old = |(a, b)| lookup::<false>(data, &starts, groups, a, b);
        let new = |(a, b)| lookup::<true>(&packed, &index, groups, a, b);
        for &p in &queries {
            assert_eq!(old(p), new(p));
        }
        let mut times = [vec![], vec![]];
        for r in 0..10 {
            let k = (r + r / 2) % 2;
            let t = Instant::now();
            let sum: usize = if k == 0 {
                queries.iter().copied().map(old).sum()
            } else {
                queries.iter().copied().map(new).sum()
            };
            black_box(sum);
            times[k].push(t.elapsed().as_nanos() / queries.len() as u128);
        }
        for v in &mut times {
            v.sort();
        }
        println!(
            "{} median ns/query {} -> {}",
            if hits { "hit" } else { "random target" },
            times[0][2],
            times[1][2]
        );
    }
}
