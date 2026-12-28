// Copyright (c) 2026 Buddhimal Chamod Madagedara. All rights reserved.

//! Tags, colors, ratings and comments of files and folders. They are kept in one file of ours,
//! so that no file of the user is changed, and they also work on drives without extra streams.

use std::collections::HashMap;
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

use crate::merge::lock_beside;
use crate::settings::{SettingsError, write_whole};

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum Color {
    Red,
    Orange,
    Yellow,
    Green,
    Blue,
    Purple,
    Gray,
}

impl Color {
    pub const ALL: [(&str, Self); 7] = [
        ("Red", Self::Red),
        ("Orange", Self::Orange),
        ("Yellow", Self::Yellow),
        ("Green", Self::Green),
        ("Blue", Self::Blue),
        ("Purple", Self::Purple),
        ("Gray", Self::Gray),
    ];
}

pub const MOST_STARS: u8 = 5;

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default, rename_all = "kebab-case")]
pub struct Mark {
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub tags: Vec<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub color: Option<Color>,
    /// From 1 to 5. Zero is no rating.
    #[serde(skip_serializing_if = "is_zero")]
    pub stars: u8,
    #[serde(skip_serializing_if = "String::is_empty")]
    pub comment: String,
    /// Drive and file number, to find the item after another program has moved it.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub id: Option<String>,
}

fn is_zero(number: &u8) -> bool {
    *number == 0
}

impl Mark {
    pub fn is_empty(&self) -> bool {
        self.tags.is_empty() && self.color.is_none() && self.stars == 0 && self.comment.is_empty()
    }
}

/// Splits what the user typed. Double tags are left out.
pub fn tags_of(text: &str) -> Vec<String> {
    let mut tags: Vec<String> = Vec::new();
    for tag in text
        .split([',', ';'])
        .map(str::trim)
        .filter(|t| !t.is_empty())
    {
        if !tags
            .iter()
            .any(|known| known.to_lowercase() == tag.to_lowercase())
        {
            tags.push(tag.to_owned());
        }
    }
    tags
}

#[derive(Serialize, Deserialize)]
struct Line {
    path: PathBuf,
    #[serde(flatten)]
    mark: Mark,
}

#[derive(Default, Serialize, Deserialize)]
#[serde(default)]
struct Lines {
    items: Vec<Line>,
}

/// All marks, by folder and then by name in lower case, because Windows ignores the case.
#[derive(Clone, Debug, Default)]
pub struct Marks {
    folders: HashMap<String, HashMap<String, (PathBuf, Mark)>>,
}

fn key(path: &Path) -> Option<(String, String)> {
    // Names that are not valid Unicode cannot be written into the file without loss.
    let path = path.to_str()?.to_lowercase();
    let at = path.rfind('\\')?;
    Some((path[..at].to_owned(), path[at + 1..].to_owned()))
}

impl Marks {
    pub fn is_empty(&self) -> bool {
        self.folders.is_empty()
    }

    /// The marked items of a folder, by name in lower case.
    pub fn in_folder(&self, folder: &Path) -> Option<&HashMap<String, (PathBuf, Mark)>> {
        if self.folders.is_empty() {
            return None;
        }
        let folder = folder.to_str()?.to_lowercase();
        self.folders.get(folder.trim_end_matches('\\'))
    }

    pub fn get(&self, path: &Path) -> Option<&Mark> {
        let (folder, name) = key(path)?;
        Some(&self.folders.get(&folder)?.get(&name)?.1)
    }

    /// Sets or removes the mark of an item. Returns false if its name cannot be stored.
    pub fn set(&mut self, path: &Path, mark: Mark) -> bool {
        let Some((folder, name)) = key(path) else {
            return false;
        };
        if mark.is_empty() {
            if let Some(items) = self.folders.get_mut(&folder) {
                items.remove(&name);
                if items.is_empty() {
                    self.folders.remove(&folder);
                }
            }
        } else {
            let items = self.folders.entry(folder).or_default();
            items.insert(name, (path.to_owned(), mark));
        }
        true
    }

    pub fn all(&self) -> impl Iterator<Item = &(PathBuf, Mark)> {
        self.folders.values().flat_map(HashMap::values)
    }

    /// An item is somewhere else now, with everything in it. Returns whether that mattered.
    pub fn moved(&mut self, from: &Path, to: &Path) -> bool {
        let moved = self.take(from);
        for (path, mark) in &moved {
            // `take` compares without case, so the rest is found by counting.
            let rest: PathBuf = path.components().skip(from.components().count()).collect();
            let new = if rest.as_os_str().is_empty() {
                to.to_owned()
            } else {
                to.join(rest)
            };
            self.set(&new, mark.clone());
        }
        !moved.is_empty()
    }

    /// Removes the marks of an item and of everything in it.
    pub fn forget(&mut self, path: &Path) -> bool {
        !self.take(path).is_empty()
    }

    fn take(&mut self, path: &Path) -> Vec<(PathBuf, Mark)> {
        let mut taken = Vec::new();
        let Some((folder, name)) = key(path) else {
            return taken;
        };
        if let Some(items) = self.folders.get_mut(&folder) {
            taken.extend(items.remove(&name));
            if items.is_empty() {
                self.folders.remove(&folder);
            }
        }
        let whole = format!("{folder}\\{name}");
        let below = format!("{whole}\\");
        self.folders.retain(|folder, items| {
            let inside = *folder == whole || folder.starts_with(&below);
            if inside {
                taken.extend(items.drain().map(|(_, item)| item));
            }
            !inside
        });
        taken
    }

    pub fn load(path: &Path) -> Result<Self, SettingsError> {
        let text = match std::fs::read_to_string(path) {
            Ok(text) => text,
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
                return Ok(Self::default());
            }
            Err(source) => {
                return Err(SettingsError::Io {
                    path: path.to_owned(),
                    source,
                });
            }
        };
        let lines: Lines = toml::from_str(&text).map_err(|source| SettingsError::Invalid {
            path: path.to_owned(),
            source: Box::new(source),
        })?;
        let mut marks = Self::default();
        for line in lines.items {
            marks.set(&line.path, line.mark);
        }
        Ok(marks)
    }

    /// The stored path and the mark.
    fn entry(&self, path: &Path) -> Option<&(PathBuf, Mark)> {
        let (folder, name) = key(path)?;
        self.folders.get(&folder)?.get(&name)
    }

    /// Writes what was changed since `base`, which is what this window has read or written last.
    /// What other windows have written meanwhile stays.
    pub fn save_changes(&self, path: &Path, base: &mut Self) -> Result<(), SettingsError> {
        let _lock = lock_beside(path).map_err(|source| SettingsError::Io {
            path: path.to_owned(),
            source,
        })?;
        let mut whole = match path.exists() {
            true => Self::load(path)?,
            // Somebody has removed the file, so all of it is written again.
            false => base.clone(),
        };
        for (item, _) in base.all().filter(|(item, _)| self.entry(item).is_none()) {
            whole.set(item, Mark::default());
        }
        for entry in self.all() {
            if base.entry(&entry.0) != Some(entry) {
                whole.set(&entry.0, entry.1.clone());
            }
        }
        whole.save(path)?;
        base.clone_from(self);
        Ok(())
    }

    fn save(&self, path: &Path) -> Result<(), SettingsError> {
        let mut items: Vec<Line> = self
            .all()
            .map(|(path, mark)| Line {
                path: path.clone(),
                mark: mark.clone(),
            })
            .collect();
        items.sort_by(|a, b| a.path.cmp(&b.path));
        let text = toml::to_string(&Lines { items })?;
        write_whole(path, &text).map_err(|source| SettingsError::Io {
            path: path.to_owned(),
            source,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn mark(tags: &str) -> Mark {
        Mark {
            tags: tags_of(tags),
            ..Default::default()
        }
    }

    #[test]
    fn two_windows_keep_the_marks_of_each_other() {
        let folder = tempfile::tempdir().unwrap();
        let store = folder.path().join("marks.toml");
        let [x, y, z] = [r"C:\x", r"C:\y", r"C:\z"].map(Path::new);
        let mut a = Marks::default();
        a.set(x, mark("first"));
        a.save_changes(&store, &mut Marks::default()).unwrap();

        let mut a = Marks::load(&store).unwrap();
        let (mut b, mut base_a, mut base_b) = (a.clone(), a.clone(), a.clone());
        b.set(y, mark("from b"));
        b.save_changes(&store, &mut base_b).unwrap();
        a.set(z, mark("from a"));
        a.save_changes(&store, &mut base_a).unwrap();
        b.moved(x, Path::new(r"D:\x"));
        b.save_changes(&store, &mut base_b).unwrap();
        a.save_changes(&store, &mut base_a).unwrap();

        let both = Marks::load(&store).unwrap();
        assert_eq!(both.get(y).unwrap().tags, ["from b"]);
        assert_eq!(both.get(z).unwrap().tags, ["from a"]);
        assert!(both.get(x).is_none() && both.get(Path::new(r"D:\x")).is_some());
        assert_eq!(std::fs::read_dir(folder.path()).unwrap().count(), 1);

        std::fs::remove_file(&store).unwrap();
        a.save_changes(&store, &mut base_a).unwrap();
        assert_eq!(Marks::load(&store).unwrap().folders, a.folders);
    }

    #[test]
    fn marks_follow_moved_folders_and_are_saved() {
        let mut marks = Marks::default();
        let file = Path::new(r"C:\Work\Plan\ශ්‍රී.txt");
        assert!(marks.set(file, mark("Home, home; urgent,")));
        assert!(marks.set(
            Path::new(r"C:\Work\Plan"),
            Mark {
                stars: 4,
                ..mark("")
            }
        ));
        assert!(marks.set(Path::new(r"C:\Work\Planet\x"), mark("other")));
        assert_eq!(
            marks.get(Path::new(r"c:\work\plan\ශ්‍රී.TXT")).unwrap().tags,
            ["Home", "urgent"]
        );
        assert!(marks.moved(Path::new(r"c:\work\PLAN"), Path::new(r"D:\Old")));
        assert!(marks.get(file).is_none());
        assert_eq!(marks.get(Path::new(r"D:\Old")).unwrap().stars, 4);
        assert!(marks.get(Path::new(r"D:\Old\ශ්‍රී.txt")).is_some());
        assert!(marks.get(Path::new(r"C:\Work\Planet\x")).is_some());

        let folder = tempfile::tempdir().unwrap();
        let store = folder.path().join("marks.toml");
        assert!(Marks::load(&store).unwrap().is_empty());
        marks.save(&store).unwrap();
        let mut read = Marks::load(&store).unwrap();
        assert_eq!(read.folders, marks.folders);
        assert!(read.forget(Path::new(r"D:\old")) && !read.forget(Path::new(r"D:\old")));
        assert!(read.set(Path::new(r"C:\Work\Planet\x"), Mark::default()));
        assert!(read.is_empty());
        // A damaged file is an error, so that it is not replaced by an empty one.
        std::fs::write(&store, "items = 3").unwrap();
        assert!(Marks::load(&store).is_err());
    }
}
