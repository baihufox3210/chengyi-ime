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

#[derive(Debug, Clone, Copy)]
struct Group {
    key: u32,
    len: u8,
    slot: u32,
}

#[derive(Debug, Clone, Copy)]
struct Slot {
    off: u32,
    len: u16,
    cost: f32,
}

#[derive(Debug, Default)]
pub(super) struct Index {
    keys: Vec<u32>,
    groups: Vec<Group>,
    slots: Vec<Slot>,
    text: String,
    max_len: usize,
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

impl Index {
    fn push_group(&mut self, key: &[u32], entries: &[(&str, f32)]) {
        self.max_len = self.max_len.max(key.len());
        self.groups.push(Group {
            key: self.keys.len() as u32,
            len: key.len() as u8,
            slot: self.slots.len() as u32,
        });
        self.keys.extend_from_slice(key);
        for &(text, cost) in entries {
            self.slots.push(Slot {
                off: self.text.len() as u32,
                len: text.len() as u16,
                cost,
            });
            self.text.push_str(text);
        }
    }

    fn shrink(&mut self) {
        self.keys.shrink_to_fit();
        self.groups.shrink_to_fit();
        self.slots.shrink_to_fit();
        self.text.shrink_to_fit();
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

    pub(super) fn key(&self, i: usize) -> &[u32] {
        let g = &self.groups[i];
        &self.keys[g.key as usize..g.key as usize + g.len as usize]
    }

    pub(super) fn entries(&self, i: usize) -> impl Iterator<Item = (&str, f32)> {
        let end = self
            .groups
            .get(i + 1)
            .map_or(self.slots.len(), |g| g.slot as usize);
        self.slots[self.groups[i].slot as usize..end]
            .iter()
            .map(|s| {
                (
                    &self.text[s.off as usize..s.off as usize + s.len as usize],
                    s.cost,
                )
            })
    }

    pub(super) fn sounding(&self, base: &[u32]) -> Range<usize> {
        if self.groups.is_empty() {
            return 0..0;
        }
        let lo = self.lower_bound(base);
        let hi = lo
            + self.groups[lo..]
                .partition_point(|g| cmp_toneless(self.group_key(g), base) == Ordering::Equal);
        lo..hi
    }

    fn group_key(&self, g: &Group) -> &[u32] {
        &self.keys[g.key as usize..g.key as usize + g.len as usize]
    }

    fn lower_bound(&self, base: &[u32]) -> usize {
        self.groups
            .partition_point(|g| cmp_toneless(self.group_key(g), base) == Ordering::Less)
    }

    pub(super) fn get(&self, key: &[u32]) -> Option<usize> {
        let range = self.sounding(key);
        range.clone().find(|&i| self.key(i) == key)
    }

    pub(super) fn longer(&self, base: &[u32]) -> impl Iterator<Item = usize> {
        let lo = self.lower_bound(base);
        let hi = lo
            + self.groups[lo..].partition_point(|g| starts_with_toneless(self.group_key(g), base));
        (lo..hi).filter(move |&i| self.groups[i].len as usize > base.len())
    }

    pub(super) fn has_prefix(&self, base: &[u32]) -> bool {
        if self.groups.is_empty() {
            return false;
        }
        self.groups
            .get(self.lower_bound(base))
            .is_some_and(|g| starts_with_toneless(self.group_key(g), base))
    }

    pub(super) fn write(&self, w: &mut Writer) {
        w.slice_u32(&self.keys);
        w.len(self.groups.len());
        for g in &self.groups {
            w.u32(g.key);
            w.u8(g.len);
            w.u32(g.slot);
        }
        w.len(self.slots.len());
        for s in &self.slots {
            w.u32(s.off);
            w.u16(s.len);
            w.f32(s.cost);
        }
        w.string(&self.text);
        w.u64(self.max_len as u64);
    }

    pub(super) fn read(r: &mut Reader) -> Result<Index, String> {
        let keys = r.vec_u32()?;
        let group_count = r.len(9)?;
        let groups = (0..group_count)
            .map(|_| {
                Ok(Group {
                    key: r.u32()?,
                    len: r.u8()?,
                    slot: r.u32()?,
                })
            })
            .collect::<Result<Vec<_>, String>>()?;
        let slot_count = r.len(10)?;
        let slots = (0..slot_count)
            .map(|_| {
                Ok(Slot {
                    off: r.u32()?,
                    len: r.u16()?,
                    cost: r.f32()?,
                })
            })
            .collect::<Result<Vec<_>, String>>()?;
        let text = r.string()?;
        let max_len =
            usize::try_from(r.u64()?).map_err(|_| "詞庫編譯檔的長度欄過大".to_string())?;
        let index = Index {
            keys,
            groups,
            slots,
            text,
            max_len,
        };
        index.validate()?;
        Ok(index)
    }

    fn validate(&self) -> Result<(), String> {
        let bad = |what: &str| format!("詞庫編譯檔索引損壞：{what}");
        let mut next_slot = 0usize;
        let mut longest = 0usize;
        for (i, g) in self.groups.iter().enumerate() {
            let key_end = (g.key as usize)
                .checked_add(g.len as usize)
                .ok_or_else(|| bad("鍵範圍"))?;
            if key_end > self.keys.len() {
                return Err(bad("鍵範圍超出"));
            }
            let slot = g.slot as usize;
            let slot_end = self
                .groups
                .get(i + 1)
                .map_or(self.slots.len(), |n| n.slot as usize);
            if slot != next_slot || slot_end <= slot || slot_end > self.slots.len() {
                return Err(bad("slot 區間"));
            }
            next_slot = slot_end;
            longest = longest.max(g.len as usize);
        }
        if next_slot != self.slots.len() {
            return Err(bad("slot 未被涵蓋"));
        }
        if longest != self.max_len {
            return Err(bad("max_len"));
        }
        for s in &self.slots {
            let end = (s.off as usize)
                .checked_add(s.len as usize)
                .ok_or_else(|| bad("文字範圍"))?;
            if end > self.text.len()
                || !self.text.is_char_boundary(s.off as usize)
                || !self.text.is_char_boundary(end)
            {
                return Err(bad("文字範圍超出"));
            }
        }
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
        Index::read(&mut Reader::new(&b))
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
        a.groups[0].key = 99;
        assert!(roundtrip(&a).is_err());
        let mut b = sample();
        b.groups[1].slot = 9;
        assert!(roundtrip(&b).is_err());
        let mut c = sample();
        c.slots[0].len = 200;
        assert!(roundtrip(&c).is_err());
        let mut d = sample();
        d.slots[0].len = 1; // splits a 3-byte char
        assert!(roundtrip(&d).is_err());
        let mut e = sample();
        e.groups[1].slot = 0; // non-increasing
        assert!(roundtrip(&e).is_err());
    }
}
