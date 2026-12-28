// Copyright (c) 2026 Buddhimal Chamod Madagedara. All rights reserved.

//! Keeps the index up to date in the background. It starts with the saved one, so searching
//! works at once, reads everything again at low priority, and then follows changes.

use std::collections::BTreeSet;
use std::io::{BufReader, BufWriter};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Arc, Condvar, Mutex, MutexGuard, PoisonError, RwLock, RwLockReadGuard};
use std::time::{Duration, Instant};

use bcm_fs::listing::{Cancel, list};
use bcm_fs::walk::Work;
use bcm_fs::watch::Watcher;
use bcm_fs::worker::use_background_priority;

use crate::index::Index;

const THREADS: usize = 4;
/// Changes are collected for a moment, because one action often causes many.
const PAUSE: Duration = Duration::from_millis(500);
const SAVE_EVERY: Duration = Duration::from_secs(10 * 60);
/// After taking over changes, this many times as long is only waited, so that a busy computer
/// is not kept busier. But never longer than `LONGEST_PAUSE`.
const REST: u32 = 10;
const LONGEST_PAUSE: Duration = Duration::from_secs(20);
/// Reading all drives again takes several threads for a while. If changes get lost all the time,
/// it must not happen all the time.
const SCAN_REST: Duration = Duration::from_secs(5 * 60);
const SCAN_REST_TIMES: u32 = 20;

#[derive(Default)]
struct Changes {
    folders: BTreeSet<PathBuf>,
    /// Windows reported more changes than it could list.
    lost: bool,
}

struct Shared {
    roots: Vec<PathBuf>,
    file: PathBuf,
    index: RwLock<Index>,
    /// The first full scan is complete.
    ready: AtomicBool,
    scanned: AtomicUsize,
    changes: Mutex<Changes>,
    changed: Condvar,
    stop: Cancel,
}

pub struct Service(Arc<Shared>);

fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}

impl Service {
    /// Indexes everything below `roots` and saves the index in `file`.
    pub fn start(roots: Vec<PathBuf>, file: PathBuf) -> Self {
        let shared = Arc::new(Shared {
            roots,
            file,
            index: RwLock::default(),
            ready: AtomicBool::new(false),
            scanned: AtomicUsize::new(0),
            changes: Mutex::default(),
            changed: Condvar::new(),
            stop: Cancel::default(),
        });
        let thread = shared.clone();
        std::thread::spawn(move || thread.run());
        Self(shared)
    }

    pub fn index(&self) -> RwLockReadGuard<'_, Index> {
        self.0.index.read().unwrap_or_else(PoisonError::into_inner)
    }

    /// False until all folders were read since the start of the program.
    pub fn is_ready(&self) -> bool {
        self.0.ready.load(Ordering::Acquire)
    }

    /// How many items the running scan has found.
    pub fn scanned(&self) -> usize {
        self.0.scanned.load(Ordering::Relaxed)
    }

    /// Whether everything in this folder is in the index.
    pub fn covers(&self, folder: &Path) -> bool {
        self.0.roots.iter().any(|root| folder.starts_with(root))
    }
}

impl Drop for Service {
    fn drop(&mut self) {
        self.0.stop.cancel();
        self.0.changed.notify_all();
    }
}

impl Shared {
    /// Only the threads of `scan` have a low priority. This one also locks the index, and
    /// would make a search wait if Windows held it back.
    fn run(self: &Arc<Self>) {
        if let Ok(file) = std::fs::File::open(&self.file)
            && let Some(index) = Index::load(BufReader::new(file))
            && index.roots() == self.roots
        {
            self.replace(index);
        }
        // Watches first, so that nothing that changes during the scan is missed.
        let _watchers: Vec<Watcher> = self.roots.iter().filter_map(|r| self.watch(r)).collect();
        let mut next_scan = self.scan();
        let mut saved = Instant::now();
        let mut unsaved = false;
        let mut pause = PAUSE;
        // The index is not complete any more, and has to be read again when that is due.
        let mut lost = false;
        while !self.stop.is_cancelled() {
            let longest = match lost {
                true => next_scan.saturating_duration_since(Instant::now()),
                false => SAVE_EVERY,
            };
            self.wait(longest, |changes| {
                changes.folders.is_empty() && (lost || !changes.lost)
            });
            self.wait(pause, |_| true);
            if self.stop.is_cancelled() {
                break;
            }
            let changes = std::mem::take(&mut *lock(&self.changes));
            lost |= changes.lost;
            if lost && Instant::now() >= next_scan {
                next_scan = self.scan();
                saved = Instant::now();
                unsaved = false;
                lost = false;
                pause = PAUSE;
                continue;
            }
            unsaved |= !changes.folders.is_empty();
            let started = Instant::now();
            for folder in changes.folders {
                self.read_again(folder);
            }
            pause = (started.elapsed() * REST).clamp(PAUSE, LONGEST_PAUSE);
            lost |= self
                .index
                .read()
                .unwrap_or_else(PoisonError::into_inner)
                .is_worn();
            if unsaved && saved.elapsed() >= SAVE_EVERY {
                self.save();
                saved = Instant::now();
                unsaved = false;
            }
        }
    }

    /// Waits while `quiet` is true for the changes, but not longer than `longest`, and not when
    /// the program ends.
    fn wait(&self, longest: Duration, quiet: impl Fn(&Changes) -> bool) {
        let go_on = |changes: &mut Changes| quiet(changes) && !self.stop.is_cancelled();
        let changes = lock(&self.changes);
        drop(self.changed.wait_timeout_while(changes, longest, go_on));
    }

    fn replace(&self, index: Index) {
        *self.index.write().unwrap_or_else(PoisonError::into_inner) = index;
    }

    fn watch(self: &Arc<Self>, root: &Path) -> Option<Watcher> {
        let (shared, folder) = (Arc::downgrade(self), root.to_owned());
        // Our own files change with every save, and would keep this busy for ever.
        let own = self.file.parent().map(Path::to_owned);
        let result = Watcher::recursive(root, move |names| {
            let Some(shared) = shared.upgrade() else {
                return;
            };
            {
                let mut changes = lock(&shared.changes);
                match names {
                    None => changes.lost = true,
                    Some(names) => {
                        let paths = names.into_iter().map(|name| folder.join(name));
                        let parents = paths.filter_map(|path| path.parent().map(Path::to_owned));
                        let others = parents.filter(|parent| own.as_ref() != Some(parent));
                        changes.folders.extend(others);
                    }
                }
            }
            shared.changed.notify_all();
        });
        result
            .inspect_err(|error| tracing::warn!("changes in {root:?} are not followed: {error}"))
            .ok()
    }

    /// Reads everything, and returns when that may happen again.
    fn scan(&self) -> Instant {
        let started = Instant::now();
        self.read_all();
        let took = started.elapsed();
        let count = self.scanned.load(Ordering::Relaxed);
        tracing::debug!("read {count} items in {took:?}");
        Instant::now() + (took * SCAN_REST_TIMES).max(SCAN_REST)
    }

    fn read_all(&self) {
        self.scanned.store(0, Ordering::Relaxed);
        let mut index = Index::default();
        let roots: Vec<_> = self
            .roots
            .iter()
            .map(|root| (index.add_root(root), root.clone()))
            .collect();
        let index = Mutex::new(index);
        Work::new(roots).run(
            THREADS,
            || self.stop.is_cancelled(),
            |(id, path)| {
                use_background_priority();
                let mut entries = Vec::new();
                // Folders without permission are left out.
                let _ = list(&path, &self.stop, |batch| entries.extend(batch));
                self.scanned.fetch_add(entries.len(), Ordering::Relaxed);
                let mut index = lock(&index);
                let mut folders = Vec::new();
                for entry in &entries {
                    // Following a link could run in a circle.
                    if let Some(id) = index.add(id, entry)
                        && entry.is_dir()
                        && !entry.is_link()
                    {
                        folders.push((id, path.join(&entry.name)));
                    }
                }
                folders
            },
        );
        if self.stop.is_cancelled() {
            return;
        }
        self.replace(index.into_inner().unwrap_or_else(PoisonError::into_inner));
        self.ready.store(true, Ordering::Release);
        self.save();
    }

    /// Reads a changed folder, and everything in folders that are new in it.
    fn read_again(&self, folder: PathBuf) {
        let mut waiting = vec![folder];
        while let Some(folder) = waiting.pop() {
            if self.stop.is_cancelled() {
                return;
            }
            let mut entries = Vec::new();
            if list(&folder, &self.stop, |batch| entries.extend(batch)).is_err() {
                // It is gone. Its parent has changed too, and takes it out.
                continue;
            }
            let mut index = self.index.write().unwrap_or_else(PoisonError::into_inner);
            if let Some(id) = index.folder(&folder) {
                let new = index.replace_children(id, &entries);
                waiting.extend(new.into_iter().map(|(_, path)| path));
            }
        }
    }

    fn save(&self) {
        let write = || -> std::io::Result<()> {
            if let Some(folder) = self.file.parent() {
                std::fs::create_dir_all(folder)?;
            }
            let part = self.file.with_extension("part");
            let file = BufWriter::new(std::fs::File::create(&part)?);
            let index = self.index.read().unwrap_or_else(PoisonError::into_inner);
            index.save(file)?;
            std::fs::rename(&part, &self.file)
        };
        if let Err(error) = write() {
            tracing::warn!("the search index was not saved: {error}");
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::query::Query;

    fn wait(what: &str, done: impl Fn() -> bool) {
        let started = Instant::now();
        while !done() {
            assert!(started.elapsed() < Duration::from_secs(30), "{what}");
            std::thread::sleep(Duration::from_millis(20));
        }
    }

    #[test]
    fn changes_are_found_and_the_index_is_saved() {
        let guard = tempfile::tempdir().unwrap();
        let root = guard.path().join("files");
        let file = guard.path().join("index/search.bcmi");
        std::fs::create_dir_all(root.join("sub/deep")).unwrap();
        std::fs::write(root.join("sub/deep/alpha.txt"), "x").unwrap();
        let service = Service::start(vec![root.clone()], file.clone());
        let count = |text: &str| {
            let query = Query::parse(text, 0, 0).unwrap();
            service.index().search_exact(&query, 10).total
        };
        wait("the first scan", || service.is_ready());
        assert_eq!(count("alpha"), 1);

        std::fs::create_dir_all(root.join("new/inner")).unwrap();
        std::fs::write(root.join("new/inner/beta.txt"), "x").unwrap();
        std::fs::remove_file(root.join("sub/deep/alpha.txt")).unwrap();
        wait("a new file in a new folder", || count("beta") == 1);
        wait("a deleted file", || count("alpha") == 0);
        std::fs::rename(root.join("new"), root.join("renamed")).unwrap();
        wait("a renamed folder", || count("beta path:renamed") == 1);

        // When changes get lost, not everything is read again at once, and others still count.
        let written = || std::fs::metadata(&file).unwrap().modified().unwrap();
        let before = written();
        lock(&service.0.changes).lost = true;
        service.0.changed.notify_all();
        std::fs::write(root.join("sub/gamma.txt"), "x").unwrap();
        wait("a change after lost ones", || count("gamma") == 1);
        assert_eq!(written(), before);

        let saved = Index::load(std::fs::File::open(&file).unwrap()).unwrap();
        assert_eq!(saved.roots(), [root]);
        assert!(saved.len() >= 3);
    }
}
