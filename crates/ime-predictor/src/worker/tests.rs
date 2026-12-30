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
            prepare: Box::new(|| None),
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
    assert!(!shared.is_current(1, 3));

    let Some(Next::Job(job, _)) = shared.next(Duration::ZERO, None, true, None) else {
        panic!("expected the replacement job");
    };
    let (ctx, generation) = job.id();
    shared.finish(ctx, generation);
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
    while !worker.shared.lock().latest.is_empty() {
        assert!(Instant::now() < deadline);
        std::thread::sleep(Duration::from_millis(5));
    }
}

#[test]
fn retry_deadline_is_rechecked_while_waiting_on_the_queue() {
    let queue = Shared::default();
    queue.submit(JobInput::Ready(job(&["你好"])));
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
    queue.submit(JobInput::Ready(job(&["你好"])));
    let next = queue.next(
        Duration::ZERO,
        None,
        false,
        Some(Instant::now() + LOAD_RETRY_BASE),
    );
    assert!(matches!(next, Some(Next::Job(_, _))));
}
