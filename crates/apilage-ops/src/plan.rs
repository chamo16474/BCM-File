// Copyright (c) 2026 Buddhimal Chamod Madagedara. MIT License.

//! Looks at everything that a copy or move will touch before it begins: how much there is,
//! whether it fits, and which names are taken. So all questions come together at the start.
//!
//! This is only a forecast. The engine checks every name again right before it uses it, because
//! other programs can change the folders meanwhile.

use std::collections::HashMap;
use std::ffi::OsString;
use std::path::{Path, PathBuf};

use apilage_fs::disk;
use apilage_fs::entry::Entry;
use apilage_fs::listing::{Cancel, list};
use apilage_fs::path::root;

use crate::engine::{Choice, Conflict, Details, Kind, MANY, Operation};
use crate::win::Item;

/// A name that is taken at the destination.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Question {
    pub source: PathBuf,
    pub existing: PathBuf,
    pub source_details: Details,
    pub existing_details: Details,
    pub can_replace: bool,
    /// What copying it takes. Nothing, if it only gets a new name on the same drive.
    pub bytes: u64,
}

impl From<&Conflict<'_>> for Question {
    fn from(conflict: &Conflict) -> Self {
        Self {
            source: conflict.source.to_owned(),
            existing: conflict.existing.to_owned(),
            source_details: conflict.source_details,
            existing_details: conflict.existing_details,
            can_replace: conflict.can_replace,
            bytes: conflict.source_details.size,
        }
    }
}

impl Question {
    /// True if an answer to `self` also answers `now`. A file is replaced only if it is still
    /// the one that the user has seen.
    pub fn covers(&self, now: &Self, answer: Choice) -> bool {
        let same_names = self.source == now.source && self.existing == now.existing;
        let same_files = self.source_details == now.source_details
            && self.existing_details == now.existing_details
            && self.can_replace == now.can_replace;
        same_names && (answer != Choice::Replace || same_files)
    }

    /// Probably the same content. Only a hint for the user.
    pub fn looks_equal(&self) -> bool {
        self.can_replace && self.source_details == self.existing_details
    }
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Plan {
    /// Everything to copy, with what the questions are about.
    pub bytes: u64,
    /// Where it goes. One drive, unless rules move files to several. None if nothing is copied.
    pub drives: Vec<Drive>,
    pub questions: Vec<Question>,
}

/// A drive or share that something is copied to.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Drive {
    pub root: Option<OsString>,
    /// Everything to copy to it.
    pub bytes: u64,
    /// The room there. `None` if Windows cannot tell.
    pub free: Option<u64>,
    /// Exists already, on this drive.
    folder: PathBuf,
}

impl Plan {
    /// The bytes that will be written with these answers, in the order of `questions`.
    pub fn needed(&self, answers: &[Choice]) -> u64 {
        self.bytes.saturating_sub(self.skipped(answers, |_| true))
    }

    fn skipped(&self, answers: &[Choice], counts: impl Fn(&Question) -> bool) -> u64 {
        let skipped = self.questions.iter().zip(answers);
        let skipped = skipped.filter(|(asked, answer)| **answer == Choice::Skip && counts(asked));
        skipped.map(|(asked, _)| asked.bytes).sum()
    }

    /// The first drive that is known to have too little room, with what it needs. An old file is
    /// deleted after its replacement is complete, so replacing needs room for both.
    pub fn too_small(&self, answers: &[Choice]) -> Option<(&Drive, u64)> {
        self.drives.iter().find_map(|drive| {
            let here = |asked: &Question| root(&asked.existing) == drive.root;
            let needed = drive.bytes.saturating_sub(self.skipped(answers, here));
            (needed > drive.free?).then_some((drive, needed))
        })
    }

    /// False only if it is known that there is not enough room.
    pub fn fits(&self, answers: &[Choice]) -> bool {
        self.too_small(answers).is_none()
    }
}

/// Reads only what folder listings contain, so nothing is downloaded. Links are not followed.
/// Items that cannot be read are left out: the operation itself reports them.
pub fn plan(operation: &Operation, cancel: &Cancel) -> Plan {
    let mut plan = Plan::default();
    if !matches!(operation.kind, Kind::Copy | Kind::Move) {
        return plan;
    }
    // Rules move files to several folders. Not all of them exist yet.
    let mut places: HashMap<PathBuf, Option<Place>> = HashMap::new();
    let known = (operation.targets.is_empty() && operation.sources.len() >= MANY)
        .then(|| names_in(&operation.destination, cancel));
    let known = known.and_then(|(names, complete)| complete.then_some(names));
    for (at, source) in operation.sources.iter().enumerate() {
        if cancel.is_cancelled() {
            break;
        }
        let (Ok(item), Some(name)) = (Item::look(source), source.file_name()) else {
            continue;
        };
        let target = match operation.targets.get(at) {
            Some(target) => target.clone(),
            None => operation.destination.join(name),
        };
        let folder = target.parent().unwrap_or(&target);
        if !places.contains_key(folder) {
            places.insert(folder.to_owned(), Place::of(folder));
        }
        let place = places[folder].as_ref();
        // Only a new name on the same drive: nothing is copied.
        let renamed = operation.kind == Kind::Move
            && place.is_some_and(|there| {
                there.volume.is_some() && there.volume == item.identity.volume()
            });
        let before = plan.drives.len();
        // For many files, one list of the names is quicker than a question for each.
        let is_free = known.as_ref().is_some_and(|names| {
            let name = target.file_name().unwrap_or_default();
            !names.contains_key(&key(Path::new(name)))
        });
        let existing = match is_free {
            true => None,
            false => Item::look(&target).ok(),
        };
        // It is copied beside itself, or stays where it is.
        let same = existing
            .as_ref()
            .is_some_and(|there| there.identity.is_same_item(&item.identity));
        let existing = existing.filter(|_| !same);
        if renamed && existing.is_none() {
            continue;
        }
        let one = Found {
            folder: item.is_dir() && !item.link,
            link: item.link,
            details: Details::of(&item),
        };
        let other = existing.map(|there| Found {
            folder: there.is_dir() && !there.link,
            link: there.link,
            details: Details::of(&there),
        });
        plan.add(source.clone(), one, target, other, renamed, cancel);
        if let (Some(drive), Some(place)) = (plan.drives.get_mut(before), place) {
            drive.folder.clone_from(&place.folder);
        }
    }
    if operation.resumed {
        // Probably copied before the interruption. If not, the engine asks.
        let done = plan
            .questions
            .extract_if(.., |question| question.looks_equal());
        for question in done.collect::<Vec<_>>() {
            let (size, on) = (question.bytes, root(&question.existing));
            plan.bytes = plan.bytes.saturating_sub(size);
            for drive in plan.drives.iter_mut().filter(|drive| drive.root == on) {
                drive.bytes = drive.bytes.saturating_sub(size);
            }
        }
    }
    for drive in &mut plan.drives {
        drive.free = disk::free_space(&drive.folder);
    }
    plan
}

/// The nearest folder that exists already, where new items will be.
struct Place {
    folder: PathBuf,
    volume: Option<u64>,
}

impl Place {
    fn of(folder: &Path) -> Option<Self> {
        let (folder, item) = folder.ancestors().find_map(|folder| {
            let item = Item::look(folder).ok()?;
            Some((folder.to_owned(), item))
        })?;
        // A link can lead to another drive.
        let behind = item
            .link
            .then(|| std::fs::canonicalize(&folder).ok())
            .flatten();
        let item = behind
            .and_then(|real| Item::look(&real).ok())
            .unwrap_or(item);
        Some(Self {
            folder,
            volume: item.identity.volume(),
        })
    }
}

/// The part of an item that matters here.
#[derive(Clone, Copy)]
struct Found {
    /// A folder that is no link.
    folder: bool,
    link: bool,
    details: Details,
}

impl From<&Entry> for Found {
    fn from(entry: &Entry) -> Self {
        Self {
            folder: entry.is_dir() && !entry.is_link(),
            link: entry.is_link(),
            details: Details {
                size: entry.size,
                modified: entry.modified,
            },
        }
    }
}

impl Plan {
    fn count(&mut self, root: &Option<OsString>, bytes: u64) {
        self.bytes += bytes;
        if let Some(drive) = self.drives.iter_mut().find(|drive| drive.root == *root) {
            drive.bytes += bytes;
        } else if bytes > 0 {
            self.drives.push(Drive {
                root: root.clone(),
                bytes,
                ..Default::default()
            });
        }
    }

    fn add(
        &mut self,
        source: PathBuf,
        item: Found,
        target: PathBuf,
        existing: Option<Found>,
        renamed: bool,
        cancel: &Cancel,
    ) {
        let on = root(&target);
        let mut waiting = vec![(source, item, target, existing)];
        while let Some((source, item, target, existing)) = waiting.pop() {
            if cancel.is_cancelled() {
                return;
            }
            let merged = existing.is_some_and(|there| there.folder);
            let bytes = match item.folder || item.link || renamed {
                true => 0,
                false => item.details.size,
            };
            if let Some(there) = existing.filter(|_| !(item.folder && merged)) {
                let can_replace = !item.folder && !item.link && !there.folder && !there.link;
                self.questions.push(Question {
                    source: source.clone(),
                    existing: target.clone(),
                    source_details: item.details,
                    existing_details: there.details,
                    can_replace,
                    bytes,
                });
            }
            if !item.folder {
                self.count(&on, bytes);
                continue;
            }
            // Without a folder there, no name inside can be taken.
            let taken = match merged {
                true => names_in(&target, cancel).0,
                false => HashMap::new(),
            };
            let _ = list(&source, cancel, |batch| {
                for entry in batch {
                    let there = taken.get(&key(Path::new(&entry.name))).copied();
                    if renamed && there.is_none() {
                        continue;
                    }
                    let (from, to) = (source.join(&entry.name), target.join(&entry.name));
                    waiting.push((from, Found::from(&entry), to, there));
                }
            });
        }
    }
}

/// Whatever can be read, and whether that is everything.
fn names_in(folder: &Path, cancel: &Cancel) -> (HashMap<String, Found>, bool) {
    let mut names = HashMap::new();
    let listed = list(folder, cancel, |batch| {
        for entry in batch {
            names.insert(key(Path::new(&entry.name)), Found::from(&entry));
        }
    });
    (names, listed.is_ok())
}

/// Names that differ only in the size of letters are the same in most folders.
fn key(name: &Path) -> String {
    name.to_string_lossy().to_lowercase()
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;

    /// Copies from "from" to "to" in a new temporary folder.
    fn look(kind: Kind, fill: impl Fn(&Path)) -> (tempfile::TempDir, Plan) {
        let guard = tempfile::tempdir().unwrap();
        let root = guard.path();
        for name in ["from/tree/inner", "to"] {
            fs::create_dir_all(root.join(name)).unwrap();
        }
        fs::write(root.join("from/a.txt"), "12345").unwrap();
        fs::write(root.join("from/tree/b.txt"), "123").unwrap();
        fs::write(root.join("from/tree/inner/c.txt"), "1").unwrap();
        fill(root);
        let sources = vec![root.join("from/a.txt"), root.join("from/tree")];
        let operation = Operation::new(kind, sources, root.join("to"));
        let plan = plan(&operation, &Cancel::default());
        (guard, plan)
    }

    #[test]
    fn everything_is_counted_and_nothing_is_asked_without_a_reason() {
        let (_guard, plan) = look(Kind::Copy, |_| {});
        assert_eq!((plan.bytes, plan.questions.len()), (9, 0));
        assert!(plan.drives[0].free.unwrap() > 9 && plan.fits(&[]));
        // On the same drive, only names change.
        let (_guard, plan) = look(Kind::Move, |_| {});
        assert_eq!(plan, Plan::default());
    }

    #[test]
    fn taken_names_are_found_at_every_depth() {
        let fill = |root: &Path| {
            fs::create_dir_all(root.join("to/TREE/Inner")).unwrap();
            fs::write(root.join("to/tree/inner/C.TXT"), "old one").unwrap();
            // A folder in the place of a file.
            fs::create_dir(root.join("to/a.txt")).unwrap();
        };
        for (kind, bytes) in [(Kind::Copy, 9), (Kind::Move, 0)] {
            let (guard, mut plan) = look(kind, fill);
            plan.questions.sort_by(|a, b| a.source.cmp(&b.source));
            let [a, c] = &plan.questions[..] else {
                panic!("{:?}", plan.questions);
            };
            assert_eq!(a.source, guard.path().join("from/a.txt"));
            assert_eq!(c.source, guard.path().join("from/tree/inner/c.txt"));
            assert_eq!((a.can_replace, c.can_replace), (false, true));
            assert_eq!(
                (c.source_details.size, c.existing_details.size),
                (1, 7),
                "{kind:?}"
            );
            assert_eq!(plan.bytes, bytes);
            // What only gets a new name saves no room if it is skipped.
            let saved = plan.needed(&[Choice::Skip, Choice::Skip]);
            assert_eq!(saved, bytes.saturating_sub(5 + 1));
            let size: u64 = plan.questions.iter().map(|asked| asked.bytes).sum();
            assert_eq!(size, if kind == Kind::Copy { 6 } else { 0 });
        }
    }

    #[test]
    fn copying_beside_itself_asks_nothing() {
        let guard = tempfile::tempdir().unwrap();
        let file = guard.path().join("a");
        fs::write(&file, "12").unwrap();
        let operation = Operation::new(Kind::Copy, vec![file], guard.path().to_owned());
        let plan = plan(&operation, &Cancel::default());
        assert_eq!((plan.bytes, plan.questions.len()), (2, 0));
    }

    #[test]
    fn skipped_files_need_no_room() {
        let question = Question {
            source: "a".into(),
            existing: "b".into(),
            source_details: Details {
                size: 60,
                modified: 1,
            },
            existing_details: Details {
                size: 5,
                modified: 1,
            },
            can_replace: true,
            bytes: 60,
        };
        let plan = Plan {
            bytes: 100,
            drives: vec![drive(None, 100, Some(50))],
            questions: vec![question],
        };
        assert!(!plan.fits(&[Choice::Replace]) && !plan.fits(&[Choice::KeepBoth]));
        assert!(plan.fits(&[Choice::Skip]));
        let drives = vec![drive(None, 100, None)];
        assert!(Plan { drives, ..plan }.fits(&[]));
    }

    fn drive(root: Option<&str>, bytes: u64, free: Option<u64>) -> Drive {
        Drive {
            root: root.map(Into::into),
            bytes,
            free,
            ..Default::default()
        }
    }

    #[test]
    fn the_drive_with_too_little_room_is_named() {
        let asked = |existing: &str, size| Question {
            source: "a".into(),
            existing: existing.into(),
            source_details: Details { size, modified: 1 },
            existing_details: Details { size, modified: 2 },
            can_replace: true,
            bytes: size,
        };
        let plan = Plan {
            bytes: 130,
            drives: vec![
                drive(Some("D:"), 100, Some(100)),
                drive(Some("E:"), 30, Some(20)),
            ],
            questions: vec![asked(r"D:\a", 100), asked(r"E:\b", 10)],
        };
        let (skip, both) = (Choice::Skip, Choice::KeepBoth);
        let small = plan.too_small(&[both, both]).unwrap();
        assert_eq!((small.0.root.clone(), small.1), (Some("E:".into()), 30));
        // What is skipped on another drive does not help this one.
        assert!(!plan.fits(&[skip, both]));
        assert!(plan.fits(&[both, skip]));
        assert_eq!(plan.needed(&[both, skip]), 120);
    }

    #[test]
    fn rules_have_a_target_for_each_file() {
        let guard = tempfile::tempdir().unwrap();
        let path = |name: &str| guard.path().join(name);
        fs::create_dir_all(path("from/Old")).unwrap();
        for name in ["a.zip", "b.zip", "c.log", "d.txt"] {
            fs::write(path("from").join(name), "12345").unwrap();
        }
        fs::write(path("from/Old/a.zip"), "old").unwrap();
        fs::write(path("from/e.txt"), "old one").unwrap();
        let mut operation = Operation {
            targets: ["Old/a.zip", "Old/b.zip", "Logs/2026/c.log", "e.txt"]
                .map(|name| path("from").join(name))
                .into(),
            ..Operation::new(
                Kind::Move,
                ["a.zip", "b.zip", "c.log", "d.txt"]
                    .map(|name| path("from").join(name))
                    .into(),
                path("from"),
            )
        };
        let plan = super::plan(&operation, &Cancel::default());
        // The folder of the log does not exist yet, but it will be on the same drive.
        assert_eq!((plan.bytes, plan.drives.len()), (0, 0));
        let taken: Vec<&PathBuf> = plan.questions.iter().map(|q| &q.existing).collect();
        assert_eq!(taken, [&operation.targets[0], &operation.targets[3]]);
        // A copy shows that the room is looked up at a folder that exists.
        operation.kind = Kind::Copy;
        let plan = super::plan(&operation, &Cancel::default());
        assert_eq!((plan.bytes, plan.drives.len()), (20, 1));
        assert!(plan.drives[0].free.is_some());
        assert!(!path("from/Logs").exists());
    }
}
