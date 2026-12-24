// Copyright (c) 2026 Buddhimal Chamod Madagedara. All rights reserved.

//! Searches inside files, and walks folders that are not in the index, such as shares.

use std::io::{self, Read};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Mutex, PoisonError};
use std::time::Duration;

use bcm_fs::entry::Entry;
use bcm_fs::listing::{Cancel, list};
use bcm_fs::path::open_without_download;
use regex::bytes::Regex;

use crate::index::{Found, Index};
use crate::query::Query;

/// Larger files are skipped. They are rarely text, and would need much memory.
const LARGEST: u64 = 64 << 20;
const THREADS: usize = 4;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Line {
    /// Counted from one.
    pub number: usize,
    pub text: String,
}

/// The first line that matches. `None` also for files that are not text.
pub fn first_match(path: &Path, pattern: &Regex) -> io::Result<Option<Line>> {
    let file = open_without_download(path)?;
    let mut bytes = Vec::new();
    file.take(LARGEST).read_to_end(&mut bytes)?;
    let Some(text) = text_of(bytes) else {
        return Ok(None);
    };
    Ok(pattern.find(&text).map(|found| {
        let start = memchr::memrchr(b'\n', &text[..found.start()]).map_or(0, |at| at + 1);
        let end = memchr::memchr(b'\n', &text[start..]).map_or(text.len(), |at| start + at);
        let number = memchr::memchr_iter(b'\n', &text[..start]).count() + 1;
        // A line can be as long as the file. Shows the part with the match.
        let from = start.max(found.start().saturating_sub(60));
        let part = &text[from..end.max(from).min(from + 240)];
        let text = String::from_utf8_lossy(part).trim().to_owned();
        Line { number, text }
    }))
}

/// The start of a text file. `None` if it is not text.
pub fn read_text(path: &Path, most: u64) -> io::Result<Option<String>> {
    let mut bytes = Vec::new();
    open_without_download(path)?
        .take(most)
        .read_to_end(&mut bytes)?;
    let text = text_of(bytes).map(|text| String::from_utf8_lossy(&text).into_owned());
    // Some programs put a mark at the start of UTF-8 files.
    Ok(text.map(|text| text.trim_start_matches('\u{feff}').to_owned()))
}

/// UTF-8, or UTF-16 with its mark at the start. `None` if it looks like binary data.
fn text_of(bytes: Vec<u8>) -> Option<Vec<u8>> {
    let units = |swap: bool| -> Vec<u8> {
        let units = bytes[2..].as_chunks::<2>().0.iter().map(|pair| match swap {
            true => u16::from_be_bytes(*pair),
            false => u16::from_le_bytes(*pair),
        });
        char::decode_utf16(units)
            .map(|c| c.unwrap_or(char::REPLACEMENT_CHARACTER))
            .collect::<String>()
            .into_bytes()
    };
    match bytes.get(..2) {
        Some([0xFF, 0xFE]) => Some(units(false)),
        Some([0xFE, 0xFF]) => Some(units(true)),
        _ => {
            let start = &bytes[..bytes.len().min(8192)];
            memchr::memchr(0, start).is_none().then_some(bytes)
        }
    }
}

/// Reading an online-only file would download it.
fn can_read(entry: &Entry) -> bool {
    !entry.is_dir() && !entry.is_online_only() && entry.size > 0 && entry.size <= LARGEST
}

/// Looks into the given files with a few threads. `on_match` runs on these threads.
pub fn search_files(
    files: &[Found],
    pattern: &Regex,
    cancel: &Cancel,
    on_match: impl Fn(&Found, Line) + Sync,
) {
    let next = AtomicUsize::new(0);
    std::thread::scope(|scope| {
        for _ in 0..THREADS.min(files.len()) {
            scope.spawn(|| {
                while let Some(file) = files.get(next.fetch_add(1, Ordering::Relaxed)) {
                    if cancel.is_cancelled() {
                        return;
                    }
                    if can_read(&file.entry)
                        && let Ok(Some(line)) = first_match(&file.path, pattern)
                    {
                        on_match(file, line);
                    }
                }
            });
        }
    });
}

/// The folders that wait, and how many are being read at the moment.
pub(crate) struct Work<T>(Mutex<(Vec<T>, usize)>);

impl<T> Work<T> {
    pub fn new(first: Vec<T>) -> Self {
        Self(Mutex::new((first, 0)))
    }

    /// Runs `read` for every folder and for all folders that it returns, on several threads.
    pub fn run(&self, threads: usize, stop: &Cancel, read: impl Fn(T) -> Vec<T> + Sync)
    where
        T: Send,
    {
        let lock = || self.0.lock().unwrap_or_else(PoisonError::into_inner);
        std::thread::scope(|scope| {
            for _ in 0..threads {
                scope.spawn(|| {
                    while !stop.is_cancelled() {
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

/// Searches below a folder without the index. Works everywhere, also on a share. `on_found`
/// is called for every folder with matches, from several threads. Links are not followed.
pub fn walk(
    folder: &Path,
    query: &Query,
    cancel: &Cancel,
    on_found: impl Fn(Vec<(Found, Option<Line>)>) + Sync,
) {
    let read = |folder: PathBuf| {
        let mut entries = Vec::new();
        // A folder that cannot be read is left out, as Explorer does.
        let _ = list(&folder, cancel, |batch| entries.extend(batch));
        let mut index = Index::default();
        let root = index.add_root(&folder);
        let mut folders = Vec::new();
        for entry in &entries {
            index.add(root, entry);
            if entry.is_dir() && !entry.is_link() {
                folders.push(folder.join(&entry.name));
            }
        }
        let mut found = Vec::new();
        for hit in index.search_exact(query, entries.len().max(1)).best {
            let Some(item) = index.found(hit.id.0) else {
                continue;
            };
            let line = match &query.content {
                None => None,
                Some(_) if cancel.is_cancelled() || !can_read(&item.entry) => continue,
                Some(pattern) => match first_match(&item.path, pattern) {
                    Ok(Some(line)) => Some(line),
                    _ => continue,
                },
            };
            found.push((item, line));
        }
        if !found.is_empty() && !cancel.is_cancelled() {
            on_found(found);
        }
        folders
    };
    Work::new(vec![folder.to_owned()]).run(THREADS, cancel, read);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn walks_folders_and_reads_text_in_both_encodings() {
        let folder = tempfile::tempdir().unwrap();
        let root = folder.path();
        std::fs::create_dir_all(root.join("a/b")).unwrap();
        std::fs::write(root.join("a/one.txt"), "first\nthe Needle is here\n").unwrap();
        let wide: Vec<u8> = "\u{feff}x\nneedle සිංහල"
            .encode_utf16()
            .flat_map(u16::to_le_bytes)
            .collect();
        std::fs::write(root.join("a/b/two.txt"), wide).unwrap();
        std::fs::write(root.join("a/b/three.bin"), b"\0\0needle").unwrap();
        std::fs::write(root.join("a/b/four.txt"), "nothing").unwrap();
        let search = |text: &str, cancel: &Cancel| {
            let query = Query::parse(text, 0, 0).unwrap();
            let all = Mutex::new(Vec::new());
            walk(root, &query, cancel, |found| {
                let found = found.into_iter().map(|(found, line)| {
                    let name = found.entry.name.to_string_lossy().into_owned();
                    (name, line.map(|line| (line.number, line.text)))
                });
                all.lock().unwrap().extend(found);
            });
            let mut all = all.into_inner().unwrap();
            all.sort();
            all
        };
        let line = |number, text: &str| Some((number, text.to_owned()));
        assert_eq!(
            search("content:needle", &Cancel::default()),
            [
                ("one.txt".to_owned(), line(2, "the Needle is here")),
                ("two.txt".to_owned(), line(2, "needle සිංහල")),
            ]
        );
        assert_eq!(search("*.txt", &Cancel::default()).len(), 3);
        assert_eq!(search("b kind:folder", &Cancel::default()).len(), 1);
        let cancelled = Cancel::default();
        cancelled.cancel();
        assert_eq!(search("*.txt", &cancelled), []);
    }
}
