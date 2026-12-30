// Copyright (c) 2026 Buddhimal Chamod Madagedara. MIT License.

//! Filters and sorts a listing. Returns positions, so entries are never copied.

use std::cmp::Ordering;
use std::ffi::OsStr;

use apilage_core::old_name;

use crate::entry::Entry;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Key {
    #[default]
    Name,
    Modified,
    Type,
    Size,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Arrangement {
    pub key: Key,
    pub descending: bool,
    /// Orders items that are equal so far, one key after the other. `true` is descending.
    pub then: Vec<(Key, bool)>,
    pub show_hidden: bool,
    /// Case-insensitive part of the name. Empty shows everything.
    pub filter: String,
}

struct Row {
    index: u32,
    dir: bool,
    /// Range of the sort key in the shared key buffer.
    key: (usize, usize),
}

/// Folders always come first. Equal items are ordered by name.
pub fn arrange(entries: &[Entry], how: &Arrangement) -> Vec<u32> {
    let filter = how.filter.to_lowercase();
    // One buffer for all keys: far faster than one allocation per name.
    let mut keys = Vec::with_capacity(entries.len() * 24);
    let mut rows = Vec::with_capacity(entries.len());
    let by_type = how.key == Key::Type || how.then.iter().any(|(key, _)| *key == Key::Type);
    for (index, entry) in (0u32..).zip(entries) {
        let name = lower(&entry.name);
        if (entry.is_hidden() || is_unfinished(&name)) && !how.show_hidden {
            continue;
        }
        if !name.contains(&filter) {
            continue;
        }
        let start = keys.len();
        if by_type {
            keys.extend(entry.extension().map(lower).unwrap_or_default().bytes());
            // Ends the type, and sorts below every character of a longer one.
            keys.push(0);
        }
        let name_start = keys.len();
        natural_key(&name, &mut keys);
        rows.push((
            Row {
                index,
                dir: entry.is_dir(),
                key: (name_start, keys.len()),
            },
            start,
        ));
    }
    let key = |(from, to): (usize, usize)| &keys[from..to];
    rows.sort_unstable_by(|(a, a_type), (b, b_type)| {
        let (x, y) = (&entries[a.index as usize], &entries[b.index as usize]);
        let by = |wanted: Key, descending: bool| {
            let order = match wanted {
                Key::Name => key(a.key).cmp(key(b.key)),
                Key::Modified => x.modified.cmp(&y.modified),
                Key::Type => key((*a_type, a.key.0)).cmp(key((*b_type, b.key.0))),
                Key::Size => x.size.cmp(&y.size),
            };
            if descending { order.reverse() } else { order }
        };
        b.dir
            .cmp(&a.dir)
            .then_with(|| by(how.key, how.descending))
            .then_with(|| {
                let next = how
                    .then
                    .iter()
                    .map(|(key, descending)| by(*key, *descending));
                next.fold(Ordering::Equal, Ordering::then)
            })
            .then_with(|| key(a.key).cmp(key(b.key)))
            .then_with(|| x.name.cmp(&y.name))
    });
    rows.into_iter().map(|(row, _)| row.index).collect()
}

/// A file that is only there while this program works.
pub fn is_from_here(name: &str) -> bool {
    name.starts_with(".apilage-") || name.starts_with(old_name::PART)
}

/// A file that this program is still writing. The name can be relative to a folder above it.
pub fn is_unfinished(name: &str) -> bool {
    let name = name.rsplit('\\').next().unwrap_or(name);
    is_from_here(name) && name.contains(".part")
}

fn lower(text: &OsStr) -> String {
    let mut text = text.to_string_lossy().into_owned();
    if text.is_ascii() {
        text.make_ascii_lowercase();
        text
    } else {
        text.to_lowercase()
    }
}

/// Appends bytes that compare in natural order, so "file 2" comes before "file 10". Every
/// number becomes "0", its digit count without leading zeros, and its digits.
fn natural_key(text: &str, out: &mut Vec<u8>) {
    let mut rest = text.as_bytes();
    while let Some(&byte) = rest.first() {
        if byte.is_ascii_digit() {
            let digits = rest.iter().take_while(|b| b.is_ascii_digit()).count();
            let zeros = rest[..digits].iter().take_while(|b| **b == b'0').count();
            // Windows names have at most 255 characters, so the count fits.
            out.extend([b'0', u8::try_from(digits - zeros).unwrap_or(u8::MAX)]);
            out.extend(&rest[zeros..digits]);
            rest = &rest[digits..];
        } else {
            out.push(byte);
            rest = &rest[1..];
        }
    }
}

#[cfg(test)]
mod tests {
    use windows::Win32::Storage::FileSystem::{FILE_ATTRIBUTE_DIRECTORY, FILE_ATTRIBUTE_HIDDEN};

    use super::*;

    fn entry(name: &str, attributes: u32, size: u64, modified: i64) -> Entry {
        Entry {
            name: name.into(),
            attributes,
            reparse_tag: 0,
            size,
            modified,
            created: 0,
        }
    }

    fn names(how: &Arrangement) -> Vec<String> {
        let entries = [
            entry("file 10.txt", 0, 5, 3),
            entry("File 2.TXT", 0, 9, 1),
            entry("zeta", FILE_ATTRIBUTE_DIRECTORY.0, 0, 9),
            entry("hidden.log", FILE_ATTRIBUTE_HIDDEN.0, 1, 1),
            entry("a.log", 0, 7, 2),
        ];
        arrange(&entries, how)
            .into_iter()
            .map(|i| entries[i as usize].name.to_string_lossy().into_owned())
            .collect()
    }

    #[test]
    fn sorts_numbers_naturally_with_folders_first() {
        let mut how = Arrangement::default();
        assert_eq!(names(&how), ["zeta", "a.log", "File 2.TXT", "file 10.txt"]);
        how.descending = true;
        assert_eq!(names(&how), ["zeta", "file 10.txt", "File 2.TXT", "a.log"]);
    }

    #[test]
    fn sorts_by_other_keys_and_shows_hidden() {
        let by = |key| {
            names(&Arrangement {
                key,
                ..Default::default()
            })
        };
        assert_eq!(
            by(Key::Size),
            ["zeta", "file 10.txt", "a.log", "File 2.TXT"]
        );
        assert_eq!(
            by(Key::Modified),
            ["zeta", "File 2.TXT", "a.log", "file 10.txt"]
        );
        assert_eq!(
            by(Key::Type),
            ["zeta", "a.log", "File 2.TXT", "file 10.txt"]
        );
        let hidden = Arrangement {
            show_hidden: true,
            filter: "LOG".into(),
            ..Default::default()
        };
        assert_eq!(names(&hidden), ["a.log", "hidden.log"]);
    }

    #[test]
    fn equal_items_are_ordered_by_the_next_keys() {
        let entries = [
            entry("b.txt", 0, 5, 1),
            entry("a.txt", 0, 5, 2),
            entry("c.log", 0, 5, 2),
            entry("d.log", 0, 9, 3),
            entry("z", FILE_ATTRIBUTE_DIRECTORY.0, 0, 1),
            entry("y", FILE_ATTRIBUTE_DIRECTORY.0, 0, 2),
        ];
        let by = |key, descending, then: &[(Key, bool)]| {
            let how = Arrangement {
                key,
                descending,
                then: then.to_vec(),
                ..Default::default()
            };
            let order = arrange(&entries, &how).into_iter();
            order
                .map(|i| entries[i as usize].name.to_str().unwrap())
                .collect::<Vec<_>>()
        };
        assert_eq!(
            by(Key::Type, false, &[(Key::Name, true)]),
            ["z", "y", "d.log", "c.log", "b.txt", "a.txt"]
        );
        assert_eq!(
            by(Key::Type, false, &[(Key::Modified, true)]),
            ["y", "z", "d.log", "c.log", "a.txt", "b.txt"]
        );
        assert_eq!(
            by(
                Key::Size,
                true,
                &[(Key::Type, true), (Key::Modified, false)]
            ),
            ["z", "y", "d.log", "b.txt", "a.txt", "c.log"]
        );
        // Without other keys, the name decides.
        assert_eq!(
            by(Key::Size, true, &[]),
            ["y", "z", "d.log", "a.txt", "b.txt", "c.log"]
        );
    }

    #[test]
    fn natural_order_is_consistent() {
        let natural = |a: &str, b: &str| {
            let (mut x, mut y) = (Vec::new(), Vec::new());
            natural_key(a, &mut x);
            natural_key(b, &mut y);
            x.cmp(&y)
        };
        let sorted = [
            "",
            "a",
            "a1",
            "a02",
            "a2b",
            "a10",
            "a99999999999999999999999",
            "b",
        ];
        for (i, a) in sorted.iter().enumerate() {
            for (j, b) in sorted.iter().enumerate() {
                assert_eq!(natural(a, b), i.cmp(&j), "{a} {b}");
            }
        }
    }

    /// Run with: `cargo test --release -p apilage-fs arrange -- --ignored --nocapture`
    #[test]
    #[ignore = "benchmark"]
    fn benchmark_sorting_100_000_names() {
        let entries: Vec<Entry> = (0..100_000u64)
            .map(|i| entry(&format!("Document {}.txt", i * 7_919 % 100_000), 0, i, 0))
            .collect();
        for run in 1..=5 {
            let start = std::time::Instant::now();
            assert_eq!(arrange(&entries, &Arrangement::default()).len(), 100_000);
            println!("run {run}: {:?}", start.elapsed());
        }
        let by_all = Arrangement {
            key: Key::Type,
            then: vec![(Key::Modified, true), (Key::Size, true)],
            ..Default::default()
        };
        for run in 1..=5 {
            let start = std::time::Instant::now();
            assert_eq!(arrange(&entries, &by_all).len(), 100_000);
            println!("three columns, run {run}: {:?}", start.elapsed());
        }
    }
}
