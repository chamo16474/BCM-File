// Copyright (c) 2026 Buddhimal Chamod Madagedara. All rights reserved.

//! Finds files with the same content. Nothing is downloaded, and links are not followed.

use std::collections::HashMap;
use std::fs::File;
use std::io::{self, Read, Seek, SeekFrom};
use std::path::PathBuf;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Mutex, PoisonError};

use bcm_fs::path::open_without_download;
use bcm_fs::walk::{self, Work};

use crate::Control;
use crate::hash::feed;
use crate::win::Item;

const THREADS: usize = 4;
/// Read from both ends first. Most different files differ there.
const ENDS: u64 = 16 * 1024;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Same {
    pub path: PathBuf,
    pub modified: i64,
}

/// Files with the same content, the oldest first.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Group {
    pub size: u64,
    pub files: Vec<Same>,
}

impl Group {
    /// Bytes that become free when only one file stays.
    pub fn wasted(&self) -> u64 {
        self.size * (self.files.len() as u64 - 1)
    }
}

#[derive(Debug, Default)]
pub struct Found {
    /// The largest waste first.
    pub groups: Vec<Group>,
    pub looked_at: u64,
    /// Files and folders that could not be read.
    pub unread: u64,
}

type Key = [u8; 32];

/// Hashes files on several threads and returns those that share a hash with another one.
fn split_by<F>(
    groups: Vec<Vec<Same>>,
    control: &Control,
    unread: &AtomicUsize,
    hash: F,
) -> Vec<Vec<Same>>
where
    F: Fn(&Same) -> io::Result<Option<Key>> + Sync,
{
    let files: Vec<(usize, Same)> = groups
        .into_iter()
        .enumerate()
        .flat_map(|(group, files)| files.into_iter().map(move |file| (group, file)))
        .collect();
    let next = AtomicUsize::new(0);
    let sorted: Mutex<HashMap<(usize, Key), Vec<Same>>> = Mutex::default();
    std::thread::scope(|scope| {
        for _ in 0..THREADS {
            scope.spawn(|| {
                while !control.is_cancelled() {
                    let Some((group, file)) = files.get(next.fetch_add(1, Ordering::Relaxed))
                    else {
                        return;
                    };
                    match hash(file) {
                        Ok(Some(key)) => {
                            let mut sorted = sorted.lock().unwrap_or_else(PoisonError::into_inner);
                            sorted.entry((*group, key)).or_default().push(file.clone());
                        }
                        Ok(None) => return,
                        Err(_) => drop(unread.fetch_add(1, Ordering::Relaxed)),
                    }
                }
            });
        }
    });
    let sorted = sorted.into_inner().unwrap_or_else(PoisonError::into_inner);
    sorted
        .into_values()
        .filter(|files| files.len() > 1)
        .collect()
}

/// `None` if it was cancelled.
pub fn find(folders: &[PathBuf], smallest: u64, control: &Control) -> Option<Found> {
    let sizes: Mutex<HashMap<u64, Vec<Same>>> = Mutex::default();
    let unread = AtomicUsize::new(0);
    let count = AtomicUsize::new(0);
    // A folder inside another chosen one would be read twice.
    let mut roots = folders.to_vec();
    roots.sort();
    roots.dedup_by(|inner, outer| inner.starts_with(outer));
    let stop = || control.is_cancelled();
    Work::new(roots).run(THREADS, stop, |folder: PathBuf| {
        let Ok(entries) = walk::read(&folder) else {
            unread.fetch_add(1, Ordering::Relaxed);
            return Vec::new();
        };
        let mut more = Vec::new();
        let mut files = Vec::new();
        for entry in entries.iter().filter(|entry| !entry.is_link()) {
            let path = folder.join(&entry.name);
            if entry.is_dir() {
                more.push(path);
            } else if entry.size >= smallest.max(1) && !entry.is_online_only() {
                let modified = entry.modified;
                files.push((entry.size, Same { path, modified }));
            }
        }
        count.fetch_add(files.len(), Ordering::Relaxed);
        let mut sizes = sizes.lock().unwrap_or_else(PoisonError::into_inner);
        for (size, file) in files {
            sizes.entry(size).or_default().push(file);
        }
        more
    });
    let sizes = sizes.into_inner().unwrap_or_else(PoisonError::into_inner);
    let candidates: Vec<_> = sizes
        .into_values()
        .filter(|files| files.len() > 1)
        .collect();
    let candidates = split_by(candidates, control, &unread, |file| ends(file).map(Some));
    let same = split_by(candidates, control, &unread, |file| {
        let mut hasher = blake3::Hasher::new();
        let mut from = open_without_download(&file.path)?;
        let done = feed(&mut from, control, |bytes| {
            hasher.update(bytes);
            Ok(())
        })?;
        Ok(done.map(|()| *hasher.finalize().as_bytes()))
    });
    if control.is_cancelled() {
        return None;
    }
    let mut groups: Vec<Group> = same.into_iter().filter_map(without_hard_links).collect();
    groups.sort_by(|a, b| {
        let paths = || a.files[0].path.cmp(&b.files[0].path);
        b.wasted().cmp(&a.wasted()).then_with(paths)
    });
    Some(Found {
        groups,
        looked_at: count.into_inner() as u64,
        unread: unread.into_inner() as u64,
    })
}

fn ends(file: &Same) -> io::Result<Key> {
    let mut from: File = open_without_download(&file.path)?;
    let mut data = Vec::with_capacity(2 * ENDS as usize);
    (&mut from).take(ENDS).read_to_end(&mut data)?;
    let length = from.metadata()?.len();
    if length > ENDS {
        from.seek(SeekFrom::Start(length.saturating_sub(ENDS).max(ENDS)))?;
        from.take(ENDS).read_to_end(&mut data)?;
    }
    Ok(*blake3::hash(&data).as_bytes())
}

/// Two names of one file waste no space. Deleting one would free nothing.
fn without_hard_links(files: Vec<Same>) -> Option<Group> {
    let mut items: Vec<Item> = Vec::new();
    let mut size = 0;
    let mut kept = Vec::new();
    for file in files {
        let item = Item::look(&file.path).ok()?;
        if items
            .iter()
            .any(|known| known.identity.is_same_item(&item.identity))
        {
            continue;
        }
        size = item.identity.size;
        items.push(item);
        kept.push(file);
    }
    kept.sort_by(|a, b| (a.modified, &a.path).cmp(&(b.modified, &b.path)));
    (kept.len() > 1).then_some(Group { size, files: kept })
}

#[cfg(test)]
mod tests {
    use std::fs;

    use super::*;

    #[test]
    fn only_files_with_the_same_content_are_found() {
        let folder = tempfile::tempdir().unwrap();
        let root = folder.path();
        fs::create_dir_all(root.join("a/b")).unwrap();
        let big = vec![7_u8; 100_000];
        // Same size and same ends, but different in the middle.
        let mut other = big.clone();
        other[50_000] = 8;
        for (name, data) in [
            ("one", &big[..]),
            ("a/two", &big),
            ("a/b/three", &other),
            ("x", b"tiny"),
            ("a/y", b"tiny"),
            ("empty", b""),
            ("a/empty", b""),
        ] {
            fs::write(root.join(name), data).unwrap();
        }
        fs::hard_link(root.join("one"), root.join("link")).unwrap();
        let none = Control::default();
        let names = |smallest| -> Vec<Vec<String>> {
            // The second folder is inside the first one.
            let found = find(&[root.into(), root.join("a")], smallest, &none).unwrap();
            assert_eq!(found.unread, 0);
            let name = |file: &Same| {
                let name = file.path.file_name().unwrap().to_str().unwrap();
                if name == "link" {
                    "one".to_owned()
                } else {
                    name.to_owned()
                }
            };
            let sorted = |group: &Group| {
                let mut names: Vec<String> = group.files.iter().map(name).collect();
                names.sort();
                names
            };
            found.groups.iter().map(sorted).collect()
        };
        assert_eq!(names(0), [["one", "two"], ["x", "y"]]);
        assert_eq!(names(1000), [["one", "two"]]);
        none.cancel();
        assert!(find(&[root.into()], 0, &none).is_none());
    }
}
