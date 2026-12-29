// Copyright (c) 2026 Buddhimal Chamod Madagedara. All rights reserved.

//! Pause, cancel, speed limit and progress of a running operation, shared between threads.

use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Mutex, PoisonError};
use std::time::{Duration, Instant};

use bcm_fs::listing::Cancel;

#[derive(Debug, Default)]
pub struct Control {
    cancelled: Cancel,
    paused: AtomicBool,
    /// Bytes per second. Zero means no limit.
    limit: AtomicU64,
    /// Bytes copied so far.
    bytes: AtomicU64,
    /// With a speed limit: when the next bytes may be copied. Shared by all threads that copy.
    free_at: Mutex<Option<Instant>>,
}

impl Control {
    pub fn cancel(&self) {
        self.cancelled.cancel();
    }

    /// For work that only needs to know when to stop.
    pub fn stop_flag(&self) -> &Cancel {
        &self.cancelled
    }

    pub fn is_cancelled(&self) -> bool {
        self.cancelled.is_cancelled()
    }

    pub fn set_paused(&self, paused: bool) {
        self.paused.store(paused, Ordering::Relaxed);
    }

    pub fn set_limit(&self, bytes_per_second: u64) {
        self.limit.store(bytes_per_second, Ordering::Relaxed);
    }

    pub fn limit(&self) -> u64 {
        self.limit.load(Ordering::Relaxed)
    }

    pub fn is_paused(&self) -> bool {
        self.paused.load(Ordering::Relaxed)
    }

    pub fn bytes(&self) -> u64 {
        self.bytes.load(Ordering::Relaxed)
    }

    /// The time at which bytes that were copied now fit the speed limit.
    fn reserve(&self, bytes: u64) -> Option<Instant> {
        let limit = self.limit();
        if limit == 0 || bytes == 0 {
            return None;
        }
        let mut free_at = self.free_at.lock().unwrap_or_else(PoisonError::into_inner);
        let start = free_at.unwrap_or_else(Instant::now).max(Instant::now());
        let ready = start + Duration::from_secs_f64(bytes as f64 / limit as f64);
        *free_at = Some(ready);
        Some(ready)
    }

    /// Counts copied bytes, then waits while paused or too fast. Returns false if cancelled.
    pub fn advance(&self, bytes: u64) -> bool {
        const STEP: Duration = Duration::from_millis(20);
        self.bytes.fetch_add(bytes, Ordering::Relaxed);
        let ready = self.reserve(bytes);
        loop {
            if self.is_cancelled() {
                return false;
            }
            let paused = self.is_paused();
            // Removing the limit takes effect at once.
            let left = match (ready, self.limit()) {
                (Some(ready), 1..) => ready.saturating_duration_since(Instant::now()),
                _ => Duration::ZERO,
            };
            if !paused && left.is_zero() {
                return true;
            }
            std::thread::sleep(if paused { STEP } else { left.min(STEP) });
        }
    }
}
