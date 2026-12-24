// Copyright (c) 2026 Buddhimal Chamod Madagedara. All rights reserved.

//! Goes through many folders on several threads.

use std::path::Path;
use std::sync::{Mutex, PoisonError};
use std::time::Duration;

use crate::entry::Entry;
use crate::listing::{Cancel, ListError, list};

/// The folders that wait, and how many are being read at the moment.
pub struct Work<T>(Mutex<(Vec<T>, usize)>);

impl<T: Send> Work<T> {
    pub fn new(first: Vec<T>) -> Self {
        Self(Mutex::new((first, 0)))
    }

    /// Runs `read` for every folder and for all folders that it returns, on several threads.
    pub fn run(
        &self,
        threads: usize,
        stop: impl Fn() -> bool + Sync,
        read: impl Fn(T) -> Vec<T> + Sync,
    ) {
        let lock = || self.0.lock().unwrap_or_else(PoisonError::into_inner);
        std::thread::scope(|scope| {
            for _ in 0..threads {
                scope.spawn(|| {
                    while !stop() {
                        let next = {
                            let mut work = lock();
                            let next = work.0.pop();
                            if next.is_none() && work.1 == 0 {
                                return;
                            }
                            work.1 += usize::from(next.is_some());
                            next
                        };
                        match next {
                            Some(next) => {
                                let more = read(next);
                                let mut work = lock();
                                work.0.extend(more);
                                work.1 -= 1;
                            }
                            // Other threads may still find more folders.
                            None => std::thread::sleep(Duration::from_millis(2)),
                        }
                    }
                });
            }
        });
    }
}

/// All entries of a folder at once.
pub fn read(folder: &Path) -> Result<Vec<Entry>, ListError> {
    let mut entries = Vec::new();
    list(folder, &Cancel::default(), |batch| entries.extend(batch))?;
    Ok(entries)
}
