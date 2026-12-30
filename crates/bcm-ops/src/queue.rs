// Copyright (c) 2026 Buddhimal Chamod Madagedara. All rights reserved.

//! Runs operations in the background, each on its own thread. An operation waits while an
//! earlier one works on the same files or folders, or on the same slow drive. So a dead server
//! delays only its own work. All windows stand in one line. See ADR 0029.

use std::collections::{HashMap, HashSet};
use std::ffi::OsString;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Condvar, Mutex, MutexGuard, OnceLock, PoisonError};
use std::time::Duration;

use bcm_fs::disk::Disk;
use bcm_fs::path::root;

use crate::control::Control;
use crate::engine::{Change, Choice, Kind, Operation, Options, Report, run};
use crate::plan::{Plan, Question, plan};

/// How often a waiting thread checks whether it was cancelled.
const CHECK: Duration = Duration::from_millis(100);

#[derive(Clone, Debug)]
pub enum Phase {
    /// Another operation works on the same folder or the same slow drive.
    Waiting,
    /// Looks at everything before the first change.
    Planning,
    /// Several names are taken, or there is not enough room. Stands still until `Job::begin`.
    Choosing(Arc<Plan>),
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

/// What a job works on, in lower case.
struct Places {
    paths: HashSet<PathBuf>,
    /// Drives and shares, with whether two jobs at once would slow each other down there.
    roots: HashMap<OsString, bool>,
}

impl Places {
    fn overlap(&self, other: &Self) -> bool {
        let inside = |one: &Self, other: &Self| {
            let mut above = one.paths.iter().flat_map(|path| path.ancestors());
            above.any(|path| other.paths.contains(path))
        };
        inside(self, other) || inside(other, self)
    }

    fn share_root(&self, other: &Self, only_slow: bool) -> bool {
        let mut roots = self.roots.iter();
        roots.any(|(root, slow)| (*slow || !only_slow) && other.roots.contains_key(root))
    }
}

pub struct Job {
    /// Different in all windows.
    pub id: u64,
    /// The queue that it was added to.
    queue: u64,
    pub operation: Operation,
    pub control: Control,
    /// Bytes to copy, plus one. Zero while still counting.
    total: AtomicU64,
    phase: Mutex<Phase>,
    answer: Mutex<Option<(Choice, bool)>>,
    /// To the questions of the plan, in their order.
    answers: Mutex<Option<Vec<Choice>>>,
    /// Set by its own thread, because looking at drives takes time.
    places: OnceLock<Places>,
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

    /// Begins after `Phase::Choosing`, with one answer for each question of the plan.
    pub fn begin(&self, answers: Vec<Choice>) {
        let mut phase = lock(&self.phase);
        if matches!(&*phase, Phase::Choosing(plan) if plan.questions.len() == answers.len()) {
            *phase = Phase::Running;
            *lock(&self.answers) = Some(answers);
        }
    }

    fn ask(&self, question: Question) -> (Choice, bool) {
        *lock(&self.answer) = None;
        *lock(&self.phase) = Phase::Asking(question);
        self.wait_for(&self.answer)
            .unwrap_or((Choice::Cancel, true))
    }

    /// `None` if cancelled.
    fn wait_for<T>(&self, answer: &Mutex<Option<T>>) -> Option<T> {
        loop {
            if let Some(answer) = lock(answer).take() {
                return Some(answer);
            }
            if self.control.is_cancelled() {
                *lock(&self.phase) = Phase::Running;
                return None;
            }
            std::thread::sleep(CHECK / 5);
        }
    }

    /// Looks at everything, and asks if there is something to decide. Gives the answers by the
    /// name of the source, or `None` if cancelled.
    fn prepare(&self) -> Option<HashMap<PathBuf, (Question, Choice)>> {
        let plan = Arc::new(plan(&self.operation, self.control.stop_flag()));
        if self.control.is_cancelled() {
            return None;
        }
        // A single question is asked with more details when its turn comes.
        let answers = if plan.questions.len() > 1 || !plan.fits(&[]) {
            *lock(&self.phase) = Phase::Choosing(plan.clone());
            self.wait_for(&self.answers)?
        } else {
            Vec::new()
        };
        if matches!(self.operation.kind, Kind::Copy | Kind::Move) {
            let total = plan.needed(&answers);
            self.total.store(total + 1, Ordering::Release);
        }
        let asked = plan.questions.iter().cloned().zip(answers);
        Some(
            asked
                .map(|(question, answer)| (question.source.clone(), (question, answer)))
                .collect(),
        )
    }

    fn places(&self) -> Places {
        let operation = &self.operation;
        let undone = operation.undo.iter().flat_map(Change::paths);
        let paths = operation.sources.iter().map(PathBuf::as_path);
        let all = paths
            .chain([operation.destination.as_path()])
            .chain(operation.targets.iter().map(PathBuf::as_path))
            .chain(undone);
        let mut places = Places {
            paths: HashSet::new(),
            roots: HashMap::new(),
        };
        for path in all {
            // An empty path has none.
            let Some(root) = root(path) else { continue };
            places
                .paths
                .insert(path.to_string_lossy().to_lowercase().into());
            places.roots.entry(root).or_insert_with(|| {
                // Two copies make the head of a hard disk jump between them. Servers and SSDs
                // are used to many at once.
                !matches!(Disk::of(path), Disk::Ssd | Disk::Nvme | Disk::Network)
            });
        }
        places
    }

    /// It does nothing until the user decides something.
    fn rests(&self) -> bool {
        self.control.is_paused() || matches!(self.phase(), Phase::Choosing(_) | Phase::Asking(_))
    }

    /// Whether `later` has to wait until this one is over. If this one `rests`, others may use
    /// its drive meanwhile.
    fn blocks(&self, later: &Self, rests: bool) -> bool {
        if self.phase().is_over() {
            return false;
        }
        let (Some(own), Some(other)) = (self.places.get(), later.places.get()) else {
            // It has only just begun.
            return true;
        };
        if own.overlap(other) {
            return true;
        }
        // An undo puts many things back, each to its own place.
        let undoes = [self, later]
            .iter()
            .any(|job| job.operation.kind == Kind::Undo);
        own.share_root(other, !undoes) && (undoes || !rests)
    }

    fn run(&self, journals: &Path) -> Phase {
        *lock(&self.phase) = Phase::Planning;
        let Some(answers) = self.prepare() else {
            return cancelled();
        };
        *lock(&self.phase) = Phase::Running;
        let mut for_all = None;
        let result = run(
            &self.operation,
            journals,
            &self.control,
            &mut |conflict| {
                let question = Question::from(conflict);
                if let Some((asked, answer)) = answers.get(conflict.source)
                    && asked.covers(&question, *answer)
                {
                    return *answer;
                }
                if let Some(choice) = for_all
                    // "Replace all" does not answer for a folder in the place of a file.
                    && (choice != Choice::Replace || conflict.can_replace)
                {
                    return choice;
                }
                let (choice, all) = self.ask(question);
                if all {
                    for_all = Some(choice);
                }
                choice
            },
            &Options {
                name_programs: true,
                ..Default::default()
            },
        );
        match result {
            Ok(report) => Phase::Done(Arc::new(report)),
            Err(error) => Phase::Failed(format!("the journal cannot be written: {error}")),
        }
    }
}

/// Stopped before anything was changed.
fn cancelled() -> Phase {
    Phase::Done(Arc::new(Report {
        cancelled: true,
        ..Default::default()
    }))
}

/// All jobs of the program, in their order.
#[derive(Default)]
struct Jobs {
    list: Mutex<Vec<Arc<Job>>>,
    finished: Condvar,
    next: AtomicU64,
}

/// The jobs of one window.
pub struct Queue {
    number: u64,
    jobs: Arc<Jobs>,
    journals: PathBuf,
}

impl Drop for Queue {
    fn drop(&mut self) {
        // Nobody will look at them again.
        lock(&self.jobs.list).retain(|job| job.queue != self.number || !job.phase().is_over());
    }
}

impl Queue {
    pub fn new(journals: PathBuf) -> Self {
        Self::join(Arc::default(), journals)
    }

    /// For another window. Each sees only its own jobs, but they wait for each other.
    pub fn beside(&self, journals: PathBuf) -> Self {
        Self::join(self.jobs.clone(), journals)
    }

    fn join(jobs: Arc<Jobs>, journals: PathBuf) -> Self {
        Self {
            number: jobs.next.fetch_add(1, Ordering::Relaxed),
            jobs,
            journals,
        }
    }

    /// Returns at once. The job stays in `jobs` until `forget`.
    pub fn add(&self, operation: Operation) -> Arc<Job> {
        let job = Arc::new(Job {
            id: self.jobs.next.fetch_add(1, Ordering::Relaxed),
            queue: self.number,
            operation,
            control: Control::default(),
            total: AtomicU64::new(0),
            phase: Mutex::new(Phase::Waiting),
            answer: Mutex::new(None),
            answers: Mutex::new(None),
            places: OnceLock::new(),
        });
        lock(&self.jobs.list).push(job.clone());
        let (jobs, journals, own) = (self.jobs.clone(), self.journals.clone(), job.clone());
        std::thread::spawn(move || {
            let result =
                std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                    match await_turn(&jobs, &own) {
                        true => own.run(&journals),
                        false => cancelled(),
                    }
                }));
            let phase = result.unwrap_or_else(|_| Phase::Failed("an internal error".to_owned()));
            *lock(&own.phase) = phase;
            jobs.finished.notify_all();
        });
        job
    }

    pub fn jobs(&self) -> Vec<Arc<Job>> {
        let list = lock(&self.jobs.list);
        let own = list.iter().filter(|job| job.queue == self.number);
        own.cloned().collect()
    }

    pub fn is_busy(&self) -> bool {
        self.jobs().iter().any(|job| !job.phase().is_over())
    }

    /// Also counts the jobs of the other windows.
    pub fn is_any_busy(&self) -> bool {
        let list = lock(&self.jobs.list);
        list.iter().any(|job| !job.phase().is_over())
    }

    /// Removes a job that is over from the list.
    pub fn forget(&self, id: u64) {
        lock(&self.jobs.list).retain(|job| job.id != id || !job.phase().is_over());
    }
}

/// Whether an earlier job is in the way. One that waits for a job that rests does nothing either.
fn is_blocked(list: &[Arc<Job>], own: &Job) -> bool {
    let mut earlier: Vec<(&Job, bool)> = Vec::new();
    for job in list.iter().take_while(|job| job.id != own.id) {
        let rests = job.rests()
            || matches!(job.phase(), Phase::Waiting)
                && earlier
                    .iter()
                    .any(|(before, rests)| *rests && before.blocks(job, true));
        if job.blocks(own, rests) {
            return true;
        }
        earlier.push((job, rests));
    }
    false
}

/// Waits until no earlier job is in the way. Returns false if cancelled.
fn await_turn(jobs: &Jobs, own: &Job) -> bool {
    own.places.get_or_init(|| own.places());
    let mut list = lock(&jobs.list);
    loop {
        if own.control.is_cancelled() {
            return false;
        }
        if !is_blocked(&list, own) {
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

#[cfg(test)]
mod tests {
    use super::*;

    /// Works on this path of a drive that does only one thing well at a time.
    fn job(id: u64, path: &str, phase: Phase) -> Arc<Job> {
        let places = Places {
            paths: HashSet::from([PathBuf::from(path)]),
            roots: HashMap::from([("e:".into(), true)]),
        };
        Arc::new(Job {
            id,
            queue: 0,
            operation: Operation::new(Kind::Copy, Vec::new(), PathBuf::new()),
            control: Control::default(),
            total: AtomicU64::new(0),
            phase: Mutex::new(phase),
            answer: Mutex::new(None),
            answers: Mutex::new(None),
            places: OnceLock::from(places),
        })
    }

    #[test]
    fn a_slow_drive_does_one_thing_but_waits_for_no_decision() {
        let choosing = || Phase::Choosing(Arc::default());
        let own = job(9, r"e:\other", Phase::Waiting);
        let blocked = |jobs: &[Arc<Job>]| is_blocked(jobs, &own);
        assert!(blocked(&[job(1, r"e:\a", Phase::Running)]));
        assert!(!blocked(&[job(1, r"e:\a", choosing())]));
        assert!(blocked(&[job(1, r"e:\other\below", choosing())]));

        // The second one waits for the answer, too, so it does not need the drive.
        let second = || job(2, r"e:\a\below", Phase::Waiting);
        assert!(!blocked(&[job(1, r"e:\a", choosing()), second()]));
        let third = job(3, r"e:\a\below\more", Phase::Waiting);
        assert!(!blocked(&[job(1, r"e:\a", choosing()), second(), third]));
        // This one is about to begin.
        assert!(blocked(&[second()]));
        assert!(blocked(&[job(1, r"e:\b", choosing()), second()]));

        let paused = job(1, r"e:\a", Phase::Running);
        paused.control.set_paused(true);
        assert!(!blocked(&[paused, second()]));
    }
}
