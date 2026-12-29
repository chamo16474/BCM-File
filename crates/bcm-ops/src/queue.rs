// Copyright (c) 2026 Buddhimal Chamod Madagedara. All rights reserved.

//! Runs operations in the background, each on its own thread. An operation waits while an
//! earlier one uses the same drive or share, so a dead server delays only its own work.

use std::ffi::OsString;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Condvar, Mutex, MutexGuard, PoisonError};
use std::time::Duration;

use bcm_fs::listing::{Cancel, list};
use bcm_fs::path::root;

use crate::control::Control;
use crate::engine::{Change, Choice, Conflict, Details, Kind, Operation, Options, Report, run};
use crate::win::Item;

/// How often a waiting thread checks whether it was cancelled.
const CHECK: Duration = Duration::from_millis(100);

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Question {
    pub source: PathBuf,
    pub existing: PathBuf,
    pub source_details: Details,
    pub existing_details: Details,
    pub can_replace: bool,
}

#[derive(Clone, Debug)]
pub enum Phase {
    /// Another operation uses the same drive.
    Waiting,
    Running,
    /// Stands still until `Job::answer`.
    Asking(Question),
    Done(Arc<Report>),
    /// Nothing was started, or the operation broke off. The journal cleans up later.
    Failed(String),
}

impl Phase {
    pub fn is_over(&self) -> bool {
        matches!(self, Self::Done(_) | Self::Failed(_))
    }
}

pub struct Job {
    pub id: u64,
    pub operation: Operation,
    pub control: Control,
    /// Bytes to copy, plus one. Zero while still counting.
    total: AtomicU64,
    phase: Mutex<Phase>,
    answer: Mutex<Option<(Choice, bool)>>,
}

impl Job {
    pub fn phase(&self) -> Phase {
        lock(&self.phase).clone()
    }

    /// `None` while still counting.
    pub fn total_bytes(&self) -> Option<u64> {
        self.total.load(Ordering::Acquire).checked_sub(1)
    }

    /// Answers the current question, and all later ones of this job if `for_all` is set.
    pub fn answer(&self, choice: Choice, for_all: bool) {
        let mut phase = lock(&self.phase);
        if matches!(*phase, Phase::Asking(_)) {
            *phase = Phase::Running;
            *lock(&self.answer) = Some((choice, for_all));
        }
    }

    fn ask(&self, conflict: &Conflict) -> (Choice, bool) {
        *lock(&self.answer) = None;
        *lock(&self.phase) = Phase::Asking(Question {
            source: conflict.source.to_owned(),
            existing: conflict.existing.to_owned(),
            source_details: conflict.source_details,
            existing_details: conflict.existing_details,
            can_replace: conflict.can_replace,
        });
        loop {
            if let Some(answer) = lock(&self.answer).take() {
                return answer;
            }
            if self.control.is_cancelled() {
                *lock(&self.phase) = Phase::Running;
                return (Choice::Cancel, true);
            }
            std::thread::sleep(CHECK / 5);
        }
    }

    fn roots(&self) -> Vec<OsString> {
        let operation = &self.operation;
        let undone = operation.undo.iter().flat_map(Change::paths);
        let paths = operation.sources.iter().map(PathBuf::as_path);
        // An empty path has no root.
        paths
            .chain([operation.destination.as_path()])
            .chain(operation.targets.iter().map(PathBuf::as_path))
            .chain(undone)
            .filter_map(root)
            .collect()
    }

    fn run(&self, journals: &Path) -> Phase {
        let mut for_all = None;
        let mut ask = |conflict: &Conflict| {
            if let Some(choice) = for_all
                // "Replace all" does not answer for a folder in the place of a file.
                && (choice != Choice::Replace || conflict.can_replace)
            {
                return choice;
            }
            let (choice, all) = self.ask(conflict);
            if all {
                for_all = Some(choice);
            }
            choice
        };
        let done = Cancel::default();
        let result = std::thread::scope(|scope| {
            if matches!(self.operation.kind, Kind::Copy | Kind::Move) {
                scope.spawn(|| {
                    let bytes = self.operation.sources.iter().map(|s| size_of(s, &done));
                    let total = bytes.sum::<u64>();
                    if !done.is_cancelled() {
                        self.total.store(total + 1, Ordering::Release);
                    }
                });
            }
            let result = run(
                &self.operation,
                journals,
                &self.control,
                &mut ask,
                &Options {
                    name_programs: true,
                    ..Default::default()
                },
            );
            done.cancel();
            result
        });
        match result {
            Ok(report) => Phase::Done(Arc::new(report)),
            Err(error) => Phase::Failed(format!("the journal cannot be written: {error}")),
        }
    }
}

/// Reads only what folder listings contain, so nothing is downloaded. Links are not followed.
fn size_of(path: &Path, cancel: &Cancel) -> u64 {
    let Ok(item) = Item::look(path) else {
        return 0;
    };
    if item.link {
        return 0;
    }
    if !item.is_dir() {
        return item.identity.size;
    }
    let mut total = 0;
    let mut folders = vec![path.to_owned()];
    while let Some(folder) = folders.pop() {
        // What cannot be listed is reported by the operation itself.
        let _ = list(&folder, cancel, |batch| {
            for entry in batch {
                if entry.is_link() {
                } else if entry.is_dir() {
                    folders.push(folder.join(&entry.name));
                } else {
                    total += entry.size;
                }
            }
        });
        if cancel.is_cancelled() {
            break;
        }
    }
    total
}

#[derive(Default)]
struct Jobs {
    list: Mutex<Vec<Arc<Job>>>,
    finished: Condvar,
}

pub struct Queue {
    jobs: Arc<Jobs>,
    journals: PathBuf,
    next: AtomicU64,
}

impl Queue {
    pub fn new(journals: PathBuf) -> Self {
        Self {
            jobs: Arc::default(),
            journals,
            next: AtomicU64::new(0),
        }
    }

    /// Returns at once. The job stays in `jobs` until `forget`.
    pub fn add(&self, operation: Operation) -> Arc<Job> {
        let job = Arc::new(Job {
            id: self.next.fetch_add(1, Ordering::Relaxed),
            operation,
            control: Control::default(),
            total: AtomicU64::new(0),
            phase: Mutex::new(Phase::Waiting),
            answer: Mutex::new(None),
        });
        lock(&self.jobs.list).push(job.clone());
        let (jobs, journals, own) = (self.jobs.clone(), self.journals.clone(), job.clone());
        std::thread::spawn(move || {
            let result = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                if await_turn(&jobs, &own) {
                    *lock(&own.phase) = Phase::Running;
                    own.run(&journals)
                } else {
                    Phase::Done(Arc::new(Report {
                        cancelled: true,
                        ..Default::default()
                    }))
                }
            }));
            let phase = result.unwrap_or_else(|_| Phase::Failed("an internal error".to_owned()));
            *lock(&own.phase) = phase;
            jobs.finished.notify_all();
        });
        job
    }

    pub fn jobs(&self) -> Vec<Arc<Job>> {
        lock(&self.jobs.list).clone()
    }

    pub fn is_busy(&self) -> bool {
        lock(&self.jobs.list)
            .iter()
            .any(|job| !job.phase().is_over())
    }

    /// Removes a job that is over from the list.
    pub fn forget(&self, id: u64) {
        lock(&self.jobs.list).retain(|job| job.id != id || !job.phase().is_over());
    }
}

/// Waits until no earlier job uses the same drive. Returns false if cancelled.
fn await_turn(jobs: &Jobs, own: &Job) -> bool {
    let roots = own.roots();
    let mut list = lock(&jobs.list);
    loop {
        if own.control.is_cancelled() {
            return false;
        }
        let blocked = list
            .iter()
            .take_while(|job| job.id != own.id)
            .any(|job| !job.phase().is_over() && job.roots().iter().any(|r| roots.contains(r)));
        if !blocked {
            return true;
        }
        let waited = jobs.finished.wait_timeout(list, CHECK);
        list = waited.unwrap_or_else(PoisonError::into_inner).0;
    }
}

fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    // Every value here stays valid if a thread panics while holding the lock.
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}
