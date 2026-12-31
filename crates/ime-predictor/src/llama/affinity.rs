//! On a two-CPU allowance, two OpenMP workers sharing one CPU can spend
//! multiple scheduler slices waiting at each graph barrier. Separate them
//! only during selection. Leave IPC threads and explicit placement alone.
use libc::{c_void, cpu_set_t, pid_t};
use std::sync::atomic::{AtomicI32, Ordering};

type Parallel = unsafe extern "C" fn(extern "C" fn(*mut c_void), *mut c_void, u32, u32);

#[derive(Clone, Copy)]
pub(super) struct Placement(Parallel);

impl Placement {
    pub(super) fn detect(threads: i32) -> Option<Self> {
        if threads < 2
            || (threads > 2 && std::env::var("OMP_THREAD_LIMIT").as_deref() != Ok("2"))
            || [
                "OMP_PROC_BIND",
                "OMP_PLACES",
                "GOMP_CPU_AFFINITY",
                "OMP_DYNAMIC",
            ]
            .iter()
            .any(|name| std::env::var_os(name).is_some())
        {
            return None;
        }
        // The CPU backend can also be built without GNU OpenMP. Resolve its
        // synchronous parallel-region entry point only when already linked.
        unsafe {
            let symbol = libc::dlsym(libc::RTLD_DEFAULT, c"GOMP_parallel".as_ptr());
            if symbol.is_null() {
                return None;
            }
            Some(Self(std::mem::transmute::<*mut c_void, Parallel>(symbol)))
        }
    }

    pub(super) fn enter(self) -> Option<Guard> {
        let original = mask()?;
        // SAFETY: original was initialized by sched_getaffinity.
        let cpus = unsafe {
            if libc::CPU_COUNT(&original) != 2 {
                return None;
            }
            let mut ids =
                (0..libc::CPU_SETSIZE as usize).filter(|&i| libc::CPU_ISSET(i, &original));
            [ids.next()?, ids.next()?]
        };
        let guard = Guard {
            parallel: self.0,
            original,
            cpus,
            owner: unsafe { libc::gettid() },
            helper: AtomicI32::new(0),
        };
        guard.run(bind);
        Some(guard)
    }
}

pub(super) struct Guard {
    parallel: Parallel,
    original: cpu_set_t,
    cpus: [usize; 2],
    owner: pid_t,
    helper: AtomicI32,
}

fn mask() -> Option<cpu_set_t> {
    // SAFETY: a zeroed CPU set is valid and the kernel writes at most its size.
    unsafe {
        let mut set = std::mem::zeroed();
        (libc::sched_getaffinity(0, size_of::<cpu_set_t>(), &mut set) == 0).then_some(set)
    }
}

impl Guard {
    fn run(&self, callback: extern "C" fn(*mut c_void)) {
        // SAFETY: GOMP_parallel joins the team before returning. Both
        // callbacks borrow this guard read-only except for the atomic TID.
        unsafe { (self.parallel)(callback, std::ptr::from_ref(self).cast_mut().cast(), 2, 0) }
    }
}

extern "C" fn bind(data: *mut c_void) {
    // SAFETY: see Guard::run. Both indices are from the original CPU set.
    unsafe {
        let guard = &*data.cast::<Guard>();
        let tid = libc::gettid();
        let helper = tid != guard.owner;
        if helper && !mask().is_some_and(|m| libc::CPU_EQUAL(&m, &guard.original)) {
            return;
        }
        let mut one = std::mem::zeroed();
        libc::CPU_SET(guard.cpus[usize::from(helper)], &mut one);
        if libc::sched_setaffinity(0, size_of::<cpu_set_t>(), &one) == 0 && helper {
            guard.helper.store(tid, Ordering::Relaxed);
        }
    }
}

extern "C" fn restore(data: *mut c_void) {
    // SAFETY: see Guard::run. Only change the calling thread's mask.
    unsafe {
        let guard = &*data.cast::<Guard>();
        let tid = libc::gettid();
        if tid == guard.owner || tid == guard.helper.load(Ordering::Relaxed) {
            libc::sched_setaffinity(0, size_of::<cpu_set_t>(), &guard.original);
        }
    }
}

impl Drop for Guard {
    fn drop(&mut self) {
        self.run(restore);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn single_thread_never_changes_affinity() {
        assert!(Placement::detect(1).is_none());
    }

    #[test]
    fn restores_both_workers_after_selection() {
        // Run under taskset with two CPUs to exercise the binding path.
        let Some(placement) = Placement::detect(2) else {
            return;
        };
        let Some(original) = mask() else { return };
        let Some(guard) = placement.enter() else {
            return;
        };
        let helper = guard.helper.load(Ordering::Relaxed);
        if helper == 0 {
            // A single-thread runtime or sandbox can disable helper placement.
            drop(guard);
            assert!(unsafe { libc::CPU_EQUAL(&original, &mask().unwrap()) });
            return;
        }
        let helper_mask = || {
            // SAFETY: the kernel writes at most the size of this CPU set.
            unsafe {
                let mut set = std::mem::zeroed();
                assert_eq!(
                    libc::sched_getaffinity(helper, size_of::<cpu_set_t>(), &mut set),
                    0
                );
                set
            }
        };
        // SAFETY: all sets are initialized by successful affinity queries.
        unsafe {
            assert_eq!(libc::CPU_COUNT(&mask().unwrap()), 1);
            assert_eq!(libc::CPU_COUNT(&helper_mask()), 1);
            assert!(!libc::CPU_EQUAL(&mask().unwrap(), &helper_mask()));
            drop(guard);
            assert!(libc::CPU_EQUAL(&original, &mask().unwrap()));
            assert!(libc::CPU_EQUAL(&original, &helper_mask()));
        }
    }
}
