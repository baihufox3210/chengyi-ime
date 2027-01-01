use super::*;
use std::sync::atomic::AtomicBool;

pub trait ModelSource: Send {
    fn load(&mut self) -> Option<Box<dyn LanguageModel>>;

    fn reload(&mut self) -> Option<Box<dyn LanguageModel>> {
        self.load()
    }

    fn unloaded(&mut self) {}
}

type Prepare = dyn FnOnce(&mut Predictor, &dyn Fn() -> bool) -> Option<LlmJob> + Send;
enum JobInput {
    Ready(LlmJob),
    Deferred {
        ctx: CtxId,
        generation: u64,
        completed: bool,
        completed_right: bool,
        prepare: Box<Prepare>,
    },
}

impl JobInput {
    fn id(&self) -> (CtxId, u64) {
        match self {
            Self::Ready(job) => (job.ctx, job.generation),
            Self::Deferred {
                ctx, generation, ..
            } => (*ctx, *generation),
        }
    }

    fn is_priming(&self) -> bool {
        matches!(self, Self::Ready(job) if job.is_priming())
    }

    fn is_completed(&self) -> bool {
        matches!(
            self,
            Self::Deferred {
                completed: true,
                ..
            } | Self::Deferred {
                completed_right: true,
                ..
            }
        )
    }

    fn debounce(&self, debounce: Duration, replacing_completed_work: bool) -> Duration {
        match self {
            Self::Deferred {
                completed_right: true,
                ..
            } if !replacing_completed_work => debounce.min(Duration::from_millis(3)),
            Self::Deferred {
                completed: true, ..
            } => debounce.min(Duration::from_millis(6)),
            _ => debounce,
        }
    }

    fn prepare(self, predictor: &mut Predictor, stale: &dyn Fn() -> bool) -> Option<LlmJob> {
        match self {
            Self::Ready(job) => Some(job),
            Self::Deferred { prepare, .. } => prepare(predictor, stale),
        }
    }
}

const LOAD_RETRY_BASE: Duration = Duration::from_secs(15);
const LOAD_RETRY_MAX: Duration = Duration::from_secs(600);

enum Next {
    Job(JobInput, Instant),
    Idle,
    Wanted,
    Reload,
}

struct PendingJob {
    input: JobInput,
    queued_at: Instant,
    replacing_completed_work: bool,
}

#[derive(Default)]
struct Queue {
    pending: HashMap<CtxId, PendingJob>,
    order: Vec<CtxId>,
    running: Option<(CtxId, u64, bool)>,
    reload: bool,
    closed: bool,
}

#[derive(Default)]
struct Shared {
    queue: Mutex<Queue>,
    // One consumer resets this under the queue lock at dispatch. Producers
    // only invalidate the running job. No job data travels through this flag.
    cancelled: AtomicBool,
    ghost_chars: AtomicUsize,
    ready: Condvar,
}

pub struct PredictorWorker {
    shared: Arc<Shared>,
    results: Receiver<LlmResult>,
    handle: Option<JoinHandle<()>>,
}

impl PredictorWorker {
    pub fn spawn(predictor: Predictor) -> Self {
        Self::start(predictor, None, None)
    }

    pub fn spawn_unloading(
        predictor: Predictor,
        idle: Duration,
        source: Box<dyn ModelSource>,
    ) -> Self {
        Self::start(predictor, Some(idle), Some(source))
    }

    pub fn spawn_reloadable(
        predictor: Predictor,
        idle: Option<Duration>,
        source: Box<dyn ModelSource>,
    ) -> Self {
        Self::start(predictor, idle, Some(source))
    }

    fn start(
        mut predictor: Predictor,
        idle: Option<Duration>,
        mut source: Option<Box<dyn ModelSource>>,
    ) -> Self {
        let shared = Arc::new(Shared {
            ghost_chars: AtomicUsize::new(predictor.cfg.ghost_max_chars),
            ..Shared::default()
        });
        let (tx, results): (Sender<LlmResult>, _) = mpsc::channel();
        let worker = Arc::clone(&shared);
        let handle = std::thread::Builder::new()
            .name("ime-predictor".into())
            .spawn(move || {
                #[cfg(windows)]
                {
                    use windows_sys::Win32::System::Threading::{
                        GetCurrentThread, SetThreadPriority, THREAD_PRIORITY_BELOW_NORMAL,
                    };
                    unsafe { SetThreadPriority(GetCurrentThread(), THREAD_PRIORITY_BELOW_NORMAL) };
                }
                timed("startup-warmup", || predictor.model.warm_up());
                let mut debounce = predictor.debounce();
                let mut loaded = true;
                let mut fails = 0u32;
                let mut retry_at: Option<Instant> = None;
                let idle_after = || idle.map(|idle| Instant::now() + idle);
                let mut idle_at = idle_after();
                loop {
                    match worker.next(debounce, idle_at.filter(|_| loaded), loaded, retry_at) {
                        None => break,
                        Some(Next::Idle) => {
                            predictor.model = Box::new(NullModel);
                            loaded = false;
                            if let Some(source) = source.as_mut() {
                                source.unloaded();
                            }
                        }
                        Some(Next::Wanted) => {
                            if let Some(mut model) = timed("idle-load", || source.as_mut()?.load())
                            {
                                timed("idle-warmup", || model.wake_up());
                                predictor.model = model;
                                debounce = predictor.debounce();
                                loaded = true;
                                fails = 0;
                                retry_at = None;
                                idle_at = idle_after();
                            } else {
                                // 載入失敗：維持未載入，退避後再試（與 daemon 端重試退避一致）
                                let wait = LOAD_RETRY_BASE
                                    .saturating_mul(1u32 << fails.min(10))
                                    .min(LOAD_RETRY_MAX);
                                fails = fails.saturating_add(1);
                                retry_at = Some(Instant::now() + wait);
                            }
                        }
                        Some(Next::Reload) => {
                            if let Some(source) = source.as_mut()
                                && let Some(mut model) = source.reload()
                            {
                                model.warm_up();
                                predictor.model = model;
                                debounce = predictor.debounce();
                                loaded = true;
                                fails = 0;
                                retry_at = None;
                                idle_at = idle_after();
                            }
                        }
                        Some(Next::Job(input, queued_at)) => {
                            let stale = || worker.cancelled.load(Ordering::Relaxed);
                            let send = |res| tx.send(res).is_ok();
                            let priming = input.is_priming();
                            if timing_enabled() && !priming {
                                log_elapsed("queue", queued_at);
                            }
                            if !stale()
                                && let Some(job) =
                                    timed("prepare", || input.prepare(&mut predictor, &stale))
                            {
                                predictor.cfg.ghost_max_chars =
                                    worker.ghost_chars.load(Ordering::Relaxed);
                                predictor.work(&job, &stale, &send);
                            }
                            if timing_enabled() && stale() {
                                eprintln!("[ime-llm] cancelled during inference");
                            }
                            worker.finish();
                            if !priming {
                                idle_at = idle_after();
                            }
                        }
                    }
                }
            })
            .expect("無法建立預測執行緒");
        PredictorWorker {
            shared,
            results,
            handle: Some(handle),
        }
    }

    pub fn handle(&self) -> PredictorHandle {
        PredictorHandle {
            shared: Arc::clone(&self.shared),
        }
    }

    pub fn submit(&self, job: LlmJob) {
        self.shared.submit(JobInput::Ready(job));
    }

    pub fn cancel(&self, ctx: CtxId) {
        self.shared.cancel(ctx);
    }

    pub fn results(&self) -> &Receiver<LlmResult> {
        &self.results
    }

    pub fn try_results(&self) -> Vec<LlmResult> {
        self.results.try_iter().collect()
    }
}

#[derive(Clone)]
pub struct PredictorHandle {
    shared: Arc<Shared>,
}

impl PredictorHandle {
    pub fn set_ghost_chars(&self, limit: usize) {
        self.shared.ghost_chars.store(limit, Ordering::Relaxed);
    }

    pub fn submit(&self, job: LlmJob) {
        self.shared.submit(JobInput::Ready(job));
    }

    pub fn submit_deferred(
        &self,
        ctx: CtxId,
        generation: u64,
        prepare: impl FnOnce() -> Option<LlmJob> + Send + 'static,
    ) {
        self.submit_with_completion(ctx, generation, false, prepare);
    }

    pub fn submit_with_completion(
        &self,
        ctx: CtxId,
        generation: u64,
        completed: bool,
        prepare: impl FnOnce() -> Option<LlmJob> + Send + 'static,
    ) {
        self.defer(ctx, generation, completed, false, move |_, _| prepare());
    }

    pub fn submit_request(
        &self,
        request: LlmRequest,
        prepare: impl FnOnce() -> Option<LlmJob> + Send + 'static,
    ) {
        self.submit_guided(request, move |_, _| prepare());
    }

    pub fn submit_guided(
        &self,
        request: LlmRequest,
        prepare: impl FnOnce(&mut Predictor, &dyn Fn() -> bool) -> Option<LlmJob> + Send + 'static,
    ) {
        self.defer(
            request.ctx,
            request.generation,
            request.is_completed_input(),
            request.has_completed_right_context(),
            prepare,
        );
    }

    fn defer(
        &self,
        ctx: CtxId,
        generation: u64,
        completed: bool,
        completed_right: bool,
        prepare: impl FnOnce(&mut Predictor, &dyn Fn() -> bool) -> Option<LlmJob> + Send + 'static,
    ) {
        self.shared.submit(JobInput::Deferred {
            ctx,
            generation,
            completed,
            completed_right,
            prepare: Box::new(prepare),
        });
    }

    pub fn cancel(&self, ctx: CtxId) {
        self.shared.cancel(ctx);
    }

    pub fn reload(&self) {
        self.shared.reload();
    }
}

impl Shared {
    fn submit(&self, job: JobInput) {
        let mut q = self.lock();
        if q.closed {
            return;
        }
        let (ctx, generation) = job.id();
        // Completing a pending syllable can use the fast debounce. Repeated
        // completions and updates during inference keep the usual delay.
        let replacing_completed_work = matches!(q.running, Some((id, _, false)) if id == ctx)
            || q.pending.get(&ctx).is_some_and(|p| p.input.is_completed());
        if matches!(q.running, Some((id, g, _)) if id == ctx && g != generation) {
            self.cancelled.store(true, Ordering::Relaxed);
        }
        let pending = PendingJob {
            input: job,
            queued_at: Instant::now(),
            replacing_completed_work,
        };
        let replaced = q.pending.insert(ctx, pending).is_some();
        if !replaced {
            q.order.push(ctx);
        }
        drop(q);
        if replaced && timing_enabled() {
            eprintln!("[ime-llm] replaced before inference");
        }
        self.ready.notify_one();
    }

    fn cancel(&self, ctx: CtxId) {
        let mut q = self.lock();
        q.pending.remove(&ctx);
        q.order.retain(|c| *c != ctx);
        if matches!(q.running, Some((id, _, _)) if id == ctx) {
            self.cancelled.store(true, Ordering::Relaxed);
        }
        drop(q);
        self.ready.notify_one();
    }

    fn reload(&self) {
        self.lock().reload = true;
        self.ready.notify_one();
    }

    fn finish(&self) {
        self.lock().running = None;
    }

    fn lock(&self) -> std::sync::MutexGuard<'_, Queue> {
        self.queue.lock().unwrap_or_else(PoisonError::into_inner)
    }

    fn next(
        &self,
        debounce: Duration,
        idle_at: Option<Instant>,
        loaded: bool,
        retry_at: Option<Instant>,
    ) -> Option<Next> {
        let mut q = self.lock();
        loop {
            if q.closed {
                return None;
            }
            if q.reload {
                q.reload = false;
                return Some(Next::Reload);
            }
            let now = Instant::now();
            let mut wait: Option<Duration> = None;
            // The queue may have slept through the entire backoff. Recheck
            // the deadline on every wake before dispatching a job to NullModel.
            if !loaded && q.pending.values().any(|p| !p.input.is_priming()) {
                match retry_at {
                    Some(at) if now < at => wait = Some(at - now),
                    _ => return Some(Next::Wanted),
                }
            }
            let due = q.order.iter().position(|c| {
                let Some(pending) = q.pending.get(c) else {
                    return false;
                };
                let delay = pending
                    .input
                    .debounce(debounce, pending.replacing_completed_work);
                let left = (pending.queued_at + delay).saturating_duration_since(now);
                if left.is_zero() {
                    return true;
                }
                wait = Some(wait.map_or(left, |w| w.min(left)));
                false
            });
            if let Some(pos) = due {
                let ctx = q.order.remove(pos);
                if let Some(pending) = q.pending.remove(&ctx) {
                    q.running = Some((ctx, pending.input.id().1, pending.input.is_priming()));
                    self.cancelled.store(false, Ordering::Relaxed);
                    return Some(Next::Job(pending.input, pending.queued_at));
                }
                continue;
            }
            if let Some(at) = idle_at.filter(|_| q.pending.is_empty()) {
                let left = at.saturating_duration_since(now);
                if left.is_zero() {
                    return Some(Next::Idle);
                }
                wait = Some(wait.map_or(left, |w| w.min(left)));
            }
            q = match wait {
                Some(d) => {
                    self.ready
                        .wait_timeout(q, d)
                        .unwrap_or_else(PoisonError::into_inner)
                        .0
                }
                None => self.ready.wait(q).unwrap_or_else(PoisonError::into_inner),
            };
        }
    }
}

impl Drop for PredictorWorker {
    fn drop(&mut self) {
        {
            let mut queue = self.shared.lock();
            queue.closed = true;
            self.shared.cancelled.store(true, Ordering::Relaxed);
        }
        self.shared.ready.notify_all();
        if let Some(h) = self.handle.take() {
            h.join().ok();
        }
    }
}

#[cfg(test)]
mod tests;
