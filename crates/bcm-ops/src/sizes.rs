// Copyright (c) 2026 Buddhimal Chamod Madagedara. All rights reserved.

//! Measures how much space folders use and for what, and places them as rings or as a treemap.

use std::cmp::Reverse;
use std::f32::consts::TAU;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Mutex, PoisonError};

use bcm_core::category::Category;
use bcm_fs::walk::{self, Work};

use crate::Control;

const THREADS: usize = 4;
/// Files that are kept by name for every folder. The rest counts only in the sum.
const FILES_KEPT: usize = 40;

/// The kinds of files that are counted apart, in the order in which they are shown.
pub const KINDS: [Category; 8] = [
    Category::Video,
    Category::Image,
    Category::Audio,
    Category::Document,
    Category::Archive,
    Category::Program,
    Category::Code,
    Category::Other,
];

/// Where the kind of a file stands in `KINDS`.
pub fn kind_of(name: &str) -> usize {
    let ending = Path::new(name).extension().unwrap_or_default();
    let kind = Category::of(&ending.to_string_lossy());
    let place = KINDS.iter().position(|other| *other == kind);
    place.unwrap_or(KINDS.len() - 1)
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct File {
    pub name: String,
    pub size: u64,
}

#[derive(Clone, Debug, Default)]
pub struct Folder {
    pub name: String,
    pub parent: Option<usize>,
    pub children: Vec<usize>,
    /// With everything in it.
    pub size: u64,
    pub files: u64,
    /// The size again, divided by `KINDS`.
    pub kinds: [u64; KINDS.len()],
    /// The largest files directly in it, largest first.
    pub largest: Vec<File>,
}

/// All folders below one. The first one is that folder itself, and parents come first.
#[derive(Debug, Default)]
pub struct Sizes {
    pub root: PathBuf,
    pub folders: Vec<Folder>,
    /// Folders that could not be read.
    pub unread: u64,
}

/// Only the total size of a folder, counted like `measure` does. `None` if it was stopped.
pub fn total(root: &Path, threads: usize, stop: impl Fn() -> bool + Sync) -> Option<u64> {
    let sum = AtomicU64::new(0);
    Work::new(vec![root.to_owned()]).run(threads, &stop, |path: PathBuf| {
        let entries = walk::read(&path).unwrap_or_default();
        let files = entries.iter().filter(|entry| !entry.is_dir());
        let local = files.filter(|file| !file.is_link() && !file.is_online_only());
        sum.fetch_add(local.map(|file| file.size).sum(), Ordering::Relaxed);
        let folders = entries.iter().filter(|e| e.is_dir() && !e.is_link());
        folders.map(|folder| path.join(&folder.name)).collect()
    });
    (!stop()).then(|| sum.into_inner())
}

/// Links are not followed. Files that are only online use no space here, so they do not count.
/// `None` if it was cancelled.
pub fn measure(root: &Path, control: &Control) -> Option<Sizes> {
    let folders = Mutex::new(vec![Folder {
        name: root.to_string_lossy().into_owned(),
        ..Default::default()
    }]);
    let unread = AtomicU64::new(0);
    let stop = || control.is_cancelled();
    Work::new(vec![(root.to_owned(), 0)]).run(THREADS, stop, |(path, index): (PathBuf, usize)| {
        let Ok(entries) = walk::read(&path) else {
            unread.fetch_add(1, Ordering::Relaxed);
            return Vec::new();
        };
        let mut names = Vec::new();
        let mut largest: Vec<File> = Vec::new();
        let (mut size, mut files) = (0, 0);
        let mut kinds = [0; KINDS.len()];
        for entry in entries.iter().filter(|entry| !entry.is_link()) {
            if entry.is_dir() {
                names.push(&entry.name);
            } else {
                files += 1;
                if !entry.is_online_only() {
                    let name = entry.name.to_string_lossy().into_owned();
                    size += entry.size;
                    kinds[kind_of(&name)] += entry.size;
                    largest.push(File {
                        name,
                        size: entry.size,
                    });
                }
            }
        }
        largest.sort_by_key(|file| Reverse(file.size));
        largest.truncate(FILES_KEPT);
        let _ = control.advance(size);
        let mut folders = folders.lock().unwrap_or_else(PoisonError::into_inner);
        let first = folders.len();
        folders.extend(names.iter().map(|name| Folder {
            name: name.to_string_lossy().into_owned(),
            parent: Some(index),
            ..Default::default()
        }));
        let own = &mut folders[index];
        (own.size, own.files, own.kinds, own.largest) = (size, files, kinds, largest);
        own.children = (first..first + names.len()).collect();
        let more = names.iter().enumerate();
        more.map(|(at, name)| (path.join(name), first + at))
            .collect()
    });
    if control.is_cancelled() {
        return None;
    }
    let mut folders = folders.into_inner().unwrap_or_else(PoisonError::into_inner);
    for index in (1..folders.len()).rev() {
        let (size, files, kinds) = {
            let folder = &folders[index];
            (folder.size, folder.files, folder.kinds)
        };
        if let Some(parent) = folders[index].parent {
            let parent = &mut folders[parent];
            parent.size += size;
            parent.files += files;
            for (sum, more) in parent.kinds.iter_mut().zip(kinds) {
                *sum += more;
            }
        }
    }
    let sizes: Vec<u64> = folders.iter().map(|folder| folder.size).collect();
    for folder in &mut folders {
        folder.children.sort_by_key(|child| Reverse(sizes[*child]));
    }
    Some(Sizes {
        root: root.to_owned(),
        folders,
        unread: unread.into_inner(),
    })
}

impl Folder {
    /// The kind that uses the most space in it.
    pub fn main_kind(&self) -> usize {
        let kinds = self.kinds.iter().enumerate();
        // The first one of equals, so that an empty folder has a kind as well.
        kinds
            .rev()
            .max_by_key(|(_, size)| **size)
            .map_or(0, |(kind, _)| kind)
    }
}

impl Sizes {
    pub fn path(&self, index: usize) -> PathBuf {
        let mut names = Vec::new();
        let mut at = index;
        while let Some(parent) = self.folders[at].parent {
            names.push(&self.folders[at].name);
            at = parent;
        }
        names
            .iter()
            .rev()
            .fold(self.root.clone(), |path, name| path.join(name))
    }

    /// A folder and all folders below it.
    fn below(&self, from: usize) -> Vec<usize> {
        let mut all = vec![from];
        let mut at = 0;
        while at < all.len() {
            all.extend(&self.folders[all[at]].children);
            at += 1;
        }
        all
    }

    /// The largest files in a folder and below it, with the folder that they are in. Only files
    /// of one kind, if it is given.
    pub fn largest(&self, from: usize, kind: Option<usize>, count: usize) -> Vec<(usize, &File)> {
        let mut all: Vec<(usize, &File)> = self
            .below(from)
            .into_iter()
            .flat_map(|index| {
                self.folders[index]
                    .largest
                    .iter()
                    .map(move |file| (index, file))
            })
            .filter(|(_, file)| kind.is_none_or(|kind| kind_of(&file.name) == kind))
            .collect();
        all.sort_by_key(|(_, file)| Reverse(file.size));
        all.truncate(count);
        all
    }

    fn find(&self, path: &Path) -> Option<usize> {
        let mut at = 0;
        for name in path.strip_prefix(&self.root).ok()?.iter() {
            let name = name.to_string_lossy();
            let children = &self.folders[at].children;
            at = *children
                .iter()
                .find(|child| self.folders[**child].name == *name)?;
        }
        Some(at)
    }

    /// Counts a file or a folder no longer, because it was deleted.
    pub fn forget(&mut self, path: &Path) {
        let Some(parent) = path.parent().and_then(|parent| self.find(parent)) else {
            return;
        };
        let name = path.file_name().unwrap_or_default().to_string_lossy();
        let (size, files, kinds);
        if let Some(folder) = self.find(path) {
            let gone = &self.folders[folder];
            (size, files, kinds) = (gone.size, gone.files, gone.kinds);
            self.folders[parent]
                .children
                .retain(|child| *child != folder);
        } else {
            let known = &mut self.folders[parent].largest;
            let Some(at) = known.iter().position(|file| file.name == *name) else {
                return;
            };
            let file = known.remove(at);
            (size, files) = (file.size, 1);
            let mut only = [0; KINDS.len()];
            only[kind_of(&file.name)] = size;
            kinds = only;
        }
        let mut next = Some(parent);
        while let Some(index) = next {
            let folder = &mut self.folders[index];
            folder.size = folder.size.saturating_sub(size);
            folder.files = folder.files.saturating_sub(files);
            for (sum, less) in folder.kinds.iter_mut().zip(kinds) {
                *sum = sum.saturating_sub(less);
            }
            next = folder.parent;
        }
        // The parents may no longer be the largest ones beside them.
        let sizes: Vec<u64> = self.folders.iter().map(|folder| folder.size).collect();
        let mut next = Some(parent);
        while let Some(index) = next {
            let folder = &mut self.folders[index];
            folder.children.sort_by_key(|child| Reverse(sizes[*child]));
            next = folder.parent;
        }
    }
}

/// What a part of the rings stands for.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Part {
    Folder(usize),
    /// A folder, and which of its largest files.
    File(usize, usize),
    /// Everything in this folder that is too small to be shown.
    Rest(usize),
}

/// A piece of a ring. The angles go clockwise from the top, in radians.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Slice {
    pub part: Part,
    /// The folder around it is one level further in. The innermost ring is level 0.
    pub level: usize,
    pub start: f32,
    pub end: f32,
    pub size: u64,
    pub kind: usize,
}

/// Shows what is in a folder as rings around it. A piece is as wide as its part of the folder.
/// Pieces below `narrowest` radians are put together.
pub fn rings(sizes: &Sizes, at: usize, levels: usize, narrowest: f32) -> Vec<Slice> {
    let mut slices = Vec::new();
    let mut open = vec![(at, 0, 0., TAU)];
    while let Some((index, level, start, end)) = open.pop() {
        let folder = &sizes.folders[index];
        if level >= levels || folder.size == 0 {
            continue;
        }
        let folders = folder.children.iter().map(|&child| {
            let inner = &sizes.folders[child];
            (Part::Folder(child), inner.size, inner.main_kind())
        });
        let files = folder.largest.iter().enumerate();
        let files = files.map(|(at, file)| (Part::File(index, at), file.size, kind_of(&file.name)));
        let mut parts: Vec<_> = folders.chain(files).collect();
        parts.sort_by_key(|(_, size, _)| Reverse(*size));
        let wide = |size: u64| (f64::from(end - start) * size as f64 / folder.size as f64) as f32;
        let mut from = start;
        let mut left = folder.size;
        for (part, size, kind) in parts {
            if wide(size) < narrowest {
                break;
            }
            let to = (from + wide(size)).min(end);
            slices.push(Slice {
                part,
                level,
                start: from,
                end: to,
                size,
                kind,
            });
            if let Part::Folder(child) = part {
                open.push((child, level + 1, from, to));
            }
            from = to;
            left = left.saturating_sub(size);
        }
        if end - from >= narrowest {
            slices.push(Slice {
                part: Part::Rest(index),
                level,
                start: from,
                end,
                size: left,
                kind: KINDS.len() - 1,
            });
        }
    }
    slices
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Rect {
    pub x: f32,
    pub y: f32,
    pub width: f32,
    pub height: f32,
}

/// Divides an area by the sizes, which must be sorted from large to small, into rectangles that
/// are close to squares (Bruls, Huizing and van Wijk, 2000).
pub fn treemap(sizes: &[u64], area: Rect) -> Vec<Rect> {
    let total: f64 = sizes.iter().map(|size| *size as f64).sum();
    let mut result = Vec::with_capacity(sizes.len());
    if total <= 0. {
        return vec![
            Rect {
                width: 0.,
                height: 0.,
                ..area
            };
            sizes.len()
        ];
    }
    let scale = f64::from(area.width) * f64::from(area.height) / total;
    let areas: Vec<f64> = sizes.iter().map(|size| *size as f64 * scale).collect();
    let (mut x, mut y) = (f64::from(area.x), f64::from(area.y));
    let (mut width, mut height) = (f64::from(area.width), f64::from(area.height));
    let mut start = 0;
    while start < areas.len() {
        let side = width.min(height).max(f64::EPSILON);
        // How far the worst rectangle of a row is from a square.
        let worst = |sum: f64, end: usize| {
            let thick = sum / side;
            let ratio = |area: f64| {
                let long = area / thick;
                (thick / long).max(long / thick)
            };
            ratio(areas[start]).max(ratio(areas[end - 1]))
        };
        let mut end = start + 1;
        let mut sum = areas[start];
        while end < areas.len() && areas[end] > 0. {
            let more = sum + areas[end];
            if worst(more, end + 1) > worst(sum, end) {
                break;
            }
            sum = more;
            end += 1;
        }
        let thick = (sum / side).min(width.max(height));
        let mut along = 0.;
        for area in &areas[start..end] {
            let long = if thick > 0. { area / thick } else { 0. };
            let (rx, ry, rw, rh) = match width >= height {
                true => (x, y + along, thick, long),
                false => (x + along, y, long, thick),
            };
            result.push(Rect {
                x: rx as f32,
                y: ry as f32,
                width: rw as f32,
                height: rh as f32,
            });
            along += long;
        }
        if width >= height {
            x += thick;
            width = (width - thick).max(0.);
        } else {
            y += thick;
            height = (height - thick).max(0.);
        }
        start = end;
    }
    result
}

#[cfg(test)]
mod tests {
    use std::fs;

    use super::*;

    #[test]
    fn folders_count_everything_in_them() {
        let folder = tempfile::tempdir().unwrap();
        let root = folder.path();
        fs::create_dir_all(root.join("big/deep")).unwrap();
        fs::create_dir_all(root.join("small")).unwrap();
        for (name, size) in [
            ("a", 10),
            ("big/b", 200),
            ("big/deep/c", 3000),
            ("small/d", 5),
        ] {
            fs::write(root.join(name), vec![1; size]).unwrap();
        }
        let sizes = measure(root, &Control::default()).unwrap();
        let top = &sizes.folders[0];
        assert_eq!((top.size, top.files), (3215, 4));
        let big = top.children[0];
        assert_eq!(
            (sizes.folders[big].name.as_str(), sizes.folders[big].size),
            ("big", 3200)
        );
        let deep = sizes.folders[big].children[0];
        assert_eq!(sizes.path(deep), root.join("big").join("deep"));
        let largest = sizes.largest(0, None, 2);
        assert_eq!((largest[0].0, largest[0].1.name.as_str()), (deep, "c"));
        assert_eq!(largest[1].1.name, "b");
    }

    fn some_sizes() -> (tempfile::TempDir, Sizes) {
        let folder = tempfile::tempdir().unwrap();
        let root = folder.path();
        fs::create_dir_all(root.join("films/old")).unwrap();
        fs::create_dir_all(root.join("notes")).unwrap();
        for (name, size) in [
            ("films/a.mp4", 500),
            ("films/old/b.mkv", 300),
            ("films/old/c.txt", 10),
            ("notes/d.txt", 150),
            ("e", 40),
        ] {
            fs::write(root.join(name), vec![1; size]).unwrap();
        }
        let sizes = measure(root, &Control::default()).unwrap();
        (folder, sizes)
    }

    #[test]
    fn kinds_are_counted_apart() {
        let (_folder, sizes) = some_sizes();
        let place = |kind| KINDS.iter().position(|other| *other == kind).unwrap();
        let (video, text) = (place(Category::Video), place(Category::Document));
        let top = &sizes.folders[0];
        assert_eq!((top.kinds[video], top.kinds[text]), (800, 160));
        assert_eq!(top.kinds.iter().sum::<u64>(), top.size);
        assert_eq!(top.main_kind(), video);
        let films = sizes.find(&sizes.root.join("films")).unwrap();
        let names = |from, kind| -> Vec<String> {
            let files = sizes.largest(from, kind, 9).into_iter();
            files.map(|(_, file)| file.name.clone()).collect()
        };
        assert_eq!(names(0, Some(text)), ["d.txt", "c.txt"]);
        assert_eq!(names(films, None), ["a.mp4", "b.mkv", "c.txt"]);
    }

    #[test]
    fn what_was_deleted_no_longer_counts() {
        let (_folder, mut sizes) = some_sizes();
        let root = sizes.root.clone();
        sizes.forget(&root.join("films/a.mp4"));
        assert_eq!((sizes.folders[0].size, sizes.folders[0].files), (500, 4));
        sizes.forget(&root.join("films"));
        assert_eq!((sizes.folders[0].size, sizes.folders[0].files), (190, 2));
        assert_eq!(sizes.folders[0].kinds.iter().sum::<u64>(), 190);
        assert_eq!(sizes.largest(0, None, 9).len(), 2);
        // Neither of these is there, so nothing changes.
        sizes.forget(&root.join("films/old"));
        sizes.forget(&root.join("unknown"));
        sizes.forget(Path::new("Z:/other"));
        assert_eq!(sizes.folders[0].size, 190);
    }

    #[test]
    fn rings_divide_every_folder_completely() {
        let (_folder, sizes) = some_sizes();
        let slices = rings(&sizes, 0, 3, 0.1);
        let width = |level: usize| -> f32 {
            let ring = slices.iter().filter(|slice| slice.level == level);
            ring.map(|slice| slice.end - slice.start).sum()
        };
        assert!((width(0) - TAU).abs() < 0.001);
        // Around a file there is nothing.
        assert!(width(1) < TAU);
        assert_eq!(slices.iter().map(|slice| slice.level).max(), Some(2));
        for slice in slices.iter().filter(|slice| slice.level > 0) {
            let inside = slices.iter().any(|outer| {
                matches!(outer.part, Part::Folder(_))
                    && outer.level + 1 == slice.level
                    && outer.start <= slice.start + 0.001
                    && outer.end >= slice.end - 0.001
            });
            assert!(inside, "{slice:?}");
        }
        // Ten bytes are too narrow, but they are not hidden.
        let few = rings(&sizes, 0, 1, 1.);
        assert!(matches!(few.last().unwrap().part, Part::Rest(0)));
        assert_eq!(few.iter().map(|slice| slice.size).sum::<u64>(), 1000);
        assert!(
            rings(
                &Sizes {
                    folders: vec![Folder::default()],
                    ..Default::default()
                },
                0,
                3,
                0.1
            )
            .is_empty()
        );
    }

    #[test]
    fn the_treemap_fills_its_area_without_overlap() {
        let area = Rect {
            x: 10.,
            y: 20.,
            width: 600.,
            height: 400.,
        };
        let sizes = [500, 300, 120, 60, 60, 30, 10, 1, 0];
        let rects = treemap(&sizes, area);
        assert_eq!(rects.len(), sizes.len());
        let total: f32 = rects.iter().map(|rect| rect.width * rect.height).sum();
        assert!((total - 240_000.).abs() < 100., "{total}");
        for (index, a) in rects.iter().enumerate() {
            assert!(a.x >= 9.9 && a.y >= 19.9);
            assert!(a.x + a.width <= 610.1 && a.y + a.height <= 420.1, "{a:?}");
            for b in &rects[..index] {
                let apart = a.x + a.width <= b.x + 0.1
                    || b.x + b.width <= a.x + 0.1
                    || a.y + a.height <= b.y + 0.1
                    || b.y + b.height <= a.y + 0.1;
                assert!(apart, "{a:?} {b:?}");
            }
        }
        // The large ones are close to squares.
        assert!(
            rects[..4]
                .iter()
                .all(|r| (r.width / r.height).max(r.height / r.width) < 3.)
        );
        assert_eq!(treemap(&[0, 0], area).len(), 2);
    }
}
