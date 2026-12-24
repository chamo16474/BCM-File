// Copyright (c) 2026 Buddhimal Chamod Madagedara. All rights reserved.

//! Goes through many folders on several threads.

use std::ffi::OsString;
use std::path::{Path, PathBuf};
use std::sync::{Mutex, PoisonError};
use std::time::Duration;

use windows::Win32::Storage::FileSystem::FILE_ATTRIBUTE_HIDDEN;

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

/// The files of a folder and of everything below it, named relative to the folder. Links are
/// not followed, and folders that cannot be read are left out. Files in hidden folders count
/// as hidden. Returns whether these were all: it stops after `most` files.
pub fn files_below(
    root: &Path,
    most: usize,
    cancel: &Cancel,
    mut found: impl FnMut(Vec<Entry>),
) -> Result<bool, ListError> {
    let mut folders: Vec<(PathBuf, bool)> = vec![(PathBuf::new(), false)];
    let mut left = most;
    while let Some((folder, hidden)) = folders.pop() {
        let mut more = Vec::new();
        let result = list(&root.join(&folder), cancel, |batch| {
            let mut files = Vec::new();
            for mut entry in batch {
                let name = match folder.as_os_str().is_empty() {
                    true => PathBuf::from(&entry.name),
                    false => folder.join(&entry.name),
                };
                if entry.is_dir() {
                    if !entry.is_link() {
                        more.push((name, hidden || entry.is_hidden()));
                    }
                } else if files.len() < left {
                    if hidden {
                        entry.attributes |= FILE_ATTRIBUTE_HIDDEN.0;
                    }
                    entry.name = OsString::from(name);
                    files.push(entry);
                } else {
                    left = 0;
                    break;
                }
            }
            left = left.saturating_sub(files.len());
            found(files);
        });
        match result {
            Err(ListError::Cancelled) => return Err(ListError::Cancelled),
            Err(error) if folder.as_os_str().is_empty() => return Err(error),
            _ => {}
        }
        if left == 0 {
            return Ok(false);
        }
        // The first folder is read next.
        folders.extend(more.into_iter().rev());
    }
    Ok(true)
}

/// All entries of a folder at once.
pub fn read(folder: &Path) -> Result<Vec<Entry>, ListError> {
    read_until(folder, &Cancel::default())
}

/// All entries of a folder at once, unless it is cancelled.
pub fn read_until(folder: &Path, cancel: &Cancel) -> Result<Vec<Entry>, ListError> {
    let mut entries = Vec::new();
    list(folder, cancel, |batch| entries.extend(batch))?;
    Ok(entries)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn files_below_have_relative_names() {
        let folder = tempfile::tempdir().unwrap();
        for name in ["a.txt", "one/b.txt", "one/two/c.txt", "three/d.txt"] {
            let path = folder.path().join(name);
            std::fs::create_dir_all(path.parent().unwrap()).unwrap();
            std::fs::write(path, name).unwrap();
        }
        let read = |most| {
            let mut names = Vec::new();
            let all = files_below(folder.path(), most, &Cancel::default(), |batch| {
                names.extend(batch.into_iter().map(|e| e.name.into_string().unwrap()));
            });
            names.sort();
            (all.unwrap(), names)
        };
        let all = ["a.txt", r"one\b.txt", r"one\two\c.txt", r"three\d.txt"];
        assert_eq!(read(100), (true, all.map(str::to_owned).to_vec()));
        let (complete, some) = read(2);
        assert_eq!((complete, some.len()), (false, 2));
        let cancel = Cancel::default();
        cancel.cancel();
        assert!(files_below(folder.path(), 9, &cancel, |_| {}).is_err());
        assert!(files_below(&folder.path().join("no"), 9, &Cancel::default(), |_| {}).is_err());
    }
}
