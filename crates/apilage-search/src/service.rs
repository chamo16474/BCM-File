// Copyright (c) 2026 Buddhimal Chamod Madagedara. MIT License.

//! Keeps the index up to date in the background. It starts with the saved one, so searching
//! works at once. The journal of each drive tells which folders changed since then, and only
//! those are read again. Where it cannot tell, everything is read, at low priority. After that
//! it follows changes.

use std::collections::BTreeSet;
use std::io::{BufReader, BufWriter};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{
    Arc, Condvar, Mutex, MutexGuard, PoisonError, RwLock, RwLockReadGuard, RwLockWriteGuard,
};
use std::time::{Duration, Instant};

use apilage_fs::entry::{Entry, now_and_midnight};
use apilage_fs::journal::{self, Gap, Position};
use apilage_fs::listing::{Cancel, ListError, list_with_ids};
use apilage_fs::walk::Work;
use apilage_fs::watch::Watcher;
use apilage_fs::worker::use_background_priority;

use crate::index::{Index, Source};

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

/// Reading more of a journal than this takes longer than reading the folders.
const MOST_JOURNAL: i64 = 256 << 20;
/// With more changed folders than this, and than a quarter of all, a full scan is faster. It uses
/// several threads.
const MANY_FOLDERS: usize = 5000;
/// After so much of the journal the index is saved soon, so that the next start has less to read
/// and the journal still goes back far enough.
const MUCH_JOURNAL: i64 = 8 << 20;
/// Some changes are in no journal, such as those by another operating system on this computer. So
/// everything is read again from time to time.
const LONGEST_TRUST: i64 = 7 * 24 * 60 * 60 * 10_000_000;

/// Why the journal does not help, so a root has to be read completely.
#[derive(Debug, thiserror::Error)]
enum Doubt {
    #[error("there is no position in a journal")]
    NoPosition,
    #[error("the last full scan was too long ago")]
    Old,
    #[error("another folder has this path now")]
    OtherFolder,
    #[error("the numbers of some folders are not known")]
    NoNumbers,
    #[error("{0}")]
    Journal(#[from] Gap),
    #[error("a changed folder cannot be read: {0}")]
    Unreadable(#[from] ListError),
}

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
    /// Everything is in the index, from the journals or from a full scan.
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
        let shared = Arc::new(Shared::new(roots, file));
        let thread = shared.clone();
        std::thread::spawn(move || thread.run());
        Self(shared)
    }

    pub fn index(&self) -> RwLockReadGuard<'_, Index> {
        self.0.read_index()
    }

    /// False until everything that changed before the start of the program is known.
    pub fn is_ready(&self) -> bool {
        self.0.ready.load(Ordering::Acquire)
    }

    /// How many items the running scan has found.
    pub fn scanned(&self) -> usize {
        self.0.scanned.load(Ordering::Relaxed)
    }

    pub fn roots(&self) -> &[PathBuf] {
        &self.0.roots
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
    fn new(roots: Vec<PathBuf>, file: PathBuf) -> Self {
        Self {
            roots,
            file,
            index: RwLock::default(),
            ready: AtomicBool::new(false),
            scanned: AtomicUsize::new(0),
            changes: Mutex::default(),
            changed: Condvar::new(),
            stop: Cancel::default(),
        }
    }

    /// Only the threads of `scan` have a low priority. This one also locks the index, and
    /// would make a search wait if Windows held it back.
    fn run(self: &Arc<Self>) {
        self.load();
        // Watches first, so that nothing that changes in the meantime is missed.
        let _watchers: Vec<Watcher> = self.roots.iter().filter_map(|r| self.watch(r)).collect();
        // The roots of which the index is not complete, and which have to be read completely when
        // that is due.
        let (mut stale, read) = self.begin();
        let mut next_scan = Instant::now();
        let mut unsaved = true;
        if stale.contains(&true) {
            next_scan = self.scan(&stale);
            stale.fill(false);
            unsaved = false;
        } else if read > MUCH_JOURNAL {
            self.save();
            unsaved = false;
        }
        self.ready
            .store(!self.stop.is_cancelled(), Ordering::Release);
        let mut saved = Instant::now();
        let mut pause = PAUSE;
        while !self.stop.is_cancelled() {
            let lost = stale.contains(&true);
            let longest = match lost {
                true => next_scan.saturating_duration_since(Instant::now()),
                false => SAVE_EVERY,
            };
            self.wait(longest, |changes| {
                changes.folders.is_empty() && !changes.lost
            });
            self.wait(pause, |_| true);
            if self.stop.is_cancelled() {
                break;
            }
            let changes = std::mem::take(&mut *lock(&self.changes));
            let started = Instant::now();
            unsaved |= changes.lost || !changes.folders.is_empty();
            for folder in changes.folders {
                self.read_again(&folder);
            }
            if changes.lost {
                // The journals know what Windows could not list.
                for (root, stale) in stale.iter_mut().enumerate() {
                    *stale |= self.catch_up(root).is_err();
                }
            }
            if self.read_index().is_worn() {
                self.compact();
            }
            pause = (started.elapsed() * REST).clamp(PAUSE, LONGEST_PAUSE);
            if stale.contains(&true) && Instant::now() >= next_scan {
                next_scan = self.scan(&stale);
                stale.fill(false);
                saved = Instant::now();
                unsaved = false;
                pause = PAUSE;
            } else if unsaved && saved.elapsed() >= SAVE_EVERY {
                self.save_current(&mut stale);
                saved = Instant::now();
                unsaved = false;
            }
        }
    }

    fn read_index(&self) -> RwLockReadGuard<'_, Index> {
        self.index.read().unwrap_or_else(PoisonError::into_inner)
    }

    fn write_index(&self) -> RwLockWriteGuard<'_, Index> {
        self.index.write().unwrap_or_else(PoisonError::into_inner)
    }

    /// Takes the saved index if it is about the same folders.
    fn load(&self) {
        if let Ok(file) = std::fs::File::open(&self.file)
            && let Some(index) = Index::load(BufReader::new(file))
            && index.roots() == self.roots
        {
            *self.write_index() = index;
        }
    }

    /// Takes over what changed while the program was closed. Returns for each root whether it
    /// has to be read completely, and how much of the journals was read.
    fn begin(&self) -> (Vec<bool>, i64) {
        let mut read = 0;
        let stale = self.roots.iter().enumerate().map(|(root, path)| {
            let result = self.trust(root).and_then(|()| self.catch_up(root));
            match &result {
                Ok(length) => read += length,
                Err(doubt) => tracing::debug!("{path:?} is read completely: {doubt}"),
            }
            result.is_err()
        });
        (stale.collect(), read)
    }

    fn source(&self, root: usize) -> Source {
        let index = self.read_index();
        index.sources.get(root).copied().unwrap_or_default()
    }

    fn trust(&self, root: usize) -> Result<(), Doubt> {
        let age = now_and_midnight().0 - self.source(root).scanned;
        // A date in the future comes from a clock that was wrong.
        match (0..LONGEST_TRUST).contains(&age) {
            true => Ok(()),
            false => Err(Doubt::Old),
        }
    }

    /// Reads the folders again that changed since the position of this root, and moves the
    /// position. Afterwards the index is as after a full scan at that moment. Returns how much of
    /// the journal was read. After an error the position is not known any more.
    fn catch_up(&self, root: usize) -> Result<i64, Doubt> {
        let from = self.source(root).position.ok_or(Doubt::NoPosition)?;
        let result = self.follow(root, from);
        let mut index = self.write_index();
        index.sources[root].position = result.as_ref().ok().copied();
        result.map(|until| until.next - from.next)
    }

    fn follow(&self, root: usize, from: Position) -> Result<Position, Doubt> {
        let path = &self.roots[root];
        let number = root as u32;
        let changed = journal::changed_since(path, from, MOST_JOURNAL)?;
        let mut known = {
            let index = self.read_index();
            if index.file_id(number) != journal::folder_id(path) {
                return Err(Doubt::OtherFolder);
            }
            let ids = index.file_ids(number).ok_or(Doubt::NoNumbers)?;
            if changed.folders.len() > MANY_FOLDERS.max(ids.len() / 4) {
                return Err(Gap::TooMuch.into());
            }
            // The others are new, gone or not in this root. What is new or gone is seen in the
            // folder around it, which has changed, too.
            let known = changed.folders.iter().filter_map(|id| ids.get(id).copied());
            known.collect::<Vec<u32>>()
        };
        // A folder has a higher number than the one around it. So a folder that was moved away is
        // taken out before anything is read at its old path, where another one can be now.
        known.sort_unstable();
        for id in known {
            let path = {
                let index = self.read_index();
                let is_there = index.file_id(id).is_some() && !index.is_link(id);
                is_there.then(|| index.path(id)).flatten()
            };
            if let Some(path) = path {
                self.read_changed(id, path)?;
            }
        }
        match self.stop.is_cancelled() {
            true => Err(ListError::Cancelled.into()),
            false => Ok(changed.until),
        }
    }

    /// Reads a folder that is in the index, so that it is as after a full scan.
    fn read_changed(&self, id: u32, path: PathBuf) -> Result<(), ListError> {
        // The listing of a folder does not tell the date of the folder itself.
        if let Ok(entry) = Entry::of_folder(&path) {
            self.write_index().update_folder(id, &entry);
        }
        match self.read_into(id, &path) {
            // It was deleted after the journal was read. The folder around it is reported once
            // more, by the watcher or at the next time.
            Err(error) if error.is_gone() => Ok(()),
            // A full scan would not find anything in it either.
            Err(error) if error.is_denied() => {
                self.write_index().replace_children(id, &[]);
                Ok(())
            }
            result => result,
        }
    }

    /// Lists a folder, and everything in folders that are new in it.
    fn read_into(&self, id: u32, path: &Path) -> Result<(), ListError> {
        let read = |id, path: &Path| {
            let mut entries = Vec::new();
            list_with_ids(path, &self.stop, |batch| entries.extend(batch))?;
            Ok::<_, ListError>(self.write_index().replace_children(id, &entries))
        };
        let mut waiting = read(id, path)?;
        while let Some((id, path)) = waiting.pop() {
            // Folders without permission are left out.
            waiting.extend(read(id, &path).unwrap_or_default());
        }
        Ok(())
    }

    /// Waits while `quiet` is true for the changes, but not longer than `longest`, and not when
    /// the program ends.
    fn wait(&self, longest: Duration, quiet: impl Fn(&Changes) -> bool) {
        let go_on = |changes: &mut Changes| quiet(changes) && !self.stop.is_cancelled();
        let changes = lock(&self.changes);
        drop(self.changed.wait_timeout_while(changes, longest, go_on));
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

    /// Reads some roots completely, and returns when that may happen again.
    fn scan(&self, stale: &[bool]) -> Instant {
        let started = Instant::now();
        self.read_all(stale);
        let took = started.elapsed();
        let count = self.scanned.load(Ordering::Relaxed);
        tracing::debug!("read {count} items in {took:?}");
        Instant::now() + (took * SCAN_REST_TIMES).max(SCAN_REST)
    }

    /// An index with these roots, and everything in them that the present one has, except in the
    /// stale ones.
    fn prepare(&self, stale: impl Fn(usize) -> bool) -> Index {
        let mut index = Index::default();
        for root in &self.roots {
            index.add_root(root, journal::folder_id(root).unwrap_or_default());
        }
        let old = self.read_index();
        // Nothing is in the index before the first scan.
        if old.sources.len() == self.roots.len() {
            index.take_over(&old, |root| !stale(root));
        }
        index
    }

    /// Frees the places of deleted items.
    fn compact(&self) {
        let mut index = self.prepare(|_| false);
        index.shrink();
        *self.write_index() = index;
    }

    fn read_all(&self, stale: &[bool]) {
        self.scanned.store(0, Ordering::Relaxed);
        let mut index = self.prepare(|root| stale[root]);
        let mut roots = Vec::new();
        for (root, path) in self
            .roots
            .iter()
            .enumerate()
            .filter(|(root, _)| stale[*root])
        {
            // Before anything is read, so that what changes during the scan is not missed.
            index.sources[root] = Source {
                position: journal::position(path),
                scanned: now_and_midnight().0,
            };
            roots.push((root as u32, path.clone()));
        }
        let index = Mutex::new(index);
        Work::new(roots).run(
            THREADS,
            || self.stop.is_cancelled(),
            |(id, path)| {
                // Beside a build that needs all processors, the tests would wait for minutes.
                if !cfg!(test) {
                    use_background_priority();
                }
                let mut entries = Vec::new();
                // Folders without permission are left out.
                let _ = list_with_ids(&path, &self.stop, |batch| entries.extend(batch));
                self.scanned.fetch_add(entries.len(), Ordering::Relaxed);
                let mut index = lock(&index);
                let mut folders = Vec::new();
                for (entry, file_id) in &entries {
                    // Following a link could run in a circle.
                    if let Some(id) = index.add_known(id, entry, *file_id)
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
        let mut index = index.into_inner().unwrap_or_else(PoisonError::into_inner);
        index.shrink();
        *self.write_index() = index;
        self.save();
    }

    /// Reads a folder in which something changed just now.
    fn read_again(&self, folder: &Path) {
        let id = self.read_index().folder(folder);
        // If it is gone, the folder around it has changed too, and takes it out.
        if let Some(id) = id
            && let Err(error) = self.read_into(id, folder)
        {
            tracing::trace!("{folder:?} was not read again: {error}");
        }
    }

    /// Saves the index with positions up to which it is really complete. The watchers may not have
    /// reported the last changes yet, so the journals are asked first.
    fn save_current(&self, stale: &mut [bool]) {
        for (root, stale) in stale.iter_mut().enumerate() {
            let result = self.catch_up(root);
            // Without a journal there is nothing to save, but the index is as good as before.
            *stale |= !matches!(result, Ok(_) | Err(Doubt::NoPosition));
        }
        if !self.stop.is_cancelled() {
            self.save();
        }
    }

    fn save(&self) {
        let write = || -> std::io::Result<()> {
            if let Some(folder) = self.file.parent() {
                std::fs::create_dir_all(folder)?;
            }
            // If the program ends here, the old file is still complete.
            let part = self.file.with_extension("part");
            let file = BufWriter::new(std::fs::File::create(&part)?);
            let index = self.read_index();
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

    /// The folders "files" and "index" in a new temporary folder.
    struct Place(tempfile::TempDir);

    impl Place {
        fn new() -> Self {
            let place = Self(tempfile::tempdir().unwrap());
            std::fs::create_dir(place.root()).unwrap();
            place
        }

        fn root(&self) -> PathBuf {
            self.0.path().join("files")
        }

        fn write(&self, name: &str, text: &str) {
            let path = self.root().join(name);
            std::fs::create_dir_all(path.parent().unwrap()).unwrap();
            std::fs::write(path, text).unwrap();
        }

        fn rename(&self, from: &str, to: &str) {
            std::fs::rename(self.root().join(from), self.root().join(to)).unwrap();
        }

        fn service(&self) -> Shared {
            Shared::new(vec![self.root()], self.0.path().join("index/names.apfi"))
        }

        /// Reads everything and saves it, as the first start does.
        fn first(&self) {
            self.service().read_all(&[true]);
        }

        /// Loads the saved index and follows the journal. Everything has to be as after a full
        /// scan.
        fn next(&self) -> Shared {
            let service = self.service();
            service.load();
            assert_eq!(service.begin().0, [false]);
            assert_eq!(service.scanned.load(Ordering::Relaxed), 0);
            let full = self.service();
            full.read_all(&[true]);
            assert_eq!(content(&service), content(&full));
            service
        }

        /// Why the journal is not used at the next start.
        fn doubt(&self) -> String {
            let service = self.service();
            service.load();
            if let Err(doubt) = service.trust(0) {
                return doubt.to_string();
            }
            let result = service.catch_up(0);
            // After an error nobody may go on from the old position.
            assert_eq!(service.source(0).position.is_none(), result.is_err());
            result.map_or_else(|doubt| doubt.to_string(), |_| String::new())
        }

        /// Changes what is known about the root in the saved index.
        fn change(&self, change: impl FnOnce(&mut Source)) {
            let service = self.service();
            service.load();
            change(&mut service.write_index().sources[0]);
            service.save();
        }
    }

    /// Without the dates of folders. NTFS writes the date of a folder into the listing around it
    /// only some time after the change, so two full scans can differ, too.
    /// <https://learn.microsoft.com/windows/win32/api/fileapi/nf-fileapi-findfirstfilew#remarks>
    fn content(service: &Shared) -> Vec<(PathBuf, Entry)> {
        let index = service.read_index();
        let mut all: Vec<_> = index.all().map(|found| (found.path, found.entry)).collect();
        for (_, entry) in all.iter_mut().filter(|(_, entry)| entry.is_dir()) {
            entry.modified = 0;
        }
        all.sort_by(|a, b| a.0.cmp(&b.0));
        all
    }

    fn has(service: &Shared, name: &str) -> bool {
        let name = service.roots[0].join(name);
        content(service).iter().any(|(path, _)| *path == name)
    }

    #[test]
    fn what_changed_while_closed_is_as_after_a_full_scan() {
        let place = Place::new();
        for name in ["a/one", "a/in/deep/two", "b/three", "c/four", "same/five"] {
            place.write(name, "text");
        }
        place.first();
        assert_eq!(place.next().read_index().len(), 12);

        place.write("new/tree/six", "x");
        place.write("a/one", "a longer text");
        place.rename("a/in", "b/moved");
        place.rename("b/three", "b/3");
        std::fs::remove_dir_all(place.root().join("c")).unwrap();
        // Another folder takes over the name of one that is gone.
        std::fs::remove_dir_all(place.root().join("same")).unwrap();
        place.rename("new", "same");
        let service = place.next();
        for (name, there) in [
            ("same/tree/six", true),
            ("same/five", false),
            ("b/moved/deep/two", true),
            ("a/in", false),
            ("c", false),
            ("b/3", true),
        ] {
            assert_eq!(has(&service, name), there, "{name}");
        }
        // The date of a folder in which something changed is the real one.
        let folder = place.root().join("a");
        let index = service.read_index();
        let known = index.all().find(|found| found.path == folder).unwrap();
        let real = Entry::of_folder(&folder).unwrap();
        assert_eq!(known.entry.modified, real.modified);
    }

    #[test]
    fn folders_can_change_their_places() {
        let place = Place::new();
        for name in ["a/x/one", "a/x/in/two", "a/y/three", "b/four"] {
            place.write(name, "text");
        }
        place.first();
        // Two folders exchange their names, and something changes in both after that.
        place.rename("a/x", "a/z");
        place.rename("a/y", "a/x");
        place.rename("a/z", "a/y");
        place.write("a/y/in/five", "text");
        place.write("a/x/six", "text");
        // One goes into another one, which gets another name afterwards.
        place.rename("a", "b/a");
        place.rename("b", "c");
        place.write("a/again", "text");
        let service = place.next();
        assert!(has(&service, "c/a/y/in/five") && has(&service, "c/a/x/three"));
        assert!(!has(&service, "b") && !has(&service, "a/x"));
    }

    #[test]
    fn files_with_several_names_and_attributes_are_followed() {
        let place = Place::new();
        place.write("a/one", "text");
        std::fs::create_dir(place.root().join("b")).unwrap();
        std::fs::hard_link(place.root().join("a/one"), place.root().join("b/two")).unwrap();
        place.first();
        std::fs::write(place.root().join("a/one"), "a longer text").unwrap();
        place.next();
        std::fs::write(place.root().join("b/two"), "an even longer text").unwrap();
        place.next();
        std::fs::hard_link(place.root().join("a/one"), place.root().join("a/three")).unwrap();
        std::fs::remove_file(place.root().join("a/one")).unwrap();
        place.next();
        let file = place.root().join("b/two");
        let mut rights = std::fs::metadata(&file).unwrap().permissions();
        rights.set_readonly(true);
        std::fs::set_permissions(&file, rights.clone()).unwrap();
        place.next();
        #[expect(clippy::permissions_set_readonly_false, reason = "only for Windows")]
        rights.set_readonly(false);
        std::fs::set_permissions(&file, rights).unwrap();
        place.next();
    }

    #[test]
    fn a_position_is_from_before_the_scan() {
        let place = Place::new();
        place.write("a/one", "text");
        let service = place.service();
        service.read_all(&[true]);
        // This happened after the scan, and nobody told the program before it saved.
        place.write("a/two", "text");
        service.save();
        assert!(!has(&service, "a/two"));
        assert!(has(&place.next(), "a/two"));
        // The next time it is saved, the journal is asked first.
        let mut stale = [false];
        service.save_current(&mut stale);
        assert_eq!(stale, [false]);
        assert!(has(&service, "a/two"));
        assert_ne!(service.source(0).position, None);
    }

    #[test]
    fn everything_is_read_when_the_journal_cannot_tell() {
        let place = Place::new();
        place.write("a/one", "text");
        assert_eq!(place.doubt(), Doubt::Old.to_string());
        let expect = |doubt: Doubt| assert_eq!(place.doubt(), doubt.to_string());
        let with = |change: fn(&mut Position), gap: Gap| {
            place.first();
            place.change(|source| change(source.position.as_mut().unwrap()));
            expect(gap.into());
        };
        with(|p| p.volume ^= 1, Gap::OtherDrive);
        with(|p| p.journal ^= 1, Gap::OtherJournal);
        with(|p| p.next = 1, Gap::Dropped);
        with(|p| p.next += 1 << 50, Gap::Dropped);
        place.change(|source| source.position = None);
        expect(Doubt::NoPosition);
        place.first();
        place.change(|source| source.scanned -= LONGEST_TRUST);
        expect(Doubt::Old);
        place.change(|source| source.scanned += 2 * LONGEST_TRUST);
        expect(Doubt::Old);
        place.first();
        assert_eq!(place.doubt(), "");
        place.first();
        std::fs::rename(place.root(), place.0.path().join("old")).unwrap();
        place.write("b/two", "text");
        expect(Doubt::OtherFolder);
        // And then the scan finds what is there now.
        let service = place.service();
        service.load();
        let (stale, _) = service.begin();
        assert_eq!(stale, [true]);
        service.scan(&stale);
        assert!(has(&service, "b/two") && !has(&service, "a"));
    }

    #[test]
    fn only_the_stale_root_is_read_completely() {
        let place = Place::new();
        place.write("one/file", "text");
        place.write("two/file", "text");
        let roots = ["one", "two"].map(|name| place.root().join(name));
        let file = place.0.path().join("index/names.apfi");
        let service = Shared::new(roots.to_vec(), file);
        service.read_all(&[true, true]);
        assert_eq!(service.scanned.load(Ordering::Relaxed), 2);
        std::fs::write(roots[0].join("new"), "text").unwrap();
        std::fs::write(roots[1].join("new"), "text").unwrap();
        let before = service.source(0);
        service.write_index().sources[1].position = None;
        service.read_all(&[false, true]);
        assert_eq!(service.scanned.load(Ordering::Relaxed), 2);
        assert_eq!(service.source(0), before);
        assert_ne!(service.source(1).position, None);
        assert_eq!(service.read_index().len(), 2 + 3);
        assert!(service.catch_up(0).is_ok());
        assert_eq!(service.read_index().len(), 2 + 4);
        service.compact();
        assert_eq!(service.read_index().len(), 2 + 4);
        assert!(service.catch_up(0).is_ok() && service.catch_up(1).is_ok());
    }

    #[test]
    fn a_crash_while_saving_leaves_the_old_file() {
        let place = Place::new();
        place.write("a/one", "text");
        place.first();
        let file = place.0.path().join("index/names.apfi");
        std::fs::write(file.with_extension("part"), "half of a file").unwrap();
        place.write("a/two", "text");
        assert!(has(&place.next(), "a/two"));
        // Damage is noticed, and then everything is read.
        let length = std::fs::metadata(&file).unwrap().len();
        let damaged = std::fs::File::options().write(true).open(&file).unwrap();
        damaged.set_len(length - 9).unwrap();
        drop(damaged);
        let service = place.service();
        service.load();
        assert!(service.read_index().is_empty());
        assert_eq!(service.begin().0, [true]);
    }

    #[test]
    fn changes_are_found_and_the_index_is_saved() {
        let guard = tempfile::tempdir().unwrap();
        let root = guard.path().join("files");
        let file = guard.path().join("index/search.apfi");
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
        assert_eq!(saved.roots(), [root.as_path()]);
        assert!(saved.len() >= 3);

        // The next start does not read everything again.
        drop(service);
        std::fs::write(root.join("sub/delta.txt"), "x").unwrap();
        let service = Service::start(vec![root], file);
        wait("the second start", || service.is_ready());
        let query = Query::parse("delta", 0, 0).unwrap();
        assert_eq!(service.index().search_exact(&query, 10).total, 1);
        assert_eq!(service.scanned(), 0);
    }
}
