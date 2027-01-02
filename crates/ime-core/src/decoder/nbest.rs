use super::*;

impl Decoder {
    pub fn nbest(
        &self,
        spans: &[Span],
        lex: &dyn Lexicon,
        locks: &[Lock],
        k: usize,
    ) -> Vec<Vec<Segment>> {
        self.nbest_scored(spans, lex, locks, k)
            .into_iter()
            .map(|(_, sent)| sent)
            .collect()
    }

    pub fn nbest_scored(
        &self,
        spans: &[Span],
        lex: &dyn Lexicon,
        locks: &[Lock],
        k: usize,
    ) -> Vec<(f32, Vec<Segment>)> {
        self.nbest_between(
            spans,
            lex,
            locks,
            k,
            Before::lead(&self.lead),
            Some(BOUNDARY),
        )
    }

    pub(crate) fn nbest_scored_cached(
        &mut self,
        spans: &[Span],
        lex: &dyn Lexicon,
        constraints: Constraints<'_>,
        k: usize,
    ) -> Vec<(f32, Vec<Segment>)> {
        let mut cache = std::mem::take(&mut self.nbest_cache);
        if cache.lead != self.lead {
            cache.lead.clone_from(&self.lead);
            cache.clear();
        }
        let out = self.nbest_inner(
            spans,
            lex,
            constraints,
            k,
            Before::lead(&self.lead),
            Some(BOUNDARY),
            Some(&mut cache.runs),
        );
        self.nbest_cache = cache;
        out
    }

    pub fn nbest_between(
        &self,
        spans: &[Span],
        lex: &dyn Lexicon,
        locks: &[Lock],
        k: usize,
        before: Before,
        next: Option<&str>,
    ) -> Vec<(f32, Vec<Segment>)> {
        self.nbest_inner(spans, lex, Constraints::words(locks), k, before, next, None)
    }

    #[allow(clippy::too_many_arguments)]
    fn nbest_inner(
        &self,
        spans: &[Span],
        lex: &dyn Lexicon,
        constraints: Constraints<'_>,
        k: usize,
        before: Before,
        next: Option<&str>,
        mut cache: Option<&mut Vec<Vec<NbestRun>>>,
    ) -> Vec<(f32, Vec<Segment>)> {
        if k == 0 {
            return Vec::new();
        }
        let groups: Vec<&[Span]> = spans.chunk_by(|a, b| is_zh(a) == is_zh(b)).collect();
        let last = groups.len().saturating_sub(1);
        let mut parts: Vec<Vec<Path>> = Vec::new();
        for (gi, group) in groups.into_iter().enumerate() {
            if is_zh(&group[0]) {
                let before = if gi == 0 { before } else { Before::Nothing };
                let next = if gi == last { next } else { Some(BOUNDARY) };
                let slot = cache.as_deref_mut().map(|runs| {
                    if runs.len() <= gi {
                        runs.resize_with(gi + 1, Vec::new);
                    }
                    &mut runs[gi]
                });
                parts.push(run_nbest(
                    group,
                    lex,
                    &self.cfg,
                    constraints,
                    k,
                    before,
                    next,
                    slot,
                ));
            } else {
                parts.push(vec![Path {
                    cost: 0.0,
                    segments: group.iter().filter_map(english_segment).collect(),
                }]);
            }
        }
        combine(&parts, k)
    }
}
impl Lattice {
    #[allow(clippy::too_many_arguments)]
    pub(super) fn kbest(
        &self,
        items: &[(Syllable, usize, usize)],
        syls: &[Syllable],
        lex: &dyn Lexicon,
        before: Before,
        after: After,
        k: usize,
        penalty: impl Fn(&[Segment]) -> f32,
    ) -> Vec<Path> {
        let n = syls.len();
        let mut arena: Vec<(usize, usize, usize)> = Vec::new();
        let mut heap = BinaryHeap::new();
        for (i, node) in self.nodes[n].iter().enumerate() {
            let tail = self.tail(lex, n, node, after);
            arena.push((usize::MAX, n, i));
            heap.push(Ranked {
                cost: node.best - tail,
                count: node.count,
                item: (n, i, -tail, 0usize, arena.len() - 1, true),
            });
        }
        let mut seen: HashSet<String> = HashSet::new();
        let mut out = Vec::new();
        let mut deferred = Vec::new();
        let mut pops = 0;

        while let Some(Ranked { count, item, .. }) = heap.pop() {
            let (pos, i, g, depth, ptr, exact) = item;
            if pos > 0 && !exact {
                let p = &self.nodes[pos][i];
                let (_, end, idx) = arena[arena[ptr].0];
                let next = self.text(end, &self.nodes[end][idx]);
                let g = g + p.cap.unwrap_or(0.0) - self.link(lex, syls, before, pos, p, next);
                heap.push(Ranked {
                    cost: p.best + g,
                    count: p.count + depth,
                    item: (pos, i, g, depth, ptr, true),
                });
                continue;
            }
            if exact {
                pops += 1;
                // Even a single unambiguous path can require one pop per syllable.
                if pops > k.saturating_mul(NBEST_POP_FACTOR.max(n + 1)) {
                    break;
                }
            }
            if pos == 0 {
                let segments = if exact {
                    let mut segments = Vec::new();
                    let mut cur = arena[ptr].0;
                    while cur != usize::MAX {
                        let (parent, end, idx) = arena[cur];
                        segments.push(self.segment(items, syls, end, &self.nodes[end][idx]));
                        cur = parent;
                    }
                    let extra = penalty(&segments);
                    if extra > 0.0 {
                        // Requeue under the adjusted cost before keeping the text.
                        // Lazy links never reach position 0, so this item can
                        // point into the deferred paths instead of the arena.
                        let cost = g + extra;
                        let deferred_index = deferred.len();
                        deferred.push(segments);
                        heap.push(Ranked {
                            cost,
                            count,
                            item: (pos, i, cost, depth, deferred_index, false),
                        });
                        continue;
                    }
                    segments
                } else {
                    std::mem::take(&mut deferred[ptr])
                };
                let text: String = segments.iter().map(|g| g.text.as_str()).collect();
                if seen.insert(text) {
                    out.push(Path { cost: g, segments });
                    if out.len() == k {
                        break;
                    }
                }
                continue;
            }
            let node = &self.nodes[pos][i];
            let text = self.text(pos, node);
            for (j, p) in self.nodes[node.from].iter().enumerate() {
                let lazy = !node.locked && node.from > 0 && p.cap.is_some();
                let bonus = match () {
                    _ if node.locked => 0.0,
                    _ if lazy => p.cap.unwrap_or(0.0),
                    _ => self.link(lex, syls, before, node.from, p, text),
                };
                let g2 = g + node.cost - bonus + p.out;
                arena.push((ptr, node.from, j));
                heap.push(Ranked {
                    cost: p.best + g2,
                    count: p.count + depth + 1,
                    item: (node.from, j, g2, depth + 1, arena.len() - 1, !lazy),
                });
            }
        }
        out
    }
}
pub(super) struct Path {
    pub(super) cost: f32,
    pub(super) segments: Vec<Segment>,
}

struct Ranked<T> {
    cost: f32,
    count: usize,
    item: T,
}

impl<T> PartialEq for Ranked<T> {
    fn eq(&self, other: &Self) -> bool {
        self.cmp(other) == Ordering::Equal
    }
}

impl<T> Eq for Ranked<T> {}

impl<T> PartialOrd for Ranked<T> {
    fn partial_cmp(&self, other: &Self) -> Option<Ordering> {
        Some(self.cmp(other))
    }
}

impl<T> Ord for Ranked<T> {
    fn cmp(&self, other: &Self) -> Ordering {
        other
            .cost
            .total_cmp(&self.cost)
            .then_with(|| other.count.cmp(&self.count))
    }
}

const NBEST_POP_FACTOR: usize = 64;

#[derive(Debug, Default)]
pub(super) struct NbestCache {
    lead: String,
    runs: Vec<Vec<NbestRun>>,
}

impl NbestCache {
    pub(super) fn clear(&mut self) {
        self.runs.clear();
    }
}

pub(super) const NBEST_SLOTS: usize = 8;

#[derive(Debug, Default)]
struct NbestRun {
    syls: Vec<Syllable>,
    locks: Vec<RunLock>,
    max_len: usize,
    lattice: Lattice,
}

#[allow(clippy::too_many_arguments)]
fn run_nbest(
    run: &[Span],
    lex: &dyn Lexicon,
    cfg: &DecodeConfig,
    constraints: Constraints<'_>,
    k: usize,
    before: Before,
    next: Option<&str>,
    slots: Option<&mut Vec<NbestRun>>,
) -> Vec<Path> {
    let items = run_items(run);
    let syls: Vec<Syllable> = items.iter().map(|x| x.0).collect();
    let run_locks = map_locks(&items, constraints);
    let Some(slots) = slots else {
        let mut lattice = Lattice::default();
        lattice.extend(&syls, &run_locks, 0, lex, cfg, before);
        return lattice.kbest(&items, &syls, lex, before, next.into(), k, |_| 0.0);
    };
    let max_len = lex.max_word_len();
    let n = syls.len();
    let mut best: Option<(usize, bool, usize)> = None;
    for (i, slot) in slots.iter().enumerate() {
        if slot.max_len != max_len || slot.lattice.nodes.is_empty() {
            continue;
        }
        let same = slot
            .syls
            .iter()
            .zip(&syls)
            .take_while(|(a, b)| a == b)
            .count();
        let diff = first_lock_diff(&slot.locks, &run_locks, n);
        let p = diff.map_or(same, |d| d.min(same));
        let key = (diff.is_none(), p);
        if best.is_none_or(|(_, eq, bp)| key > (eq, bp)) {
            best = Some((i, diff.is_none(), p));
        }
    }
    let (mut slot, p) = match best {
        Some((i, false, p)) if i != 0 || slots.len() < NBEST_SLOTS => {
            let lattice = slots[i].lattice.prefix(p);
            (
                NbestRun {
                    lattice,
                    ..NbestRun::default()
                },
                p,
            )
        }
        Some((i, _, p)) => (slots.remove(i), p),
        None => (NbestRun::default(), 0),
    };
    if p < n || slot.lattice.nodes.len() != n + 1 {
        slot.lattice.extend(&syls, &run_locks, p, lex, cfg, before);
    }
    slot.locks = run_locks;
    slot.max_len = max_len;
    let out = slot
        .lattice
        .kbest(&items, &syls, lex, before, next.into(), k, |_| 0.0);
    slot.syls = syls;
    if slots.len() >= NBEST_SLOTS {
        slots.remove(0);
    }
    slots.push(slot);
    out
}

fn combine(parts: &[Vec<Path>], k: usize) -> Vec<(f32, Vec<Segment>)> {
    if parts.iter().any(Vec::is_empty) {
        return Vec::new();
    }
    let total = |idx: &[usize]| -> (f32, usize) {
        parts.iter().zip(idx).fold((0.0, 0), |(c, n), (p, &i)| {
            (c + p[i].cost, n + p[i].segments.len())
        })
    };
    let start = vec![0; parts.len()];
    let (cost, count) = total(&start);
    let mut heap = BinaryHeap::from([Ranked {
        cost,
        count,
        item: start.clone(),
    }]);
    let mut seen: HashSet<Vec<usize>> = HashSet::from([start]);
    let mut out = Vec::new();

    while let Some(Ranked {
        item: idx, cost, ..
    }) = heap.pop()
    {
        out.push((
            cost,
            parts
                .iter()
                .zip(&idx)
                .flat_map(|(p, &i)| p[i].segments.iter().cloned())
                .collect(),
        ));
        if out.len() == k {
            break;
        }
        for r in 0..parts.len() {
            if idx[r] + 1 < parts[r].len() {
                let mut next = idx.clone();
                next[r] += 1;
                if seen.insert(next.clone()) {
                    let (cost, count) = total(&next);
                    heap.push(Ranked {
                        cost,
                        count,
                        item: next,
                    });
                }
            }
        }
    }
    out
}
