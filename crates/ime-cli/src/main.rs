use std::borrow::Cow;
use std::error::Error;
use std::io::{self, BufRead, BufWriter, Write};
use std::path::Path;
use std::process::ExitCode;

use ime_core::decoder::{Decoder, SegKind, Segment};
use ime_core::keymap::{Keymap, ZhuyinKey};
use ime_core::lexicon::PairTable;
use ime_core::llm::CompletionHint;
use ime_core::segment::{Span, segment};
use ime_core::syllable::{Syllable, Tone};
use ime_core::{
    Dachen, Effect, Engine, EngineConfig, EnglishLexicon, MemLexicon, english, raw_from_str,
};
use ime_history::{FileStore, HistoryEvent};
use ime_platform::mapped::MappedFile;
use ime_platform::{FileKeyStore, paths};
use ime_protocol::{Action, CtxId, KeyEvent, ShellMsg};
use std::collections::HashMap;
use std::sync::Arc;

#[cfg_attr(not(feature = "llama"), allow(dead_code))]
mod bench;
mod ghost;
mod keys;
mod ngram;
mod replay;

use ghost::*;
use keys::corpus_keys;
use replay::*;

const SAMPLE_LEX: &str = include_str!("../../../data/zh/lexicon.sample.tsv");
const SAMPLE_EN: &str = include_str!("../../../data/en/words.sample.txt");

const USAGE: &str = "\
用法：
  ime-cli decode [按鍵...]       顯示分段與轉換結果；沒有按鍵參數時從 stdin 逐行讀取
  ime-cli nbest <k> [按鍵...]    列出前 k 名整句候選；沒有按鍵參數時從 stdin 逐行讀取
  ime-cli eval [--llm] --right <cases.tsv>  欄位依序為按鍵、期望文字、前文、後文、其他可接受寫法
  ime-cli eval [--llm] <cases.tsv>
                                 跑評估集（按鍵<TAB>期望文字[<TAB>前文[<TAB>可接受的其他寫法…]]），有失敗案例時結束碼為 1；
                                 --llm 透過完整輸入引擎與語言模型轉換（需 llama 功能）
  ime-cli eval --candidates <cases.tsv>
                                 統計解碼錯的句子有幾句可由首輪語言模型候選修正
  ime-cli jobs [--llm | --gate]   從 stdin 讀按鍵<TAB>前文，逐句輸出首輪候選 JSON；
                                 --llm 先輸出融合設定，再附上原始模型分數（需 llama 功能）
                                 --gate 標記哪些首輪會略過模型重排（需 llama 功能，無須載入模型）
  ime-cli keys [N]               從 stdin 的文字取出 4–24 字的純漢字片段，轉成大千按鍵，
                                 每 N 個輸出一個（預設 1）：按鍵<TAB>文字，可直接給 eval 當評估集
  ime-cli replay [--llm] [--show]
                                 用自己的輸入紀錄評估：把送出過的句子依詞庫讀音轉回大千按鍵重打，
                                 只印統計數字；--show 另外列出轉錯的句子（只輸出到終端機）；
                                 --first N 只用最早的 N 句（固定範圍才能公平比較模型）；
                                 --out 檔案 逐句寫入「紀錄ID:事件序號<TAB>1／0」（不含內容），供 eval/bench/compare.py 做配對檢定
  ime-cli ghost-replay [--no-phrases] [--no-model] [--complete 信心門檻 [--complete-first]] [--first N] [--out 檔案]
                                 用自己的輸入紀錄評估幽靈文字：逐字以正確的前文與已打部分詢問，
                                 先查常用片語（只用該句之前的紀錄建立）再問語言模型；提示完全吻合就按右鍵，
                                 只有前幾個詞吻合就按 Shift+右鍵逐詞接受，只印統計；
                                 --no-phrases／--no-model 只評估其中一種（評估模型需 llama 功能）；
                                 --out 逐句寫入「句ID<TAB>淨省鍵數<TAB>鍵數」（不含內容）
  ime-cli ngram (--out 目錄 | --counts 目錄) [--min-count N] [--weight W] [--unigram-weight U] [--unigram-cap C] [--min-bonus B]
                                 從 stdin 讀語料（一行一段文字），用 IME_LEXICON 的詞分詞後統計，
                                 寫出 unigram.tsv（語料與詞庫頻率的落差）與 bigram.tsv（搭配強度，
                                 。代表句首／句尾）；預設 min-count 5、weight 0.8、unigram-weight 0.8、
                                 unigram-cap 4、min-bonus 0.5；--counts 改寫原始次數
                                 unigram-counts.tsv 與 bigram-counts.tsv（給 scripts/build_stats.py）
  ime-cli compile-bigram <bigram.tsv> <bigram.bin>
                                 把 bigram 文字檔轉成 daemon 以記憶體映射讀取的二進位檔（無損；
                                 加分超過小數 4 位時拒絕轉換）
  ime-cli compile-lexicon <lexicon.tsv> <lexicon.bin>
                                 把中文詞庫預先編譯成 daemon 可快速載入的二進位檔，省去啟動時的
                                 解析與排序；詞庫更新後需重新編譯
  ime-cli bench-lm (--corpus 檔案 | --history) [--limit N] [--out 檔案]
                                 語言模型基準：每字位元數（跨詞表可比）與同音詞判別力（需 llama 功能）；
                                 --corpus 一行一段文字；--history 用自己的輸入紀錄，只印統計

環境變數：
  IME_LEXICON      中文詞庫路徑，未設定時使用內建範例
  IME_ENGLISH      英文字表路徑，未設定時使用內建範例
  IME_BIGRAM       語料詞 bigram 加分檔（前詞<TAB>後詞<TAB>加分，或 compile-bigram 產生的二進位檔），
                   未設定時不使用
  IME_UNIGRAM      語料詞頻修正檔（詞<TAB>加分），未設定時不使用
  IME_LLAMA_MODEL  --llm 使用的 GGUF 模型
  IME_LLAMA_LOG    設定後顯示 llama.cpp 的日誌（預設靜音）
  IME_SWITCH_BIAS     覆寫非第一候選要多贏過的語言模型分數（nats）
  IME_WORD_MARGIN     覆寫一次改多個詞時，每個詞至少要讓模型分數提高多少（nats，0 = 不逐詞檢查）
  IME_COST_WEIGHT     覆寫融合時解碼成本差的權重
  IME_SWITCH_MARGIN   覆寫沒有解碼成本時的語言模型切換門檻
  IME_RERANK_MIN_GAP  覆寫略過模型重排所需的綜合解碼分差（預設 6，0 = 每次評分）
  IME_CALIBRATION     --llm 使用的離線機率校準（逗號分隔的機率門檻、截距、ΔLM、Δcost、模型分差）
  IME_GHOST_MIN_PROB  覆寫幽靈文字的機率門檻
  IME_PREEDIT_CHARS   覆寫預選最多保留的字數（超過就送出最前面的詞；0 = 不滑動）";

const GHOST_USAGE: &str = "用法：ime-cli ghost-replay [--no-phrases] [--no-model] [--complete 信心門檻 [--complete-first]] [--first N] [--out 檔案]";

type CliResult<T> = Result<T, Box<dyn Error>>;

fn load(var: &str, fallback: &'static str) -> CliResult<Cow<'static, str>> {
    let Some(path) = std::env::var_os(var) else {
        return Ok(Cow::Borrowed(fallback));
    };
    let path = Path::new(&path);
    std::fs::read_to_string(path)
        .map(Cow::Owned)
        .map_err(|e| format!("讀取 {var}={} 失敗：{e}", path.display()).into())
}

fn load_lexicon() -> CliResult<MemLexicon> {
    let Some(path) = std::env::var_os("IME_LEXICON") else {
        return Ok(MemLexicon::from_tsv(SAMPLE_LEX).map_err(|e| format!("中文詞庫格式錯誤：{e}"))?);
    };
    let path = Path::new(&path);
    if path.extension().is_some_and(|e| e == "bin") {
        let bytes = std::fs::read(path)
            .map_err(|e| format!("讀取 IME_LEXICON={} 失敗：{e}", path.display()))?;
        Ok(MemLexicon::from_bytes(&bytes).map_err(|e| format!("中文詞庫編譯檔錯誤：{e}"))?)
    } else {
        let text = std::fs::read_to_string(path)
            .map_err(|e| format!("讀取 IME_LEXICON={} 失敗：{e}", path.display()))?;
        Ok(MemLexicon::from_tsv(&text).map_err(|e| format!("中文詞庫格式錯誤：{e}"))?)
    }
}

struct Ime {
    lex: Arc<MemLexicon>,
    en: Arc<EnglishLexicon>,
    cfg: EngineConfig,
}

impl Ime {
    fn load() -> CliResult<Self> {
        let mut lex = load_lexicon()?;
        if let Some(path) = std::env::var_os("IME_UNIGRAM") {
            let text = std::fs::read_to_string(&path)
                .map_err(|e| format!("讀取 {} 失敗：{e}", path.to_string_lossy()))?;
            lex = lex
                .with_corpus_unigrams_tsv(&text)
                .map_err(|e| format!("語料詞頻修正格式錯誤：{e}"))?;
        }
        if let Some(path) = std::env::var_os("IME_BIGRAM") {
            let file = MappedFile::open(Path::new(&path))
                .map_err(|e| format!("讀取 {} 失敗：{e}", path.to_string_lossy()))?;
            let table = PairTable::load(Arc::new(file))
                .map_err(|e| format!("語料 bigram 格式錯誤：{e}"))?;
            lex = lex.with_corpus_bigrams(table);
        }
        let en = EnglishLexicon::from_list(&load("IME_ENGLISH", SAMPLE_EN)?)
            .map_err(|e| format!("英文字表格式錯誤：{e}"))?;
        let mut cfg = EngineConfig::default();
        if let Some(n) = std::env::var("IME_PREEDIT_CHARS")
            .ok()
            .and_then(|v| v.parse::<usize>().ok())
        {
            cfg.preedit_chars = n;
        }
        Ok(Ime {
            lex: Arc::new(lex),
            en: Arc::new(en),
            cfg,
        })
    }

    fn spans(&self, keys: &str) -> Vec<Span> {
        segment(
            &raw_from_str(keys),
            &Dachen,
            &*self.lex,
            &self.en,
            &self.cfg.costs,
        )
    }

    fn decoder(&self) -> Decoder {
        Decoder::new(self.cfg.decode.clone())
    }

    fn convert(&self, keys: &str) -> Vec<Segment> {
        self.decoder().decode(&self.spans(keys), &*self.lex, &[])
    }

    fn nbest(&self, keys: &str, k: usize) -> Vec<(f32, Vec<Segment>)> {
        self.decoder()
            .nbest_scored(&self.spans(keys), &*self.lex, &[], k)
    }
}

fn committed(actions: &[Action]) -> String {
    actions
        .iter()
        .filter_map(|a| match a {
            Action::Commit(t) => Some(t.as_str()),
            _ => None,
        })
        .collect()
}

struct Typist {
    engine: Engine,
    #[cfg(feature = "llama")]
    predictor: Option<ime_predictor::Predictor>,
    ctx: CtxId,
}

#[cfg(feature = "llama")]
struct TypingStep {
    key: char,
    composition: String,
    candidates: Vec<String>,
    best: Option<usize>,
    ghost: Option<String>,
}

impl Typist {
    fn new(ime: &Ime, llm: bool) -> CliResult<Self> {
        let typist = Self::without_model(ime, llm);
        #[cfg(feature = "llama")]
        let typist = Self {
            predictor: llm.then(load_predictor).transpose()?,
            ..typist
        };
        Ok(typist)
    }

    fn without_model(ime: &Ime, llm: bool) -> Self {
        let cfg = EngineConfig {
            enable_llm: llm,
            ..ime.cfg.clone()
        };
        let engine = Engine::new(
            Box::new(Dachen),
            Arc::clone(&ime.lex) as _,
            Arc::clone(&ime.en),
            cfg,
        );
        Typist {
            engine,
            #[cfg(feature = "llama")]
            predictor: None,
            ctx: 0,
        }
    }

    fn job(&mut self, keys: &str, context: &str) -> (String, usize, Option<ime_core::llm::LlmJob>) {
        self.ctx += 1;
        let ctx = self.ctx;
        self.engine.handle(ShellMsg::FocusIn {
            ctx,
            program: "ime-cli".into(),
            caps: 0,
        });
        if !context.is_empty() {
            self.engine.handle(ShellMsg::Surrounding {
                ctx,
                text: context.into(),
                cursor: u32::try_from(context.len()).unwrap_or(u32::MAX),
            });
        }
        let mut done = String::new();
        for c in keys.chars() {
            let r = self.engine.handle(ShellMsg::Key {
                ctx,
                key: KeyEvent::char(c),
            });
            done.push_str(&committed(&r.actions));
        }
        let job = self
            .engine
            .take_effects()
            .into_iter()
            .rev()
            .find_map(|f| match f {
                Effect::Llm(job) if job.ctx == ctx => Some(job),
                _ => None,
            });
        let committed_len = done.len();
        let out = done + &self.engine.composition(ctx);
        self.engine.handle(ShellMsg::Destroy { ctx });
        (out, committed_len, job)
    }

    #[cfg(feature = "llama")]
    fn type_steps(&mut self, keys: &str, context: &str) -> Vec<TypingStep> {
        self.ctx += 1;
        let ctx = self.ctx;
        self.engine.handle(ShellMsg::FocusIn {
            ctx,
            program: "ime-cli".into(),
            caps: 0,
        });
        if !context.is_empty() {
            self.engine.handle(ShellMsg::Surrounding {
                ctx,
                text: context.into(),
                cursor: u32::try_from(context.len()).unwrap_or(u32::MAX),
            });
        }
        let mut steps = Vec::new();
        let mut done = String::new();
        for c in keys.chars() {
            let r = self.engine.handle(ShellMsg::Key {
                ctx,
                key: KeyEvent::char(c),
            });
            done.push_str(&committed(&r.actions));
            let job = self
                .engine
                .take_effects()
                .into_iter()
                .rev()
                .find_map(|f| match f {
                    Effect::Llm(job) if job.ctx == ctx => Some(job),
                    _ => None,
                });
            let (cands, best) = match (job, self.predictor.as_mut()) {
                (Some(job), Some(p)) => {
                    let res = p.run(&job);
                    let best = res.best;
                    self.engine.apply_llm(res);
                    (job.candidates.clone(), best)
                }
                _ => (Vec::new(), None),
            };
            steps.push(TypingStep {
                key: c,
                composition: format!("{done}{}", self.engine.composition(ctx)),
                candidates: cands,
                best,
                ghost: self.engine.ghost(ctx),
            });
        }
        self.engine.handle(ShellMsg::Destroy { ctx });
        steps
    }

    fn convert(&mut self, keys: &str, context: &str, right: &str) -> String {
        self.ctx += 1;
        let ctx = self.ctx;
        self.engine.handle(ShellMsg::FocusIn {
            ctx,
            program: "ime-cli".into(),
            caps: 0,
        });
        if !context.is_empty() || !right.is_empty() {
            self.engine.handle(ShellMsg::Surrounding {
                ctx,
                text: format!("{context}{right}"),
                cursor: u32::try_from(context.len()).unwrap_or(u32::MAX),
            });
        }
        let mut done = String::new();
        for c in keys.chars() {
            let r = self.engine.handle(ShellMsg::Key {
                ctx,
                key: KeyEvent::char(c),
            });
            done.push_str(&committed(&r.actions));
        }
        let job = self
            .engine
            .take_effects()
            .into_iter()
            .rev()
            .find_map(|f| match f {
                Effect::Llm(job) if job.ctx == ctx => Some(job),
                _ => None,
            });
        #[cfg(feature = "llama")]
        if let (Some(mut job), Some(p)) = (job, self.predictor.as_mut()) {
            loop {
                if let Some(acts) = self.engine.apply_llm(p.run(&job)) {
                    done.push_str(&committed(&acts));
                }
                let next = self
                    .engine
                    .take_effects()
                    .into_iter()
                    .rev()
                    .find_map(|f| match f {
                        Effect::Llm(j) if j.ctx == ctx => Some(j),
                        _ => None,
                    });
                match next {
                    Some(j) => job = j,
                    None => break,
                }
            }
        }
        #[cfg(not(feature = "llama"))]
        drop(job);
        let out = done + &self.engine.composition(ctx);
        self.engine.handle(ShellMsg::Destroy { ctx });
        out
    }
}

#[cfg(feature = "llama")]
fn load_model() -> CliResult<ime_predictor::llama::LlamaModel> {
    use ime_predictor::LanguageModel;
    use ime_predictor::llama::{LlamaConfig, LlamaModel};
    let path = std::env::var_os("IME_LLAMA_MODEL").ok_or("--llm 需要設定 IME_LLAMA_MODEL")?;
    let mut model =
        LlamaModel::load(&LlamaConfig::new(path)).map_err(|e| format!("載入語言模型失敗：{e}"))?;
    eprintln!("語言模型裝置：{}", model.device());
    model.warm_up();
    Ok(model)
}

#[cfg(feature = "llama")]
fn predictor_settings() -> CliResult<(
    ime_predictor::PredictorConfig,
    Option<ime_predictor::RerankCalibration>,
)> {
    use ime_predictor::PredictorConfig;
    let mut cfg = PredictorConfig::default();
    for (var, field) in [
        ("IME_SWITCH_MARGIN", &mut cfg.switch_margin),
        ("IME_SWITCH_BIAS", &mut cfg.switch_bias),
        ("IME_WORD_MARGIN", &mut cfg.word_margin),
        ("IME_COST_WEIGHT", &mut cfg.cost_weight),
    ] {
        if let Some(v) = std::env::var(var).ok().and_then(|v| v.parse::<f32>().ok()) {
            *field = v;
        }
    }
    if let Some(p) = std::env::var("IME_GHOST_MIN_PROB")
        .ok()
        .and_then(|v| v.parse::<f32>().ok())
    {
        cfg.ghost_min_prob = p;
    }
    if let Some(value) = std::env::var_os("IME_RERANK_MIN_GAP") {
        cfg.rerank_min_gap = value
            .to_str()
            .and_then(|value| value.parse::<f64>().ok())
            .filter(|value| value.is_finite() && *value >= 0.0)
            .ok_or("IME_RERANK_MIN_GAP 必須是非負有限數字")?;
    }
    let calibration = std::env::var_os("IME_CALIBRATION")
        .map(|value| -> CliResult<_> {
            let value = value.to_str().ok_or("IME_CALIBRATION 必須是有效的 UTF-8")?;
            value
                .parse()
                .map_err(|err| format!("IME_CALIBRATION：{err}").into())
        })
        .transpose()?;
    Ok((cfg, calibration))
}

#[cfg(feature = "llama")]
fn configure_predictor(
    model: impl FnOnce() -> CliResult<Box<dyn ime_predictor::LanguageModel>>,
) -> CliResult<ime_predictor::Predictor> {
    let (cfg, calibration) = predictor_settings()?;
    let predictor = ime_predictor::Predictor::new(model()?, cfg);
    Ok(match calibration {
        Some(calibration) => predictor.with_calibration(calibration),
        None => predictor,
    })
}

#[cfg(feature = "llama")]
fn load_predictor() -> CliResult<ime_predictor::Predictor> {
    configure_predictor(|| Ok(Box::new(load_model()?)))
}

fn text(segs: &[Segment]) -> String {
    segs.iter().map(|s| s.text.as_str()).collect()
}

fn inputs(args: &[String]) -> Box<dyn Iterator<Item = io::Result<String>> + '_> {
    if args.is_empty() {
        Box::new(io::stdin().lock().lines())
    } else {
        Box::new(args.iter().cloned().map(Ok))
    }
}

fn decode(ime: &Ime, args: &[String]) -> CliResult<ExitCode> {
    let mut out = BufWriter::new(io::stdout().lock());
    for keys in inputs(args) {
        let keys = keys?;
        let segs = ime.convert(&keys);
        writeln!(out, "{keys:?} → {}", text(&segs))?;
        for s in &segs {
            let kind = match s.kind {
                SegKind::Zh => "中",
                SegKind::En => "英",
            };
            let zhuyin: Vec<String> = s.syllables.iter().map(ToString::to_string).collect();
            let pending = if s.pending { " 未完成" } else { "" };
            let alts = match s.kind {
                SegKind::Zh => s.alternatives.clone(),
                SegKind::En if s.text.trim().is_empty() => Vec::new(),
                SegKind::En => english::alternatives(&s.text, &ime.en, 5),
            };
            writeln!(
                out,
                "  [{kind}{pending}] {:?} raw={:?} {} 候選={:?}",
                s.text,
                s.raw,
                zhuyin.join(" "),
                &alts[..alts.len().min(5)],
            )?;
        }
    }
    out.flush()?;
    Ok(ExitCode::SUCCESS)
}

fn nbest(ime: &Ime, k: usize, args: &[String]) -> CliResult<ExitCode> {
    let mut out = BufWriter::new(io::stdout().lock());
    for keys in inputs(args) {
        let keys = keys?;
        writeln!(out, "{keys:?}")?;
        for (i, (cost, sent)) in ime.nbest(&keys, k).iter().enumerate() {
            let words: Vec<&str> = sent.iter().map(|s| s.text.as_str()).collect();
            writeln!(
                out,
                "  {}. {}  [{}]  {cost:.2}",
                i + 1,
                text(sent),
                words.join(" | ")
            )?;
        }
    }
    out.flush()?;
    Ok(ExitCode::SUCCESS)
}

fn json_str(s: &str) -> String {
    let mut o = String::from("\"");
    for c in s.chars() {
        match c {
            '"' => o.push_str("\\\""),
            '\\' => o.push_str("\\\\"),
            c if (c as u32) < 0x20 => o.push_str(&format!("\\u{:04x}", c as u32)),
            c => o.push(c),
        }
    }
    o.push('"');
    o
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum JobsMode {
    Candidates,
    Scores,
    Gate,
}

fn jobs(ime: &Ime, mode: JobsMode) -> CliResult<ExitCode> {
    if mode != JobsMode::Candidates && !cfg!(feature = "llama") {
        return Err("jobs --llm 和 --gate 需要以 llama 功能編譯".into());
    }
    let score = mode == JobsMode::Scores;
    let mut typist = Typist::without_model(ime, true);
    let mut out = BufWriter::new(io::stdout().lock());
    #[cfg(feature = "llama")]
    let mut predictor = match mode {
        JobsMode::Candidates => None,
        JobsMode::Scores => Some(load_predictor()?),
        JobsMode::Gate => Some(configure_predictor(|| {
            Ok(Box::new(ime_predictor::NullModel))
        })?),
    };
    #[cfg(feature = "llama")]
    if score && let Some(predictor) = &predictor {
        let cfg = predictor.config();
        if [cfg.cost_weight, cfg.switch_bias, cfg.switch_margin]
            .iter()
            .any(|value| !value.is_finite())
        {
            return Err("jobs --llm 的融合設定必須是有限數字".into());
        }
        writeln!(
            out,
            "{{\"cost_weight\":{},\"switch_bias\":{},\"switch_margin\":{}}}",
            cfg.cost_weight, cfg.switch_bias, cfg.switch_margin
        )?;
    }
    for line in io::stdin().lock().lines() {
        let line = line?;
        let mut f = line.split('\t');
        let keys = f.next().unwrap_or("");
        let context = f.next().unwrap_or("");
        let (default, committed_bytes, job) = typist.job(keys, context);
        #[cfg(feature = "llama")]
        let (scores, skip_rerank) = match (job.as_ref(), predictor.as_mut(), mode) {
            (Some(job), Some(predictor), JobsMode::Scores) => {
                (predictor.score_candidates(job), false)
            }
            (Some(job), Some(predictor), JobsMode::Gate) => (None, predictor.skips_rerank(job)),
            _ => (None, false),
        };
        #[cfg(not(feature = "llama"))]
        let (scores, skip_rerank): (Option<Vec<f32>>, bool) = (None, false);
        let (cands, costs) = match job {
            Some(j) => (j.candidates, j.costs),
            None => (vec![default.clone()], vec![None]),
        };
        let cands: Vec<_> = cands.iter().map(|c| json_str(c)).collect();
        let costs: Vec<_> = costs
            .into_iter()
            .map(|c| match c.filter(|v| v.is_finite()) {
                Some(v) if score => v.to_string(),
                Some(v) => format!("{v:.4}"),
                None => "null".to_string(),
            })
            .collect();
        write!(
            out,
            "{{\"default\":{},\"candidates\":[{}],\"costs\":[{}]",
            json_str(&default),
            cands.join(","),
            costs.join(",")
        )?;
        if score {
            let scores = scores.map_or_else(
                || "null".to_string(),
                |values| {
                    let values: Vec<_> = values
                        .into_iter()
                        .map(|v| {
                            if v.is_finite() {
                                v.to_string()
                            } else {
                                "null".to_string()
                            }
                        })
                        .collect();
                    format!("[{}]", values.join(","))
                },
            );
            write!(
                out,
                ",\"committed_bytes\":{committed_bytes},\"scores\":{scores}"
            )?;
        }
        if mode == JobsMode::Gate {
            write!(out, ",\"skip_rerank\":{skip_rerank}")?;
        }
        writeln!(out, "}}")?;
    }
    out.flush()?;
    Ok(ExitCode::SUCCESS)
}

#[cfg(feature = "llama")]
fn type_sim(ime: &Ime) -> CliResult<ExitCode> {
    let mut typist = Typist::new(ime, true)?;
    let mut out = BufWriter::new(io::stdout().lock());
    for line in io::stdin().lock().lines() {
        let line = line?;
        let mut f = line.split('\t');
        let keys = f.next().unwrap_or("");
        let context = f.next().unwrap_or("");
        let steps = typist.type_steps(keys, context);
        writeln!(out, "{keys:?} 前文={context:?}")?;
        for TypingStep {
            key,
            composition,
            candidates,
            best,
            ghost,
        } in steps
        {
            let ghost = ghost.map_or(String::new(), |g| format!("   幽靈={g:?}"));
            writeln!(
                out,
                "  +{key:?} → {composition}   LLM候選={candidates:?} 選={best:?}{ghost}"
            )?;
        }
    }
    out.flush()?;
    Ok(ExitCode::SUCCESS)
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum EvalMode {
    Decoder,
    Model,
    ModelRight,
    DecoderRight,
    Candidates,
}

fn eval(ime: &Ime, path: &str, mode: EvalMode) -> CliResult<ExitCode> {
    let use_model = matches!(mode, EvalMode::Model | EvalMode::ModelRight);
    if use_model && !cfg!(feature = "llama") {
        return Err("--llm 需要以 llama 功能編譯：cargo run -p ime-cli --features llama".into());
    }
    let mut typist = match mode {
        EvalMode::Candidates => Typist::without_model(ime, true),
        _ => Typist::new(ime, use_model)?,
    };
    let src = std::fs::read_to_string(path).map_err(|e| format!("讀取評估集 {path} 失敗：{e}"))?;
    let mut out = BufWriter::new(io::stdout().lock());
    let (mut total, mut ok) = (0usize, 0usize);
    let mut covered = 0;

    for (i, line) in src.lines().enumerate() {
        let line_no = i + 1;
        let line = line.trim_end_matches('\r');
        if line.trim().is_empty() || line.trim_start().starts_with('#') {
            continue;
        }
        let mut fields = line.split('\t');
        let (Some(keys), Some(want)) = (fields.next(), fields.next()) else {
            return Err(format!("{path}:{line_no}：缺少 <TAB> 分隔的期望文字").into());
        };
        let context = fields.next().unwrap_or("");
        let right = if matches!(mode, EvalMode::DecoderRight | EvalMode::ModelRight) {
            fields
                .next()
                .ok_or_else(|| format!("{path}:{line_no}：需提供前文與後文欄位"))?
        } else {
            ""
        };
        let alternatives: Vec<&str> = fields.filter(|text| !text.is_empty()).collect();
        let matches = |text: &str| text == want || alternatives.contains(&text);
        total += 1;
        if mode == EvalMode::Candidates {
            let (shown, committed_len, job) = typist.job(keys, context);
            let (before, preedit) = shown.split_at(committed_len);
            if matches(&shown) {
                ok += 1;
            } else if let Some(job) = job
                && let Some(base) = job.candidates.first()
                && let Some(pending) = preedit.strip_prefix(base)
                && job
                    .candidates
                    .iter()
                    .any(|c| matches(&format!("{before}{c}{pending}")))
            {
                covered += 1;
            }
            continue;
        }
        let got = typist.convert(keys, context, right);
        if matches(&got) {
            ok += 1;
        } else {
            let expected = std::iter::once(want)
                .chain(alternatives)
                .collect::<Vec<_>>()
                .join("] 或 [");
            writeln!(
                out,
                "✗ {path}:{line_no} {keys:?}\n    期望 {context}[{expected}]{right}\n    得到 {context}[{got}]{right}"
            )?;
        }
    }

    if total == 0 {
        return Err(format!("{path} 沒有任何評估案例").into());
    }
    if mode == EvalMode::Candidates {
        let misses = total - ok;
        if misses == 0 {
            writeln!(out, "解碼正確 {ok}/{total}，沒有需要重排的錯句")?;
        } else {
            writeln!(
                out,
                "解碼正確 {ok}/{total}，解碼錯誤中有 {covered}/{misses} 句的正解在首輪候選"
            )?;
        }
        out.flush()?;
        return Ok(ExitCode::SUCCESS);
    }
    let rate = ok as f64 * 100.0 / total as f64;
    writeln!(out, "整句正確 {ok}/{total}（{rate:.1}%）")?;
    out.flush()?;
    Ok(if ok == total {
        ExitCode::SUCCESS
    } else {
        ExitCode::FAILURE
    })
}

#[cfg(not(feature = "llama"))]
fn bench_lm(_: &Ime, _: &[String]) -> CliResult<ExitCode> {
    Err("bench-lm 需要以 llama 功能編譯：cargo run -p ime-cli --features llama".into())
}

#[cfg(feature = "llama")]
fn split_sentences(text: &str) -> Vec<String> {
    let mut out = Vec::new();
    for line in text
        .lines()
        .map(str::trim)
        .filter(|l| !l.is_empty() && !l.starts_with('#'))
    {
        for piece in line.split_inclusive(['。', '！', '？', '；', '!', '?', ';']) {
            let piece = piece.trim();
            if piece.chars().count() >= 4 {
                out.push(piece.to_string());
            }
        }
    }
    out
}

#[cfg(feature = "llama")]
fn bench_lm(ime: &Ime, args: &[String]) -> CliResult<ExitCode> {
    use ime_predictor::LanguageModel;
    const BPC_CHARS: usize = 100;
    let history = args.iter().any(|a| a == "--history");
    let corpus = flag_value(args, "--corpus")?;
    let mut id_prefix = String::new();
    let mut sentences = match (history, corpus) {
        (true, None) => {
            let (history_id, events) = open_history()?.events_with_id()?;
            id_prefix = format!("{history_id}:");
            events
                .into_iter()
                .filter_map(|(_, ev)| match ev {
                    HistoryEvent::Committed { words, .. } => Some(words.concat()),
                    _ => None,
                })
                .filter(|s| s.chars().count() >= 4)
                .collect()
        }
        (false, Some(path)) => split_sentences(&std::fs::read_to_string(path)?),
        _ => return Err("bench-lm 需要 --corpus 檔案 或 --history 其中一個".into()),
    };
    if let Some(n) = count_flag(args, "--limit")? {
        sentences.truncate(n);
    }
    if sentences.is_empty() {
        return Err("沒有可用的句子".into());
    }
    let exact = ime.lex.with_exact_tones(true);
    let readings = exact.word_readings();
    let mut model = load_model()?;

    let mut nats = 0.0f64;
    let mut chars = 0usize;
    let mut rows = String::new();
    let mut unscored = 0usize;
    for (i, s) in sentences.iter().enumerate() {
        let s: String = s.chars().take(BPC_CHARS).collect();
        let Some(lp) = model
            .score("", std::slice::from_ref(&s))
            .and_then(|v| v.first().copied())
        else {
            unscored += 1;
            continue;
        };
        nats += f64::from(-lp);
        chars += s.chars().count();
        rows.push_str(&format!("b\t{id_prefix}{i}\t{:.4}\n", -lp));
    }

    let (mut n, mut top1, mut recip, mut margin) = (0usize, 0usize, 0.0f64, 0.0f64);
    let mut by_len = [(0usize, 0usize); 2];
    let mut candidates = 0usize;
    for (i, s) in sentences.iter().enumerate() {
        for (k, case) in bench::homophone_cases(s, &exact, &readings)
            .into_iter()
            .enumerate()
        {
            let Some(scores) = model.score(&case.prefix, &case.cands) else {
                continue;
            };
            let Some(o) = bench::judge(&scores) else {
                continue;
            };
            n += 1;
            candidates += case.cands.len();
            top1 += usize::from(o.rank == 0);
            recip += 1.0 / (o.rank + 1) as f64;
            margin += f64::from(o.margin.clamp(-20.0, 20.0));
            let slot = &mut by_len[usize::from(case.word_chars > 1)];
            slot.0 += 1;
            slot.1 += usize::from(o.rank == 0);
            rows.push_str(&format!(
                "h\t{id_prefix}{i}.{k}\t{}\n",
                u8::from(o.rank == 0)
            ));
        }
    }
    if n == 0 {
        return Err("沒有產生任何同音詞題目".into());
    }
    let pct = |a: usize, b: usize| a as f64 * 100.0 / b.max(1) as f64;
    let (lo, hi) = bench::wilson(top1, n);
    println!(
        "句子 {}（無法評分 {unscored}），評分字數 {chars}",
        sentences.len()
    );
    println!(
        "每字位元數 {:.4} bits/char（每字困惑度 {:.2}）",
        nats / std::f64::consts::LN_2 / chars as f64,
        (nats / chars as f64).exp()
    );
    println!(
        "同音詞判別 {n} 題（平均 {:.1} 個候選）：首選正確 {:.1}%（95% 信賴區間 {lo:.1}–{hi:.1}），MRR {:.3}，平均分差 {:.2} nats",
        candidates as f64 / n as f64,
        pct(top1, n),
        recip / n as f64,
        margin / n as f64
    );
    for (label, (t, ok)) in ["單字詞", "多字詞"].iter().zip(by_len) {
        println!("  {label} {t} 題：{:.1}%", pct(ok, t));
    }
    if let Some(path) = flag_value(args, "--out")? {
        std::fs::write(path, rows)?;
    }
    Ok(ExitCode::SUCCESS)
}

// Existing readers can keep the old inode mapped until they reload.
fn publish_table(output: &Path, bytes: &[u8]) -> io::Result<()> {
    use std::fs::{self, File};
    let dir = output
        .parent()
        .filter(|p| !p.as_os_str().is_empty())
        .unwrap_or(Path::new("."));
    let permissions = match fs::metadata(output) {
        Ok(meta) => Some(meta.permissions()),
        Err(e) if e.kind() == io::ErrorKind::NotFound => None,
        Err(e) => return Err(e),
    };
    for i in 0..128 {
        let tmp = dir.join(format!(".ime-table-{}-{i}.tmp", std::process::id()));
        let mut file = match File::create_new(&tmp) {
            Ok(file) => file,
            Err(e) if e.kind() == io::ErrorKind::AlreadyExists => continue,
            Err(e) => return Err(e),
        };
        let result = (|| {
            if let Some(mode) = permissions {
                file.set_permissions(mode)?;
            }
            file.write_all(bytes)?;
            file.sync_all()?;
            drop(file);
            fs::rename(&tmp, output)
        })();
        if result.is_err() {
            let _ = fs::remove_file(tmp);
        }
        result?;
        #[cfg(unix)]
        File::open(dir)?.sync_all()?;
        return Ok(());
    }
    Err(io::Error::new(
        io::ErrorKind::AlreadyExists,
        "無法建立詞庫暫存檔",
    ))
}

fn compile_bigram(input: &Path, output: &Path) -> CliResult<ExitCode> {
    let file =
        MappedFile::open(input).map_err(|e| format!("讀取 {} 失敗：{e}", input.display()))?;
    let text = std::str::from_utf8(file.as_ref())
        .map_err(|_| format!("{} 不是 UTF-8 文字", input.display()))?;
    let bytes: Arc<Vec<u8>> = Arc::new(PairTable::compile(text)?);
    let table = PairTable::from_bytes(bytes.clone())?;
    publish_table(output, bytes.as_slice())
        .map_err(|e| format!("寫入 {} 失敗：{e}", output.display()))?;
    println!(
        "寫出 {}：{} 組詞對，{:.1} MB",
        output.display(),
        table.len(),
        bytes.len() as f64 / 1e6
    );
    Ok(ExitCode::SUCCESS)
}

fn compile_lexicon(input: &Path, output: &Path) -> CliResult<ExitCode> {
    let file =
        MappedFile::open(input).map_err(|e| format!("讀取 {} 失敗：{e}", input.display()))?;
    let text = std::str::from_utf8(file.as_ref())
        .map_err(|_| format!("{} 不是 UTF-8 文字", input.display()))?;
    let lexicon = MemLexicon::from_tsv(text).map_err(|e| e.to_string())?;
    let bytes = lexicon.to_bytes();
    MemLexicon::from_bytes(&bytes).map_err(|e| format!("自我驗證失敗：{e}"))?;
    publish_table(output, &bytes).map_err(|e| format!("寫入 {} 失敗：{e}", output.display()))?;
    println!(
        "寫出 {}：{} 筆詞，{:.1} MB",
        output.display(),
        lexicon.len(),
        bytes.len() as f64 / 1e6
    );
    Ok(ExitCode::SUCCESS)
}

fn run() -> CliResult<ExitCode> {
    let args: Vec<String> = std::env::args_os()
        .skip(1)
        .map(|a| {
            a.into_string()
                .map_err(|a| format!("參數不是有效的 UTF-8：{a:?}"))
        })
        .collect::<Result<_, _>>()?;
    let Some((cmd, rest)) = args.split_first() else {
        eprintln!("{USAGE}");
        return Ok(ExitCode::from(2));
    };
    match cmd.as_str() {
        "decode" => decode(&Ime::load()?, rest),
        "nbest" => {
            let k = rest
                .first()
                .and_then(|k| k.parse::<usize>().ok())
                .filter(|&k| k > 0)
                .ok_or("nbest 需要正整數 k，例如：ime-cli nbest 5 su3cl3")?;
            nbest(&Ime::load()?, k, &rest[1..])
        }
        "jobs" => match rest {
            [] => jobs(&Ime::load()?, JobsMode::Candidates),
            [flag] if flag == "--llm" => jobs(&Ime::load()?, JobsMode::Scores),
            [flag] if flag == "--gate" => jobs(&Ime::load()?, JobsMode::Gate),
            _ => Err("用法：ime-cli jobs [--llm | --gate]".into()),
        },
        "keys" => {
            let every = match rest {
                [] => 1,
                [n] => n
                    .parse::<usize>()
                    .ok()
                    .filter(|&n| n > 0)
                    .ok_or("用法：ime-cli keys [N]")?,
                _ => return Err("用法：ime-cli keys [N]".into()),
            };
            corpus_keys(&Ime::load()?, every)
        }
        #[cfg(feature = "llama")]
        "type" => type_sim(&Ime::load()?),
        "eval" => match rest {
            [flag, right, path] if flag == "--llm" && right == "--right" => {
                eval(&Ime::load()?, path, EvalMode::ModelRight)
            }
            [path] => eval(&Ime::load()?, path, EvalMode::Decoder),
            [flag, path] if flag == "--right" => eval(&Ime::load()?, path, EvalMode::DecoderRight),
            [flag, path] if flag == "--llm" => eval(&Ime::load()?, path, EvalMode::Model),
            [flag, path] if flag == "--candidates" => {
                eval(&Ime::load()?, path, EvalMode::Candidates)
            }
            _ => Err("用法：ime-cli eval [[--llm] [--right] | --candidates] <cases.tsv>".into()),
        },
        "replay" => {
            let known = ["--llm", "--show", "--first", "--out"];
            let mut skip = false;
            for a in rest {
                if std::mem::take(&mut skip) {
                    continue;
                }
                skip = a == "--first" || a == "--out";
                if !known.contains(&a.as_str()) {
                    return Err(
                        "用法：ime-cli replay [--llm] [--show] [--first N] [--out 檔案]".into(),
                    );
                }
            }
            replay(
                &Ime::load()?,
                ReplayOpts {
                    llm: rest.iter().any(|a| a == "--llm"),
                    show: rest.iter().any(|a| a == "--show"),
                    first: count_flag(rest, "--first")?,
                    out: flag_value(rest, "--out")?.map(str::to_string),
                },
            )
        }
        "ghost-replay" => {
            let known = [
                "--no-phrases",
                "--no-model",
                "--complete",
                "--complete-first",
                "--first",
                "--out",
            ];
            let mut skip = false;
            for a in rest {
                if std::mem::take(&mut skip) {
                    continue;
                }
                skip = a == "--first" || a == "--out" || a == "--complete";
                if !known.contains(&a.as_str()) {
                    return Err(GHOST_USAGE.into());
                }
            }
            ghost_replay(
                &Ime::load()?,
                GhostOpts {
                    phrases: !rest.iter().any(|a| a == "--no-phrases"),
                    model: !rest.iter().any(|a| a == "--no-model"),
                    complete: flag_value(rest, "--complete")?
                        .map(|v| v.parse::<f32>().map_err(|_| GHOST_USAGE))
                        .transpose()?,
                    complete_first: rest.iter().any(|a| a == "--complete-first"),
                    first: count_flag(rest, "--first")?,
                    out: flag_value(rest, "--out")?.map(str::to_string),
                },
            )
        }
        "bench-lm" => bench_lm(&Ime::load()?, rest),
        "compile-bigram" => match rest {
            [input, output] => compile_bigram(Path::new(input), Path::new(output)),
            _ => Err("用法：ime-cli compile-bigram <bigram.tsv> <bigram.bin>".into()),
        },
        "compile-lexicon" => match rest {
            [input, output] => compile_lexicon(Path::new(input), Path::new(output)),
            _ => Err("用法：ime-cli compile-lexicon <lexicon.tsv> <lexicon.bin>".into()),
        },
        "ngram" => {
            let known = [
                "--out",
                "--counts",
                "--min-count",
                "--weight",
                "--unigram-weight",
                "--unigram-cap",
                "--min-bonus",
            ];
            if rest.len() % 2 != 0 || rest.iter().step_by(2).any(|a| !known.contains(&a.as_str())) {
                return Err(ngram::NGRAM_USAGE.into());
            }
            let num = |flag: &str, default: f64| -> CliResult<f64> {
                flag_value(rest, flag)?.map_or(Ok(default), |v| {
                    v.parse::<f64>().map_err(|_| ngram::NGRAM_USAGE.into())
                })
            };
            let out = flag_value(rest, "--out")?.map(str::to_string);
            let counts = flag_value(rest, "--counts")?.map(str::to_string);
            if out.is_none() && counts.is_none() {
                return Err(ngram::NGRAM_USAGE.into());
            }
            ngram::ngram(
                &load("IME_LEXICON", SAMPLE_LEX)?,
                ngram::NgramOpts {
                    out,
                    counts,
                    min_count: match flag_value(rest, "--min-count")? {
                        None => 5,
                        Some(v) => v.parse::<u32>().map_err(|_| "--min-count 需要非負整數")?,
                    },
                    weight: num("--weight", 0.8)?,
                    unigram_weight: num("--unigram-weight", 0.8)?,
                    unigram_cap: {
                        let c = num("--unigram-cap", 4.0)?;
                        if !c.is_finite() || c < 0.0 {
                            return Err("--unigram-cap 需要有限且不小於 0 的數".into());
                        }
                        c
                    },
                    min_bonus: num("--min-bonus", 0.5)?,
                },
            )?;
            Ok(ExitCode::SUCCESS)
        }
        "help" | "-h" | "--help" => {
            println!("{USAGE}");
            Ok(ExitCode::SUCCESS)
        }
        other => {
            eprintln!("未知的指令：{other}\n\n{USAGE}");
            Ok(ExitCode::from(2))
        }
    }
}

fn main() -> ExitCode {
    run().unwrap_or_else(|e| {
        if e.downcast_ref::<io::Error>()
            .is_some_and(|e| e.kind() == io::ErrorKind::BrokenPipe)
        {
            return ExitCode::SUCCESS;
        }
        eprintln!("錯誤：{e}");
        ExitCode::from(2)
    })
}

#[cfg(test)]
mod tests;
