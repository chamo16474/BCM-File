// Copyright (c) 2026 Buddhimal Chamod Madagedara. All rights reserved.

//! Several windows use the same files. Each one writes only what was changed in it, onto what
//! the others have written since.

use std::fs::{File, OpenOptions};
use std::os::windows::fs::OpenOptionsExt;
use std::path::Path;
use std::time::{Duration, Instant};

use toml::{Table, Value};

/// Lists in which every entry stands for itself. Of all others, the last version counts.
const LISTS: [&str; 7] = [
    "favorites",
    "recent",
    "saved-searches",
    "search-folders",
    "git-folders",
    "buttons",
    "workspaces",
];

/// Only one program at a time holds it. Windows removes the file at the end, also after a crash.
pub(crate) fn lock_beside(path: &Path) -> std::io::Result<File> {
    const PATIENCE: Duration = Duration::from_secs(5);
    const WRITE_AND_DELETE: u32 = 0x4000_0000 | 0x0001_0000;
    const DELETE_ON_CLOSE: u32 = 0x0400_0000;
    const ACCESS_DENIED: i32 = 5;
    const SHARING_VIOLATION: i32 = 32;
    if let Some(folder) = path.parent() {
        std::fs::create_dir_all(folder)?;
    }
    // Added to the whole name. "x.lock" could be a file of the user, and would be removed.
    let mut name = path.as_os_str().to_owned();
    name.push(".bcm-lock");
    let start = Instant::now();
    loop {
        let opened = OpenOptions::new()
            .write(true)
            .create(true)
            .truncate(false)
            .access_mode(WRITE_AND_DELETE)
            .share_mode(0)
            .custom_flags(DELETE_ON_CLOSE)
            .open(&name);
        match opened {
            // "Access denied" also means that it is just being removed.
            Err(error)
                if matches!(
                    error.raw_os_error(),
                    Some(ACCESS_DENIED | SHARING_VIOLATION)
                ) && start.elapsed() < PATIENCE =>
            {
                std::thread::sleep(Duration::from_millis(10));
            }
            result => return result,
        }
    }
}

/// Makes the changes from `base` to `ours` in `theirs`.
pub(crate) fn merge(base: &Table, ours: &Table, theirs: &Table) -> Table {
    let mut merged = Table::new();
    for key in ours
        .keys()
        .chain(theirs.keys().filter(|key| !ours.contains_key(*key)))
    {
        let (before, mine, other) = (base.get(key), ours.get(key), theirs.get(key));
        let value = if mine == before {
            other.cloned()
        } else if other == before {
            mine.cloned()
        } else {
            match (mine, other) {
                (Some(Value::Table(mine)), Some(Value::Table(other))) => {
                    let none = Table::new();
                    let before = before.and_then(Value::as_table).unwrap_or(&none);
                    Some(Value::Table(merge(before, mine, other)))
                }
                (Some(Value::Array(mine)), Some(Value::Array(other)))
                    if LISTS.contains(&key.as_str()) =>
                {
                    let before = before.and_then(Value::as_array);
                    let before = before.map_or(&[][..], Vec::as_slice);
                    Some(Value::Array(merge_lists(before, mine, other)))
                }
                _ => mine.cloned(),
            }
        };
        if let Some(value) = value {
            merged.insert(key.clone(), value);
        }
    }
    merged
}

fn merge_lists(base: &[Value], ours: &[Value], theirs: &[Value]) -> Vec<Value> {
    let removed = |value: &&Value| base.contains(value) && !theirs.contains(value);
    let added = |value: &&Value| !base.contains(value) && !ours.contains(value);
    let mine = ours.iter().filter(|value| !removed(value));
    mine.chain(theirs.iter().filter(added)).cloned().collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn changes_of_both_sides_are_kept() {
        let table = |text: &str| text.parse::<Table>().unwrap();
        let base = table("a = 1\nb = 1\nfavorites = [1, 2]\ntoolbar = [1]\n[keys]\nx = 1\ny = 1");
        let ours = table("a = 2\nb = 1\nfavorites = [2, 3]\ntoolbar = [2]\n[keys]\nx = 2\ny = 1");
        let theirs =
            table("a = 3\nb = 5\nfavorites = [1, 2, 4]\ntoolbar = [3]\n[keys]\nx = 1\nz = 1");
        let expected =
            table("a = 2\nb = 5\nfavorites = [2, 3, 4]\ntoolbar = [2]\n[keys]\nx = 2\nz = 1");
        assert_eq!(merge(&base, &ours, &theirs), expected);
        assert_eq!(merge(&base, &base, &theirs), theirs);
        assert_eq!(merge(&base, &ours, &base), ours);
    }

    #[test]
    fn a_lock_file_of_somebody_else_stays() {
        let folder = tempfile::tempdir().unwrap();
        let other = folder.path().join("settings.lock");
        std::fs::write(&other, "not ours").unwrap();
        drop(lock_beside(&folder.path().join("settings.toml")).unwrap());
        assert_eq!(std::fs::read_to_string(&other).unwrap(), "not ours");
        assert_eq!(std::fs::read_dir(folder.path()).unwrap().count(), 1);
    }

    #[test]
    fn only_one_holds_the_lock_and_no_file_stays() {
        let folder = tempfile::tempdir().unwrap();
        let path = folder.path().join("settings.toml");
        let count = std::sync::atomic::AtomicU32::new(0);
        std::thread::scope(|scope| {
            for _ in 0..4 {
                scope.spawn(|| {
                    for _ in 0..20 {
                        let lock = lock_beside(&path).unwrap();
                        assert_eq!(count.fetch_add(1, std::sync::atomic::Ordering::SeqCst), 0);
                        std::thread::yield_now();
                        count.fetch_sub(1, std::sync::atomic::Ordering::SeqCst);
                        drop(lock);
                    }
                });
            }
        });
        assert_eq!(std::fs::read_dir(folder.path()).unwrap().count(), 0);
    }
}
