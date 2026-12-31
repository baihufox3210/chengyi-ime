use super::pairs::Bytes;
use super::serial::{Reader, Writer};
use crate::syllable::Syllable;
use std::cmp::Ordering;
use std::ops::Range;

const TONE_MASK: u32 = 0xffff_ff00;

pub(super) fn pack(syls: &[Syllable]) -> Vec<u32> {
    syls.iter().map(Syllable::pack).collect()
}

pub(super) fn tone_of(code: u32) -> u32 {
    code & !TONE_MASK
}

fn cmp_toneless(a: &[u32], b: &[u32]) -> Ordering {
    a.iter()
        .zip(b)
        .map(|(x, y)| (x & TONE_MASK).cmp(&(y & TONE_MASK)))
        .find(|o| o.is_ne())
        .unwrap_or_else(|| a.len().cmp(&b.len()))
}

fn starts_with_toneless(key: &[u32], base: &[u32]) -> bool {
    key.len() >= base.len()
        && key
            .iter()
            .zip(base)
            .all(|(x, y)| x & TONE_MASK == y & TONE_MASK)
}

// All V2 numeric columns are little-endian and four-byte aligned. The
// mapping owns the bytes; no reference escapes the lifetime of the column.
enum Column<T> {
    Owned(Vec<T>),
    Mapped(Bytes, Range<usize>),
}

impl<T> Default for Column<T> {
    fn default() -> Self {
        Self::Owned(Vec::new())
    }
}

impl<T> Column<T> {
    fn building(&mut self) -> &mut Vec<T> {
        match self {
            Self::Owned(v) => v,
            Self::Mapped(..) => unreachable!("mapped index is immutable"),
        }
    }
}

impl<T: bytemuck::Pod> std::ops::Deref for Column<T> {
    type Target = [T];
    fn deref(&self) -> &[T] {
        match self {
            Self::Owned(v) => v,
            Self::Mapped(data, range) => bytemuck::cast_slice(&(**data).as_ref()[range.clone()]),
        }
    }
}

impl<T: bytemuck::Pod> Column<T> {
    fn read(
        r: &mut Reader,
        backing: Option<&Bytes>,
        decode: impl Fn(&[u8]) -> T,
    ) -> Result<Self, String> {
        let width = size_of::<T>();
        let count = r.len(width)?;
        let start = r.position();
        let bytes = r.take(count * width)?;
        if cfg!(target_endian = "little")
            && let Some(data) = backing
            && bytemuck::try_cast_slice::<u8, T>(bytes).is_ok()
        {
            return Ok(Self::Mapped(data.clone(), start..r.position()));
        }
        Ok(Self::Owned(bytes.chunks_exact(width).map(decode).collect()))
    }
}

struct FirstSyllable {
    groups: Range<usize>,
    single_end: usize,
}

#[derive(Default)]
pub(super) struct Index {
    keys: Column<u32>,
    // Cumulative ends: [key, slot] and [text byte, f32 cost bits].
    groups: Column<[u32; 2]>,
    slots: Column<[u32; 2]>,
    text: Column<u8>,
    max_len: usize,
    // First toneless syllable -> contiguous group range in large dictionaries.
    first: rustc_hash::FxHashMap<u32, FirstSyllable>,
}

impl std::fmt::Debug for Index {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Index")
            .field("groups", &self.group_count())
            .field("slots", &self.len())
            .finish()
    }
}

#[derive(Debug, Clone, Copy)]
struct Row {
    key: u32,
    len: u8,
    text: u32,
    text_len: u16,
    value: f64,
}

#[derive(Debug, Default)]
pub(super) struct Rows {
    keys: Vec<u32>,
    text: String,
    rows: Vec<Row>,
}

impl Rows {
    pub(super) fn push(&mut self, key: &[Syllable], text: &str, value: f64) -> bool {
        let (Ok(len), Ok(text_len)) = (u8::try_from(key.len()), u16::try_from(text.len())) else {
            return false;
        };
        let (Ok(key_off), Ok(text_off)) = (
            u32::try_from(self.keys.len()),
            u32::try_from(self.text.len()),
        ) else {
            return false;
        };
        self.keys.extend(key.iter().map(Syllable::pack));
        self.text.push_str(text);
        self.rows.push(Row {
            key: key_off,
            len,
            text: text_off,
            text_len,
            value,
        });
        true
    }

    fn key(&self, r: &Row) -> &[u32] {
        &self.keys[r.key as usize..r.key as usize + r.len as usize]
    }

    fn text_of(&self, r: &Row) -> &str {
        &self.text[r.text as usize..r.text as usize + r.text_len as usize]
    }

    pub(super) fn merge(&mut self, combine: impl Fn(f64, f64) -> f64) {
        let mut rows = std::mem::take(&mut self.rows);
        rows.sort_unstable_by(|a, b| {
            cmp_toneless(self.key(a), self.key(b))
                .then_with(|| self.key(a).cmp(self.key(b)))
                .then_with(|| self.text_of(a).cmp(self.text_of(b)))
        });
        let mut merged: Vec<Row> = Vec::with_capacity(rows.len());
        for r in rows {
            match merged.last_mut() {
                Some(last)
                    if self.key(last) == self.key(&r) && self.text_of(last) == self.text_of(&r) =>
                {
                    last.value = combine(last.value, r.value);
                }
                _ => merged.push(r),
            }
        }
        merged.shrink_to_fit();
        self.rows = merged;
    }

    pub(super) fn total(&self) -> f64 {
        self.rows.iter().map(|r| r.value).sum()
    }

    pub(super) fn iter(&self) -> impl Iterator<Item = (Vec<Syllable>, &str, f64)> {
        self.packed_entries().map(|(text, key, value)| {
            (
                key.iter().copied().map(Syllable::unpack).collect(),
                text,
                value,
            )
        })
    }

    pub(super) fn packed_entries(&self) -> impl Iterator<Item = (&str, &[u32], f64)> {
        self.rows
            .iter()
            .map(|r| (self.text_of(r), self.key(r), r.value))
    }

    pub(super) fn into_index(
        self,
        cost: impl Fn(f64) -> f32,
        adjust: impl Fn(&[u32], &mut [(&str, f32)]),
    ) -> Index {
        let mut index = Index::default();
        let mut pending: Vec<(&str, f32)> = Vec::new();
        let mut start = 0;
        while start < self.rows.len() {
            let key = self.key(&self.rows[start]);
            let end = start
                + self.rows[start..]
                    .iter()
                    .take_while(|r| self.key(r) == key)
                    .count();
            pending.clear();
            pending.extend(
                self.rows[start..end]
                    .iter()
                    .map(|r| (self.text_of(r), cost(r.value))),
            );
            adjust(key, &mut pending);
            pending.sort_by(|a, b| a.1.total_cmp(&b.1).then_with(|| a.0.cmp(b.0)));
            index.push_group(key, &pending);
            start = end;
        }
        index.shrink();
        index
    }
}

fn start(rows: &[[u32; 2]], i: usize, field: usize) -> usize {
    if i == 0 {
        0
    } else {
        rows[i - 1][field] as usize
    }
}

struct Keys<'a> {
    codes: &'a [u32],
    groups: &'a [[u32; 2]],
}

impl<'a> Keys<'a> {
    fn key(&self, i: usize) -> &'a [u32] {
        &self.codes[start(self.groups, i, 0)..self.groups[i][0] as usize]
    }

    fn partition(&self, mut lo: usize, mut hi: usize, matches: impl Fn(&[u32]) -> bool) -> usize {
        while lo < hi {
            let mid = lo + (hi - lo) / 2;
            if matches(self.key(mid)) {
                lo = mid + 1;
            } else {
                hi = mid;
            }
        }
        lo
    }
}

impl Index {
    fn push_group(&mut self, key: &[u32], entries: &[(&str, f32)]) {
        self.max_len = self.max_len.max(key.len());
        self.keys.building().extend_from_slice(key);
        for &(text, cost) in entries {
            self.text.building().extend_from_slice(text.as_bytes());
            self.slots
                .building()
                .push([self.text.len() as u32, cost.to_bits()]);
        }
        self.groups
            .building()
            .push([self.keys.len() as u32, self.slots.len() as u32]);
    }

    fn shrink(&mut self) {
        self.keys.building().shrink_to_fit();
        self.groups.building().shrink_to_fit();
        self.slots.building().shrink_to_fit();
        self.text.building().shrink_to_fit();
        self.index_first();
    }

    fn index_first(&mut self) {
        if self.groups.len() < 1024 {
            return;
        }
        let keys = self.keys();
        let mut first = rustc_hash::FxHashMap::default();
        let mut i = 0;
        while i < keys.groups.len() {
            let code = keys.key(i)[0] >> 8;
            let end = keys.partition(i + 1, keys.groups.len(), |key| key[0] >> 8 == code);
            let single_end = keys.partition(i, end, |key| key.len() == 1);
            first.insert(
                code,
                FirstSyllable {
                    groups: i..end,
                    single_end,
                },
            );
            i = end;
        }
        self.first = first;
    }

    fn search(&self, base: &[u32]) -> (Keys<'_>, Range<usize>) {
        let keys = self.keys();
        let mut range = if self.first.is_empty() || base.is_empty() {
            0..keys.groups.len()
        } else {
            self.first
                .get(&(base[0] >> 8))
                .map(|f| f.groups.clone())
                .unwrap_or_default()
        };
        if self.first.is_empty() || base.len() > 1 {
            range.start = keys.partition(range.start, range.end, |key| {
                cmp_toneless(key, base) == Ordering::Less
            });
        }
        (keys, range)
    }

    pub(super) fn max_len(&self) -> usize {
        self.max_len
    }
    pub(super) fn len(&self) -> usize {
        self.slots.len()
    }
    pub(super) fn is_empty(&self) -> bool {
        self.groups.is_empty()
    }
    pub(super) fn group_count(&self) -> usize {
        self.groups.len()
    }

    fn keys(&self) -> Keys<'_> {
        Keys {
            codes: &self.keys,
            groups: &self.groups,
        }
    }
    pub(super) fn key(&self, i: usize) -> &[u32] {
        self.keys().key(i)
    }

    pub(super) fn entries(&self, i: usize) -> impl Iterator<Item = (&str, f32)> {
        let groups = &*self.groups;
        let slots = &*self.slots;
        let text = &*self.text;
        let first = start(groups, i, 1);
        let end = groups[i][1] as usize;
        let offset = start(slots, first, 0);
        // Validate the UTF-8 slice once for the whole reading, even for many homophones.
        let words = std::str::from_utf8(&text[offset..slots[end - 1][0] as usize])
            .expect("validated group");
        (first..end).map(move |j| {
            let [until, bits] = slots[j];
            (
                &words[start(slots, j, 0) - offset..until as usize - offset],
                f32::from_bits(bits),
            )
        })
    }

    pub(super) fn sounding(&self, base: &[u32]) -> Range<usize> {
        if let [code] = base
            && !self.first.is_empty()
        {
            return self
                .first
                .get(&(code >> 8))
                .map_or(0..0, |f| f.groups.start..f.single_end);
        }
        let (keys, range) = self.search(base);
        range.start..keys.partition(range.start, range.end, |key| {
            cmp_toneless(key, base) == Ordering::Equal
        })
    }
    pub(super) fn get(&self, key: &[u32]) -> Option<usize> {
        self.sounding(key).find(|&i| self.key(i) == key)
    }
    pub(super) fn longer(&self, base: &[u32]) -> impl Iterator<Item = usize> {
        let (keys, range) = self.search(base);
        let hi = keys.partition(range.start, range.end, |key| {
            starts_with_toneless(key, base)
        });
        (range.start..hi).filter(move |&i| keys.key(i).len() > base.len())
    }
    pub(super) fn has_prefix(&self, base: &[u32]) -> bool {
        if let [code] = base
            && !self.first.is_empty()
        {
            return self.first.contains_key(&(code >> 8));
        }
        let (keys, range) = self.search(base);
        !range.is_empty() && starts_with_toneless(keys.key(range.start), base)
    }

    pub(super) fn write(&self, w: &mut Writer) {
        w.slice_u32(&self.keys);
        for column in [&self.groups, &self.slots] {
            w.len(column.len());
            for &[a, b] in column.iter() {
                w.u32(a);
                w.u32(b);
            }
        }
        w.len(self.text.len());
        w.raw(&self.text);
        w.align4();
    }

    pub(super) fn read(
        r: &mut Reader,
        version: u32,
        backing: Option<&Bytes>,
    ) -> Result<Self, String> {
        if version == 1 {
            return Self::read_v1(r);
        }
        let pair = |b: &[u8]| {
            [
                u32::from_le_bytes(b[..4].try_into().unwrap()),
                u32::from_le_bytes(b[4..].try_into().unwrap()),
            ]
        };
        let mut index = Self {
            keys: Column::read(r, backing, |b| u32::from_le_bytes(b.try_into().unwrap()))?,
            groups: Column::read(r, backing, pair)?,
            slots: Column::read(r, backing, pair)?,
            text: Column::read(r, backing, |b| b[0])?,
            max_len: 0,
            first: Default::default(),
        };
        r.take((4 - r.position() % 4) % 4)?;
        index.validate()?;
        Ok(index)
    }

    fn read_v1(r: &mut Reader) -> Result<Self, String> {
        let keys = r.vec_u32()?;
        let n = r.len(9)?;
        let mut groups: Vec<[u32; 2]> = Vec::with_capacity(n);
        let mut key = 0u32;
        for _ in 0..n {
            if r.u32()? != key {
                return Err("詞庫鍵位移錯誤".into());
            }
            key = key.checked_add(r.u8()? as u32).ok_or("詞庫鍵溢位")?;
            let slot = r.u32()?;
            if let Some([_, end]) = groups.last_mut() {
                *end = slot;
            } else if slot != 0 {
                return Err("詞庫起點錯誤".into());
            }
            groups.push([key, 0]);
        }
        let n = r.len(10)?;
        if let Some([_, end]) = groups.last_mut() {
            *end = u32::try_from(n).map_err(|_| "詞庫過大")?;
        }
        let mut slots = Vec::with_capacity(n);
        let mut off = 0u32;
        for _ in 0..n {
            if r.u32()? != off {
                return Err("詞庫文字位移錯誤".into());
            }
            off = off.checked_add(r.u16()? as u32).ok_or("詞庫文字溢位")?;
            slots.push([off, r.f32()?.to_bits()]);
        }
        let text = r.string()?.into_bytes();
        let mut index = Self {
            keys: Column::Owned(keys),
            groups: Column::Owned(groups),
            slots: Column::Owned(slots),
            text: Column::Owned(text),
            max_len: 0,
            first: Default::default(),
        };
        index.validate()?;
        if r.u64()? != index.max_len as u64 {
            return Err("詞庫最長讀音錯誤".into());
        }
        Ok(index)
    }

    fn validate(&mut self) -> Result<(), String> {
        let mut key = 0;
        let mut slot = 0;
        for &[k, s] in self.groups.iter() {
            if k <= key || k - key > 255 || s <= slot {
                return Err("詞庫索引區間錯誤".into());
            }
            self.max_len = self.max_len.max((k - key) as usize);
            key = k;
            slot = s;
        }
        if key as usize != self.keys.len() || slot as usize != self.slots.len() {
            return Err("詞庫索引長度錯誤".into());
        }
        let text = std::str::from_utf8(&self.text).map_err(|_| "詞庫文字不是 UTF-8")?;
        let mut off = 0;
        for &[end, _] in self.slots.iter() {
            if end < off || end - off > u16::MAX as u32 || !text.is_char_boundary(end as usize) {
                return Err("詞庫文字區間錯誤".into());
            }
            off = end;
        }
        if off as usize != text.len() {
            return Err("詞庫文字長度錯誤".into());
        }
        self.index_first();
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn roundtrip(i: &Index) -> Result<Index, String> {
        let mut w = Writer::new();
        i.write(&mut w);
        let b = w.into_bytes();
        Index::read(&mut Reader::new(&b), 2, None)
    }

    #[test]
    fn empty_index_queries_do_not_panic() {
        let i = Index::default();
        assert_eq!(i.sounding(&[1]), 0..0);
        assert!(i.get(&[1]).is_none());
        assert_eq!(i.longer(&[1]).count(), 0);
        assert!(!i.has_prefix(&[1]));
        assert!(roundtrip(&i).is_ok());
    }

    fn sample() -> Index {
        let mut i = Index::default();
        i.push_group(&[0x100], &[("你", 1.0), ("尼", 2.0)]);
        i.push_group(&[0x200], &[("好", 1.0)]);
        i
    }

    #[test]
    fn valid_index_roundtrips() {
        assert_eq!(roundtrip(&sample()).unwrap().len(), 3);
    }

    #[test]
    fn corrupt_indexes_are_rejected() {
        let mut a = sample();
        a.groups.building()[0][0] = 99;
        assert!(roundtrip(&a).is_err());
        let mut b = sample();
        b.groups.building()[1][1] = 9;
        assert!(roundtrip(&b).is_err());
        let mut c = sample();
        c.slots.building()[0][0] = 200;
        assert!(roundtrip(&c).is_err());
        let mut d = sample();
        d.slots.building()[0][0] = 1; // splits a 3-byte char
        assert!(roundtrip(&d).is_err());
        let mut e = sample();
        e.groups.building()[1][1] = 0; // non-increasing
        assert!(roundtrip(&e).is_err());
    }

    #[test]
    fn first_syllable_directory_matches_full_search() {
        let mut i = Index::default();
        for n in 1..=600 {
            i.push_group(&[n << 8 | 1], &[("甲", 1.0)]);
            i.push_group(&[n << 8 | 2, 0x301], &[("乙丙", 2.0)]);
        }
        let indexed = roundtrip(&i).unwrap();
        assert!(!indexed.first.is_empty());
        for base in [
            &[][..],
            &[0],
            &[0x101],
            &[0x102, 0x302],
            &[600 << 8],
            &[601 << 8],
        ] {
            assert_eq!(i.has_prefix(base), indexed.has_prefix(base));
            assert_eq!(
                i.sounding(base).collect::<Vec<_>>(),
                indexed.sounding(base).collect::<Vec<_>>()
            );
            assert!(i.longer(base).eq(indexed.longer(base)));
        }
    }

    #[test]
    fn legacy_index_converts_to_cumulative_offsets() {
        let mut w = Writer::new();
        w.slice_u32(&[0x100, 0x200]);
        w.len(2);
        for i in 0..2 {
            w.u32(i);
            w.raw(&[1]);
            w.u32(i);
        }
        w.len(2);
        for i in 0..2 {
            w.u32(i * 3);
            w.raw(&3u16.to_le_bytes());
            w.u32(1.5f32.to_bits());
        }
        w.string("你好");
        w.u64(1);
        let b = w.into_bytes();
        let index = Index::read(&mut Reader::new(&b), 1, None).unwrap();
        assert_eq!(index.entries(1).next(), Some(("好", 1.5)));
        assert_eq!(index.key(0), &[0x100]);
    }
}
