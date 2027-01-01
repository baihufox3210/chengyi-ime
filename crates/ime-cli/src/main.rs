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
mod bench_lm;
mod commands;
mod compile;
mod ghost;
mod keys;
mod ngram;
mod replay;
#[cfg(feature = "llama")]
mod trace;

use bench_lm::bench_lm;
use commands::{EvalMode, JobsMode, decode, eval, jobs, nbest};
use compile::{compile_bigram, compile_lexicon};

use ghost::*;
use keys::corpus_keys;
use replay::*;

const SAMPLE_LEX: &str = include_str!("../../../data/zh/lexicon.sample.tsv");
const SAMPLE_EN: &str = include_str!("../../../data/en/words.sample.txt");

const USAGE: &str = "\
用法：
  ime-cli decode [按鍵...]       顯示分段與轉換結果；沒有按鍵參數時從 stdin 逐行讀取
  ime-cli nbest <k> [按鍵...]    列出前 k 名整句候選；沒有按鍵參數時從 stdin 逐行讀取
  ime-cli trace [--burst] [--right] <cases.tsv>
                                 逐鍵追蹤候選、評分和實際選字，輸入格式與 eval 相同（需 llama 功能）
  ime-cli eval [--llm] --right <cases.tsv>  欄位依序為按鍵、期望文字、前文、後文、其他可接受寫法
  ime-cli eval [--llm] <cases.tsv>
                                 跑評估集（按鍵<TAB>期望文字[<TAB>前文[<TAB>可接受的其他寫法…]]），有失敗案例時結束碼為 1；
                                 --llm 透過完整輸入引擎與語言模型轉換（需 llama 功能）
  ime-cli eval --llm --paced [--right] <cases.tsv>
                                 每按一鍵就等模型算完再按下一鍵，模擬打字比模型慢的情況；
                                 結果應與只在最後評分的 --llm 一致
  ime-cli eval [--llm] --candidates <cases.tsv>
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
  IME_RERANK_MIN_GAP  覆寫略過模型重排所需的綜合解碼分差（預設 5，0 = 每次評分）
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
        let file = MappedFile::open(path)
            .map_err(|e| format!("讀取 IME_LEXICON={} 失敗：{e}", path.display()))?;
        let file = Arc::new(file);
        let lex = MemLexicon::from_mapped(file.clone())
            .map_err(|e| format!("中文詞庫編譯檔錯誤：{e}"))?;
        file.release_pages();
        Ok(lex)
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
        let job = self.effects().into_iter().rev().find_map(|f| match f {
            Effect::Llm(job) if job.ctx == ctx => Some(job),
            _ => None,
        });
        let committed_len = done.len();
        let out = done + &self.engine.composition(ctx);
        self.engine.handle(ShellMsg::Destroy { ctx });
        (out, committed_len, job)
    }

    fn effects(&mut self) -> Vec<Effect> {
        #[cfg(feature = "llama")]
        if let Some(predictor) = &mut self.predictor {
            return self
                .engine
                .take_deferred_effects()
                .into_iter()
                .filter_map(|effect| match effect {
                    Effect::PrepareLlm(request) => {
                        let snapshot = self.engine.snapshot_llm(request)?;
                        let prepared = predictor.prepare(snapshot, &|| false)?;
                        self.engine.install_llm(prepared).map(Effect::Llm)
                    }
                    e => Some(e),
                })
                .collect();
        }
        self.engine.take_effects()
    }

    fn convert(&mut self, keys: &str, context: &str, right: &str) -> String {
        self.type_out(keys, context, right, false)
    }

    /// With `paced`, the model finishes after every key, as it does for
    /// someone typing slower than it answers. Otherwise it only sees the
    /// completed input.
    fn type_out(&mut self, keys: &str, context: &str, right: &str, paced: bool) -> String {
        self.replay_keys(
            keys,
            context,
            right,
            paced,
            #[cfg(feature = "llama")]
            None,
        )
    }

    fn replay_keys(
        &mut self,
        keys: &str,
        context: &str,
        right: &str,
        paced: bool,
        #[cfg(feature = "llama")] mut steps: Option<&mut Vec<trace::TypingStep>>,
    ) -> String {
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
        let mut keys = keys.chars().peekable();
        while let Some(c) = keys.next() {
            let r = self.engine.handle(ShellMsg::Key {
                ctx,
                key: KeyEvent::char(c),
            });
            done.push_str(&committed(&r.actions));
            #[cfg(feature = "llama")]
            let mut step = steps.as_ref().map(|_| trace::TypingStep {
                key: c,
                before: self.engine.composition(ctx),
                committed: done.clone(),
                rounds: Vec::new(),
                ghost: None,
            });
            if paced || keys.peek().is_none() {
                self.settle(
                    &mut done,
                    #[cfg(feature = "llama")]
                    step.as_mut().map(|step| &mut step.rounds),
                );
            }
            #[cfg(feature = "llama")]
            if let (Some(steps), Some(mut step)) = (steps.as_deref_mut(), step) {
                step.ghost = self.engine.ghost(ctx);
                steps.push(step);
            }
        }
        let out = done + &self.engine.composition(ctx);
        self.engine.handle(ShellMsg::Destroy { ctx });
        out
    }

    /// Runs the pending prediction and every follow-up it asks for.
    fn settle(
        &mut self,
        done: &mut String,
        #[cfg(feature = "llama")] mut rounds: Option<&mut Vec<trace::TypingRound>>,
    ) {
        let ctx = self.ctx;
        while let Some(job) = self.effects().into_iter().rev().find_map(|f| match f {
            Effect::Llm(job) if job.ctx == ctx => Some(job),
            _ => None,
        }) {
            #[cfg(not(feature = "llama"))]
            {
                let _ = (job, done);
                break;
            }
            #[cfg(feature = "llama")]
            {
                let Some(predictor) = self.predictor.as_mut() else {
                    break;
                };
                if let Some(rounds) = rounds.as_deref_mut() {
                    let before = self.engine.composition(ctx);
                    let committed_before = done.clone();
                    let (result, ranking) = predictor.run_traced(&job);
                    if let Some(actions) = self.engine.apply_llm(result.clone()) {
                        done.push_str(&committed(&actions));
                    }
                    rounds.push(trace::TypingRound {
                        job,
                        ranking,
                        result,
                        before,
                        after: self.engine.composition(ctx),
                        committed: committed_before,
                        committed_after: done.clone(),
                    });
                } else if let Some(actions) = self.engine.apply_llm(predictor.run(&job)) {
                    done.push_str(&committed(&actions));
                }
            }
        }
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
        "type" => trace::type_sim(&Ime::load()?),
        #[cfg(feature = "llama")]
        "trace" => trace::run(&Ime::load()?, rest),
        #[cfg(not(feature = "llama"))]
        "trace" => Err("trace 需要以 llama 功能編譯".into()),
        "eval" => match rest {
            [flag, mode, path] if flag == "--llm" && mode == "--candidates" => {
                eval(&Ime::load()?, path, EvalMode::ModelCandidates)
            }
            [flag, right, path] if flag == "--llm" && right == "--right" => {
                eval(&Ime::load()?, path, EvalMode::ModelRight)
            }
            [flag, paced, path] if flag == "--llm" && paced == "--paced" => {
                eval(&Ime::load()?, path, EvalMode::ModelPaced)
            }
            [flag, paced, right, path]
                if flag == "--llm" && paced == "--paced" && right == "--right" =>
            {
                eval(&Ime::load()?, path, EvalMode::ModelPacedRight)
            }
            [path] => eval(&Ime::load()?, path, EvalMode::Decoder),
            [flag, path] if flag == "--right" => eval(&Ime::load()?, path, EvalMode::DecoderRight),
            [flag, path] if flag == "--llm" => eval(&Ime::load()?, path, EvalMode::Model),
            [flag, path] if flag == "--candidates" => {
                eval(&Ime::load()?, path, EvalMode::Candidates)
            }
            _ => Err(
                "用法：ime-cli eval [--llm [--paced]] [--right | --candidates] <cases.tsv>".into(),
            ),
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
