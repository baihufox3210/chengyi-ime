//! The daemon has one inference worker. Change its context only between
//! decodes, never from the IPC threads or while a graph is running.
use llama_cpp_sys_2::{llama_batch, llama_context, llama_n_threads, llama_set_n_threads};
use std::sync::OnceLock;
use std::sync::atomic::{AtomicI32, AtomicU8, AtomicU64, Ordering};
use std::time::Instant;

static LIMIT: AtomicI32 = AtomicI32::new(0);
static LAST_KEY: AtomicU64 = AtomicU64::new(0);
static PREVIOUS_GAP: AtomicU64 = AtomicU64::new(0);
// Only the serialized key handler updates the recovery counter.
static RECOVERY: AtomicU8 = AtomicU8::new(0);
// Valid predictions are at most 1200 ms. Zero means insufficient history.
const IRREGULAR: u64 = u64::MAX;
static EXPECTED_GAP: AtomicU64 = AtomicU64::new(0);

pub fn configure(auto: bool) {
    let limit = if auto {
        std::thread::available_parallelism().map_or(2, |n| n.get().min(4) as i32)
    } else {
        0
    };
    LIMIT.store(limit, Ordering::Relaxed);
}

fn millis() -> u64 {
    static START: OnceLock<Instant> = OnceLock::new();
    START.get_or_init(Instant::now).elapsed().as_millis() as u64
}

// Ignore keys inside a burst. Only predict a pause when two recent gaps
// agree within 20%. A long idle interval starts a fresh sample.
fn cadence(previous: u64, gap: u64) -> (u64, u64) {
    if gap > 1200 {
        (0, 0)
    } else if previous.abs_diff(gap) <= previous / 5 {
        (gap, (previous + gap) / 2)
    } else {
        (gap, 0)
    }
}

// After a mismatch, require three matching intervals before trusting
// the estimate again. A single similar pair is common in mixed input.
fn update(previous: u64, gap: u64, recovery: u8) -> (u64, u64, u8) {
    let (recent, prediction) = cadence(previous, gap);
    if recent == 0 || previous == 0 {
        return (recent, 0, 0);
    }
    let remaining = if prediction == 0 {
        3
    } else {
        recovery.saturating_sub(1)
    };
    (
        recent,
        if remaining == 0 {
            prediction
        } else {
            IRREGULAR
        },
        remaining,
    )
}

pub fn key() {
    if LIMIT.load(Ordering::Relaxed) == 0 {
        return;
    }
    // Calls are serialized by the engine lock. Publish the prediction
    // before its timestamp so the next decode observes the new cadence.
    let now = millis() + 1;
    let last = LAST_KEY.load(Ordering::Relaxed);
    let gap = now.saturating_sub(last);
    if last != 0 && gap >= 32 {
        let (previous, expected, remaining) = update(
            PREVIOUS_GAP.load(Ordering::Relaxed),
            gap,
            RECOVERY.load(Ordering::Relaxed),
        );
        RECOVERY.store(remaining, Ordering::Relaxed);
        PREVIOUS_GAP.store(previous, Ordering::Relaxed);
        EXPECTED_GAP.store(expected, Ordering::Relaxed);
    }
    LAST_KEY.store(now, Ordering::Release);
}

fn threads(limit: i32, quiet: u64, expected: u64) -> i32 {
    // With no reliable next key, reserve CPU for bursts and only
    // promote after the pause itself provides evidence of inactivity.
    if expected == IRREGULAR {
        return limit.min(match quiet {
            0..=179 => 2,
            180..=449 => 3,
            _ => 4,
        });
    }
    // Leave room for an in-flight graph before the likely next burst.
    // If the pause continues, resume normal promotion.
    let near_key = expected != 0 && (expected.saturating_sub(30)..=expected + 40).contains(&quiet);
    let (first, second) = if expected >= 350 { (24, 96) } else { (50, 150) };
    limit.min(if near_key || quiet < first {
        2
    } else if quiet < second {
        3
    } else {
        4
    })
}

unsafe extern "C" {
    fn __real_llama_decode(ctx: *mut llama_context, batch: llama_batch) -> i32;
}

// SAFETY: The linker redirects llama_decode here with its original C ABI.
// The caller lends a live, exclusively accessed context for this call.
// Forward the batch once, without retaining either pointer.
#[unsafe(no_mangle)]
unsafe extern "C" fn __wrap_llama_decode(ctx: *mut llama_context, batch: llama_batch) -> i32 {
    let limit = LIMIT.load(Ordering::Relaxed);
    unsafe {
        if limit > 0 {
            let last = LAST_KEY.load(Ordering::Acquire);
            let quiet = (millis() + 1).saturating_sub(last);
            let n = threads(limit, quiet, EXPECTED_GAP.load(Ordering::Relaxed));
            if llama_n_threads(ctx) != n {
                llama_set_n_threads(ctx, n, n);
            }
        }
        __real_llama_decode(ctx, batch)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn scales_after_a_pause_and_respects_cpu_limit() {
        for (ms, expected) in [(0, 2), (49, 2), (50, 3), (149, 3), (150, 4), (0, 2)] {
            for limit in 1..=4 {
                assert_eq!(threads(limit, ms, 0), expected.min(limit));
            }
        }
    }

    #[test]
    fn prediction_requires_consistent_gaps_and_expires_after_idle() {
        assert_eq!(cadence(0, 150), (150, 0));
        assert_eq!(cadence(150, 180), (180, 165));
        assert_eq!(cadence(150, 181), (181, 0));
        assert_eq!(cadence(1200, 1201), (0, 0));
    }

    #[test]
    fn protects_the_next_burst_and_recovers_after_a_missed_prediction() {
        for (quiet, count) in [(49, 2), (50, 3), (119, 3), (120, 2), (190, 2), (191, 4)] {
            assert_eq!(threads(4, quiet, 150), count);
        }
        assert_eq!(threads(4, 50, 45), 2);
        assert_eq!(threads(4, 86, 45), 3);
    }

    #[test]
    fn promotes_earlier_only_after_consistent_long_pauses() {
        for (quiet, count) in [(23, 2), (24, 3), (95, 3), (96, 4), (670, 2)] {
            for limit in 1..=4 {
                assert_eq!(threads(limit, quiet, 700), count.min(limit));
            }
        }
        assert_eq!(threads(4, 24, 349), 2);
        assert_eq!(threads(4, 24, 350), 3);
    }

    #[test]
    fn mixed_pauses_do_not_restore_predictions_after_one_similar_pair() {
        let mut last = 0;
        let mut remaining = 0;
        for (gap, expected) in [
            (45, 0),
            (47, 46),
            (380, IRREGULAR),
            (420, IRREGULAR),
            (95, IRREGULAR),
            (100, IRREGULAR),
            (110, IRREGULAR),
            (106, 108),
        ] {
            let (recent, prediction, count) = update(last, gap, remaining);
            assert_eq!(prediction, expected);
            last = recent;
            remaining = count;
        }
    }

    #[test]
    fn idle_resets_recovery_and_a_new_mismatch_restarts_it() {
        assert_eq!(update(120, 55, 1), (55, IRREGULAR, 3));
        assert_eq!(update(55, 1201, 3), (0, 0, 0));
        assert_eq!(update(0, 350, 0), (350, 0, 0));
        assert_eq!(update(350, 350, 0), (350, 350, 0));
    }

    #[test]
    fn irregular_input_waits_for_a_real_pause() {
        for (quiet, count) in [(0, 2), (179, 2), (180, 3), (449, 3), (450, 4)] {
            for limit in 1..=4 {
                assert_eq!(threads(limit, quiet, IRREGULAR), count.min(limit));
            }
        }
    }
}
