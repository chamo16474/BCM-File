// Copyright (c) 2026 Buddhimal Chamod Madagedara. All rights reserved.

//! One thread per drive or share, so a dead server blocks only its own folders.

use std::collections::HashMap;
use std::ffi::OsString;
use std::path::Path;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::mpsc::{Sender, channel};
use std::sync::{Arc, Mutex, PoisonError};
use std::time::{Duration, Instant};

use windows::Win32::System::Threading::{
    GetCurrentThread, SetThreadPriority, THREAD_MODE_BACKGROUND_BEGIN,
};

/// Lowers the priority of this thread for the processor, the disk and the memory, so that
/// long work in the background does not slow down the user.
pub fn use_background_priority() {
    // SAFETY: a handle of the current thread is always valid. Fails harmlessly if the thread
    // already has this priority.
    let _ = unsafe { SetThreadPriority(GetCurrentThread(), THREAD_MODE_BACKGROUND_BEGIN) };
}

type Job = Box<dyn FnOnce() + Send>;

#[derive(Debug, PartialEq, Eq, thiserror::Error)]
pub enum WorkerError {
    #[error("this location is not responding")]
    NotResponding,
    #[error("this is not a full path")]
    NotAbsolute,
}

struct Worker {
    jobs: Sender<Job>,
    /// When the current job began, from `elapsed`. Zero while idle.
    busy_since: Arc<AtomicU64>,
}

pub struct Workers {
    epoch: Instant,
    timeout: Duration,
    workers: Mutex<HashMap<OsString, Worker>>,
}

impl Workers {
    pub fn new(timeout: Duration) -> Self {
        Self {
            epoch: Instant::now(),
            timeout,
            workers: Mutex::default(),
        }
    }

    /// Queues a job for the drive or share that `path` is on. Never blocks. Refuses at once
    /// while that location is stuck on an earlier job, so waiting jobs do not pile up.
    pub fn submit(
        &self,
        path: &Path,
        job: impl FnOnce() + Send + 'static,
    ) -> Result<(), WorkerError> {
        let root = crate::path::root(path).ok_or(WorkerError::NotAbsolute)?;
        let mut workers = self.workers.lock().unwrap_or_else(PoisonError::into_inner);
        let worker = workers.entry(root).or_insert_with(|| start(self.epoch));
        let since = worker.busy_since.load(Ordering::Acquire);
        let busy_for = elapsed(self.epoch).saturating_sub(since);
        if since != 0 && busy_for > self.timeout.as_millis() as u64 {
            return Err(WorkerError::NotResponding);
        }
        worker
            .jobs
            .send(Box::new(job))
            .map_err(|_| WorkerError::NotResponding)
    }
}

/// Milliseconds since `epoch`, plus one so that it is never zero.
fn elapsed(epoch: Instant) -> u64 {
    epoch.elapsed().as_millis() as u64 + 1
}

fn start(epoch: Instant) -> Worker {
    let (jobs, queue) = channel::<Job>();
    let busy_since = Arc::new(AtomicU64::new(0));
    let busy = busy_since.clone();
    std::thread::spawn(move || {
        for job in queue {
            busy.store(elapsed(epoch), Ordering::Release);
            // One failed job must not end the worker for this location.
            let _ = std::panic::catch_unwind(std::panic::AssertUnwindSafe(job));
            busy.store(0, Ordering::Release);
        }
    });
    Worker { jobs, busy_since }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_stuck_location_does_not_affect_others() {
        let workers = Workers::new(Duration::from_millis(50));
        let (dead, alive) = (Path::new(r"\\dead\share"), Path::new(r"\\alive\share"));
        let (release, wait) = channel::<()>();
        let (begin, begun) = channel();
        workers
            .submit(dead, move || {
                begin.send(()).unwrap();
                let _ = wait.recv();
            })
            .unwrap();
        // On a busy computer the thread can start late.
        begun.recv_timeout(Duration::from_secs(5)).unwrap();
        std::thread::sleep(Duration::from_millis(150));

        let start = Instant::now();
        assert_eq!(workers.submit(dead, || {}), Err(WorkerError::NotResponding));
        let (done, finished) = channel();
        workers
            .submit(alive, move || done.send(()).unwrap())
            .unwrap();
        finished.recv_timeout(Duration::from_secs(5)).unwrap();
        assert!(start.elapsed() < Duration::from_secs(1));

        // It works again after the server answers.
        release.send(()).unwrap();
        let start = Instant::now();
        while workers.submit(dead, || {}).is_err() {
            assert!(start.elapsed() < Duration::from_secs(5));
            std::thread::sleep(Duration::from_millis(5));
        }
    }
}
