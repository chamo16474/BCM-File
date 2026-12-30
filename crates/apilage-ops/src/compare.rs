// Copyright (c) 2026 Buddhimal Chamod Madagedara. MIT License.

//! Compares two folders with everything in them, and makes them the same.

use std::collections::{BTreeMap, HashMap};
use std::io;
use std::path::{Path, PathBuf};
use std::sync::{Mutex, PoisonError};

use apilage_fs::arrange::is_from_here;
use apilage_fs::entry::Entry;
use apilage_fs::path::open_without_download;
use apilage_fs::walk::{self, Work};

use crate::engine::{self, Choice, Details, Kind, Operation, Options, Problem, Report};
use crate::hash::feed;
use crate::{Change, Control};

const THREADS: usize = 4;
/// FAT drives store times in steps of two seconds.
const SAME_TIME: i64 = 2 * 10_000_000;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum State {
    Same,
    OnlyLeft,
    OnlyRight,
    NewerLeft,
    NewerRight,
    /// Changed at the same time, but not the same.
    Different,
    /// A file on one side and a folder on the other, or something that cannot be read.
    Blocked,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Row {
    /// Below both folders.
    pub path: PathBuf,
    pub folder: bool,
    pub state: State,
    pub left: Option<Details>,
    pub right: Option<Details>,
}

fn details(entry: &Entry) -> Details {
    Details {
        size: entry.size,
        modified: entry.modified,
    }
}

fn same_bytes(left: &Path, right: &Path, control: &Control) -> io::Result<bool> {
    let hash = |path: &Path| {
        let mut hasher = blake3::Hasher::new();
        feed(&mut open_without_download(path)?, control, |bytes| {
            hasher.update(bytes);
            Ok(())
        })?;
        Ok::<_, io::Error>(hasher.finalize())
    };
    Ok(hash(left)? == hash(right)?)
}

/// Compares sizes and times, and with `contents` also every byte of files that look the same.
/// Folders on one side only are one row. `None` if it was cancelled.
pub fn compare(left: &Path, right: &Path, contents: bool, control: &Control) -> Option<Vec<Row>> {
    let rows = Mutex::new(Vec::new());
    let stop = || control.is_cancelled();
    Work::new(vec![PathBuf::new()]).run(THREADS, stop, |inner: PathBuf| {
        let (from, to) = (left.join(&inner), right.join(&inner));
        let (Ok(from_entries), Ok(to_entries)) = (walk::read(&from), walk::read(&to)) else {
            let mut rows = rows.lock().unwrap_or_else(PoisonError::into_inner);
            rows.push(Row {
                path: inner,
                folder: true,
                state: State::Blocked,
                left: None,
                right: None,
            });
            return Vec::new();
        };
        // Windows does not tell capital letters apart.
        let key = |entry: &Entry| entry.name.to_string_lossy().to_lowercase();
        let mut pairs: BTreeMap<String, (Option<Entry>, Option<Entry>)> = BTreeMap::new();
        let own = |entry: &Entry| is_from_here(&entry.name.to_string_lossy());
        for entry in from_entries.into_iter().filter(|entry| !own(entry)) {
            let name = key(&entry);
            pairs.entry(name).or_default().0 = Some(entry);
        }
        for entry in to_entries.into_iter().filter(|entry| !own(entry)) {
            let name = key(&entry);
            pairs.entry(name).or_default().1 = Some(entry);
        }
        let mut more = Vec::new();
        let mut found = Vec::new();
        for (from_entry, to_entry) in pairs.into_values() {
            let Some(any) = from_entry.as_ref().or(to_entry.as_ref()) else {
                continue;
            };
            let path = inner.join(&any.name);
            let state = match (&from_entry, &to_entry) {
                (Some(a), Some(b)) if a.is_link() || b.is_link() || a.is_dir() != b.is_dir() => {
                    State::Blocked
                }
                (Some(a), Some(_)) if a.is_dir() => {
                    more.push(path);
                    continue;
                }
                (Some(a), Some(b)) => {
                    let later = a.modified - b.modified;
                    let look = || same_bytes(&left.join(&path), &right.join(&path), control);
                    if later.abs() > SAME_TIME {
                        if later > 0 {
                            State::NewerLeft
                        } else {
                            State::NewerRight
                        }
                    } else if a.size != b.size {
                        State::Different
                    } else if contents {
                        match look() {
                            Ok(true) => State::Same,
                            Ok(false) => State::Different,
                            Err(_) => State::Blocked,
                        }
                    } else {
                        State::Same
                    }
                }
                (Some(_), None) => State::OnlyLeft,
                _ => State::OnlyRight,
            };
            found.push(Row {
                path,
                folder: any.is_dir(),
                state,
                left: from_entry.as_ref().map(details),
                right: to_entry.as_ref().map(details),
            });
        }
        rows.lock()
            .unwrap_or_else(PoisonError::into_inner)
            .append(&mut found);
        more
    });
    if control.is_cancelled() {
        return None;
    }
    let mut rows = rows.into_inner().unwrap_or_else(PoisonError::into_inner);
    rows.sort_by(|a, b| a.path.cmp(&b.path));
    Some(rows)
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Mode {
    /// Copies what is new or newer to the other side, in both directions. Deletes nothing.
    Both,
    /// Copies what is new or newer from left to right. Deletes nothing.
    ToRight,
    /// Makes the right side equal to the left one, and removes what is only on the right.
    Mirror,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Do {
    CopyToRight,
    CopyToLeft,
    /// Removes it from the right side, to the Recycle Bin.
    Remove,
}

/// What to do for a row. `None` if it stays, also because only the user can decide.
pub fn action(row: &Row, mode: Mode) -> Option<Do> {
    match (row.state, mode) {
        (State::Same | State::Blocked, _) => None,
        (State::OnlyLeft | State::NewerLeft, _) => Some(Do::CopyToRight),
        (State::OnlyRight, Mode::Mirror) => Some(Do::Remove),
        (State::NewerRight | State::Different, Mode::Mirror) => Some(Do::CopyToRight),
        (State::OnlyRight | State::NewerRight, Mode::Both) => Some(Do::CopyToLeft),
        (State::OnlyRight | State::NewerRight | State::Different, _) => None,
    }
}

/// Copies the given rows with the same safety as every other copy: through a temporary name and
/// with a journal. A file that changed after the comparison is left alone and reported.
pub fn copy(
    rows: &[(Row, Do)],
    left: &Path,
    right: &Path,
    journals: &Path,
    control: &Control,
) -> io::Result<Report> {
    let mut groups: BTreeMap<(bool, PathBuf), Vec<&Row>> = BTreeMap::new();
    for (row, what) in rows.iter().filter(|(_, what)| *what != Do::Remove) {
        let parent = row.path.parent().unwrap_or(Path::new("")).to_owned();
        let to_right = *what == Do::CopyToRight;
        groups.entry((to_right, parent)).or_default().push(row);
    }
    let mut all = Report::default();
    for ((to_right, parent), rows) in groups {
        let (from, to) = if to_right {
            (left, right)
        } else {
            (right, left)
        };
        let sources = rows.iter().map(|row| from.join(&row.path)).collect();
        let target = to.join(&parent);
        // What was seen in the target. Anything else means that it changed since.
        let known: HashMap<PathBuf, Option<Details>> = rows
            .iter()
            .map(|row| {
                (
                    from.join(&row.path),
                    if to_right { row.right } else { row.left },
                )
            })
            .collect();
        let operation = Operation::new(Kind::Copy, sources, target);
        let mut ask = |conflict: &engine::Conflict| {
            let seen = known.get(conflict.source).copied().flatten();
            if conflict.can_replace && seen == Some(conflict.existing_details) {
                Choice::Replace
            } else {
                Choice::Skip
            }
        };
        let report = engine::run(&operation, journals, control, &mut ask, &Options::default())?;
        all.changes.extend(report.changes);
        all.failed.extend(report.failed);
        all.warnings.extend(report.warnings);
        all.failed
            .extend(report.skipped.into_iter().map(|path| Problem {
                path,
                message: "the other side changed meanwhile".into(),
                denied: false,
            }));
        if report.cancelled {
            all.cancelled = true;
            break;
        }
    }
    Ok(all)
}

/// The number of files that a report has copied.
pub fn copied(report: &Report) -> usize {
    let is_file = |change: &&Change| matches!(change, Change::Created(_));
    report.changes.iter().filter(is_file).count()
}

#[cfg(test)]
mod tests {
    use std::fs::{self, File};
    use std::time::{Duration, SystemTime};

    use super::*;

    struct Pair(tempfile::TempDir);

    impl Pair {
        fn new() -> Self {
            let pair = Self(tempfile::tempdir().unwrap());
            for (side, name, text, age) in [
                ("left", "same.txt", "same", 100),
                ("right", "same.txt", "same", 100),
                ("left", "sub/newer.txt", "left is newer", 10),
                ("right", "sub/newer.txt", "old", 100),
                ("left", "sub/older.txt", "old", 100),
                ("right", "sub/older.txt", "right is newer", 10),
                ("left", "new/deep/a.txt", "a", 50),
                ("right", "extra.txt", "extra", 50),
                ("left", "odd.txt", "one", 100),
                ("right", "odd.txt", "two", 100),
                ("left", "mixed", "a file", 10),
                ("right", "mixed/inside.txt", "a folder", 10),
            ] {
                pair.write(side, name, text, age);
            }
            pair
        }

        fn at(&self, path: &str) -> PathBuf {
            path.split('/')
                .fold(self.0.path().to_owned(), |all, part| all.join(part))
        }

        fn write(&self, side: &str, name: &str, text: &str, age: u64) {
            let path = self.at(&format!("{side}/{name}"));
            fs::create_dir_all(path.parent().unwrap()).unwrap();
            fs::write(&path, text).unwrap();
            // One fixed point in time, so that both sides get the same one.
            let base = SystemTime::UNIX_EPOCH + Duration::from_secs(1_700_000_000);
            let file = File::options().write(true).open(&path).unwrap();
            file.set_modified(base - Duration::from_secs(age * 1000))
                .unwrap();
        }

        fn rows(&self, contents: bool) -> Vec<Row> {
            let none = Control::default();
            compare(&self.at("left"), &self.at("right"), contents, &none).unwrap()
        }

        fn sync(&self, mode: Mode) -> Report {
            let rows = self.rows(true).into_iter();
            let rows: Vec<_> = rows
                .filter_map(|row| action(&row, mode).map(|a| (row, a)))
                .collect();
            let journals = self.at("journal");
            copy(
                &rows,
                &self.at("left"),
                &self.at("right"),
                &journals,
                &Control::default(),
            )
            .unwrap()
        }

        fn read(&self, path: &str) -> String {
            fs::read_to_string(self.at(path)).unwrap()
        }
    }

    #[test]
    fn every_difference_is_found() {
        let pair = Pair::new();
        let states = |contents| -> Vec<(String, State)> {
            let rows = pair.rows(contents).into_iter();
            rows.map(|row| (row.path.to_str().unwrap().replace('\\', "/"), row.state))
                .collect()
        };
        let mut expected = vec![
            ("extra.txt", State::OnlyRight),
            ("mixed", State::Blocked),
            ("new", State::OnlyLeft),
            ("odd.txt", State::Same),
            ("same.txt", State::Same),
            ("sub/newer.txt", State::NewerLeft),
            ("sub/older.txt", State::NewerRight),
        ];
        let owned = |list: &[(&str, State)]| -> Vec<(String, State)> {
            list.iter()
                .map(|(path, state)| ((*path).to_owned(), *state))
                .collect()
        };
        assert_eq!(states(false), owned(&expected));
        // Same size and time, but another content.
        expected[3].1 = State::Different;
        assert_eq!(states(true), owned(&expected));
    }

    #[test]
    fn both_sides_get_the_newer_files() {
        let pair = Pair::new();
        let report = pair.sync(Mode::Both);
        assert_eq!((copied(&report), report.failed.len()), (4, 0), "{report:?}");
        assert_eq!(pair.read("right/sub/newer.txt"), "left is newer");
        assert_eq!(pair.read("left/sub/older.txt"), "right is newer");
        assert_eq!(pair.read("right/new/deep/a.txt"), "a");
        assert_eq!(pair.read("left/extra.txt"), "extra");
        // Undecided ones stay.
        assert_eq!(
            (pair.read("left/odd.txt"), pair.read("right/odd.txt")),
            ("one".into(), "two".into())
        );
        assert!(pair.sync(Mode::Both).changes.is_empty());
    }

    #[test]
    fn a_mirror_follows_the_left_side_and_lists_what_to_remove() {
        let pair = Pair::new();
        let removed: Vec<PathBuf> = pair
            .rows(true)
            .into_iter()
            .filter(|row| action(row, Mode::Mirror) == Some(Do::Remove))
            .map(|row| row.path)
            .collect();
        assert_eq!(removed, [PathBuf::from("extra.txt")]);
        pair.sync(Mode::Mirror);
        assert_eq!(pair.read("right/sub/older.txt"), "old");
        assert_eq!(pair.read("right/odd.txt"), "one");
        assert_eq!(pair.read("right/extra.txt"), "extra");
    }

    #[test]
    fn a_file_that_changed_after_the_comparison_is_left_alone() {
        let pair = Pair::new();
        let rows = pair.rows(false).into_iter();
        let rows: Vec<_> = rows
            .filter_map(|row| action(&row, Mode::ToRight).map(|a| (row, a)))
            .collect();
        pair.write("right", "sub/newer.txt", "written meanwhile", 1);
        let (left, right) = (pair.at("left"), pair.at("right"));
        let none = Control::default();
        let report = copy(&rows, &left, &right, &pair.at("journal"), &none).unwrap();
        assert_eq!(report.failed.len(), 1);
        assert_eq!(pair.read("right/sub/newer.txt"), "written meanwhile");
    }
}
