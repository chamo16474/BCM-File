// Copyright (c) 2026 Buddhimal Chamod Madagedara. MIT License.

//! The names and details of all files, packed closely in memory. A search looks at every
//! different name, with several threads, and then at every item. That is fast enough for
//! millions of files.

use std::cmp::Reverse;
use std::collections::{BinaryHeap, HashMap, HashSet};
use std::ffi::{OsStr, OsString};
use std::hash::{DefaultHasher, Hasher};
use std::io::{self, Read, Write};
use std::ops::Range;
use std::path::{Path, PathBuf};

use apilage_core::category::Category;
use apilage_core::file_header;
use apilage_fs::entry::Entry;
use apilage_fs::journal::Position;
use hashbrown::HashTable;

use crate::names::{Form, Names, hash, lower, push};
use crate::query::{Query, Unwanted};

/// Version 1 had every name twice, and no positions in the journals of the drives.
const VERSION: u32 = 2;
const NO_PARENT: u32 = u32::MAX;
/// The item was deleted. Its place is not used again until the next full scan or start.
const DELETED: u32 = u32::MAX - 1;
const FOLDER: u32 = 0x10;
/// The end of a list of children, or a number that is not there.
const NONE: u32 = u32::MAX;
/// The size does not fit, and is in `Index::large`.
const LARGE: u32 = u32::MAX;
/// The files that this program writes are far smaller. Nothing larger is read into memory.
const LARGEST_FILE: u64 = 8 << 30;

/// Packed, because there are millions of them.
#[derive(Clone, Copy, Debug)]
#[repr(Rust, packed(2))]
struct Item {
    parent: u32,
    /// The number in `Index::names`.
    name: u32,
    /// The next item with the same parent, or `NONE`. Not saved.
    next: u32,
    /// The size of a file. For a folder, its number in `Index::folders`.
    size: u32,
    modified: i64,
    /// The number in `Index::kinds`.
    kind: u16,
}

#[derive(Clone, Copy, Debug)]
struct Folder {
    item: u32,
    /// The first item in it, or `NONE`. With `Item::next` it finds the content of a folder
    /// without looking at all items.
    first: u32,
    /// The number that the file system gave it, or zero if that is not known.
    file_id: u64,
}

#[derive(Default)]
pub struct Index {
    items: Vec<Item>,
    names: Names,
    folders: Vec<Folder>,
    /// The sizes that do not fit into `Item::size`.
    large: HashMap<u32, u64>,
    /// All different attributes with their reparse tags. There are only a few.
    kinds: Vec<(u32, u32)>,
    /// The numbers of the folders by the hash of the parent and the lowercase name.
    by_name: HashTable<u32>,
    deleted: usize,
    /// One for each root.
    pub(crate) sources: Vec<Source>,
}

/// How far the content of a root is known.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) struct Source {
    /// Everything in the journal of the drive before this is in the index. `None` if that is not
    /// known, so everything has to be read again at the next start.
    pub position: Option<Position>,
    /// When everything was read for the last time, as a Windows file time.
    pub scanned: i64,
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

/// How well a name matches, and whether its ending fits, which counts only for files.
#[derive(Clone, Copy)]
struct Fit(i32);

impl Fit {
    const NO: Self = Self(i32::MIN);

    fn new(score: i32, ending: bool) -> Self {
        Self(score * 2 + i32::from(ending))
    }

    fn score(self, folder: bool) -> Option<i32> {
        let fits = self.0 != Self::NO.0 && (folder || self.0 & 1 == 1);
        fits.then_some(self.0 >> 1)
    }
}

impl Index {
    pub fn len(&self) -> usize {
        self.items.len() - self.deleted
    }

    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }

    /// Adds a folder that is searched, and returns its number. Add these before all others.
    /// `file_id` is zero if it is not known.
    pub fn add_root(&mut self, path: &Path, file_id: u64) -> u32 {
        let entry = Entry::folder(path.into());
        self.sources.push(Source::default());
        self.add_known(NO_PARENT, &entry, file_id)
            .unwrap_or(NO_PARENT)
    }

    /// Whether so many items were deleted that reading everything again is worth it.
    pub fn is_worn(&self) -> bool {
        self.deleted > self.items.len() / 3
    }

    fn attributes(&self, item: &Item) -> u32 {
        self.kinds[usize::from(item.kind)].0
    }

    fn is_folder(&self, item: &Item) -> bool {
        self.attributes(item) & FOLDER != 0
    }

    fn size(&self, id: u32, item: &Item) -> u64 {
        match item.size {
            _ if self.is_folder(item) => 0,
            LARGE => self.large.get(&id).copied().unwrap_or(LARGE.into()),
            size => size.into(),
        }
    }

    /// The details of a folder, if this item is one that was not deleted.
    fn folder_of(&self, id: u32) -> Option<&Folder> {
        let item = self.items.get(id as usize)?;
        let known = item.parent != DELETED && self.is_folder(item);
        known.then(|| &self.folders[item.size as usize])
    }

    fn first_of(&mut self, id: u32) -> Option<&mut u32> {
        let item = *self.items.get(id as usize)?;
        let folder = self.is_folder(&item).then_some(item.size as usize)?;
        Some(&mut self.folders[folder].first)
    }

    /// Puts the item with this number into the list of its parent.
    fn attach(&mut self, id: u32) {
        // Roots and deleted items have no parent.
        let parent = self.items[id as usize].parent;
        if let Some(first) = self.first_of(parent) {
            let next = std::mem::replace(first, id);
            self.items[id as usize].next = next;
        }
    }

    fn children(&self, folder: u32) -> impl Iterator<Item = u32> + '_ {
        let known = |id: u32| (id != NONE).then_some(id);
        let first = self.folder_of(folder).and_then(|f| known(f.first));
        std::iter::successors(first, move |id| known(self.items[*id as usize].next))
    }

    fn kind(&mut self, entry: &Entry) -> Option<u16> {
        let kind = (entry.attributes, entry.reparse_tag);
        let known = self.kinds.iter().position(|other| *other == kind);
        let number = u16::try_from(known.unwrap_or(self.kinds.len())).ok()?;
        if known.is_none() {
            self.kinds.push(kind);
        }
        Some(number)
    }

    fn set_size(&mut self, id: u32, size: u64) {
        let small = u32::try_from(size).ok().filter(|size| *size != LARGE);
        if self.items[id as usize].size == LARGE {
            self.large.remove(&id);
        }
        self.items[id as usize].size = small.unwrap_or(LARGE);
        if small.is_none() {
            self.large.insert(id, size);
        }
    }

    /// `None` if the index is full, which takes 4 GB of names.
    pub fn add(&mut self, parent: u32, entry: &Entry) -> Option<u32> {
        self.add_known(parent, entry, 0)
    }

    /// Like `add`, with the number that the file system gave to the item, or zero.
    pub fn add_known(&mut self, parent: u32, entry: &Entry, file_id: u64) -> Option<u32> {
        self.add_form(parent, entry, file_id, &Form::of(&entry.name))
    }

    fn add_form(&mut self, parent: u32, entry: &Entry, file_id: u64, form: &Form) -> Option<u32> {
        let id = u32::try_from(self.items.len())
            .ok()
            .filter(|id| *id < DELETED)?;
        let kind = self.kind(entry)?;
        let item = Item {
            parent,
            name: self.names.add(form)?,
            next: NONE,
            size: 0,
            modified: entry.modified,
            kind,
        };
        push(&mut self.items, item);
        self.attach(id);
        match entry.is_dir() {
            true => self.add_folder(id, file_id),
            false => self.set_size(id, entry.size),
        }
        Some(id)
    }

    fn add_folder(&mut self, item: u32, file_id: u64) {
        let number = self.folders.len() as u32;
        self.items[item as usize].size = number;
        let first = NONE;
        push(
            &mut self.folders,
            Folder {
                item,
                first,
                file_id,
            },
        );
        self.with_by_name(|index, by_name| {
            let hash = |number: &u32| index.name_hash(*number);
            by_name.insert_unique(hash(&number), number, hash);
        });
    }

    /// The table needs the rest of the index to find the names of its folders.
    fn with_by_name(&mut self, change: impl FnOnce(&Self, &mut HashTable<u32>)) {
        let mut by_name = std::mem::take(&mut self.by_name);
        change(self, &mut by_name);
        self.by_name = by_name;
    }

    fn name_hash(&self, folder: u32) -> u64 {
        let item = &self.items[self.folders[folder as usize].item as usize];
        hash(({ item.parent }, self.names.lower(item.name)))
    }

    /// Gives back the memory that was kept for more items.
    pub fn shrink(&mut self) {
        self.items.shrink_to_fit();
        self.folders.shrink_to_fit();
        self.names.shrink();
        self.with_by_name(|index, by_name| by_name.shrink_to_fit(|n| index.name_hash(*n)));
    }

    fn name(&self, item: &Item) -> OsString {
        self.names.get(item.name)
    }

    /// The item and all folders around it, starting with the outermost.
    fn way(&self, id: u32) -> Option<Vec<&Item>> {
        let mut way = Vec::new();
        let mut next = id;
        while next != NO_PARENT {
            let item = self.items.get(next as usize)?;
            way.push(item);
            next = item.parent;
        }
        way.reverse();
        Some(way)
    }

    pub fn path(&self, id: u32) -> Option<PathBuf> {
        let way = self.way(id)?;
        Some(way.into_iter().map(|item| self.name(item)).collect())
    }

    /// The lowercase path of a folder with a backslash at the end.
    fn lower_path(&self, id: u32) -> Option<String> {
        let mut path = String::new();
        for item in self.way(id)? {
            path.push_str(std::str::from_utf8(self.names.lower(item.name)).ok()?);
            if !path.ends_with('\\') {
                path.push('\\');
            }
        }
        Some(path)
    }

    #[cfg(test)]
    pub(crate) fn all(&self) -> impl Iterator<Item = Found> + '_ {
        (0..self.items.len() as u32).filter_map(|id| self.found(id))
    }

    pub fn found(&self, id: u32) -> Option<Found> {
        let item = self.items.get(id as usize)?;
        if item.parent == DELETED {
            return None;
        }
        let (attributes, reparse_tag) = self.kinds[usize::from(item.kind)];
        Some(Found {
            path: self.path(id)?,
            entry: Entry {
                name: self.name(item),
                attributes,
                reparse_tag,
                size: self.size(id, item),
                modified: item.modified,
                created: 0,
            },
        })
    }

    fn folder_in(&self, parent: u32, name: &OsStr) -> Option<u32> {
        let lower = lower(name);
        let item = |number: u32| &self.items[self.folders[number as usize].item as usize];
        let same = |number: &u32| {
            let item = item(*number);
            item.parent == parent && self.names.lower(item.name) == lower.as_bytes()
        };
        let hash = hash((parent, lower.as_bytes()));
        // Some folders tell "a" and "A" apart, so exactly this name is better.
        let exact = self.names.find(&Form::of(name)).and_then(|name| {
            let exact = |number: &u32| same(number) && item(*number).name == name;
            self.by_name.find(hash, exact)
        });
        let number = exact.or_else(|| self.by_name.find(hash, same))?;
        Some(self.folders[*number as usize].item)
    }

    /// The number of a folder that is in the index.
    pub fn folder(&self, path: &Path) -> Option<u32> {
        let (root, rest) = self
            .items
            .iter()
            .enumerate()
            .take_while(|(_, item)| item.parent == NO_PARENT)
            .find_map(|(id, item)| {
                let rest = path.strip_prefix(Path::new(&self.name(item))).ok()?;
                Some((id as u32, rest.to_owned()))
            })?;
        rest.iter()
            .try_fold(root, |parent, name| self.folder_in(parent, name))
    }

    /// Whether this is a link to another folder, whose content does not belong here.
    pub fn is_link(&self, id: u32) -> bool {
        let entry = |item: &Item| {
            let (attributes, reparse_tag) = self.kinds[usize::from(item.kind)];
            Entry {
                attributes,
                reparse_tag,
                ..Entry::folder(OsString::new())
            }
        };
        let item = self.items.get(id as usize);
        item.is_some_and(|item| entry(item).is_link())
    }

    /// The numbers that the file system gave to the folders of one root, with our numbers. `None`
    /// if one of them is not known, because a change in it could not be noticed.
    pub(crate) fn file_ids(&self, root: u32) -> Option<HashMap<u64, u32>> {
        let mut ids = HashMap::new();
        for folder in &self.folders {
            if self.items[folder.item as usize].parent == DELETED
                || self.root_of(folder.item) != Some(root)
            {
                continue;
            }
            if folder.file_id == 0 {
                return None;
            }
            ids.insert(folder.file_id, folder.item);
        }
        Some(ids)
    }

    pub(crate) fn file_id(&self, folder: u32) -> Option<u64> {
        self.folder_of(folder).map(|folder| folder.file_id)
    }

    /// The number of the root that this item is in.
    fn root_of(&self, mut id: u32) -> Option<u32> {
        loop {
            match self.items.get(id as usize)?.parent {
                NO_PARENT => return Some(id),
                parent => id = parent,
            }
        }
    }

    /// Takes over everything in some roots of another index. This one has the same roots, and
    /// nothing else yet. Deleted items stay behind.
    pub(crate) fn take_over(&mut self, other: &Self, wanted: impl Fn(usize) -> bool) {
        let mut items = vec![NONE; other.items.len()];
        for (root, source) in other.sources.iter().enumerate().filter(|(n, _)| wanted(*n)) {
            items[root] = root as u32;
            self.sources[root] = *source;
            if let Some(file_id) = other.file_id(root as u32) {
                self.folders[root].file_id = file_id;
            }
        }
        for (id, item) in other.items.iter().enumerate().skip(other.sources.len()) {
            let Some(&parent) = items.get(item.parent as usize).filter(|id| **id != NONE) else {
                continue;
            };
            let (attributes, reparse_tag) = other.kinds[usize::from(item.kind)];
            let entry = Entry {
                attributes,
                reparse_tag,
                size: other.size(id as u32, item),
                modified: item.modified,
                ..Entry::folder(OsString::new())
            };
            let file_id = other.file_id(id as u32).unwrap_or_default();
            let form = other.names.form(item.name);
            if let Some(new) = self.add_form(parent, &entry, file_id, &form) {
                items[id] = new;
            }
        }
    }

    /// Takes over the date and the attributes of a folder itself.
    pub fn update_folder(&mut self, id: u32, entry: &Entry) {
        let tag = match self.items.get(id as usize) {
            Some(item) if item.parent != NO_PARENT && self.is_folder(item) => {
                self.kinds[usize::from(item.kind)].1
            }
            _ => return,
        };
        let entry = Entry {
            reparse_tag: tag,
            attributes: entry.attributes | FOLDER,
            ..entry.clone()
        };
        if let Some(kind) = self.kind(&entry) {
            let item = &mut self.items[id as usize];
            item.kind = kind;
            item.modified = entry.modified;
        }
    }

    /// Replaces what is known about the content of a folder. The numbers are those that the file
    /// system gave to the items, or zero. Returns the folders that are new and have to be read
    /// too.
    pub fn replace_children(
        &mut self,
        folder: u32,
        entries: &[(Entry, u64)],
    ) -> Vec<(u32, PathBuf)> {
        let known = self.children(folder);
        let mut old: HashMap<u32, u32> =
            known.map(|id| (self.items[id as usize].name, id)).collect();
        let mut new = Vec::new();
        for (entry, file_id) in entries {
            let form = Form::of(&entry.name);
            let name = self.names.find(&form);
            let known = name.and_then(|name| Some((name, *old.get(&name)?)));
            let known = known.filter(|(_, id)| self.is_still(*id, entry, *file_id));
            if let Some((name, id)) = known
                && let Some(kind) = self.kind(entry)
            {
                old.remove(&name);
                let item = &mut self.items[id as usize];
                item.kind = kind;
                item.modified = entry.modified;
                let number = item.size as usize;
                match entry.is_dir() {
                    true if *file_id != 0 => self.folders[number].file_id = *file_id,
                    true => {}
                    false => self.set_size(id, entry.size),
                }
            } else if let Some(id) = self.add_form(folder, entry, *file_id, &form)
                && entry.is_dir()
                && !entry.is_link()
                && let Some(path) = self.path(id)
            {
                new.push((id, path));
            }
        }
        self.remove_children(folder, old.into_values().collect());
        new
    }

    /// Whether a known item with the same name is also the same thing. Another folder can have
    /// taken over the name of one that is gone, and then nothing inside is right any more.
    fn is_still(&self, id: u32, entry: &Entry, file_id: u64) -> bool {
        let folder = self.folder_of(id);
        if !entry.is_dir() {
            return folder.is_none();
        }
        folder.is_some_and(|folder| {
            let same = folder.file_id == file_id || folder.file_id == 0 || file_id == 0;
            same && self.is_link(id) == entry.is_link()
        })
    }

    fn remove_children(&mut self, folder: u32, mut gone: Vec<u32>) {
        if gone.is_empty() {
            return;
        }
        let out: HashSet<u32> = gone.iter().copied().collect();
        let stay: Vec<u32> = self
            .children(folder)
            .filter(|id| !out.contains(id))
            .collect();
        if let Some(first) = self.first_of(folder) {
            *first = NONE;
        }
        for id in stay {
            self.attach(id);
        }
        while let Some(id) = gone.pop() {
            // What is inside is gone too.
            gone.extend(self.children(id));
            let item = self.items[id as usize];
            if self.is_folder(&item) {
                let number = item.size;
                self.with_by_name(|index, by_name| {
                    let hash = index.name_hash(number);
                    if let Ok(place) = by_name.find_entry(hash, |other| *other == number) {
                        place.remove();
                    }
                });
                self.folders[number as usize].first = NONE;
            } else {
                self.set_size(id, 0);
            }
            self.items[id as usize].parent = DELETED;
            self.deleted += 1;
        }
    }

    /// How well a name matches, without what only the item knows.
    fn fit(name: &[u8], query: &Query, fuzzy: bool) -> Fit {
        for (pattern, excluded) in &query.patterns {
            if pattern.is_match(name) == *excluded {
                return Fit::NO;
            }
        }
        let mut score = 0;
        for word in &query.words {
            let at = word.finder.find(name);
            score += match (word.excluded, at) {
                (true, Some(_)) => return Fit::NO,
                (true, None) => 0,
                (false, Some(at)) => place_score(name, at, word.finder.needle().len()),
                (false, None) if fuzzy => match fuzzy_score(name, word.finder.needle()) {
                    Some(score) => score,
                    None => return Fit::NO,
                },
                (false, None) => return Fit::NO,
            };
        }
        // Short names are closer to what was typed.
        score -= name.len().min(200) as i32 / 4;
        Fit::new(score, ending_fits(name, query))
    }

    /// The score of an item, or `None` if it does not match.
    fn score(&self, id: u32, item: &Item, fits: &[Fit], query: &Query) -> Option<i32> {
        if item.parent == DELETED || item.parent == NO_PARENT {
            return None;
        }
        let fit = fits[item.name as usize];
        if fit.0 == Fit::NO.0 {
            return None;
        }
        let folder = self.is_folder(item);
        let score = fit.score(folder)?;
        if folder && !folder_fits(query) {
            return None;
        }
        let modified = item.modified;
        if query
            .size
            .is_some_and(|size| !size.contains(self.size(id, item)))
            || query.modified.is_some_and(|date| !date.contains(modified))
        {
            return None;
        }
        let unwanted = query.unwanted.iter().any(|unwanted| match unwanted {
            // Folders have no size of their own.
            Unwanted::Size(size) => !folder && size.contains(self.size(id, item)),
            Unwanted::Modified(date) => date.contains(modified),
            // `fit` and `folder_fits` look at these, and `in_folders` at the last one.
            Unwanted::Extensions(_) | Unwanted::Category(_) | Unwanted::Folder(_) => false,
        });
        (!unwanted).then_some(score + if folder { 5 } else { 0 })
    }

    /// Whether everything in this folder is in one of the folders that were asked for.
    fn in_folders(&self, parent: u32, query: &Query) -> bool {
        self.lower_path(parent).is_some_and(|path| {
            query.folders.iter().all(|folder| path.contains(folder))
                && !query.unwanted.iter().any(
                    |unwanted| matches!(unwanted, Unwanted::Folder(folder) if path.contains(folder)),
                )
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
        let fits: Vec<Vec<Fit>> = in_parts(self.names.len(), |names| {
            names
                .map(|name| Self::fit(self.names.lower(name as u32), query, fuzzy))
                .collect()
        });
        let fits = fits.concat();
        let parts = in_parts(self.items.len(), |items| {
            self.scan_part(items, &fits, query, limit)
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

    fn scan_part(&self, items: Range<usize>, fits: &[Fit], query: &Query, limit: usize) -> Hits {
        // The worst of the best is on top, to be replaced.
        let mut best: BinaryHeap<Reverse<Hit>> = BinaryHeap::new();
        let mut total = 0;
        let anywhere = query.folders.is_empty()
            && !(query.unwanted.iter()).any(|unwanted| matches!(unwanted, Unwanted::Folder(_)));
        // The items of a folder are mostly together, so the last answer is often the next one.
        let mut last = (NONE, false);
        let first = items.start;
        for (offset, item) in self.items[items].iter().enumerate() {
            let id = (first + offset) as u32;
            let Some(score) = self.score(id, item, fits, query) else {
                continue;
            };
            if !anywhere {
                let parent = item.parent;
                if last.0 != parent {
                    last = (parent, self.in_folders(parent, query));
                }
                if !last.1 {
                    continue;
                }
            }
            total += 1;
            let hit = Hit {
                score,
                id: Reverse(id),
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

    /// Leaves out deleted items and the names that only they had.
    pub fn save(&self, to: impl Write) -> io::Result<()> {
        let live = || {
            let items = self.items.iter().enumerate();
            items.filter(|(_, item)| item.parent != DELETED)
        };
        let mut items = vec![NONE; self.items.len()];
        let mut names = vec![NONE; self.names.len()];
        let (mut item_count, mut folder_count, mut large_count) = (0u32, 0u32, 0u32);
        let mut used = Vec::new();
        let mut text = 0u64;
        for (id, item) in live() {
            items[id] = item_count;
            item_count += 1;
            match self.is_folder(item) {
                true => folder_count += 1,
                false => large_count += u32::from(item.size == LARGE),
            }
            let name = &mut names[item.name as usize];
            if *name == NONE {
                *name = used.len() as u32;
                used.push(item.name);
                text += self.names.saved(item.name).1.len() as u64;
            }
        }

        let mut to = Summed::new(to);
        to.to.write_all(&file_header::encode(VERSION))?;
        for count in [
            self.sources.len() as u32,
            self.kinds.len() as u32,
            used.len() as u32,
            item_count,
            folder_count,
            large_count,
        ] {
            to.put(&count.to_le_bytes())?;
        }
        to.put(&text.to_le_bytes())?;
        for source in &self.sources {
            let position = source.position.unwrap_or_default();
            to.put(&source.scanned.to_le_bytes())?;
            to.put(&position.volume.to_le_bytes())?;
            to.put(&position.journal.to_le_bytes())?;
            to.put(&position.next.to_le_bytes())?;
        }
        for (attributes, tag) in &self.kinds {
            to.put(&attributes.to_le_bytes())?;
            to.put(&tag.to_le_bytes())?;
        }
        for name in &used {
            let (lower, bytes) = self.names.saved(*name);
            to.put(&lower.to_le_bytes())?;
            to.put(&(bytes.len() as u32).to_le_bytes())?;
        }
        for name in &used {
            to.put(self.names.saved(*name).1)?;
        }
        for (_, item) in live() {
            let folder = self.is_folder(item);
            let parent = items.get(item.parent as usize).copied();
            to.put(&parent.unwrap_or(NO_PARENT).to_le_bytes())?;
            to.put(&names[item.name as usize].to_le_bytes())?;
            to.put(&if folder { 0 } else { item.size }.to_le_bytes())?;
            to.put(&{ item.modified }.to_le_bytes())?;
            to.put(&{ item.kind }.to_le_bytes())?;
        }
        for (_, item) in live().filter(|(_, item)| self.is_folder(item)) {
            to.put(&self.folders[item.size as usize].file_id.to_le_bytes())?;
        }
        for (id, item) in live().filter(|(_, item)| item.size == LARGE) {
            if !self.is_folder(item) {
                to.put(&self.size(id as u32, item).to_le_bytes())?;
            }
        }
        to.finish()
    }

    /// `None` if the file is damaged or from another version. The index is then built again.
    pub fn load(mut from: impl Read) -> Option<Self> {
        let mut header = [0; file_header::LEN];
        from.read_exact(&mut header).ok()?;
        // A file of another version is not read any further.
        if file_header::decode(&header)? != VERSION {
            return None;
        }
        let mut bytes = Vec::new();
        from.take(LARGEST_FILE).read_to_end(&mut bytes).ok()?;
        let (data, check) = bytes.split_last_chunk::<8>()?;
        if u64::from_le_bytes(*check) != sum(data) {
            return None;
        }
        Self::from_data(data)
    }

    /// Every number is checked, so that no file can lead to a place that is not there. Memory is
    /// only taken for what is really in the file.
    fn from_data(data: &[u8]) -> Option<Self> {
        let mut data = Fields(data);
        let mut count = || Some(data.u32()? as usize);
        let [roots, kinds, names, items, folders, large] =
            [count()?, count()?, count()?, count()?, count()?, count()?];
        let text = usize::try_from(data.u64()?).ok()?;
        let sources = data.table::<32>(roots)?;
        let kinds = data.table::<8>(kinds)?;
        let names = data.table::<6>(names)?;
        let text = data.take(text)?;
        let items = data.table::<22>(items)?;
        let mut file_ids = data.table::<8>(folders)?;
        let mut large = data.table::<8>(large)?;
        if !data.0.is_empty() {
            return None;
        }
        let mut index = Self {
            names: Names::load(
                names.map(|mut name| {
                    let lower = name.u16().unwrap_or_default();
                    (lower, name.u32().unwrap_or_default())
                }),
                text,
            )?,
            items: Vec::with_capacity(items.len()),
            folders: Vec::with_capacity(folders),
            by_name: HashTable::with_capacity(folders),
            ..Self::default()
        };
        for mut source in sources {
            let scanned = source.i64()?;
            let position = Position {
                volume: source.u64()?,
                journal: source.u64()?,
                next: source.i64()?,
            };
            let position = (position != Position::default()).then_some(position);
            index.sources.push(Source { position, scanned });
        }
        for mut kind in kinds {
            index.kinds.push((kind.u32()?, kind.u32()?));
        }
        for mut item in items {
            let id = index.items.len() as u32;
            let (parent, name, size) = (item.u32()?, item.u32()?, item.u32()?);
            let (modified, kind) = (item.i64()?, item.u16()?);
            // A parent always comes first, so a path cannot run in a circle.
            let ordered = match parent {
                NO_PARENT => (id as usize) < index.sources.len(),
                parent => parent < id && index.is_folder(&index.items[parent as usize]),
            };
            if !ordered
                || name as usize >= index.names.len()
                || usize::from(kind) >= index.kinds.len()
            {
                return None;
            }
            index.items.push(Item {
                parent,
                name,
                next: NONE,
                size: 0,
                modified,
                kind,
            });
            index.attach(id);
            if index.kinds[usize::from(kind)].0 & FOLDER != 0 {
                index.add_folder(id, file_ids.next()?.u64()?);
            } else if size == LARGE {
                index.set_size(id, large.next()?.u64()?);
            } else {
                index.items[id as usize].size = size;
            }
        }
        let complete = file_ids.next().is_none() && large.next().is_none();
        (complete && index.roots().len() == index.sources.len()).then_some(index)
    }
}

/// Numbers from the bytes of a file. `None` at the end.
struct Fields<'a>(&'a [u8]);

impl<'a> Fields<'a> {
    fn take(&mut self, length: usize) -> Option<&'a [u8]> {
        let (taken, rest) = self.0.split_at_checked(length)?;
        self.0 = rest;
        Some(taken)
    }

    fn table<const N: usize>(
        &mut self,
        count: usize,
    ) -> Option<impl ExactSizeIterator<Item = Fields<'a>> + use<'a, N>> {
        let bytes = self.take(count.checked_mul(N)?)?;
        Some(bytes.as_chunks::<N>().0.iter().map(|row| Fields(row)))
    }

    fn number<const N: usize>(&mut self) -> Option<[u8; N]> {
        let (number, rest) = self.0.split_first_chunk()?;
        self.0 = rest;
        Some(*number)
    }

    fn u16(&mut self) -> Option<u16> {
        self.number().map(u16::from_le_bytes)
    }

    fn u32(&mut self) -> Option<u32> {
        self.number().map(u32::from_le_bytes)
    }

    fn u64(&mut self) -> Option<u64> {
        self.number().map(u64::from_le_bytes)
    }

    fn i64(&mut self) -> Option<i64> {
        self.number().map(i64::from_le_bytes)
    }
}

const BLOCK: usize = 64 * 1024;

/// Writes in blocks, and at the end the sum of all of them.
struct Summed<W> {
    to: W,
    block: Vec<u8>,
    hasher: DefaultHasher,
}

impl<W: Write> Summed<W> {
    fn new(to: W) -> Self {
        Self {
            to,
            block: Vec::with_capacity(BLOCK),
            hasher: DefaultHasher::new(),
        }
    }

    fn put(&mut self, mut bytes: &[u8]) -> io::Result<()> {
        while !bytes.is_empty() {
            let fits = bytes.len().min(BLOCK - self.block.len());
            self.block.extend(&bytes[..fits]);
            bytes = &bytes[fits..];
            if self.block.len() == BLOCK {
                self.write_block()?;
            }
        }
        Ok(())
    }

    fn write_block(&mut self) -> io::Result<()> {
        self.hasher.write(&self.block);
        self.to.write_all(&self.block)?;
        self.block.clear();
        Ok(())
    }

    fn finish(mut self) -> io::Result<()> {
        if !self.block.is_empty() {
            self.write_block()?;
        }
        self.to.write_all(&self.hasher.finish().to_le_bytes())?;
        self.to.flush()
    }
}

/// Finds accidental damage, not deliberate changes.
fn sum(data: &[u8]) -> u64 {
    let mut hasher = DefaultHasher::new();
    for block in data.chunks(BLOCK) {
        hasher.write(block);
    }
    hasher.finish()
}

/// Splits the numbers from zero to `count` into ranges, one for each thread.
fn in_parts<T: Send>(count: usize, work: impl Fn(Range<usize>) -> T + Sync) -> Vec<T> {
    const SMALLEST: usize = 16_384;
    let threads = std::thread::available_parallelism().map_or(4, |n| n.get().min(8));
    let size = count.div_ceil(threads).max(SMALLEST);
    if count <= size {
        return vec![work(0..count)];
    }
    std::thread::scope(|scope| {
        let work = &work;
        let parts = (0..count).step_by(size);
        let workers: Vec<_> = parts
            .map(|start| scope.spawn(move || work(start..(start + size).min(count))))
            .collect();
        workers
            .into_iter()
            .map(|worker| match worker.join() {
                Ok(part) => part,
                Err(panic) => std::panic::resume_unwind(panic),
            })
            .collect()
    })
}

/// Whether the filters for the kind of a file let this name through.
fn ending_fits(name: &[u8], query: &Query) -> bool {
    let of_kind =
        |unwanted: &Unwanted| matches!(unwanted, Unwanted::Extensions(_) | Unwanted::Category(_));
    let filtered = !query.extensions.is_empty()
        || !query.categories.is_empty()
        || query.unwanted.iter().any(of_kind);
    if !filtered {
        return true;
    }
    let extension = memchr::memrchr(b'.', name)
        .filter(|dot| *dot > 0)
        .and_then(|dot| std::str::from_utf8(&name[dot + 1..]).ok());
    let is_one_of = |others: &[String]| {
        extension.is_some_and(|extension| others.iter().any(|other| other == extension))
    };
    let category = extension.map_or(Category::Other, Category::of);
    (query.extensions.is_empty() || is_one_of(&query.extensions))
        && (query.categories.is_empty() || query.categories.contains(&category))
        && !query.unwanted.iter().any(|unwanted| match unwanted {
            Unwanted::Extensions(others) => is_one_of(others),
            Unwanted::Category(other) => category == *other,
            _ => false,
        })
}

/// Whether the filters for the kind of a file let folders through.
fn folder_fits(query: &Query) -> bool {
    query.size.is_none()
        && query.content.is_none()
        && query.extensions.is_empty()
        && (query.categories.is_empty() || query.categories.contains(&Category::Folder))
        && !(query.unwanted.iter())
            .any(|unwanted| matches!(unwanted, Unwanted::Category(Category::Folder)))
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

    /// As from a file system without numbers.
    fn plain(entries: &[Entry]) -> Vec<(Entry, u64)> {
        entries.iter().map(|entry| (entry.clone(), 0)).collect()
    }

    fn sample() -> Index {
        let mut index = Index::default();
        let root = index.add_root(Path::new(r"C:\"), 0);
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

    fn all(index: &Index) -> Vec<(PathBuf, u64)> {
        let mut all: Vec<_> = index.all().map(|f| (f.path, f.entry.size)).collect();
        all.sort();
        all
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
            &plain(&[entry("photo.JPG", false, 7), entry("inner", true, 0)]),
        );
        assert_eq!(new.len(), 1);
        assert_eq!(new[0].1, Path::new(r"C:\Work\inner"));
        index.add(new[0].0, &entry("deep.txt", false, 1)).unwrap();
        assert_eq!(names(&index, "report"), ["reports"]);
        assert_eq!(names(&index, "photo size:<10"), ["photo.JPG"]);
        assert_eq!(names(&index, "deep"), ["deep.txt"]);
        // Everything below a removed folder is gone too.
        let root = index.folder(Path::new(r"C:\")).unwrap();
        index.replace_children(root, &plain(&[entry("reports", true, 0)]));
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
            for (id, path) in index.replace_children(root, &plain(&now)) {
                assert_eq!(path, Path::new(r"C:\a"));
                index.replace_children(id, &plain(&[entry("in a", false, 1)]));
            }
            if round == 30 {
                let mut bytes = Vec::new();
                index.save(&mut bytes).unwrap();
                let before = all(&index);
                index = Index::load(&bytes[..]).unwrap();
                assert_eq!(all(&index), before);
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
        let mut fresh = Index::default();
        fresh.add_root(Path::new(r"C:\"), 0);
        fresh.take_over(&index, |_| true);
        assert_eq!((fresh.len(), fresh.items.len()), (index.len(), index.len()));
        assert_eq!(all(&fresh), all(&index));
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
        let mut old = bytes.clone();
        old[8] = 1;
        assert!(Index::load(&old[..]).is_none());
    }

    #[test]
    fn wrong_numbers_in_a_file_never_lead_out_of_it() {
        let mut index = sample();
        index.sources[0].scanned = 5;
        index.add(0, &entry("large", false, u64::MAX - 5)).unwrap();
        let mut bytes = Vec::new();
        index.save(&mut bytes).unwrap();
        let data = &bytes[file_header::LEN..bytes.len() - 8];
        assert_eq!(all(&Index::from_data(data).unwrap()), all(&index));
        // As if a program had written it with a valid sum.
        for at in 0..data.len() {
            for value in [0, 1, 0x10, 0x7f, 0xff] {
                let mut damaged = data.to_vec();
                damaged[at] = value;
                if let Some(index) = Index::from_data(&damaged) {
                    names(&index, "report");
                    names(&index, "size:>1 -path:nowhere");
                    index.folder(Path::new(r"C:\work"));
                    index.file_ids(0);
                    index.save(io::sink()).unwrap();
                }
            }
            assert!(Index::from_data(&data[..at]).is_none());
        }
    }

    #[test]
    fn large_sizes_are_kept() {
        let mut index = sample();
        let sizes = [0, 4_294_967_294, 4_294_967_295, 4_294_967_296, u64::MAX];
        let listed = |sizes: &[u64]| {
            let entries = sizes.iter().enumerate();
            let entries = entries.map(|(n, size)| (entry(format!("big {n}"), false, *size), 0));
            entries.collect::<Vec<_>>()
        };
        let check = |index: &Index, sizes: &[u64]| {
            let big = index
                .all()
                .filter(|f| f.entry.name.to_string_lossy().starts_with("big"));
            let big: Vec<u64> = big.map(|found| found.entry.size).collect();
            assert_eq!(big, sizes);
        };
        index.replace_children(0, &listed(&sizes));
        check(&index, &sizes);
        assert_eq!(names(&index, "big size:>4gb").len(), 2);
        let mut bytes = Vec::new();
        index.save(&mut bytes).unwrap();
        check(&Index::load(&bytes[..]).unwrap(), &sizes);
        let turned: Vec<u64> = sizes.iter().rev().copied().collect();
        index.replace_children(0, &listed(&turned));
        check(&index, &turned);
        assert_eq!(index.large.len(), 3);
        index.replace_children(0, &[]);
        assert!(index.large.is_empty());
    }

    #[test]
    fn another_folder_with_the_same_name_is_not_the_same() {
        let mut index = Index::default();
        let root = index.add_root(Path::new(r"C:\"), 1);
        let folder = |name: &str, id| (entry(name, true, 0), id);
        for (id, path) in index.replace_children(root, &[folder("one", 2), folder("two", 3)]) {
            let name = path.file_name().unwrap().to_string_lossy();
            let inside = entry(format!("inside {name}"), false, 1);
            index.replace_children(id, &[(inside, 9)]);
        }
        // The same again changes nothing.
        let same = [folder("two", 3), folder("one", 2)];
        assert_eq!(index.replace_children(root, &same), []);
        assert_eq!(names(&index, "inside").len(), 2);
        // "two" was renamed to "one".
        let new = index.replace_children(root, &[folder("one", 3)]);
        assert_eq!(new.len(), 1);
        assert_eq!(names(&index, "inside"), [""; 0]);
        assert_eq!(index.file_ids(0).unwrap()[&3], new[0].0);
    }

    #[test]
    fn folders_that_differ_only_in_capitals_are_told_apart() {
        let mut index = Index::default();
        let root = index.add_root(Path::new(r"C:\"), 0);
        let small = index.add(root, &entry("src", true, 0)).unwrap();
        let large = index.add(root, &entry("SRC", true, 0)).unwrap();
        assert_eq!(index.folder(Path::new(r"C:\src")), Some(small));
        assert_eq!(index.folder(Path::new(r"C:\SRC")), Some(large));
        assert!(index.folder(Path::new(r"C:\Src")).is_some());
        index.replace_children(root, &plain(&[entry("SRC", true, 0)]));
        assert_eq!(index.folder(Path::new(r"C:\src")), Some(large));
    }
}
