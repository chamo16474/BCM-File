// Copyright (c) 2026 Buddhimal Chamod Madagedara. MIT License.

//! Splits a sorted list into groups, and maps items to the rows on screen.

use std::collections::HashMap;
use std::ffi::OsString;
use std::ops::Range;
use std::sync::Arc;

use apilage_fs::arrange::{Arrangement, Key, arrange};
use apilage_fs::entry::{Entry, local_time};
use gpui::{Pixels, Size, px, size};

use crate::format;

/// How a tab orders its items. Groups follow the sort key.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Order {
    pub arrangement: Arrangement,
    pub grouped: bool,
    /// Measured sizes of folders. Empty if the list is not sorted by size.
    pub sizes: Arc<HashMap<OsString, u64>>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Group {
    pub title: String,
    /// Position of its first item.
    pub start: usize,
}

/// The items to show, as positions in the listing.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Shown {
    pub order: Vec<u32>,
    /// Empty when the list is not grouped.
    pub groups: Vec<Group>,
}

impl Order {
    /// Slow for large folders, so call it in the background.
    pub fn apply(&self, entries: &[Entry]) -> Shown {
        let mut measured = Vec::new();
        if !self.sizes.is_empty() {
            measured = entries.to_vec();
            for folder in measured.iter_mut().filter(|entry| entry.is_dir()) {
                folder.size = self.sizes.get(&folder.name).copied().unwrap_or(0);
            }
        }
        let known = if measured.is_empty() {
            entries
        } else {
            &measured
        };
        let order = arrange(known, &self.arrangement);
        let mut groups: Vec<Group> = Vec::new();
        if self.grouped {
            for (start, &index) in order.iter().enumerate() {
                let title = title(&entries[index as usize], self.arrangement.key);
                if groups.last().is_none_or(|group| group.title != title) {
                    groups.push(Group { title, start });
                }
            }
        }
        Shown { order, groups }
    }
}

fn title(entry: &Entry, key: Key) -> String {
    const MB: u64 = 1024 * 1024;
    if entry.is_dir() {
        return "Folders".to_owned();
    }
    match key {
        Key::Name => match entry.name.to_string_lossy().chars().next() {
            Some(first) if first.is_ascii_digit() => "0-9".to_owned(),
            // Lowercase first, because the list is sorted by lowercase names.
            Some(first) => first.to_lowercase().flat_map(char::to_uppercase).collect(),
            None => String::new(),
        },
        Key::Modified => match local_time(entry.modified) {
            Some([year, month, ..]) => format!("{year:04}-{month:02}"),
            None => "No date".to_owned(),
        },
        Key::Type => format::kind(entry),
        Key::Size => match entry.size {
            0 => "Empty",
            size if size < MB => "Under 1 MB",
            size if size < 100 * MB => "1 to 100 MB",
            size if size < 1024 * MB => "100 MB to 1 GB",
            _ => "1 GB and larger",
        }
        .to_owned(),
    }
}

#[derive(Debug, PartialEq, Eq)]
pub enum Row {
    /// Position in the groups.
    Title(usize),
    Items(Range<usize>),
}

/// The rows of a list with `length` items side by side. Every group starts on a new row,
/// below a row with its title.
pub struct Rows {
    length: usize,
    /// First row and first item of every section.
    sections: Vec<(usize, usize)>,
    items: usize,
    titles: bool,
    pub count: usize,
}

impl Rows {
    pub fn new(shown: &Shown, length: usize) -> Self {
        let length = length.max(1);
        let items = shown.order.len();
        let titles = !shown.groups.is_empty();
        let mut sections = Vec::with_capacity(shown.groups.len().max(1));
        let mut count = 0;
        if titles {
            for (index, group) in shown.groups.iter().enumerate() {
                let end = shown.groups.get(index + 1).map_or(items, |next| next.start);
                sections.push((count, group.start));
                count += 1 + (end - group.start).div_ceil(length);
            }
        } else {
            sections.push((0, 0));
            count = items.div_ceil(length);
        }
        Self {
            length,
            sections,
            items,
            titles,
            count,
        }
    }

    pub fn row(&self, row: usize) -> Row {
        let section = self.sections.partition_point(|(first, _)| *first <= row) - 1;
        let (first, start) = self.sections[section];
        let below = row - first;
        if self.titles && below == 0 {
            return Row::Title(section);
        }
        let from = start + (below - usize::from(self.titles)) * self.length;
        let end = self.section_end(section);
        Row::Items(from.min(end)..(from + self.length).min(end))
    }

    pub fn row_of(&self, item: usize) -> usize {
        let section = self.sections.partition_point(|(_, start)| *start <= item) - 1;
        let (first, start) = self.sections[section];
        first + usize::from(self.titles) + (item - start) / self.length
    }

    /// The height of every row. The virtual list does not use the widths.
    pub fn heights(&self, title: Pixels, item: Pixels) -> Vec<Size<Pixels>> {
        let mut heights = vec![size(px(0.), item); self.count];
        if self.titles {
            for (first, _) in &self.sections {
                heights[*first].height = title;
            }
        }
        heights
    }

    /// The item above or below, in the same column if possible.
    pub fn neighbor(&self, item: usize, down: bool) -> usize {
        let mut row = self.row_of(item);
        let Row::Items(current) = self.row(row) else {
            return item;
        };
        let column = item - current.start;
        loop {
            let next = if down { row + 1 } else { row.wrapping_sub(1) };
            if next >= self.count {
                return item;
            }
            row = next;
            if let Row::Items(items) = self.row(row)
                && !items.is_empty()
            {
                return (items.start + column).min(items.end - 1);
            }
        }
    }

    fn section_end(&self, section: usize) -> usize {
        self.sections
            .get(section + 1)
            .map_or(self.items, |(_, start)| *start)
    }
}

#[cfg(test)]
mod tests {
    use windows::Win32::Storage::FileSystem::FILE_ATTRIBUTE_DIRECTORY;

    use super::*;

    fn entry(name: &str, attributes: u32, size: u64) -> Entry {
        Entry {
            name: name.into(),
            attributes,
            reparse_tag: 0,
            size,
            modified: 0,
            created: 0,
        }
    }

    fn titles(key: Key, descending: bool) -> Vec<(String, usize)> {
        let entries = [
            entry("apple.txt", 0, 0),
            entry("Avocado.md", 0, 10),
            entry("banana.txt", 0, 2 * 1024 * 1024),
            entry("7.md", 0, 20),
            entry("folder", FILE_ATTRIBUTE_DIRECTORY.0, 0),
        ];
        let order = Order {
            arrangement: Arrangement {
                key,
                descending,
                ..Default::default()
            },
            grouped: true,
            sizes: Arc::default(),
        };
        let groups = order.apply(&entries).groups;
        groups.into_iter().map(|g| (g.title, g.start)).collect()
    }

    fn pairs(expected: &[(&str, usize)]) -> Vec<(String, usize)> {
        expected.iter().map(|(t, s)| ((*t).into(), *s)).collect()
    }

    #[test]
    fn groups_follow_the_sort_key() {
        assert_eq!(
            titles(Key::Name, false),
            pairs(&[("Folders", 0), ("0-9", 1), ("A", 2), ("B", 4)])
        );
        assert_eq!(
            titles(Key::Type, false),
            pairs(&[("Folders", 0), ("MD file", 1), ("TXT file", 3)])
        );
        assert_eq!(
            titles(Key::Size, true),
            pairs(&[
                ("Folders", 0),
                ("1 to 100 MB", 1),
                ("Under 1 MB", 2),
                ("Empty", 4)
            ])
        );
    }

    #[test]
    fn measured_folders_are_sorted_by_size() {
        let folder = FILE_ATTRIBUTE_DIRECTORY.0;
        let entries = [
            entry("a", folder, 0),
            entry("b", folder, 0),
            entry("c", 0, 5),
        ];
        let order = Order {
            arrangement: Arrangement {
                key: Key::Size,
                descending: true,
                ..Default::default()
            },
            grouped: false,
            sizes: Arc::new([("b".into(), 9)].into()),
        };
        assert_eq!(order.apply(&entries).order, [1, 0, 2]);
    }

    fn shown(items: usize, starts: &[usize]) -> Shown {
        let groups = starts.iter().map(|&start| Group {
            title: String::new(),
            start,
        });
        Shown {
            order: vec![0; items],
            groups: groups.collect(),
        }
    }

    #[test]
    fn every_item_is_in_exactly_one_row() {
        for shown in [
            shown(0, &[]),
            shown(1, &[0]),
            shown(10, &[]),
            shown(10, &[0, 1, 6]),
        ] {
            for length in 1..12 {
                let rows = Rows::new(&shown, length);
                let mut next = 0;
                for row in 0..rows.count {
                    if let Row::Items(items) = rows.row(row) {
                        assert_eq!(items.start, next);
                        assert!(!items.is_empty() && items.len() <= length);
                        for item in items.clone() {
                            assert_eq!(rows.row_of(item), row);
                        }
                        next = items.end;
                    }
                }
                assert_eq!(next, shown.order.len());
            }
        }
    }

    #[test]
    fn only_titles_have_another_height() {
        let heights = |rows: Rows| -> Vec<f32> {
            let heights = rows.heights(px(36.), px(200.));
            heights.iter().map(|size| size.height.into()).collect()
        };
        let grouped = Rows::new(&shown(10, &[0, 1, 6]), 3);
        assert_eq!(
            heights(grouped),
            [36., 200., 36., 200., 200., 36., 200., 200.]
        );
        assert_eq!(heights(Rows::new(&shown(4, &[]), 3)), [200., 200.]);
        assert!(heights(Rows::new(&shown(0, &[]), 3)).is_empty());
    }

    #[test]
    fn arrow_keys_skip_titles_and_keep_the_column() {
        // Rows of three: title, [0], title, [1 2 3], [4 5], title, [6 7 8], [9]
        let rows = Rows::new(&shown(10, &[0, 1, 6]), 3);
        assert_eq!(rows.row(0), Row::Title(0));
        assert_eq!(rows.neighbor(0, true), 1);
        assert_eq!(rows.neighbor(3, true), 5);
        assert_eq!(rows.neighbor(5, true), 7);
        assert_eq!(rows.neighbor(8, true), 9);
        assert_eq!(rows.neighbor(9, true), 9);
        assert_eq!(rows.neighbor(2, false), 0);
        assert_eq!(rows.neighbor(0, false), 0);
    }
}
