// Copyright (c) 2026 Buddhimal Chamod Madagedara. All rights reserved.

//! The names and details of all files, packed closely in memory. A search looks at every
//! name, with several threads, which is fast enough for millions of files.

use std::cmp::Reverse;
use std::collections::{BinaryHeap, HashMap, HashSet};
use std::ffi::OsStr;
use std::hash::{DefaultHasher, Hash, Hasher};
use std::io::{self, Read, Write};
use std::path::{Path, PathBuf};

use bcm_core::category::Category;
use bcm_core::file_header;
use bcm_fs::entry::Entry;

use crate::query::{Query, Unwanted};

const VERSION: u32 = 1;
const NO_PARENT: u32 = u32::MAX;
/// The item was deleted. Its place is not used again until the next full scan.
const DELETED: u32 = u32::MAX - 1;
const FOLDER: u32 = 0x10;
/// The end of a list of children.
const NONE: u32 = u32::MAX;

#[derive(Clone, Copy, Debug)]
struct Item {
    parent: u32,
    attributes: u32,
    size: u64,
    modified: i64,
    /// Where the name starts in `Index::names`. Its lowercase form is right after it.
    name: u32,
    name_length: u16,
    lower_length: u16,
    reparse_tag: u32,
    /// The next item with the same parent, or `NONE`. Not saved.
    next: u32,
}

#[derive(Default)]
pub struct Index {
    items: Vec<Item>,
    /// Names in the encoding of `OsStr`, so every Windows name survives.
    names: Vec<u8>,
    /// From the parent and a hash of the lowercase name to a folder.
    folders: HashMap<(u32, u64), u32>,
    /// The first item in each folder, or `NONE`, with the same numbers as `items`. With `next`
    /// it finds the content of a folder without looking at all items.
    first: Vec<u32>,
    deleted: usize,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub struct Hit {
    pub score: i32,
    pub id: Reverse<u32>,
}

/// What the user sees of a hit.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Found {
    pub path: PathBuf,
    pub entry: Entry,
}

#[derive(Debug, Default)]
pub struct Hits {
    /// The best ones first.
    pub best: Vec<Hit>,
    pub total: usize,
}

fn hash(name: &[u8]) -> u64 {
    let mut hasher = DefaultHasher::new();
    name.hash(&mut hasher);
    hasher.finish()
}

fn lower(name: &OsStr) -> String {
    name.to_string_lossy().to_lowercase()
}

impl Index {
    pub fn len(&self) -> usize {
        self.items.len() - self.deleted
    }

    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }

    /// Adds a folder that is searched, and returns its number. Add these before all others.
    pub fn add_root(&mut self, path: &Path) -> u32 {
        let entry = Entry {
            name: path.into(),
            attributes: FOLDER,
            reparse_tag: 0,
            size: 0,
            modified: 0,
            created: 0,
        };
        self.add(NO_PARENT, &entry).unwrap_or(NO_PARENT)
    }

    /// Whether so many items were deleted that reading everything again is worth it.
    pub fn is_worn(&self) -> bool {
        self.deleted > self.items.len() / 3
    }

    /// Puts the item with this number into the list of its parent.
    fn attach(&mut self, id: u32) {
        let item = &mut self.items[id as usize];
        // Roots and deleted items have no parent.
        if let Some(first) = self.first.get_mut(item.parent as usize) {
            item.next = std::mem::replace(first, id);
        }
    }

    fn children(&self, folder: u32) -> impl Iterator<Item = u32> + '_ {
        let known = |id: u32| (id != NONE).then_some(id);
        let first = self.first.get(folder as usize).copied().and_then(known);
        std::iter::successors(first, move |id| known(self.items[*id as usize].next))
    }

    /// `None` if the index is full, which takes 4 GB of names.
    pub fn add(&mut self, parent: u32, entry: &Entry) -> Option<u32> {
        let name = entry.name.as_encoded_bytes();
        let lower = lower(&entry.name);
        let id = u32::try_from(self.items.len())
            .ok()
            .filter(|id| *id < DELETED)?;
        self.items.push(Item {
            parent,
            attributes: entry.attributes,
            size: entry.size,
            modified: entry.modified,
            name: u32::try_from(self.names.len()).ok()?,
            name_length: u16::try_from(name.len()).ok()?,
            lower_length: u16::try_from(lower.len()).ok()?,
            reparse_tag: entry.reparse_tag,
            next: NONE,
        });
        self.first.push(NONE);
        self.attach(id);
        self.names.extend(name);
        self.names.extend(lower.as_bytes());
        if entry.is_dir() {
            self.folders.insert((parent, hash(lower.as_bytes())), id);
        }
        Some(id)
    }

    fn name(&self, item: &Item) -> &OsStr {
        let start = item.name as usize;
        let bytes = &self.names[start..start + usize::from(item.name_length)];
        // SAFETY: these bytes came from `as_encoded_bytes` of a whole name, in this process or
        // from a file that this version of the program wrote and that has a valid checksum.
        unsafe { OsStr::from_encoded_bytes_unchecked(bytes) }
    }

    fn lower(&self, item: &Item) -> &[u8] {
        let start = item.name as usize + usize::from(item.name_length);
        &self.names[start..start + usize::from(item.lower_length)]
    }

    pub fn path(&self, id: u32) -> Option<PathBuf> {
        let mut names = Vec::new();
        let mut next = id;
        while next != NO_PARENT {
            let item = self.items.get(next as usize)?;
            names.push(self.name(item));
            next = item.parent;
        }
        Some(names.into_iter().rev().collect())
    }

    pub fn found(&self, id: u32) -> Option<Found> {
        let item = self.items.get(id as usize)?;
        if item.parent == DELETED {
            return None;
        }
        Some(Found {
            path: self.path(id)?,
            entry: Entry {
                name: self.name(item).to_owned(),
                attributes: item.attributes,
                reparse_tag: item.reparse_tag,
                size: item.size,
                modified: item.modified,
                created: 0,
            },
        })
    }

    /// The number of a folder that is in the index.
    pub fn folder(&self, path: &Path) -> Option<u32> {
        let (root, rest) = self
            .items
            .iter()
            .enumerate()
            .take_while(|(_, item)| item.parent == NO_PARENT)
            .find_map(|(id, item)| {
                let rest = path.strip_prefix(Path::new(self.name(item))).ok()?;
                Some((id as u32, rest))
            })?;
        rest.iter().try_fold(root, |parent, name| {
            let key = (parent, hash(lower(name).as_bytes()));
            self.folders.get(&key).copied()
        })
    }

    /// Replaces what is known about the content of a folder. Returns the folders that are new
    /// and have to be read too.
    pub fn replace_children(&mut self, folder: u32, entries: &[Entry]) -> Vec<(u32, PathBuf)> {
        let name = |id: u32| self.name(&self.items[id as usize]).as_encoded_bytes();
        let known = self.children(folder).map(|id| (name(id).to_vec(), id));
        let mut old: HashMap<Vec<u8>, u32> = known.collect();
        let mut new = Vec::new();
        for entry in entries {
            let name = entry.name.as_encoded_bytes();
            let known = old.get(name).copied().filter(|id| {
                let is_dir = self.items[*id as usize].attributes & FOLDER != 0;
                is_dir == entry.is_dir()
            });
            if let Some(id) = known {
                old.remove(name);
                let item = &mut self.items[id as usize];
                item.attributes = entry.attributes;
                item.size = entry.size;
                item.modified = entry.modified;
                item.reparse_tag = entry.reparse_tag;
            } else if let Some(id) = self.add(folder, entry)
                && entry.is_dir()
                && !entry.is_link()
                && let Some(path) = self.path(id)
            {
                new.push((id, path));
            }
        }
        if old.is_empty() {
            return new;
        }
        let mut gone: Vec<u32> = old.into_values().collect();
        let out: HashSet<u32> = gone.iter().copied().collect();
        let stay: Vec<u32> = self
            .children(folder)
            .filter(|id| !out.contains(id))
            .collect();
        self.first[folder as usize] = NONE;
        for id in stay {
            self.attach(id);
        }
        while let Some(id) = gone.pop() {
            // What is inside is gone too.
            gone.extend(self.children(id));
            self.first[id as usize] = NONE;
            let item = self.items[id as usize];
            let key = (item.parent, hash(self.lower(&item)));
            // A new folder may have the same name already.
            if self.folders.get(&key) == Some(&id) {
                self.folders.remove(&key);
            }
            self.items[id as usize].parent = DELETED;
            self.deleted += 1;
        }
        new
    }

    /// How well an item matches, or `None` if it does not.
    fn score(&self, item: &Item, query: &Query, fuzzy: bool) -> Option<i32> {
        if item.parent == DELETED || item.parent == NO_PARENT {
            return None;
        }
        let folder = item.attributes & FOLDER != 0;
        if (folder && (query.size.is_some() || query.content.is_some()))
            || query
                .size
                .is_some_and(|size| item.size < size.low || item.size > size.high)
            || query
                .modified
                .is_some_and(|date| item.modified < date.low || item.modified > date.high)
        {
            return None;
        }
        let name = self.lower(item);
        let extension = || {
            let dot = memchr::memrchr(b'.', name).filter(|dot| *dot > 0 && !folder)?;
            std::str::from_utf8(&name[dot + 1..]).ok()
        };
        if !query.extensions.is_empty()
            && !extension().is_some_and(|e| query.extensions.iter().any(|other| other == e))
        {
            return None;
        }
        let category = || match extension() {
            _ if folder => Category::Folder,
            Some(extension) => Category::of(extension),
            None => Category::Other,
        };
        if !query.categories.is_empty() && !query.categories.contains(&category()) {
            return None;
        }
        let unwanted = query.unwanted.iter().any(|unwanted| match unwanted {
            Unwanted::Extensions(others) => {
                extension().is_some_and(|e| others.iter().any(|other| other == e))
            }
            Unwanted::Category(other) => category() == *other,
            // Folders have no size of their own.
            Unwanted::Size(size) => !folder && item.size >= size.low && item.size <= size.high,
            Unwanted::Modified(date) => item.modified >= date.low && item.modified <= date.high,
            // Needs the whole path, so `in_folders` looks at it.
            Unwanted::Folder(_) => false,
        });
        if unwanted {
            return None;
        }
        for (pattern, excluded) in &query.patterns {
            if pattern.is_match(name) == *excluded {
                return None;
            }
        }
        let mut score = 0;
        for word in &query.words {
            let at = word.finder.find(name);
            score += match (word.excluded, at) {
                (true, Some(_)) => return None,
                (true, None) => 0,
                (false, Some(at)) => place_score(name, at, word.finder.needle().len()),
                (false, None) if fuzzy => fuzzy_score(name, word.finder.needle())?,
                (false, None) => return None,
            };
        }
        // Short names are closer to what was typed.
        score -= i32::from(item.lower_length.min(200)) / 4;
        Some(score + if folder { 5 } else { 0 })
    }

    fn in_folders(&self, item: &Item, query: &Query) -> bool {
        let mut unwanted = query
            .unwanted
            .iter()
            .filter_map(|unwanted| match unwanted {
                Unwanted::Folder(folder) => Some(folder),
                _ => None,
            })
            .peekable();
        if query.folders.is_empty() && unwanted.peek().is_none() {
            return true;
        }
        self.path(item.parent)
            .map(|path| lower(path.as_os_str()) + r"\")
            .is_some_and(|path| {
                query.folders.iter().all(|folder| path.contains(folder))
                    && !unwanted.any(|folder| path.contains(folder))
            })
    }

    /// Finds the best matches. Names that contain the words come first. If there are only a
    /// few, names that contain the letters in the right order are added.
    pub fn search(&self, query: &Query, limit: usize) -> Hits {
        let hits = self.search_exact(query, limit);
        let words = query.words.iter().any(|word| !word.excluded);
        if hits.total < limit.min(20) && words {
            return self.scan(query, limit, true);
        }
        hits
    }

    /// Only names that contain the words.
    pub fn search_exact(&self, query: &Query, limit: usize) -> Hits {
        if query.is_empty() {
            return Hits::default();
        }
        self.scan(query, limit, false)
    }

    fn scan(&self, query: &Query, limit: usize, fuzzy: bool) -> Hits {
        const SMALLEST: usize = 16_384;
        let threads = std::thread::available_parallelism().map_or(4, |n| n.get().min(8));
        let size = self.items.len().div_ceil(threads).max(SMALLEST);
        if self.items.len() <= size {
            let mut hits = self.scan_part(0, &self.items, query, limit, fuzzy);
            hits.best.sort_unstable_by(|a, b| b.cmp(a));
            return hits;
        }
        let parts: Vec<Hits> = std::thread::scope(|scope| {
            let workers: Vec<_> = self
                .items
                .chunks(size)
                .enumerate()
                .map(|(part, items)| {
                    let first = (part * size) as u32;
                    scope.spawn(move || self.scan_part(first, items, query, limit, fuzzy))
                })
                .collect();
            workers
                .into_iter()
                .filter_map(|worker| worker.join().ok())
                .collect()
        });
        let mut hits = Hits::default();
        for part in parts {
            hits.total += part.total;
            hits.best.extend(part.best);
        }
        hits.best.sort_unstable_by(|a, b| b.cmp(a));
        hits.best.truncate(limit);
        hits
    }

    fn scan_part(
        &self,
        first: u32,
        items: &[Item],
        query: &Query,
        limit: usize,
        fuzzy: bool,
    ) -> Hits {
        // The worst of the best is on top, to be replaced.
        let mut best: BinaryHeap<Reverse<Hit>> = BinaryHeap::new();
        let mut total = 0;
        for (offset, item) in items.iter().enumerate() {
            let Some(score) = self.score(item, query, fuzzy) else {
                continue;
            };
            if !self.in_folders(item, query) {
                continue;
            }
            total += 1;
            let hit = Hit {
                score,
                id: Reverse(first + offset as u32),
            };
            if best.len() < limit {
                best.push(Reverse(hit));
            } else if let Some(mut worst) = best.peek_mut()
                && worst.0 < hit
            {
                *worst = Reverse(hit);
            }
        }
        Hits {
            best: best.into_iter().map(|hit| hit.0).collect(),
            total,
        }
    }

    pub fn roots(&self) -> Vec<PathBuf> {
        self.items
            .iter()
            .take_while(|item| item.parent == NO_PARENT)
            .map(|item| PathBuf::from(self.name(item)))
            .collect()
    }

    // ---- Saving ----

    pub fn save(&self, mut to: impl Write) -> io::Result<()> {
        let mut data = Vec::with_capacity(self.items.len() * 36 + self.names.len() + 16);
        data.extend((self.items.len() as u64).to_le_bytes());
        data.extend((self.names.len() as u64).to_le_bytes());
        for item in &self.items {
            data.extend(item.parent.to_le_bytes());
            data.extend(item.attributes.to_le_bytes());
            data.extend(item.size.to_le_bytes());
            data.extend(item.modified.to_le_bytes());
            data.extend(item.name.to_le_bytes());
            data.extend(item.name_length.to_le_bytes());
            data.extend(item.lower_length.to_le_bytes());
            data.extend(item.reparse_tag.to_le_bytes());
        }
        data.extend(&self.names);
        to.write_all(&file_header::encode(VERSION))?;
        to.write_all(&sum(&data).to_le_bytes())?;
        to.write_all(&data)?;
        to.flush()
    }

    /// `None` if the file is damaged or from another version. The index is then built again.
    pub fn load(mut from: impl Read) -> Option<Self> {
        const ITEM: usize = 36;
        let mut bytes = Vec::new();
        from.read_to_end(&mut bytes).ok()?;
        if file_header::decode(&bytes)? != VERSION {
            return None;
        }
        let (check, data) = bytes[file_header::LEN..].split_first_chunk::<8>()?;
        if u64::from_le_bytes(*check) != sum(data) {
            return None;
        }
        let (count, rest) = data.split_first_chunk::<8>()?;
        let (length, rest) = rest.split_first_chunk::<8>()?;
        let count = usize::try_from(u64::from_le_bytes(*count)).ok()?;
        let length = usize::try_from(u64::from_le_bytes(*length)).ok()?;
        let (items, names) = rest.split_at_checked(count.checked_mul(ITEM)?)?;
        if names.len() != length {
            return None;
        }
        let mut index = Self {
            items: Vec::with_capacity(count),
            first: vec![NONE; count],
            names: names.to_vec(),
            ..Self::default()
        };
        for bytes in items.as_chunks::<ITEM>().0 {
            let four = |at: usize| u32::from_le_bytes(std::array::from_fn(|i| bytes[at + i]));
            let eight = |at: usize| u64::from_le_bytes(std::array::from_fn(|i| bytes[at + i]));
            let two = |at: usize| u16::from_le_bytes([bytes[at], bytes[at + 1]]);
            let item = Item {
                parent: four(0),
                attributes: four(4),
                size: eight(8),
                modified: eight(16) as i64,
                name: four(24),
                name_length: two(28),
                lower_length: two(30),
                reparse_tag: four(32),
                next: NONE,
            };
            let end =
                item.name as usize + usize::from(item.name_length) + usize::from(item.lower_length);
            let id = index.items.len() as u32;
            // A parent always comes first, so a path cannot run in a circle.
            let ordered = item.parent < id || item.parent == NO_PARENT || item.parent == DELETED;
            if end > length || !ordered {
                return None;
            }
            index.items.push(item);
            index.attach(id);
            if item.parent == DELETED {
                index.deleted += 1;
            } else if item.attributes & FOLDER != 0 {
                let key = (item.parent, hash(index.lower(&item)));
                index.folders.insert(key, id);
            }
        }
        Some(index)
    }
}

/// Finds accidental damage, not deliberate changes.
fn sum(data: &[u8]) -> u64 {
    let mut hasher = DefaultHasher::new();
    hasher.write(data);
    hasher.finish()
}

fn place_score(name: &[u8], at: usize, length: usize) -> i32 {
    let ends_stem = at + length == name.len() || name[at + length] == b'.';
    match at {
        0 if ends_stem => 1000,
        0 => 500,
        // The start of a word.
        _ if name[at - 1].is_ascii() && !name[at - 1].is_ascii_alphanumeric() => 300,
        _ => 200,
    }
}

/// Letters in the right order, but with others between them. `None` if one is missing.
fn fuzzy_score(name: &[u8], letters: &[u8]) -> Option<i32> {
    let mut score = 0;
    let mut at = 0;
    let mut last = None;
    for letter in letters {
        let found = at + memchr::memchr(*letter, &name[at..])?;
        score += match last {
            Some(last) if found == last + 1 => 12,
            _ if found == 0 || !name[found - 1].is_ascii_alphanumeric() => 10,
            _ => 1,
        };
        last = Some(found);
        at = found + 1;
    }
    // Letters that are only spread over a long name would match almost everything.
    (letters.len() >= 3 && score >= letters.len() as i32 * 4).then_some(score.min(150))
}

#[cfg(test)]
mod tests {
    use std::ffi::OsString;
    use std::os::windows::ffi::OsStringExt;

    use super::*;

    fn entry(name: impl Into<OsString>, folder: bool, size: u64) -> Entry {
        Entry {
            name: name.into(),
            attributes: if folder { FOLDER } else { 0x20 },
            reparse_tag: 0,
            size,
            modified: 1000,
            created: 0,
        }
    }

    fn sample() -> Index {
        let mut index = Index::default();
        let root = index.add_root(Path::new(r"C:\"));
        let work = index.add(root, &entry("Work", true, 0)).unwrap();
        for (name, size) in [
            ("Report 2026.docx", 5000),
            ("old report.txt", 10),
            ("photo.JPG", 2_000_000),
            ("сводка.txt", 1),
        ] {
            index.add(work, &entry(name, false, size)).unwrap();
        }
        index.add(root, &entry("reports", true, 0)).unwrap();
        index
    }

    fn names(index: &Index, text: &str) -> Vec<String> {
        let query = Query::parse(text, 2000, 0).unwrap();
        let hits = index.search(&query, 50);
        assert_eq!(hits.total, hits.best.len());
        hits.best
            .iter()
            .map(|hit| index.found(hit.id.0).unwrap().entry.name)
            .map(|name| name.to_string_lossy().into_owned())
            .collect()
    }

    #[test]
    fn better_matches_come_first() {
        let index = sample();
        assert_eq!(
            names(&index, "report"),
            ["reports", "Report 2026.docx", "old report.txt"]
        );
        assert_eq!(names(&index, "report old"), ["old report.txt"]);
        assert_eq!(
            names(&index, "report -old kind:document"),
            ["Report 2026.docx"]
        );
        assert_eq!(names(&index, "СВОДКА"), ["сводка.txt"]);
        assert_eq!(names(&index, "rep26"), ["Report 2026.docx"]);
        assert_eq!(names(&index, "zzz"), [""; 0]);
        assert_eq!(names(&index, ""), [""; 0]);
    }

    #[test]
    fn filters_work_together() {
        let index = sample();
        assert_eq!(names(&index, "kind:image size:>1mb"), ["photo.JPG"]);
        assert_eq!(names(&index, "*.txt path:work size:<5"), ["сводка.txt"]);
        assert_eq!(names(&index, "kind:folder"), ["Work", "reports"]);
        assert_eq!(names(&index, "re:^photo path:nowhere"), [""; 0]);
        let mut query = Query::parse("report", 0, 0).unwrap();
        query.within(Path::new(r"C:\work"));
        assert_eq!(index.search_exact(&query, 9).total, 2);
        query.within(Path::new(r"C:\wor"));
        assert_eq!(index.search_exact(&query, 9).total, 0);
        assert_eq!(names(&index, "ext:jpg modified:<1601-01-02").len(), 1);
    }

    #[test]
    fn a_minus_sign_excludes_with_every_filter() {
        let index = sample();
        for (text, expected) in [
            ("report -ext:txt", &["reports", "Report 2026.docx"][..]),
            ("report -ext:txt,docx", &["reports"]),
            ("report -kind:folder -kind:document", &[]),
            ("report -size:>1kb", &["reports", "old report.txt"]),
            ("report -path:work", &["reports"]),
            (
                "report -path:nowhere -ext:docx",
                &["reports", "old report.txt"],
            ),
            ("report -modified:<1601-01-02", &[]),
        ] {
            assert_eq!(names(&index, text), expected, "{text}");
        }
        // Without anything else, all the others are found.
        assert_eq!(names(&index, "-path:work"), ["Work", "reports"]);
    }

    #[test]
    fn changes_are_taken_over() {
        let mut index = sample();
        let work = index.folder(Path::new(r"C:\work")).unwrap();
        let new = index.replace_children(
            work,
            &[entry("photo.JPG", false, 7), entry("inner", true, 0)],
        );
        assert_eq!(new.len(), 1);
        assert_eq!(new[0].1, Path::new(r"C:\Work\inner"));
        index.add(new[0].0, &entry("deep.txt", false, 1)).unwrap();
        assert_eq!(names(&index, "report"), ["reports"]);
        assert_eq!(names(&index, "photo size:<10"), ["photo.JPG"]);
        assert_eq!(names(&index, "deep"), ["deep.txt"]);
        // Everything below a removed folder is gone too.
        let root = index.folder(Path::new(r"C:\")).unwrap();
        index.replace_children(root, &[entry("reports", true, 0)]);
        assert_eq!(names(&index, "deep"), [""; 0]);
        assert_eq!(index.folder(Path::new(r"C:\Work\inner")), None);
        assert_eq!(index.len(), 2);
    }

    #[test]
    fn many_changes_keep_the_lists_of_folders_right() {
        let mut index = sample();
        let root = index.folder(Path::new(r"C:\")).unwrap();
        // Different files come and go. Folder "a" loses its content each time it is gone.
        for round in 0..60u32 {
            let kept = |step: u32| !(round + step).is_multiple_of(3);
            let mut now = vec![entry("Work", true, 0)];
            now.extend(kept(0).then(|| entry("a", true, 0)));
            now.extend(
                (1..9)
                    .filter(|n| kept(*n))
                    .map(|n| entry(format!("f{n}"), false, 1)),
            );
            for (id, path) in index.replace_children(root, &now) {
                assert_eq!(path, Path::new(r"C:\a"));
                index.replace_children(id, &[entry("in a", false, 1)]);
            }
            if round == 30 {
                let mut bytes = Vec::new();
                index.save(&mut bytes).unwrap();
                index = Index::load(&bytes[..]).unwrap();
            }
            for id in 0..index.items.len() as u32 {
                let mut listed: Vec<u32> = index.children(id).collect();
                listed.sort_unstable();
                let all = index.items.iter().enumerate();
                let inside = all.filter(|(_, item)| item.parent == id);
                let inside: Vec<u32> = inside.map(|(id, _)| id as u32).collect();
                assert_eq!(listed, inside, "round {round}, item {id}");
            }
            assert_eq!(names(&index, "\"in a\"").len(), usize::from(kept(0)));
            // The four files in "Work" are never touched.
            assert_eq!(index.len(), 1 + 4 + now.len() + usize::from(kept(0)));
        }
        assert!(index.is_worn());
    }

    #[test]
    fn a_saved_index_is_the_same_and_damage_is_noticed() {
        let mut index = sample();
        let odd = OsString::from_wide(&[0xD800, 0x41]);
        let root = index.folder(Path::new(r"C:\")).unwrap();
        index.add(root, &entry(odd.clone(), false, 3)).unwrap();
        let mut bytes = Vec::new();
        index.save(&mut bytes).unwrap();
        let loaded = Index::load(&bytes[..]).unwrap();
        assert_eq!(loaded.roots(), [Path::new(r"C:\")]);
        assert_eq!(names(&loaded, "report"), names(&index, "report"));
        assert_eq!(loaded.found(7).unwrap().entry.name, odd);
        assert!(loaded.folder(Path::new(r"C:\WORK")).is_some());
        for at in [0, 9, 20, 40, bytes.len() / 2, bytes.len() - 1] {
            let mut damaged = bytes.clone();
            damaged[at] ^= 1;
            assert!(Index::load(&damaged[..]).is_none(), "byte {at}");
            assert!(Index::load(&bytes[..at]).is_none());
        }
    }
}
