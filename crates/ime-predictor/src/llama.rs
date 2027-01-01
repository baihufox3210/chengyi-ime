#[cfg(all(target_os = "linux", target_env = "gnu"))]
mod affinity;

use crate::softmax::{log_sum_exp, max_and_log_sum_exp};
use crate::{LanguageModel, STOP_AFTER, drop_partial_word, trim_prediction};
use llama_cpp_2::context::LlamaContext;
use llama_cpp_2::context::params::LlamaContextParams;
use llama_cpp_2::llama_backend::LlamaBackend;
use llama_cpp_2::llama_batch::LlamaBatch;
use llama_cpp_2::model::LlamaModel as Model;
use llama_cpp_2::model::params::LlamaModelParams;
use llama_cpp_2::token::LlamaToken;
use llama_cpp_2::{LlamaBackendDeviceType, list_llama_ggml_backend_devices};
use std::collections::{HashMap, VecDeque};
use std::mem::ManuallyDrop;
use std::num::NonZeroU32;

// llama.cpp queries the Windows registry on GNU targets as well as MSVC.
#[cfg(all(windows, target_env = "gnu"))]
#[link(name = "advapi32")]
unsafe extern "system" {}
use std::path::PathBuf;
use std::sync::{Arc, OnceLock};

pub type LoadError = Box<dyn std::error::Error + Send + Sync>;

const MIN_CTX: u32 = 64;
const TOKENS_PER_CHAR: usize = 4;
const TOKEN_CACHE_ENTRIES: usize = 64;
const TOKEN_CACHE_MAX_TEXT_BYTES: usize = 4096;
// Bound CPU graph scratch and the dense logits of a short right-context
// batch separately. llama.cpp reserves output rows for the entire decode.
const CPU_BATCH: usize = 32;
const GPU_BATCH: u32 = 64;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LlamaConfig {
    pub model_path: PathBuf,
    pub n_ctx: u32,
    pub n_threads: i32,
    pub n_gpu_layers: u32,
}

impl LlamaConfig {
    pub fn new(model_path: impl Into<PathBuf>) -> Self {
        LlamaConfig {
            model_path: model_path.into(),
            n_ctx: 512,
            n_threads: 4,
            n_gpu_layers: if cfg!(feature = "vulkan") {
                u32::MAX
            } else {
                0
            },
        }
    }
}

fn backend() -> Result<&'static LlamaBackend, LoadError> {
    static BACKEND: OnceLock<Result<LlamaBackend, String>> = OnceLock::new();
    BACKEND
        .get_or_init(|| {
            // The CPU backends are DLLs next to the program. Never search other folders.
            #[cfg(all(target_env = "msvc", target_arch = "x86_64"))]
            if let Some(dir) = std::env::current_exe()
                .ok()
                .as_deref()
                .and_then(std::path::Path::parent)
                .filter(|dir| dir.to_str().is_some())
            {
                llama_cpp_2::llama_backend::load_backends_from_path(dir);
            }
            let mut b = LlamaBackend::init().map_err(|e| e.to_string())?;
            if std::env::var_os("IME_LLAMA_LOG").is_none() {
                b.void_logs();
            }
            Ok(b)
        })
        .as_ref()
        .map_err(|e| e.clone().into())
}

fn gpu_name() -> Option<String> {
    list_llama_ggml_backend_devices()
        .into_iter()
        .find(|d| {
            matches!(
                d.device_type,
                LlamaBackendDeviceType::Gpu | LlamaBackendDeviceType::IntegratedGpu
            )
        })
        .map(|d| d.description)
}

fn log_prob_with(logits: &[f32], lse: f32, token: LlamaToken) -> Option<f32> {
    let lp = *logits.get(usize::try_from(token.0).ok()?)? - lse;
    lp.is_finite().then_some(lp)
}

fn log_prob_set(logits: &[f32], lse: f32, set: &[LlamaToken]) -> Option<f32> {
    if let [token] = set {
        return log_prob_with(logits, lse, *token);
    }
    let vals: Vec<f32> = set
        .iter()
        .filter_map(|t| logits.get(usize::try_from(t.0).ok()?).copied())
        .collect();
    if vals.is_empty() {
        return None;
    }
    // A subset cannot carry more than unit probability. Roundoff in the
    // two reductions must not break the upper bound used during selection.
    let lp = log_sum_exp(&vals) - lse;
    lp.is_finite().then_some(lp.min(0.0))
}

struct TokenPieces {
    bytes: Vec<u8>,
    offsets: Vec<usize>,
    ascii_heads: [Vec<LlamaToken>; 128],
    heads: HashMap<[u8; 3], Vec<LlamaToken>>,
}

// Two bytes suffice for ASCII prefixes. Include the third byte for Han
// so neighbouring characters do not all scan the same token bucket.
fn piece_head(bytes: &[u8]) -> Option<[u8; 3]> {
    let &[a, b, ..] = bytes else { return None };
    Some([a, b, if a >= 0xe0 { *bytes.get(2)? } else { 0 }])
}

impl TokenPieces {
    fn new(pieces: impl IntoIterator<Item = Vec<u8>>) -> Self {
        let mut index = Self {
            bytes: Vec::new(),
            offsets: vec![0],
            ascii_heads: std::array::from_fn(|_| Vec::new()),
            heads: HashMap::new(),
        };
        for (id, piece) in (0..).zip(pieces) {
            index.bytes.extend_from_slice(&piece);
            index.offsets.push(index.bytes.len());
            let token = LlamaToken(id);
            if let [first @ 0..=127, ..] = piece.as_slice() {
                index.ascii_heads[usize::from(*first)].push(token);
            }
            if let Some(head) = piece_head(&piece) {
                index.heads.entry(head).or_default().push(token);
            }
        }
        index
    }

    fn piece(&self, id: usize) -> &[u8] {
        match self.offsets.get(id..) {
            Some([start, end, ..]) => &self.bytes[*start..*end],
            _ => &[],
        }
    }

    // The winning token may contain several characters. Prefer the
    // longest legal dictionary edge it covers, and rescore the entire
    // selected prefix after every step to preserve tokenizer merges.
    fn ranked_edges(&self, logits: &[f32], edges: &[String]) -> Vec<usize> {
        let mut ranked = Vec::with_capacity(3);
        for (i, edge) in edges.iter().enumerate() {
            let bytes = edge.as_bytes();
            let Some(ids) = piece_head(bytes).and_then(|h| self.heads.get(&h)) else {
                continue;
            };
            let mut top = f32::NEG_INFINITY;
            for token in ids {
                let id = token.0 as usize;
                if let Some(&value) = logits.get(id)
                    && value.is_finite()
                    && value > top
                    && self.piece(id).starts_with(bytes)
                {
                    top = value;
                }
            }
            if !top.is_finite() {
                continue;
            }
            let pos = ranked.partition_point(|&(score, len, _)| {
                score > top || (score == top && len >= bytes.len())
            });
            if pos < 3 {
                ranked.truncate(2);
                ranked.insert(pos, (top, bytes.len(), i));
            }
        }
        ranked.into_iter().map(|(_, _, i)| i).collect()
    }

    fn matching(&self, token: LlamaToken) -> Arc<[LlamaToken]> {
        let piece = usize::try_from(token.0)
            .ok()
            .map_or(&[][..], |id| self.piece(id));
        if std::str::from_utf8(piece).is_err() {
            return Arc::new([token]);
        }
        match piece {
            [first] => self.ascii_heads[usize::from(*first)].as_slice().into(),
            [_, _, ..] => self.heads[&piece_head(piece).unwrap()]
                .iter()
                .copied()
                .filter(|t| self.piece(t.0 as usize).starts_with(piece))
                .collect(),
            [] => Arc::new([token]),
        }
    }
}

fn top(logits: &[f32]) -> Option<(LlamaToken, f32)> {
    let (max, lse) = max_and_log_sum_exp(logits);
    let i = logits.iter().position(|&l| l == max)?;
    let lp = max - lse;
    Some((LlamaToken(i32::try_from(i).ok()?), lp))
}

fn common_prefix(a: &[LlamaToken], b: &[LlamaToken]) -> usize {
    a.iter().zip(b).take_while(|(x, y)| x == y).count()
}

fn valid_utf8(bytes: &[u8]) -> &str {
    match std::str::from_utf8(bytes) {
        Ok(s) => s,
        Err(e) => std::str::from_utf8(&bytes[..e.valid_up_to()]).unwrap_or_default(),
    }
}

struct Group {
    seq: i32,
    depth: usize,
    members: Vec<usize>,
}

fn split_by_token(
    items: &[usize],
    mut key: impl FnMut(usize) -> Option<LlamaToken>,
) -> Vec<Vec<usize>> {
    let mut out: Vec<(LlamaToken, Vec<usize>)> = Vec::new();
    for &i in items {
        let Some(tok) = key(i) else { continue };
        match out.iter_mut().find(|(t, _)| *t == tok) {
            Some((_, v)) => v.push(i),
            None => out.push((tok, vec![i])),
        }
    }
    out.into_iter().map(|(_, v)| v).collect()
}

// Lexicographically sorted paths that end here or extend the previous
// path share a sequence. Charge only the extension in that case. For a
// fork reserve the entire path, even though the tree shares its prefix.
fn tree_batch_len(
    items: &[usize],
    tails: &[&[LlamaToken]],
    branches: usize,
    budget: usize,
) -> usize {
    let mut previous: &[LlamaToken] = &[];
    let mut leaves = 0;
    let mut available = budget;
    for (index, &id) in items.iter().enumerate() {
        // The last token is scored from logits, never fed to the decoder.
        let path = &tails[id][..tails[id].len() - 1];
        let cost = if !previous.is_empty() && path.starts_with(previous) {
            path.len() - previous.len()
        } else {
            leaves += 1;
            path.len()
        };
        if leaves > branches || cost > available {
            return index;
        }
        available -= cost;
        previous = path;
    }
    items.len()
}

// A shared prefix needs only one recurrent state. Keep the best decoder
// contribution below each prefix and always finish the original composition.
fn narrow(groups: &mut Vec<Group>, scores: &mut [f32], offsets: Option<&[f32]>, width: usize) {
    let Some(offsets) = offsets.filter(|_| groups.len() > width) else {
        return;
    };
    let rank = |g: &Group| {
        g.members
            .iter()
            .map(|&i| {
                if i == 0 {
                    f32::INFINITY
                } else {
                    scores[i] + offsets[i]
                }
            })
            .fold(f32::NEG_INFINITY, f32::max)
    };
    groups.sort_by(|a, b| rank(b).total_cmp(&rank(a)));
    for g in groups.drain(width..) {
        for i in g.members {
            scores[i] = f32::NEG_INFINITY;
        }
    }
}

struct TreeControl<'a> {
    reuse_edges: bool,
    offsets: Option<&'a [f32]>,
    stop: &'a dyn Fn() -> bool,
    // A completed baseline and a test for whether a partial score loses.
    bound: Option<(f32, Loses<'a>)>,
    // Scores for prefixes of candidates in later batches.
    preview: &'a mut [f32],
    later: &'a [usize],
}

impl TreeControl<'_> {
    // Filter before reserving a scratch sequence or copying its state.
    fn keep(&self, i: usize, score: &mut f32) -> bool {
        let Some((base, loses)) = self.bound else {
            return true;
        };
        // Different batch shapes can slightly change quantized logits.
        // Give cross-batch estimates the same slack as the score parity tests.
        if loses(i, score.min(self.preview[i] + 0.25), base) {
            *score = f32::NEG_INFINITY;
            return false;
        }
        true
    }
}

type Loses<'a> = &'a dyn Fn(usize, f32, f32) -> bool;

const MAIN: i32 = 0;
const SCRATCH: i32 = 1;
const MAX_BRANCHES: usize = 7;
const RECURRENT_CPU_BRANCHES: usize = 5;
// Each recurrent sequence reserves state even if no candidate uses it.
// Keep the larger CPU and GPU policies independent of the small IME model.
const SMALL_RECURRENT_PARAMS: u64 = 200_000_000;
const SMALL_RECURRENT_BRANCHES: usize = MAX_BRANCHES;
const SMALL_RECURRENT_BATCH: usize = 16;
const MAX_OUTPUTS: usize = 64;
const SMALL_BATCH: usize = 8;

// Incomplete syllables are stripped before scoring. Several consecutive
// keystrokes can therefore have the exact same search, even across a ghost
// prediction. Cache only scores, never a selection or an editor generation.
struct LastSearch {
    base_len: usize,
    context: String,
    paths: Vec<String>,
    offsets: Vec<f32>,
    scores: Vec<f32>,
}

// The next keystroke may add a longer edge to an earlier fork. Cache
// logits rather than the selected word, so every fork can be re-evaluated.
struct EdgeRow {
    prefix: Arc<[LlamaToken]>,
    logits: Box<[f32]>,
}

// Several forks can evict one another's dense rows on large vocabularies.
// An exact hit also avoids tokenization and leaves the main sequence intact.
struct RankedFork {
    prefix: String,
    edges: Vec<String>,
    choices: Vec<usize>,
}

// Identical token prefixes can arrive through different word boundaries.
// They need one logit row but may have different legal outgoing words.
struct EdgeBatchPlan<'a> {
    keep: usize,
    total: usize,
    tails: Vec<&'a [LlamaToken]>,
    slots: Vec<Option<usize>>,
}

impl<'a> EdgeBatchPlan<'a> {
    fn new(pending: &'a [(usize, Arc<[LlamaToken]>)], capacity: usize) -> Option<Self> {
        let first = &pending.first()?.1;
        let keep = pending.iter().skip(1).fold(first.len(), |n, (_, tokens)| {
            common_prefix(&first[..n], tokens)
        });
        if keep == 0 || keep > capacity {
            return None;
        }
        let mut tails = Vec::new();
        let mut slots = Vec::with_capacity(pending.len());
        let mut total = 0;
        for (_, tokens) in pending {
            let tail = &tokens[keep..];
            if tail.is_empty() {
                slots.push(None);
            } else if let Some(slot) = tails.iter().position(|&seen| seen == tail) {
                slots.push(Some(slot));
            } else {
                total += tail.len();
                if total > capacity - keep {
                    return None;
                }
                slots.push(Some(tails.len()));
                tails.push(tail);
            }
        }
        Some(Self {
            keep,
            total,
            tails,
            slots,
        })
    }
}

pub struct LlamaModel {
    ranked_forks: VecDeque<RankedFork>,
    edge_rows: VecDeque<EdgeRow>,
    // Ordinary and guided searches alternate on each completed composition.
    // Keep the preceding batch for exact hits only, never for subset reuse.
    previous_search: Option<LastSearch>,
    last_search: Option<LastSearch>,
    ctx: ManuallyDrop<LlamaContext<'static>>,
    model: ManuallyDrop<Box<Model>>,
    cached: Vec<LlamaToken>,
    last_logits: Vec<f32>,
    last_lse: Option<f32>,
    n_ctx: usize,
    branches: usize,
    cpu_batch: usize,
    max_outputs: usize,
    compact_recurrent: bool,
    on_gpu: bool,
    #[cfg(all(target_os = "linux", target_env = "gnu"))]
    placement: Option<affinity::Placement>,
    device: String,
    token_cache: HashMap<String, Arc<[LlamaToken]>>,
    pieces: Option<TokenPieces>,
    prefix_sets: HashMap<LlamaToken, Arc<[LlamaToken]>>,
}

impl LlamaModel {
    pub fn load(cfg: &LlamaConfig) -> Result<Self, LoadError> {
        let branches = std::env::var("IME_LLAMA_BRANCHES")
            .ok()
            .and_then(|value| value.parse().ok());
        Self::load_with_branches(cfg, branches)
    }

    fn load_with_branches(cfg: &LlamaConfig, branches: Option<usize>) -> Result<Self, LoadError> {
        if !cfg.model_path.is_file() {
            return Err(format!("找不到模型檔：{}", cfg.model_path.display()).into());
        }
        let backend = backend()?;
        let gpu = gpu_name().filter(|_| cfg.n_gpu_layers > 0);
        let layers = if gpu.is_some() { cfg.n_gpu_layers } else { 0 };
        let params = LlamaModelParams::default()
            .with_n_gpu_layers(layers)
            .with_use_mmap(gpu.is_none());
        let model = Box::new(Model::load_from_file(backend, &cfg.model_path, &params)?);

        // Recurrent state is allocated for every sequence, even if idle.
        let recurrent_cpu = gpu.is_none() && (model.is_recurrent() || model.is_hybrid());
        let compact = recurrent_cpu && model.n_params() < SMALL_RECURRENT_PARAMS;
        let default_branches = if compact {
            SMALL_RECURRENT_BRANCHES
        } else if recurrent_cpu {
            RECURRENT_CPU_BRANCHES
        } else {
            MAX_BRANCHES
        };
        let branches = branches
            .filter(|n| (1..=MAX_BRANCHES).contains(n))
            .unwrap_or(default_branches);
        let cpu_batch = if compact {
            SMALL_RECURRENT_BATCH
        } else {
            CPU_BATCH
        };
        let n_ctx = cfg.n_ctx.max(MIN_CTX);
        let threads = cfg.n_threads.max(1);
        let ctx_params = LlamaContextParams::default()
            .with_n_ctx(NonZeroU32::new(n_ctx))
            .with_n_batch(n_ctx)
            .with_n_ubatch(if gpu.is_none() {
                cpu_batch as u32
            } else {
                GPU_BATCH.min(n_ctx)
            })
            .with_n_seq_max(1 + branches as u32)
            .with_kv_unified(true)
            .with_n_threads(threads)
            .with_n_threads_batch(threads);
        let ctx = model.new_context(backend, ctx_params)?;
        let ctx: LlamaContext<'static> = unsafe { std::mem::transmute(ctx) };

        Ok(LlamaModel {
            ranked_forks: VecDeque::new(),
            edge_rows: VecDeque::new(),
            previous_search: None,
            last_search: None,
            ctx: ManuallyDrop::new(ctx),
            model: ManuallyDrop::new(model),
            cached: Vec::new(),
            last_logits: Vec::new(),
            last_lse: None,
            n_ctx: n_ctx as usize,
            branches,
            cpu_batch,
            // Bound dense logits independently of llama.cpp's internal microbatch.
            compact_recurrent: compact,
            max_outputs: if compact {
                SMALL_RECURRENT_BATCH
            } else {
                MAX_OUTPUTS
            },
            on_gpu: gpu.is_some(),
            #[cfg(all(target_os = "linux", target_env = "gnu"))]
            placement: gpu
                .is_none()
                .then(|| affinity::Placement::detect(threads))
                .flatten(),
            device: gpu.unwrap_or_else(|| "CPU".into()),
            token_cache: HashMap::new(),
            pieces: None,
            prefix_sets: HashMap::new(),
        })
    }

    pub fn device(&self) -> &str {
        &self.device
    }

    fn prefix_tokens(&self, text: &str) -> Option<Vec<LlamaToken>> {
        let vocab = self.model.vocab();
        let mut tokens = vocab.tokenize(text.as_bytes(), true, false);
        if tokens.is_empty() {
            let bos = vocab.bos();
            if bos.0 < 0 {
                return None;
            }
            tokens.push(bos);
        }
        Some(tokens)
    }

    fn cached_tokens(&mut self, text: &str) -> Option<Arc<[LlamaToken]>> {
        // Tokenize the complete text so merges across edit boundaries are preserved.
        if let Some(tokens) = self.token_cache.get(text) {
            return Some(Arc::clone(tokens));
        }
        let tokens: Arc<_> = self.prefix_tokens(text)?.into();
        if text.len() <= TOKEN_CACHE_MAX_TEXT_BYTES {
            if self.token_cache.len() >= TOKEN_CACHE_ENTRIES {
                self.token_cache.clear();
                self.previous_search = None;
                self.last_search = None;
            }
            self.token_cache
                .insert(text.to_owned(), Arc::clone(&tokens));
        }
        Some(tokens)
    }

    fn ensure_pieces(&mut self) {
        self.pieces.get_or_insert_with(|| {
            let vocab = self.model.vocab();
            let tokens = (0..vocab.n_tokens()).map(|i| {
                let t = LlamaToken(i);
                if vocab.is_control(t) || vocab.is_eog(t) {
                    Vec::new()
                } else {
                    vocab.token_to_piece(t, false, None)
                }
            });
            TokenPieces::new(tokens)
        });
    }

    fn last_set(&mut self, tok: LlamaToken) -> Arc<[LlamaToken]> {
        self.ensure_pieces();
        let pieces = self.pieces.as_ref().unwrap();
        if let Some(set) = self.prefix_sets.get(&tok) {
            return Arc::clone(set);
        }
        let set = pieces.matching(tok);
        // Bound retained prefix sets independently of vocabulary size.
        // Oversized sets are cheap slices of the ASCII index.
        if set.len() <= 128 {
            if self.prefix_sets.len() >= 1024 {
                self.prefix_sets.clear();
            }
            self.prefix_sets.insert(tok, Arc::clone(&set));
        }
        set
    }

    fn reset(&mut self) {
        self.ctx.clear_kv_cache();
        self.ranked_forks.clear();
        self.edge_rows.clear();
        self.cached.clear();
        self.last_logits.clear();
        self.last_lse = None;
        self.previous_search = None;
        self.last_search = None;
        self.token_cache.clear();
    }

    fn clear_seq(&mut self, seq: i32) -> bool {
        u32::try_from(seq)
            .ok()
            .and_then(|s| self.ctx.clear_kv_cache_seq(Some(s), None, None).ok())
            .unwrap_or(false)
    }

    fn decode(
        &mut self,
        seq: i32,
        start: usize,
        tokens: &[LlamaToken],
        logits: impl Fn(usize) -> bool,
    ) -> Option<()> {
        if tokens.is_empty() || start + tokens.len() > self.n_ctx {
            return None;
        }
        let mut batch = LlamaBatch::new(tokens.len(), 1);
        for (i, &tok) in tokens.iter().enumerate() {
            batch
                .add(tok, i32::try_from(start + i).ok()?, &[seq], logits(i))
                .ok()?;
        }
        if self.ctx.decode(&mut batch).is_err() {
            self.reset();
            return None;
        }
        Some(())
    }

    fn sync_main(&mut self, tokens: &[LlamaToken]) -> Option<()> {
        if tokens.is_empty() || tokens.len() > self.n_ctx {
            return None;
        }
        if self.cached == tokens && !self.last_logits.is_empty() {
            return Some(());
        }
        let mut keep = common_prefix(&self.cached, tokens).min(tokens.len() - 1);
        if keep < self.cached.len() {
            let truncated = u32::try_from(keep)
                .ok()
                .and_then(|p| self.ctx.kv_cache_seq_rm(MAIN, Some(p), None).ok())
                .is_some();
            if !truncated {
                if !self.clear_seq(MAIN) {
                    self.reset();
                }
                keep = 0;
            }
        }
        self.cached.truncate(keep);
        self.last_logits.clear();
        self.last_lse = None;

        let rest = &tokens[keep..];
        let last = rest.len() - 1;
        self.decode(MAIN, keep, rest, |i| i == last)?;
        self.last_logits
            .extend_from_slice(self.ctx.get_logits_ith(i32::try_from(last).ok()?));
        self.cached.extend_from_slice(rest);
        Some(())
    }

    // The graph walk already decoded some penultimate tokens. Once every
    // member ends here, the row suffices: no child can need this KV state.
    // Keep pruning ahead of this check so a cached path earns its beam slot.
    fn finish_cached_leaves(
        &self,
        groups: &mut Vec<Group>,
        tails: &[&[LlamaToken]],
        sets: &[Arc<[LlamaToken]>],
        scores: &mut [f32],
    ) -> Option<()> {
        let mut i = 0;
        while i < groups.len() {
            let g = &groups[i];
            let n = g.depth + 1;
            if g.members.iter().all(|&m| tails[m].len() == n + 1)
                && let Some(row) = self.edge_rows.iter().rev().find(|row| {
                    row.prefix.strip_prefix(self.cached.as_slice())
                        == Some(&tails[g.members[0]][..n])
                })
            {
                let lse = log_sum_exp(&row.logits);
                for &m in &g.members {
                    scores[m] += log_prob_set(&row.logits, lse, &sets[m])?;
                }
                groups.remove(i);
            } else {
                i += 1;
            }
        }
        Some(())
    }

    fn score_tree(
        &mut self,
        start: usize,
        items: &[usize],
        tails: &[&[LlamaToken]],
        sets: &[Arc<[LlamaToken]>],
        scores: &mut [f32],
        control: TreeControl<'_>,
    ) -> Option<()> {
        let path = |i: usize| &tails[i][..tails[i].len() - 1];
        let mut groups: Vec<_> = split_by_token(items, |i| {
            path(i)
                .first()
                .copied()
                .filter(|_| control.keep(i, &mut scores[i]))
        })
        .into_iter()
        .map(|members| Group {
            seq: MAIN,
            depth: 0,
            members,
        })
        .collect();
        let mut free = Vec::with_capacity(self.branches);
        while !groups.is_empty() {
            if (control.stop)() {
                return None;
            }
            narrow(&mut groups, scores, control.offsets, self.branches);
            if self.compact_recurrent && control.reuse_edges && !self.edge_rows.is_empty() {
                self.finish_cached_leaves(&mut groups, tails, sets, scores)?;
                if groups.is_empty() {
                    break;
                }
            }
            // Assign states only to surviving children. The first child
            // inherits its parent, siblings copy before any state advances.
            free.clear();
            free.extend(
                (SCRATCH..SCRATCH + self.branches as i32)
                    .rev()
                    .filter(|&seq| !groups.iter().any(|g| g.seq == seq)),
            );
            for i in 0..groups.len() {
                let parent = groups[i].seq;
                if parent == MAIN || groups[..i].iter().any(|g| g.seq == parent) {
                    let child = free.pop()?;
                    self.clear_seq(child);
                    self.ctx.copy_kv_cache_seq(parent, child, None, None).ok()?;
                    groups[i].seq = child;
                }
            }
            let mut share = (self.max_outputs / groups.len()).max(1);
            if control.bound.is_some() {
                // Revisit the bound before decoding a long suffix.
                share = share.min(2);
            }
            let mut runs: Vec<usize> = groups
                .iter()
                .map(|g| {
                    let first = &path(g.members[0])[g.depth..];
                    g.members[1..]
                        .iter()
                        .fold(first.len(), |n, &m| {
                            n.min(common_prefix(first, &path(m)[g.depth..]))
                        })
                        .min(share)
                })
                .collect();
            // Compare live paths at the same token depth, even when one
            // branch has a longer run without a fork.
            // Once all remaining leaves fit, no further pruning is
            // possible and independent branches can finish in one batch.
            if control.offsets.is_some()
                && groups.iter().map(|g| g.members.len()).sum::<usize>() > self.branches
            {
                let step = *runs.iter().min()?;
                runs.fill(step);
            }
            let mut batch = LlamaBatch::new(runs.iter().sum(), 1);
            let mut offsets = Vec::with_capacity(groups.len());
            for (g, &run) in groups.iter().zip(&runs) {
                offsets.push(batch.n_tokens());
                let toks = &path(g.members[0])[g.depth..g.depth + run];
                for (k, &tok) in toks.iter().enumerate() {
                    let pos = i32::try_from(start + g.depth + k).ok()?;
                    batch.add(tok, pos, &[g.seq], true).ok()?;
                }
            }
            if self.ctx.decode(&mut batch).is_err() {
                self.reset();
                return None;
            }
            if (control.stop)() {
                return None;
            }
            let mut next = Vec::new();
            for ((g, &run), &offset) in groups.iter().zip(&runs).zip(&offsets) {
                for k in 0..run {
                    let logits = self.ctx.get_logits_ith(offset + i32::try_from(k).ok()?);
                    let lse = log_sum_exp(logits);
                    let next = g.depth + k + 1;
                    // This row also scores the first differing token of any
                    // later path sharing the prefix. Keep only an upper bound,
                    // never add it to that path's own accumulated score.
                    let leader = g.members[0];
                    for &i in control.later {
                        if tails[i].len() > next + 1
                            && tails[i][next] != tails[leader][next]
                            && tails[i][..next] == tails[leader][..next]
                            && let Some(lp) = log_prob_with(logits, lse, tails[i][next])
                        {
                            control.preview[i] = control.preview[i].min(scores[leader] + lp);
                        }
                    }
                    for &m in &g.members {
                        scores[m] += if next + 1 == tails[m].len() {
                            log_prob_set(logits, lse, &sets[m])?
                        } else {
                            log_prob_with(logits, lse, tails[m][next])?
                        };
                    }
                }
                let depth = g.depth + run;

                for members in split_by_token(&g.members, |i| {
                    path(i)
                        .get(depth)
                        .copied()
                        .filter(|_| control.keep(i, &mut scores[i]))
                }) {
                    next.push(Group {
                        seq: g.seq,
                        depth,
                        members,
                    });
                }
            }
            groups = next;
        }
        Some(())
    }

    fn score_flat(
        &mut self,
        start: usize,
        items: &[usize],
        tails: &[&[LlamaToken]],
        sets: &[Arc<[LlamaToken]>],
        scores: &mut [f32],
        stop: &dyn Fn() -> bool,
    ) -> Option<()> {
        let path = |i: usize| &tails[i][..tails[i].len() - 1];
        let total: usize = items.iter().map(|&i| path(i).len()).sum();
        let mut batch = LlamaBatch::new(total, 1);
        let mut offsets = Vec::with_capacity(items.len());
        for (b, &i) in items.iter().enumerate() {
            let seq = SCRATCH + b as i32;
            self.clear_seq(seq);
            self.ctx.copy_kv_cache_seq(MAIN, seq, None, None).ok()?;
            offsets.push(batch.n_tokens());
            for (k, &tok) in path(i).iter().enumerate() {
                let pos = i32::try_from(start + k).ok()?;
                batch.add(tok, pos, &[seq], true).ok()?;
            }
        }
        if self.ctx.decode(&mut batch).is_err() {
            self.reset();
            return None;
        }
        if stop() {
            return None;
        }
        for (&i, &offset) in items.iter().zip(&offsets) {
            for k in 0..path(i).len() {
                let logits = self.ctx.get_logits_ith(offset + i32::try_from(k).ok()?);
                let lse = log_sum_exp(logits);
                scores[i] += if k + 2 == tails[i].len() {
                    log_prob_set(logits, lse, &sets[i])?
                } else {
                    log_prob_with(logits, lse, tails[i][k + 1])?
                };
            }
        }
        Some(())
    }

    fn branch(&mut self) -> Option<()> {
        self.clear_seq(SCRATCH);
        self.ctx.copy_kv_cache_seq(MAIN, SCRATCH, None, None).ok()
    }

    fn score_candidates(
        &mut self,
        context: &str,
        candidates: &[String],
        right: &str,
        stop: &dyn Fn() -> bool,
    ) -> Option<Vec<f32>> {
        self.score_batch(context, candidates, right, None, None, stop)
    }

    fn score_batch(
        &mut self,
        context: &str,
        candidates: &[String],
        right: &str,
        loses: Option<Loses<'_>>,
        offsets: Option<&[f32]>,
        stop: &dyn Fn() -> bool,
    ) -> Option<Vec<f32>> {
        if stop() {
            return None;
        }
        #[cfg(all(target_os = "linux", target_env = "gnu"))]
        let _placement = if loses.is_some() && candidates.len() > self.branches {
            self.placement.and_then(|p| p.enter())
        } else {
            None
        };
        let prefix = self.cached_tokens(context)?;
        if right.is_empty() && candidates.iter().all(String::is_empty) {
            self.sync_main(&prefix)?;
            return (!stop()).then(|| vec![0.0; candidates.len()]);
        }
        let mut text = context.to_owned();
        let joints: Vec<Arc<[LlamaToken]>> = candidates
            .iter()
            .map(|c| {
                if c.is_empty() && right.is_empty() {
                    return Some(Arc::clone(&prefix));
                }
                text.truncate(context.len());
                text.push_str(c);
                text.push_str(right);
                let joint = self.cached_tokens(&text)?;
                if prefix.first() != joint.first() && prefix.len() == 1 {
                    return Some(
                        std::iter::once(prefix[0])
                            .chain(joint.iter().copied())
                            .collect(),
                    );
                }
                Some(joint)
            })
            .collect::<Option<_>>()?;
        let keep = joints
            .iter()
            .map(|j| common_prefix(&prefix, j))
            .min()
            .unwrap_or(prefix.len())
            .max(1)
            .min(prefix.len());
        let base = &prefix[..keep];
        if joints.iter().any(|j| !j.starts_with(base)) {
            return None;
        }
        self.sync_main(base)?;
        // A new keystroke often reorders or shrinks the path list.
        // Finite log probabilities are independent of costs. Reuse them
        // only when tokenization kept exactly the same context boundary
        // and the new search would fit without pruning.
        if offsets.is_some()
            && candidates.len() <= self.branches
            && let Some(last) = &self.last_search
            && last.context == context
            && last.base_len == keep
            && let Some(scores) = candidates
                .iter()
                .map(|path| {
                    let index = last.paths.iter().position(|p| p == path)?;
                    last.scores[index].is_finite().then_some(last.scores[index])
                })
                .collect::<Option<Vec<_>>>()
        {
            return (!stop()).then_some(scores);
        }
        let start = keep;
        let tails: Vec<_> = joints.iter().map(|joint| &joint[keep..]).collect();
        let sets: Vec<Arc<[LlamaToken]>> = tails
            .iter()
            .map(|t| t.last().map(|&l| self.last_set(l)).unwrap_or_default())
            .collect();
        let lse = *self
            .last_lse
            .get_or_insert_with(|| log_sum_exp(&self.last_logits));
        let mut scores = Vec::with_capacity(tails.len());
        for (tail, set) in tails.iter().zip(&sets) {
            scores.push(match tail.first() {
                Some(_) if tail.len() == 1 => log_prob_set(&self.last_logits, lse, set)?,
                Some(&first) => log_prob_with(&self.last_logits, lse, first)?,
                None => 0.0,
            });
        }

        let mut pending: Vec<usize> = (0..tails.len()).filter(|&i| tails[i].len() > 1).collect();
        let branches = self.branches;
        let short_edit = !self.on_gpu
            && !right.is_empty()
            && candidates.iter().all(|c| c.chars().nth(2).is_none());
        // Group similar-length branches without changing candidate indices.
        // Longer edits benefit more from sharing prefixes in the tree.
        if short_edit {
            pending.sort_unstable_by_key(|&i| tails[i].len());
        } else if !self.on_gpu && pending.len() > branches {
            let path = |i: usize| tails[i][..tails[i].len() - 1].iter().map(|t| t.0);
            pending.sort_unstable_by(|&a, &b| path(a).cmp(path(b)).then(a.cmp(&b)));
        }
        let budget = self.n_ctx.saturating_sub(start);
        // One joint token tree when even the unshared paths fit. Otherwise
        // use bounded batches so short contexts still have a safe fallback.
        if let Some(weights) = offsets.filter(|_| {
            !self.on_gpu
                && branches > 1
                && pending.len() > branches
                && pending.iter().map(|&i| tails[i].len() - 1).sum::<usize>() <= budget
        }) {
            let result = self.score_tree(
                start,
                &pending,
                &tails,
                &sets,
                &mut scores,
                TreeControl {
                    reuse_edges: true,
                    offsets: Some(weights),
                    stop,
                    bound: None,
                    preview: &mut [],
                    later: &[],
                },
            );
            for i in 0..branches {
                self.clear_seq(SCRATCH + i as i32);
            }
            result?;
            return (!stop()).then_some(scores);
        }
        let mut rest = pending.as_slice();
        let fitting = |rest: &[usize], limit: usize| {
            let mut used = 0;
            rest.iter()
                .take(branches)
                .take_while(|&&i| {
                    used += tails[i].len() - 1;
                    used <= limit
                })
                .count()
        };
        // Keep batch membership stable so the baseline uses the same
        // numerical path as full scoring, even when it sorts last.
        let mut batches = Vec::new();
        while !rest.is_empty() {
            if stop() {
                return None;
            }
            let flat_take = if self.on_gpu {
                fitting(rest, budget.min(MAX_OUTPUTS))
            } else if short_edit {
                fitting(rest, budget.min(self.cpu_batch))
            } else {
                0
            };
            let flat = flat_take > 0;
            let take = if flat {
                flat_take
            } else if !self.on_gpu && !short_edit && rest.len() > branches {
                tree_batch_len(rest, &tails, branches, budget)
            } else {
                fitting(rest, budget)
            };
            if take == 0 {
                return None;
            }
            let (group, tail_rest) = rest.split_at(take);
            rest = tail_rest;
            batches.push((flat, group));
        }
        let loses = loses.filter(|_| !self.on_gpu && batches.len() > 1);
        let mut preview = if loses.is_some() {
            vec![f32::INFINITY; tails.len()]
        } else {
            Vec::new()
        };
        let baseline = batches.iter().position(|(_, group)| group.contains(&0));
        if let Some(i) = baseline.filter(|_| loses.is_some()) {
            batches.swap(0, i);
        }
        let mut later = Vec::new();
        for (batch_index, &(flat, group)) in batches.iter().enumerate() {
            if stop() {
                return None;
            }
            let take = group.len();
            let bound = loses
                .filter(|_| batch_index > 0 || baseline.is_none())
                .map(|test| (scores[0], test));
            if loses.is_some() {
                // Bound lookahead even if a caller exceeds the normal 32 candidates.
                later.clear();
                later.extend(
                    batches[batch_index + 1..]
                        .iter()
                        .flat_map(|&(_, ids)| ids)
                        .take(32),
                );
            }
            let ok = if flat {
                self.score_flat(start, group, &tails, &sets, &mut scores, stop)
            } else {
                self.score_tree(
                    start,
                    group,
                    &tails,
                    &sets,
                    &mut scores,
                    TreeControl {
                        reuse_edges: offsets.is_some() && later.is_empty(),
                        offsets: None,
                        stop,
                        bound,
                        preview: &mut preview,
                        later: &later,
                    },
                )
            };
            // Both paths allocate scratch sequence IDs from the low end.
            for b in 0..take.min(branches) {
                self.clear_seq(SCRATCH + b as i32);
            }
            ok?;
        }
        (!stop()).then_some(scores)
    }

    fn remember_row(
        rows: &mut VecDeque<EdgeRow>,
        prefix: &str,
        tokens: Arc<[LlamaToken]>,
        logits: &[f32],
    ) {
        // All dense rows have the model's fixed vocabulary width. Limit
        // retained rows and bytes independently for large vocabularies.
        const MAX_BYTES: usize = 1024 * 1024;
        let size = std::mem::size_of_val(logits);
        if let Some(limit) = MAX_BYTES.checked_div(size)
            && limit > 0
            && prefix.len() <= TOKEN_CACHE_MAX_TEXT_BYTES
        {
            while rows.len() >= limit.min(TOKEN_CACHE_ENTRIES) {
                rows.pop_front();
            }
            rows.push_back(EdgeRow {
                prefix: tokens,
                logits: logits.into(),
            });
        }
    }

    fn remember_ranking(&mut self, prefix: &str, edges: &[String], choices: &[usize]) {
        if prefix.len()
            + std::mem::size_of_val(edges)
            + edges.iter().map(String::len).sum::<usize>()
            <= TOKEN_CACHE_MAX_TEXT_BYTES
        {
            if self.ranked_forks.len() == TOKEN_CACHE_ENTRIES {
                self.ranked_forks.pop_front();
            }
            self.ranked_forks.push_back(RankedFork {
                prefix: prefix.to_owned(),
                edges: edges.to_vec(),
                choices: choices.to_vec(),
            });
        }
    }

    // Only misses reach here. Tokenize whole prefixes before finding the
    // split: the last context token may merge with the first typed word.
    fn decode_edge_batch(
        &mut self,
        requests: &[(&str, &[String])],
        pending: &[(usize, Arc<[LlamaToken]>)],
        results: &mut [Vec<usize>],
        stop: &dyn Fn() -> bool,
    ) -> Option<()> {
        // A short continuation on a recurrent model would otherwise evict
        // the editor prefix and force a full replay during reranking.
        let plan = if let [(_, tokens)] = pending {
            let keep = self.cached.len();
            let tail = tokens.strip_prefix(self.cached.as_slice())?;
            if keep < tail.len() || !(1..=2).contains(&tail.len()) || tokens.len() > self.n_ctx {
                return None;
            }
            EdgeBatchPlan {
                keep,
                total: tail.len(),
                tails: vec![tail],
                slots: vec![Some(0)],
            }
        } else {
            EdgeBatchPlan::new(pending, self.n_ctx)?
        };
        if plan.tails.len() > self.max_outputs || stop() {
            return None;
        }
        let keep = plan.keep;
        let first = &pending[0].1;
        self.sync_main(&first[..keep])?;
        if stop() {
            return None;
        }

        // MAIN remains at the shared prefix. Fork only the suffixes, and
        // request one dense output per sequence regardless of suffix length.
        let mut batch = LlamaBatch::new(plan.total.max(1), 1);
        let mut offsets = Vec::with_capacity(plan.tails.len());
        for (slot, tail) in plan.tails.iter().enumerate() {
            let seq = SCRATCH + slot as i32;
            if !self.clear_seq(seq) {
                return None;
            }
            self.ctx.copy_kv_cache_seq(MAIN, seq, None, None).ok()?;
            for (i, &token) in tail.iter().enumerate() {
                batch
                    .add(
                        token,
                        i32::try_from(keep + i).ok()?,
                        &[seq],
                        i + 1 == tail.len(),
                    )
                    .ok()?;
            }
            offsets.push(batch.n_tokens() - 1);
        }
        if stop() {
            return None;
        }
        if plan.total > 0 && self.ctx.decode(&mut batch).is_err() {
            self.reset();
            return None;
        }
        if stop() {
            return None;
        }
        let pieces = self.pieces.as_ref()?;
        for ((i, tokens), slot) in pending.iter().zip(plan.slots) {
            let (prefix, edges) = requests[*i];
            let logits = match slot {
                Some(slot) => self.ctx.get_logits_ith(offsets[slot]),
                None => &self.last_logits,
            };
            results[*i] = pieces.ranked_edges(logits, edges);
            Self::remember_row(&mut self.edge_rows, prefix, Arc::clone(tokens), logits);
        }
        Some(())
    }
}

impl LanguageModel for LlamaModel {
    fn choose_edge(&mut self, prefix: &str, edges: &[String]) -> Option<usize> {
        self.rank_edges(prefix, edges).first().copied()
    }

    fn rank_edges(&mut self, prefix: &str, edges: &[String]) -> Vec<usize> {
        self.rank_edge_batch(&[(prefix, edges)], &|| false)
            .pop()
            .unwrap_or_default()
    }

    fn rank_edge_batch(
        &mut self,
        requests: &[(&str, &[String])],
        stop: &dyn Fn() -> bool,
    ) -> Vec<Vec<usize>> {
        if stop() {
            return Vec::new();
        }
        let mut results = vec![Vec::new(); requests.len()];
        let mut pending = Vec::new();
        for (i, &(prefix, edges)) in requests.iter().enumerate() {
            if stop() {
                return Vec::new();
            }
            if let Some(hit) = self
                .ranked_forks
                .iter()
                .rev()
                .find(|entry| entry.prefix == prefix && entry.edges == edges)
            {
                results[i] = hit.choices.clone();
                continue;
            }
            let Some(tokens) = self.cached_tokens(prefix) else {
                continue;
            };
            self.ensure_pieces();
            if let Some(row) = self.edge_rows.iter().rev().find(|row| row.prefix == tokens) {
                results[i] = self
                    .pieces
                    .as_ref()
                    .unwrap()
                    .ranked_edges(&row.logits, edges);
                self.remember_ranking(prefix, edges, &results[i]);
            } else {
                pending.push((i, tokens));
            }
        }
        for group in pending.chunks(self.branches) {
            let batched = if group.len() > 1 || self.compact_recurrent {
                let ok = self
                    .decode_edge_batch(requests, group, &mut results, stop)
                    .is_some();
                for slot in 0..group.len() {
                    self.clear_seq(SCRATCH + slot as i32);
                }
                ok
            } else {
                false
            };
            for (i, tokens) in group {
                let i = *i;
                if stop() {
                    return Vec::new();
                }
                let (prefix, edges) = requests[i];
                if !batched {
                    // Single miss, insufficient shared context, or a failed
                    // decode. Each request can still succeed independently.
                    if self.sync_main(tokens).is_none() {
                        continue;
                    }
                    if stop() {
                        return Vec::new();
                    }
                    results[i] = self
                        .pieces
                        .as_ref()
                        .unwrap()
                        .ranked_edges(&self.last_logits, edges);
                    Self::remember_row(
                        &mut self.edge_rows,
                        prefix,
                        Arc::clone(tokens),
                        &self.last_logits,
                    );
                }
                self.remember_ranking(prefix, edges, &results[i]);
            }
        }
        results
    }

    fn local_rescore(&self) -> bool {
        true
    }

    fn cpu_rerank(&self) -> bool {
        !self.on_gpu
    }

    fn score(&mut self, context: &str, candidates: &[String]) -> Option<Vec<f32>> {
        self.score_until(context, candidates, &|| false)
    }

    fn score_until(
        &mut self,
        context: &str,
        candidates: &[String],
        stop: &dyn Fn() -> bool,
    ) -> Option<Vec<f32>> {
        self.score_candidates(context, candidates, "", stop)
    }

    fn score_for_pick(
        &mut self,
        context: &str,
        candidates: &[String],
        loses: Loses<'_>,
        stop: &dyn Fn() -> bool,
    ) -> Option<Vec<f32>> {
        self.score_batch(context, candidates, "", Some(loses), None, stop)
    }

    fn search_paths(
        &mut self,
        context: &str,
        candidates: &[String],
        offsets: &[f32],
        stop: &dyn Fn() -> bool,
    ) -> Option<Vec<f32>> {
        if offsets.len() != candidates.len() || stop() {
            return None;
        }
        for last in self.last_search.iter().chain(&self.previous_search) {
            if last.context == context && last.paths == candidates && last.offsets == offsets {
                return (!stop()).then(|| last.scores.clone());
            }
        }
        let scores = self.score_batch(
            context,
            candidates,
            "",
            Some(&|i, upper, base| upper + offsets[i] < base),
            Some(offsets),
            stop,
        );
        let Some(scores) = scores.filter(|_| !stop()) else {
            self.previous_search = None;
            self.last_search = None;
            return None;
        };
        if candidates.len() <= TOKEN_CACHE_ENTRIES
            && context.len() + candidates.iter().map(String::len).sum::<usize>()
                <= TOKEN_CACHE_MAX_TEXT_BYTES
        {
            self.previous_search = self.last_search.take();
            self.last_search = Some(LastSearch {
                base_len: self.cached.len(),
                context: context.to_owned(),
                paths: candidates.to_vec(),
                offsets: offsets.to_vec(),
                scores: scores.clone(),
            });
        }
        Some(scores)
    }

    fn score_with_right_until(
        &mut self,
        context: &str,
        candidates: &[String],
        right: &str,
        stop: &dyn Fn() -> bool,
    ) -> Option<Vec<f32>> {
        self.score_candidates(context, candidates, right, stop)
    }

    fn warm_up(&mut self) {
        if !self.on_gpu {
            let cands = ["你好".to_string(), "妳好".to_string()];
            self.score("今天", &cands);
            self.predict("今天天氣", 2, 0.0, &|| false);
            return;
        }
        let cands: Vec<String> = [
            "今天天氣很好",
            "今天天汽很好",
            "金天天氣很好",
            "今天天氣",
            "今天天氣恨好",
            "今天添氣很好",
            "今天天器很好",
        ]
        .map(String::from)
        .into();
        for n in [1, 4, 12] {
            let context = "我們明天下午要開會討論新產品的設計，".repeat(n);
            self.score(&context, &cands);
            self.predict(&format!("{context}{}", cands[0]), 8, 0.0, &|| false);
        }
        if let Some(tokens) = self.prefix_tokens(&cands.concat()) {
            for n in 1..=SMALL_BATCH.min(tokens.len()) {
                for all in [false, true] {
                    self.clear_seq(SCRATCH);
                    self.decode(SCRATCH, 0, &tokens[..n], |i| all || i + 1 == n);
                }
            }
        }
        self.reset();
    }

    fn wake_up(&mut self) {
        if self.on_gpu {
            self.warm_up();
        }
    }

    fn predict(
        &mut self,
        text: &str,
        max_chars: usize,
        min_prob: f32,
        stop: &dyn Fn() -> bool,
    ) -> Option<String> {
        if max_chars == 0 || stop() {
            return None;
        }
        let tokens = self.cached_tokens(text)?;
        if tokens.len() > self.n_ctx {
            return None;
        }
        let common = common_prefix(&self.cached, &tokens);
        let mut best = if common > 0 && common == self.cached.len() && !self.last_logits.is_empty()
        {
            self.branch()?;
            match &tokens[common..] {
                [] => top(&self.last_logits),
                rest => {
                    let last = rest.len() - 1;
                    if self.decode(SCRATCH, common, rest, |i| i == last).is_none() {
                        self.clear_seq(SCRATCH);
                        return None;
                    }
                    top(self.ctx.get_logits_ith(i32::try_from(last).ok()?))
                }
            }
        } else {
            self.clear_seq(SCRATCH);
            let last = tokens.len() - 1;
            if self.decode(SCRATCH, 0, &tokens, |i| i == last).is_none() {
                self.clear_seq(SCRATCH);
                return None;
            }
            top(self.ctx.get_logits_ith(i32::try_from(last).ok()?))
        };

        let floor = if min_prob > 0.0 {
            min_prob.min(1.0).ln()
        } else {
            f32::NEG_INFINITY
        };
        let mut confidence = 0.0f32;
        let mut bytes = Vec::new();
        let mut out = String::new();
        for pos in (tokens.len()..).take(max_chars.saturating_mul(TOKENS_PER_CHAR)) {
            if stop() {
                self.clear_seq(SCRATCH);
                return None;
            }
            let Some((tok, lp)) = best else {
                break;
            };
            let vocab = self.model.vocab();
            if vocab.is_eog(tok) || vocab.is_control(tok) {
                break;
            }
            confidence += if lp.is_finite() {
                lp
            } else {
                f32::NEG_INFINITY
            };
            let piece = vocab.token_to_piece(tok, false, None);
            if confidence < floor {
                if piece.first().is_some_and(|b| b.is_ascii_alphanumeric()) {
                    drop_partial_word(&mut out);
                }
                break;
            }
            bytes.extend(piece);
            let text = valid_utf8(&bytes);
            let trimmed = trim_prediction(text, max_chars);
            if trimmed.as_deref() != Some(text) && !text.trim().is_empty() {
                if trim_prediction(text, usize::MAX).as_deref() != Some(text) {
                    out = trimmed.unwrap_or_default();
                }
                break;
            }
            out = text.to_string();
            if text.ends_with(STOP_AFTER) {
                break;
            }
            if self.decode(SCRATCH, pos, &[tok], |_| true).is_none() {
                break;
            }
            best = top(self.ctx.get_logits_ith(0));
        }
        self.clear_seq(SCRATCH);
        (!stop() && !out.trim().is_empty()).then_some(out)
    }

    fn word_breaks(&mut self, text: &str) -> Vec<usize> {
        let vocab = self.model.vocab();
        let mut bytes = Vec::new();
        let mut breaks = Vec::new();
        for tok in vocab.tokenize(text.as_bytes(), false, false) {
            bytes.extend(vocab.token_to_piece(tok, false, None));
            if let Ok(done) = std::str::from_utf8(&bytes) {
                breaks.push(done.chars().count());
            }
        }
        let total = text.chars().count();
        breaks.retain(|&b| b > 0 && b < total);
        breaks.dedup();
        breaks
    }

    fn name(&self) -> &str {
        "llama.cpp"
    }
}

impl Drop for LlamaModel {
    fn drop(&mut self) {
        unsafe {
            ManuallyDrop::drop(&mut self.ctx);
            ManuallyDrop::drop(&mut self.model);
        }
    }
}

#[cfg(test)]
mod tests;
