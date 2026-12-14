//! Poison-safe synchronization helpers so a panic in any auxiliary worker thread
//! can never trigger a cascading `.lock().unwrap()` crash in the UI or engine loop.

use std::sync::{Condvar, Mutex, MutexGuard, RwLock, RwLockReadGuard, RwLockWriteGuard};
#[cfg(test)]
use std::sync::WaitTimeoutResult;
#[cfg(test)]
use std::time::Duration;

pub(crate) trait MutexExt<T> {
    /// Acquires the mutex, recovering the inner guard if a previous holder panicked.
    fn lock_or_recover(&self) -> MutexGuard<'_, T>;
}

impl<T> MutexExt<T> for Mutex<T> {
    #[inline]
    fn lock_or_recover(&self) -> MutexGuard<'_, T> {
        self.lock().unwrap_or_else(|e| e.into_inner())
    }
}

pub(crate) trait RwLockExt<T> {
    fn read_or_recover(&self) -> RwLockReadGuard<'_, T>;
    fn write_or_recover(&self) -> RwLockWriteGuard<'_, T>;
}

impl<T> RwLockExt<T> for RwLock<T> {
    #[inline]
    fn read_or_recover(&self) -> RwLockReadGuard<'_, T> {
        self.read().unwrap_or_else(|e| e.into_inner())
    }

    #[inline]
    fn write_or_recover(&self) -> RwLockWriteGuard<'_, T> {
        self.write().unwrap_or_else(|e| e.into_inner())
    }
}

pub(crate) trait CondvarExt {
    fn wait_or_recover<'a, T>(&self, guard: MutexGuard<'a, T>) -> MutexGuard<'a, T>;
    #[cfg(test)]
    fn wait_timeout_or_recover<'a, T>(
        &self,
        guard: MutexGuard<'a, T>,
        dur: Duration,
    ) -> (MutexGuard<'a, T>, WaitTimeoutResult);
}

impl CondvarExt for Condvar {
    #[inline]
    fn wait_or_recover<'a, T>(&self, guard: MutexGuard<'a, T>) -> MutexGuard<'a, T> {
        self.wait(guard).unwrap_or_else(|e| e.into_inner())
    }

    #[cfg(test)]
    #[inline]
    fn wait_timeout_or_recover<'a, T>(
        &self,
        guard: MutexGuard<'a, T>,
        dur: Duration,
    ) -> (MutexGuard<'a, T>, WaitTimeoutResult) {
        self.wait_timeout(guard, dur).unwrap_or_else(|e| e.into_inner())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::Arc;

    #[test]
    fn lock_or_recover_survives_poisoned_mutex() {
        let m = Arc::new(Mutex::new(41u32));
        let m2 = Arc::clone(&m);
        let _ = std::thread::spawn(move || {
            let mut g = m2.lock_or_recover();
            *g = 42;
            panic!("intentional poison test");
        })
        .join();
        assert!(m.is_poisoned());
        assert_eq!(*m.lock_or_recover(), 42);
    }

    #[test]
    fn rwlock_or_recover_survives_poisoned_rwlock() {
        let rw = Arc::new(RwLock::new(10u32));
        let rw2 = Arc::clone(&rw);
        let _ = std::thread::spawn(move || {
            let mut g = rw2.write_or_recover();
            *g = 99;
            panic!("intentional rwlock poison test");
        })
        .join();
        assert!(rw.is_poisoned());
        assert_eq!(*rw.read_or_recover(), 99);
        *rw.write_or_recover() = 100;
        assert_eq!(*rw.read_or_recover(), 100);
    }
}
