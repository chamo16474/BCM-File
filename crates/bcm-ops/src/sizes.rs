// Copyright (c) 2026 Buddhimal Chamod Madagedara. All rights reserved.

//! Measures how much space folders use, and places them as a treemap.

use std::cmp::Reverse;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Mutex, PoisonError};

use bcm_fs::walk::{self, Work};

use crate::Control;

const THREADS: usize = 4;
/// Files that are kept by name for every folder. The rest counts only in the sum.
const FILES_KEPT: usize = 40;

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
        for entry in entries.iter().filter(|entry| !entry.is_link()) {
            if entry.is_dir() {
                names.push(&entry.name);
            } else {
                files += 1;
                if !entry.is_online_only() {
                    size += entry.size;
                    largest.push(File {
                        name: entry.name.to_string_lossy().into_owned(),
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
        (own.size, own.files, own.largest) = (size, files, largest);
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
        let (size, files) = (folders[index].size, folders[index].files);
        if let Some(parent) = folders[index].parent {
            folders[parent].size += size;
            folders[parent].files += files;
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

    /// The largest files of all, with the folder that they are in.
    pub fn largest(&self, count: usize) -> Vec<(usize, &File)> {
        let mut all: Vec<(usize, &File)> = self
            .folders
            .iter()
            .enumerate()
            .flat_map(|(index, folder)| folder.largest.iter().map(move |file| (index, file)))
            .collect();
        all.sort_by_key(|(_, file)| Reverse(file.size));
        all.truncate(count);
        all
    }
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
        let largest = sizes.largest(2);
        assert_eq!((largest[0].0, largest[0].1.name.as_str()), (deep, "c"));
        assert_eq!(largest[1].1.name, "b");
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
