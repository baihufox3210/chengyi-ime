use rustc_hash::{FxBuildHasher, FxHashMap};
use std::cell::Cell;
use std::fmt;
use std::hash::BuildHasher;
use std::sync::Arc;
use std::sync::atomic::{AtomicU32, Ordering};

const MAGIC: &[u8; 8] = b"SNTPAIR\x01";
const MAGIC_V2: &[u8; 8] = b"SNTPAIR\x02";
// V2 stores the high target ID bits in the choice of start/end offsets.
const LOW_BITS: u32 = 14;
const GROUP_SIZE: usize = 1 << LOW_BITS;
const LOW_MASK: u32 = GROUP_SIZE as u32 - 1;
const HEADER: usize = 32;
const ENTRY: usize = 5;
const ENTRY_BITS: u32 = 40;
const SCALE: f32 = 10_000.0;

pub type Bytes = Arc<dyn AsRef<[u8]> + Send + Sync>;

#[derive(Debug, Clone, Copy, Default)]
struct Layout {
    groups: usize,
    packed: bool,
    words: usize,
    pairs: usize,
    id_bits: u32,
    val_min: i64,
    offsets: usize,
    starts: usize,
    caps: usize,
    backoff: Option<usize>,
    blob: usize,
    entries: usize,
}

impl Layout {
    fn new(
        words: usize,
        pairs: usize,
        id_bits: u32,
        val_min: i64,
        has_backoff: bool,
        blob_len: usize,
        packed: bool,
    ) -> Option<(Self, usize)> {
        let table = words.checked_add(1)?.checked_mul(4)?;
        let offsets = HEADER;
        let starts = offsets.checked_add(table)?;
        let groups = if packed {
            words.div_ceil(GROUP_SIZE).max(1)
        } else {
            1
        };
        let rows = words.checked_mul(groups)?;
        let caps = starts.checked_add(rows.checked_add(1)?.checked_mul(4)?)?;
        let after_caps = caps.checked_add(words.checked_mul(4)?)?;
        let (backoff, blob) = if has_backoff {
            (
                Some(after_caps),
                after_caps.checked_add(words.checked_mul(4)?)?,
            )
        } else {
            (None, after_caps)
        };
        let entries = blob.checked_add(blob_len)?;
        let total = entries.checked_add(pairs.checked_mul(if packed { 4 } else { ENTRY })?)?;
        let layout = Layout {
            groups,
            packed,
            words,
            pairs,
            id_bits,
            val_min,
            offsets,
            starts,
            caps,
            backoff,
            blob,
            entries,
        };
        Some((layout, total))
    }
}

// Cache one- and two-character UTF-8 words without retaining dictionary data.
// Table tags never repeat, even if a replacement mapping reuses the same address.
static NEXT_TAG: AtomicU32 = AtomicU32::new(1);
const CACHE_SIZE: usize = 256;
#[derive(Clone, Copy)]
struct CachedId {
    key: u64,
    tag: u32,
    id: u32, // u32::MAX caches a miss
}
thread_local! {
    static IDS: [Cell<CachedId>; CACHE_SIZE] = const {
        [const { Cell::new(CachedId { key: 0, tag: 0, id: 0 }) }; CACHE_SIZE]
    };
}

pub struct PairTable {
    tag: u32,
    data: Bytes,
    layout: Layout,
    slots: Vec<u32>,
    id_mask: u32,
}

impl Default for PairTable {
    fn default() -> Self {
        PairTable {
            tag: 0,
            data: Arc::new(Vec::<u8>::new()),
            layout: Layout::default(),
            slots: Vec::new(),
            id_mask: 0,
        }
    }
}

impl fmt::Debug for PairTable {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("PairTable")
            .field("words", &self.layout.words)
            .field("pairs", &self.layout.pairs)
            .finish()
    }
}

fn u32_at(b: &[u8], at: usize) -> u32 {
    let mut raw = [0u8; 4];
    raw.copy_from_slice(&b[at..at + 4]);
    u32::from_le_bytes(raw)
}

fn bits(n: u64) -> u32 {
    u64::BITS - n.leading_zeros()
}

fn quantize(w: f32) -> Option<i64> {
    let q = (f64::from(w) * f64::from(SCALE)).round();
    if !q.is_finite() || q.abs() >= (1u64 << ENTRY_BITS) as f64 {
        return None;
    }
    let q = q as i64;
    (q as f32 / SCALE == w).then_some(q)
}

fn intern<'a>(w: &'a str, ids: &mut FxHashMap<&'a str, u32>, words: &mut Vec<&'a str>) -> u32 {
    *ids.entry(w).or_insert_with(|| {
        words.push(w);
        (words.len() - 1) as u32
    })
}

fn hash(word: &[u8]) -> u64 {
    FxBuildHasher.hash_one(word)
}

impl PairTable {
    pub fn from_tsv(text: &str) -> Result<Self, String> {
        Self::from_bytes(Arc::new(Self::compile(text)?))
    }

    pub fn load(data: Bytes) -> Result<Self, String> {
        let bytes = (*data).as_ref();
        if bytes.starts_with(MAGIC) || bytes.starts_with(MAGIC_V2) {
            return Self::from_bytes(data);
        }
        let text = std::str::from_utf8((*data).as_ref())
            .map_err(|_| "bigram 不是 UTF-8 文字，也不是二進位檔".to_string())?;
        Self::from_tsv(text)
    }

    pub fn compile(text: &str) -> Result<Vec<u8>, String> {
        let mut words: Vec<&str> = Vec::new();
        let mut ids: FxHashMap<&str, u32> = FxHashMap::default();
        let mut rows: Vec<(u64, i64)> = Vec::new();
        let mut backoffs: Vec<(u32, f32)> = Vec::new();
        for (i, line) in text.lines().enumerate() {
            if line.starts_with('#') || line.trim().is_empty() {
                continue;
            }
            let mut cols = line.split('\t');
            let (Some(prev), Some(next), Some(raw)) = (cols.next(), cols.next(), cols.next())
            else {
                return Err(format!("bigram 第 {} 行欄位不足", i + 1));
            };
            let w: f32 = raw
                .trim()
                .parse()
                .map_err(|_| format!("bigram 第 {} 行加分不是數字", i + 1))?;
            if next.is_empty() {
                if !(w >= 0.0 && w.is_finite()) {
                    return Err(format!(
                        "bigram 第 {} 行退避成本必須是不小於 0 的數字",
                        i + 1
                    ));
                }
                backoffs.push((intern(prev, &mut ids, &mut words), w));
                continue;
            }
            let q = quantize(w).ok_or_else(|| {
                format!(
                    "bigram 第 {} 行加分 {} 超過小數 4 位，無法無損儲存",
                    i + 1,
                    raw.trim()
                )
            })?;
            let a = intern(prev, &mut ids, &mut words);
            let b = intern(next, &mut ids, &mut words);
            let key = (u64::from(a) << 32) | u64::from(b);
            rows.push((key, q));
        }
        rows.sort_unstable_by_key(|r| r.0);
        rows.dedup_by_key(|r| r.0);

        let n = words.len();
        let id_bits = bits(n.saturating_sub(1) as u64).max(1);
        let val_min = rows.iter().map(|r| r.1).min().unwrap_or(0);
        let val_max = rows.iter().map(|r| r.1).max().unwrap_or(0);
        let score_bits = bits((val_max - val_min) as u64);
        // Each extra group costs one u32 per source word. Keep V1 for sparse tables.
        let extra = n
            .div_ceil(GROUP_SIZE)
            .saturating_sub(1)
            .saturating_mul(n)
            .saturating_mul(4);
        let packed = score_bits <= 32 - LOW_BITS && extra < rows.len();
        if !packed && id_bits + score_bits > ENTRY_BITS {
            return Err("bigram 的詞數或加分範圍太大，無法放進 5 bytes".into());
        }
        let blob_len: usize = words.iter().map(|w| w.len()).sum();
        let (layout, total) = Layout::new(
            n,
            rows.len(),
            id_bits,
            val_min,
            !backoffs.is_empty(),
            blob_len,
            packed,
        )
        .ok_or("bigram 太大")?;
        if u32::try_from(blob_len).is_err() || u32::try_from(rows.len()).is_err() {
            return Err("bigram 太大".into());
        }

        let mut out = Vec::with_capacity(total);
        out.extend_from_slice(if packed { MAGIC_V2 } else { MAGIC });
        out.extend_from_slice(&(n as u32).to_le_bytes());
        out.extend_from_slice(&(rows.len() as u32).to_le_bytes());
        out.push(id_bits as u8);
        out.push(u8::from(layout.backoff.is_some()));
        out.extend_from_slice(&[0, 0]);
        out.extend_from_slice(&(blob_len as u32).to_le_bytes());
        out.extend_from_slice(&val_min.to_le_bytes());

        let mut at = 0u32;
        out.extend_from_slice(&at.to_le_bytes());
        for w in &words {
            at += w.len() as u32;
            out.extend_from_slice(&at.to_le_bytes());
        }

        let mut counts = vec![0u32; n * layout.groups + 1];
        let mut caps = vec![None::<i64>; n];
        for &(key, q) in &rows {
            let prev = (key >> 32) as usize;
            let group = if packed {
                (key as u32 >> LOW_BITS) as usize
            } else {
                0
            };
            counts[prev * layout.groups + group + 1] += 1;
            caps[prev] = Some(caps[prev].map_or(q, |c| c.max(q)));
        }
        for i in 0..counts.len() - 1 {
            counts[i + 1] += counts[i];
        }
        for c in &counts {
            out.extend_from_slice(&c.to_le_bytes());
        }
        for cap in &caps {
            let v = cap.map_or(f32::NAN, |q| (q as f32 / SCALE).max(0.0));
            out.extend_from_slice(&v.to_bits().to_le_bytes());
        }
        if layout.backoff.is_some() {
            let mut backoff = vec![0.0f32; n];
            for (prev, w) in backoffs {
                backoff[prev as usize] = w;
            }
            for b in backoff {
                out.extend_from_slice(&b.to_bits().to_le_bytes());
            }
        }
        for w in &words {
            out.extend_from_slice(w.as_bytes());
        }
        for &(key, q) in &rows {
            if packed {
                let e = (((q - val_min) as u32) << LOW_BITS) | (key as u32 & LOW_MASK);
                out.extend_from_slice(&e.to_le_bytes());
                continue;
            }
            let next = key & 0xffff_ffff;
            let e = (((q - val_min) as u64) << id_bits) | next;
            out.extend_from_slice(&e.to_le_bytes()[..ENTRY]);
        }
        debug_assert_eq!(out.len(), total);
        Ok(out)
    }

    pub fn from_bytes(data: Bytes) -> Result<Self, String> {
        let bad = |what: &str| format!("bigram 二進位檔損壞：{what}");
        let b = (*data).as_ref();
        let packed = b.starts_with(MAGIC_V2);
        if b.len() < HEADER || (!packed && !b.starts_with(MAGIC)) {
            return Err("不是 bigram 二進位檔".into());
        }
        let words = u32_at(b, 8) as usize;
        let pairs = u32_at(b, 12) as usize;
        let id_bits = u32::from(b[16]);
        let has_backoff = match b[17] {
            0 => false,
            1 => true,
            _ => return Err(bad("標頭")),
        };
        let blob_len = u32_at(b, 20) as usize;
        let val_min = i64::from_le_bytes(b[24..32].try_into().map_err(|_| bad("標頭"))?);
        if !(1..ENTRY_BITS).contains(&id_bits) {
            return Err(bad("標頭"));
        }
        let (layout, total) = Layout::new(
            words,
            pairs,
            id_bits,
            val_min,
            has_backoff,
            blob_len,
            packed,
        )
        .ok_or_else(|| bad("大小"))?;
        if total != b.len() {
            return Err(bad("長度不符"));
        }
        let sorted = |start: usize, count: usize, last: usize| {
            let mut prev = 0;
            for i in 0..=count {
                let v = u32_at(b, start + 4 * i) as usize;
                if (i == 0 && v != 0) || v < prev {
                    return false;
                }
                prev = v;
            }
            prev == last
        };
        if !sorted(layout.offsets, words, blob_len) {
            return Err(bad("詞位移"));
        }
        if !sorted(layout.starts, words * layout.groups, pairs) {
            return Err(bad("詞組起點"));
        }
        if packed {
            if words == 0 || id_bits != bits((words - 1) as u64).max(1) {
                return Err(bad("標頭"));
            }
            // Only the final group can contain IDs beyond the vocabulary.
            let limit = words - (layout.groups - 1) * GROUP_SIZE;
            for end in (layout.groups..=words * layout.groups).step_by(layout.groups) {
                let at = layout.starts + end * 4;
                for i in u32_at(b, at - 4)..u32_at(b, at) {
                    if (u32_at(b, layout.entries + 4 * i as usize) & LOW_MASK) as usize >= limit {
                        return Err(bad("詞編號"));
                    }
                }
            }
        } else {
            let max_id = (1u64 << id_bits) - 1;
            for i in 0..pairs {
                let at = layout.entries + ENTRY * i;
                let mut raw = [0u8; 8];
                raw[..ENTRY].copy_from_slice(&b[at..at + ENTRY]);
                if (u64::from_le_bytes(raw) & max_id) as usize >= words {
                    return Err(bad("詞編號"));
                }
            }
        }
        let mut table = PairTable {
            tag: NEXT_TAG
                .try_update(Ordering::Relaxed, Ordering::Relaxed, |n| n.checked_add(1))
                .unwrap_or(0),
            data,
            layout,
            slots: Vec::new(),
            id_mask: 0,
        };
        if words > 0 {
            let size = super::hash_capacity(words);
            // Store the one-based ID in the low bits and a hash tag in the rest.
            let id_mask = u32::MAX >> (words as u32).leading_zeros();
            let mut slots = vec![0u32; size];
            for id in 0..words {
                let h = hash(table.word(id));
                let mut i = h as usize & (size - 1);
                while slots[i] != 0 {
                    i = (i + 1) & (size - 1);
                }
                slots[i] = ((h >> 32) as u32 & !id_mask) | (id as u32 + 1);
            }
            table.slots = slots;
            table.id_mask = id_mask;
        }
        Ok(table)
    }

    /// How many different words follow this one in the table.
    pub fn followers(&self, prev: &str) -> usize {
        let Some(id) = self.id(prev) else {
            return 0;
        };
        let groups = self.layout.groups;
        let at = |i: usize| u32_at(self.bytes(), self.layout.starts + 4 * i) as usize;
        at((id + 1) * groups) - at(id * groups)
    }

    fn bytes(&self) -> &[u8] {
        (*self.data).as_ref()
    }

    fn word(&self, id: usize) -> &[u8] {
        let b = self.bytes();
        let at = self.layout.offsets + 4 * id;
        let (lo, hi) = (u32_at(b, at) as usize, u32_at(b, at + 4) as usize);
        &b[self.layout.blob + lo..self.layout.blob + hi]
    }

    fn id(&self, word: &str) -> Option<usize> {
        if self.slots.is_empty() {
            return None;
        }
        let b = word.as_bytes();
        let key = match b {
            [a, b, c] => u32::from_le_bytes([*a, *b, *c, 1]) as u64,
            [a, b, c, d, e, f] => u64::from_le_bytes([*a, *b, *c, *d, *e, *f, 1, 0]),
            _ => return self.lookup_id(word),
        };
        if self.tag == 0 {
            return self.lookup_id(word);
        }
        let slot = (key.wrapping_mul(0x9e3779b97f4a7c15) >> (64 - CACHE_SIZE.ilog2())) as usize;
        IDS.with(|ids| {
            let cached = ids[slot].get();
            if cached.tag == self.tag && cached.key == key {
                return (cached.id != u32::MAX).then_some(cached.id as usize);
            }
            let id = self.lookup_id(word);
            ids[slot].set(CachedId {
                key,
                tag: self.tag,
                id: id.map_or(u32::MAX, |i| i as u32),
            });
            id
        })
    }

    fn lookup_id(&self, word: &str) -> Option<usize> {
        let mask = self.slots.len() - 1;
        let h = hash(word.as_bytes());
        let tag = (h >> 32) as u32 & !self.id_mask;
        let mut i = h as usize & mask;
        loop {
            let slot = self.slots[i];
            if slot == 0 {
                return None;
            }
            if slot & !self.id_mask == tag {
                let id = ((slot & self.id_mask) - 1) as usize;
                if self.word(id) == word.as_bytes() {
                    return Some(id);
                }
            }
            i = (i + 1) & mask;
        }
    }

    fn entry(&self, i: usize) -> (u32, f32) {
        let at = self.layout.entries + ENTRY * i;
        let mut raw = [0u8; 8];
        raw[..ENTRY].copy_from_slice(&self.bytes()[at..at + ENTRY]);
        let e = u64::from_le_bytes(raw);
        let next = (e & ((1u64 << self.layout.id_bits) - 1)) as u32;
        let q = ((e >> self.layout.id_bits) as i64).wrapping_add(self.layout.val_min);
        (next, q as f32 / SCALE)
    }

    fn per_word(&self, start: usize, id: usize) -> u32 {
        u32_at(self.bytes(), start + 4 * id)
    }

    pub fn get(&self, prev: &str, next: &str) -> f32 {
        let Some(a) = self.id(prev) else {
            return 0.0;
        };
        if self.layout.packed {
            let Some(b) = self.id(next) else { return 0.0 };
            let row = a * self.layout.groups + (b >> LOW_BITS);
            let key = b as u32 & LOW_MASK;
            let bytes = self.bytes();
            let at = self.layout.starts + 4 * row;
            let mut lo = u32_at(bytes, at) as usize;
            let mut hi = u32_at(bytes, at + 4) as usize;
            while lo < hi {
                let mid = lo + (hi - lo) / 2;
                let e = u32_at(bytes, self.layout.entries + 4 * mid);
                match (e & LOW_MASK).cmp(&key) {
                    std::cmp::Ordering::Equal => {
                        return self.layout.val_min.wrapping_add(i64::from(e >> LOW_BITS)) as f32
                            / SCALE;
                    }
                    std::cmp::Ordering::Less => lo = mid + 1,
                    std::cmp::Ordering::Greater => hi = mid,
                }
            }
            return 0.0;
        }
        let (mut lo, mut hi) = (
            self.per_word(self.layout.starts, a) as usize,
            self.per_word(self.layout.starts, a + 1) as usize,
        );
        if lo == hi {
            return 0.0;
        }
        let Some(b) = self.id(next) else {
            return 0.0;
        };
        let b = b as u32;
        while lo < hi {
            let mid = lo + (hi - lo) / 2;
            let (id, w) = self.entry(mid);
            match id.cmp(&b) {
                std::cmp::Ordering::Equal => return w,
                std::cmp::Ordering::Less => lo = mid + 1,
                std::cmp::Ordering::Greater => hi = mid,
            }
        }
        0.0
    }

    pub fn cap(&self, prev: &str) -> Option<f32> {
        let a = self.id(prev)?;
        let v = f32::from_bits(self.per_word(self.layout.caps, a));
        (!v.is_nan()).then_some(v)
    }

    pub fn backoff(&self, prev: &str) -> f32 {
        match (self.layout.backoff, self.id(prev)) {
            (Some(start), Some(a)) => f32::from_bits(self.per_word(start, a)),
            _ => 0.0,
        }
    }

    pub fn len(&self) -> usize {
        self.layout.pairs
    }

    pub fn is_empty(&self) -> bool {
        self.layout.pairs == 0
    }
}

#[cfg(test)]
mod tests;
