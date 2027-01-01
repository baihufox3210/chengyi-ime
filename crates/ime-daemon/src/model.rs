use crate::lock;
use ime_platform::paths;
use ime_predictor::{LanguageModel, ModelSource};
use ime_protocol::{ModelInfo, ModelState};
use std::path::{Path, PathBuf};
use std::sync::Mutex;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

pub const MODEL_FILE: &str = "models/model.gguf";
pub const CHOICE_FILE: &str = "model";

#[derive(Debug, Default, Clone, PartialEq)]
pub struct LoadOptions {
    pub threads: Option<i32>,
    pub gpu_layers: Option<u32>,
}

pub type Loader = Box<
    dyn Fn(&Path, &LoadOptions) -> Result<(Box<dyn LanguageModel>, String), String> + Send + Sync,
>;

#[derive(Debug, Clone, PartialEq)]
enum Choice {
    Default,
    File(PathBuf),
}

struct Status {
    path: Option<PathBuf>,
    state: ModelState,
    device: String,
    error: String,
    loading: Option<PathBuf>,
    pending: Option<Choice>,
}

pub struct ModelCtl {
    fixed: Option<PathBuf>,
    choice_file: PathBuf,
    defaults: Box<dyn Fn() -> Option<PathBuf> + Send + Sync>,
    options: LoadOptions,
    loader: Loader,
    status: Mutex<Status>,
    available: AtomicBool,
    retry: Mutex<Retry>,
}

/// Backoff for loads that failed without a user request (e.g. at startup).
#[derive(Default)]
struct Retry {
    fails: u32,
    not_before: Option<Instant>,
}

const RETRY_BASE: Duration = Duration::from_secs(15);
const RETRY_MAX: Duration = Duration::from_secs(600);

impl ModelCtl {
    pub fn new(
        fixed: Option<PathBuf>,
        choice_file: PathBuf,
        options: LoadOptions,
        loader: Loader,
    ) -> Self {
        Self::with_defaults(
            fixed,
            choice_file,
            options,
            loader,
            Box::new(|| paths::find_data(MODEL_FILE)),
        )
    }

    pub fn with_defaults(
        fixed: Option<PathBuf>,
        choice_file: PathBuf,
        options: LoadOptions,
        loader: Loader,
        defaults: Box<dyn Fn() -> Option<PathBuf> + Send + Sync>,
    ) -> Self {
        ModelCtl {
            fixed,
            choice_file,
            defaults,
            options,
            loader,
            status: Mutex::new(Status {
                path: None,
                state: ModelState::Failed,
                device: String::new(),
                error: String::new(),
                loading: None,
                pending: None,
            }),
            available: AtomicBool::new(false),
            retry: Mutex::new(Retry::default()),
        }
    }

    pub fn available(&self) -> bool {
        self.available.load(Ordering::SeqCst)
    }

    /// True when no model is loaded and the retry backoff has elapsed.
    pub fn wants_retry(&self) -> bool {
        !self.available()
            && lock(&self.retry)
                .not_before
                .is_none_or(|t| Instant::now() >= t)
    }

    fn note_failure(&self) {
        let mut r = lock(&self.retry);
        let wait = RETRY_BASE
            .saturating_mul(1u32 << r.fails.min(10))
            .min(RETRY_MAX);
        r.fails = r.fails.saturating_add(1);
        r.not_before = Some(Instant::now() + wait);
    }

    fn chosen(&self) -> Option<PathBuf> {
        let text = std::fs::read_to_string(&self.choice_file).ok()?;
        let path = PathBuf::from(text.trim());
        (!text.trim().is_empty() && path.is_file()).then_some(path)
    }

    fn target(&self, choice: Option<&Choice>) -> Option<PathBuf> {
        if let Some(p) = &self.fixed {
            return Some(p.clone());
        }
        match choice {
            Some(Choice::File(p)) => Some(p.clone()),
            Some(Choice::Default) => (self.defaults)(),
            None => self.chosen().or_else(|| (self.defaults)()),
        }
    }

    fn persist(&self, choice: &Choice) -> std::io::Result<()> {
        match choice {
            Choice::Default => match std::fs::remove_file(&self.choice_file) {
                Err(e) if e.kind() != std::io::ErrorKind::NotFound => Err(e),
                _ => Ok(()),
            },
            Choice::File(p) => {
                if let Some(dir) = self.choice_file.parent() {
                    std::fs::create_dir_all(dir)?;
                }
                let tmp = self.choice_file.with_extension("tmp");
                std::fs::write(&tmp, format!("{}\n", p.display()))?;
                std::fs::rename(&tmp, &self.choice_file)
            }
        }
    }

    pub fn load(&self) -> Option<Box<dyn LanguageModel>> {
        // Claim the target before releasing the status lock, including on idle
        // wake-up. A manager must never see an unreserved load in progress.
        let mut s = lock(&self.status);
        let pending = s.pending.take();
        let target = if pending.is_some() {
            s.loading.clone()
        } else if s.state == ModelState::Idle && s.path.as_ref().is_some_and(|p| p.is_file()) {
            // Keep a successful session-only switch across idle unloads.
            s.path.clone()
        } else {
            self.target(None)
        };
        let Some(path) = target else {
            s.state = ModelState::Failed;
            s.error = "找不到語言模型檔".to_string();
            drop(s);
            self.note_failure();
            log!("找不到語言模型檔，停用語言模型");
            return None;
        };
        s.loading = Some(path.clone());
        drop(s);
        let start = Instant::now();
        let result = (self.loader)(&path, &self.options);
        if std::env::var_os("IME_LLM_TIMING").is_some_and(|v| v != "0") {
            log!("model load {:?}", start.elapsed());
        }
        let save_error = if result.is_ok() {
            pending
                .as_ref()
                .and_then(|choice| self.persist(choice).err())
        } else {
            None
        };
        let mut s = lock(&self.status);
        s.loading = None;
        match result {
            Ok((model, device)) => {
                s.error = match save_error {
                    Some(e) => {
                        log!("記住模型選擇失敗：{e}");
                        format!("已切換模型，但無法儲存設定，重新啟動後可能還原：{e}")
                    }
                    None => String::new(),
                };
                log!("語言模型：{}（{device}） {}", path.display(), model.name());
                s.path = Some(path);
                s.state = ModelState::Ready;
                s.device = device;
                self.available.store(true, Ordering::SeqCst);
                *lock(&self.retry) = Retry::default();
                Some(model)
            }
            Err(e) => {
                log!("載入模型 {} 失敗：{e}", path.display());
                s.error = format!("無法載入 {}：{e}", file_name(&path));
                if pending.is_none() || !matches!(s.state, ModelState::Ready | ModelState::Idle) {
                    s.state = ModelState::Failed;
                    s.path = Some(path);
                }
                drop(s);
                self.note_failure();
                None
            }
        }
    }

    pub fn unloaded(&self) -> bool {
        let mut s = lock(&self.status);
        if s.state != ModelState::Ready {
            return false;
        }
        s.state = ModelState::Idle;
        true
    }

    pub fn request(&self, path: &str) -> Result<(), String> {
        if self.fixed.is_some() {
            return Err("模型由 --model 或 IME_LLAMA_MODEL 指定，無法在這裡切換".to_string());
        }
        let path = path.trim();
        let choice = if path.is_empty() {
            Choice::Default
        } else {
            let p = PathBuf::from(path);
            if !p.is_absolute() {
                return Err("模型路徑必須是絕對路徑".to_string());
            }
            if p.extension().and_then(|e| e.to_str()) != Some("gguf") {
                return Err("模型檔必須是 .gguf".to_string());
            }
            if !p.is_file() {
                return Err(format!("找不到模型檔 {}", p.display()));
            }
            Choice::File(p)
        };
        let target = self.target(Some(&choice)).ok_or("找不到預設語言模型檔")?;
        let mut s = lock(&self.status);
        if s.loading.is_some() {
            return Err("模型載入中，請稍後再試".to_string());
        }
        s.loading = Some(target);
        s.error.clear();
        s.pending = Some(choice);
        Ok(())
    }

    pub fn info(&self) -> ModelInfo {
        let s = lock(&self.status);
        let shown = s.loading.as_ref().or(s.path.as_ref());
        ModelInfo {
            path: shown.map(|p| p.display().to_string()).unwrap_or_default(),
            state: if s.loading.is_some() {
                ModelState::Loading
            } else {
                s.state
            },
            device: s.device.clone(),
            error: s.error.clone(),
            locked: self.fixed.is_some(),
        }
    }

    pub fn has_pending(&self) -> bool {
        lock(&self.status).pending.is_some()
    }
}

fn file_name(path: &Path) -> String {
    path.file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_else(|| path.display().to_string())
}

pub fn disabled_info() -> ModelInfo {
    ModelInfo {
        path: String::new(),
        state: ModelState::Disabled,
        device: String::new(),
        error: String::new(),
        locked: true,
    }
}

pub struct Reloader(pub std::sync::Arc<ModelCtl>);

impl ModelSource for Reloader {
    fn load(&mut self) -> Option<Box<dyn LanguageModel>> {
        log!("重新載入語言模型");
        self.0.load()
    }

    fn reload(&mut self) -> Option<Box<dyn LanguageModel>> {
        if !self.0.has_pending() && !self.0.wants_retry() {
            return None;
        }
        log!("切換語言模型");
        self.0.load()
    }

    fn unloaded(&mut self) {
        #[cfg(all(target_os = "linux", target_env = "gnu"))]
        unsafe {
            libc::malloc_trim(0);
        }
        if self.0.unloaded() {
            log!("閒置中，已卸載語言模型");
        }
    }
}

#[cfg(feature = "llama")]
pub fn load_llama(
    path: &Path,
    opts: &LoadOptions,
) -> Result<(Box<dyn LanguageModel>, String), String> {
    use ime_predictor::llama::{LlamaConfig, LlamaModel};
    let mut cfg = LlamaConfig::new(path);
    if let Some(n) = opts.threads {
        cfg.n_threads = match n {
            // Adaptive placement is Linux-only, so size "auto" from the CPU count.
            0 if cfg!(windows) => std::thread::available_parallelism()
                .map_or(2, |count| (count.get() / 2).clamp(1, 4) as i32),
            0 => 2,
            n => n,
        };
    }
    if cfg!(feature = "vulkan")
        && let Some(n) = opts.gpu_layers
    {
        cfg.n_gpu_layers = if n == crate::config::GPU_LAYERS_ALL {
            u32::MAX
        } else {
            n
        };
    }
    let loaded = LlamaModel::load(&cfg).or_else(|e| {
        if cfg.n_gpu_layers == 0 {
            return Err(e);
        }
        log!("用顯卡載入模型失敗，改用 CPU：{e}");
        cfg.n_gpu_layers = 0;
        LlamaModel::load(&cfg)
    });
    match loaded {
        Ok(m) => {
            let device = m.device().to_string();
            #[cfg(all(target_os = "linux", target_env = "gnu"))]
            crate::adaptive::configure(opts.threads == Some(0) && device == "CPU");
            Ok((Box::new(m), device))
        }
        Err(e) => Err(e.to_string()),
    }
}

#[cfg(not(feature = "llama"))]
pub fn load_llama(_: &Path, _: &LoadOptions) -> Result<(Box<dyn LanguageModel>, String), String> {
    Err("此版本未啟用 llama 功能".to_string())
}

#[cfg(test)]
mod tests;
