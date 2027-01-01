use super::*;
use crate::tests::job;

#[test]
fn completed_right_context_dispatches_early_except_during_a_burst() {
    let shared = Shared::default();
    let debounce = Duration::from_millis(15);
    let submit = |generation, completed, completed_right| {
        shared.submit(JobInput::Deferred {
            ctx: 1,
            generation,
            completed,
            completed_right,
            prepare: Box::new(|_, _| None),
        });
    };
    let pending_delay = |debounce| {
        let queue = shared.lock();
        let pending = &queue.pending[&1];
        pending
            .input
            .debounce(debounce, pending.replacing_completed_work)
    };

    submit(1, false, false);
    assert_eq!(pending_delay(debounce), debounce);
    submit(2, false, true);
    assert_eq!(pending_delay(debounce), Duration::from_millis(3));
    submit(3, true, true);
    assert_eq!(pending_delay(debounce), Duration::from_millis(6));

    let Some(Next::Job(job, _)) = shared.next(Duration::ZERO, None, true, None) else {
        panic!("expected the latest queued job");
    };
    assert_eq!(job.id(), (1, 3));
    submit(4, false, false);
    assert_eq!(pending_delay(debounce), debounce);
    submit(5, false, true);
    assert_eq!(pending_delay(debounce), debounce);
    assert!(shared.cancelled.load(Ordering::Relaxed));

    let Some(Next::Job(job, _)) = shared.next(Duration::ZERO, None, true, None) else {
        panic!("expected the replacement job");
    };
    assert_eq!(job.id(), (1, 5));
    assert!(!shared.cancelled.load(Ordering::Relaxed));
    shared.finish();
    submit(6, true, true);
    assert_eq!(pending_delay(debounce), Duration::from_millis(3));
    assert_eq!(pending_delay(Duration::ZERO), Duration::ZERO);
}

#[test]
fn finished_contexts_are_forgotten() {
    let worker = PredictorWorker::spawn(Predictor::new(
        Box::new(NullModel),
        PredictorConfig {
            debounce: Duration::ZERO,
            ..PredictorConfig::default()
        },
    ));
    worker.submit(job(&["a"]));
    worker
        .results()
        .recv_timeout(Duration::from_secs(5))
        .unwrap();
    let deadline = Instant::now() + Duration::from_secs(5);
    while worker.shared.lock().running.is_some() {
        assert!(Instant::now() < deadline);
        std::thread::sleep(Duration::from_millis(5));
    }
}

#[test]
fn retry_deadline_is_rechecked_while_waiting_on_the_queue() {
    let queue = Shared::default();
    queue.submit(JobInput::Ready(Box::new(job(&["你好"]))));
    let retry_at = Instant::now() + Duration::from_millis(10);
    let next = queue.next(Duration::from_millis(100), None, false, Some(retry_at));
    assert!(matches!(next, Some(Next::Wanted)));
    assert!(Instant::now() >= retry_at);
    assert!(matches!(
        queue.next(Duration::ZERO, None, true, None),
        Some(Next::Job(_, _))
    ));
}

#[test]
fn retry_backoff_still_lets_jobs_through_before_the_deadline() {
    let queue = Shared::default();
    queue.submit(JobInput::Ready(Box::new(job(&["你好"]))));
    let next = queue.next(
        Duration::ZERO,
        None,
        false,
        Some(Instant::now() + LOAD_RETRY_BASE),
    );
    assert!(matches!(next, Some(Next::Job(_, _))));
}

#[test]
fn cancellation_is_local_and_stays_set_until_dispatch() {
    let shared = Shared::default();
    let submit = |ctx| {
        let mut input = job(&["a"]);
        input.ctx = ctx;
        shared.submit(JobInput::Ready(Box::new(input)));
    };
    let dispatch = || {
        let Some(Next::Job(input, _)) = shared.next(Duration::ZERO, None, true, None) else {
            panic!("expected queued job");
        };
        assert_eq!(input.id(), (1, 3));
        assert!(!shared.cancelled.load(Ordering::Relaxed));
    };
    submit(1);
    dispatch();
    submit(2);
    shared.cancel(2);
    assert!(!shared.cancelled.load(Ordering::Relaxed));
    shared.cancel(1);
    submit(1);
    assert!(shared.cancelled.load(Ordering::Relaxed));
    shared.finish();
    dispatch();
}

#[test]
fn completed_input_without_right_context_uses_fast_delay_only_when_idle() {
    let job = JobInput::Deferred {
        ctx: 1,
        generation: 1,
        completed: true,
        completed_right: false,
        prepare: Box::new(|_, _| None),
    };
    let default = Duration::from_millis(15);
    assert_eq!(job.debounce(default, false), Duration::from_millis(3));
    assert_eq!(job.debounce(default, true), Duration::from_millis(6));
    assert_eq!(job.debounce(Duration::ZERO, false), Duration::ZERO);
}
