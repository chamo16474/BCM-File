// Copyright (c) 2026 Buddhimal Chamod Madagedara. All rights reserved.

//! Takes back what an operation did, last change first. Nothing is overwritten, and nothing
//! is deleted except empty folders: new files are only reported, for the Recycle Bin.

use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};

use bcm_fs::listing::{Cancel, list};

use crate::engine::{Change, Failure, Outcome, Run, is_taken};
use crate::win::{self, Item};

impl Run<'_> {
    pub(crate) fn undo(&mut self, changes: &[Change]) {
        let mut created = Vec::new();
        // Taken before anything leaves these folders, because that changes their dates.
        let mut details = HashMap::new();
        for change in changes.iter().rev() {
            let (path, result) = match change {
                Change::Created(path) => {
                    created.push(path.clone());
                    continue;
                }
                Change::CreatedFolder(path) => {
                    let source = changes.iter().find_map(|change| match change {
                        Change::RemovedFolder { from, to } if to == path => Some(from),
                        _ => None,
                    });
                    let Some(source) = source else {
                        created.push(path.clone());
                        continue;
                    };
                    (path, self.undo_folder(path, source, details.remove(path)))
                }
                Change::Moved { from, to } => (to, self.undo_move(from, to)),
                Change::RemovedFolder { from, to } => {
                    if let Ok(item) = Item::look(to) {
                        details.insert(to, item);
                    }
                    (from, self.create_again(from))
                }
                Change::Replaced(path) => {
                    self.warn(path, "the file that was replaced cannot be put back".into());
                    continue;
                }
                Change::Deleted(path) => (
                    path,
                    Err(Failure::Item("it was deleted permanently".into())),
                ),
            };
            if self.note(path, result).is_err() {
                self.report.cancelled = true;
                return;
            }
        }
        self.report.unwanted = whole_items(&created);
    }

    fn undo_move(&mut self, from: &Path, to: &Path) -> Outcome<()> {
        let skipped = self.report.skipped.len();
        self.transfer(to, from)?;
        if self.report.skipped.len() > skipped {
            self.report.skipped.truncate(skipped);
            return Err(Failure::Item(
                "something else now has its old name and place".into(),
            ));
        }
        Ok(())
    }

    fn create_again(&mut self, path: &Path) -> Outcome<()> {
        match win::create_folder(path) {
            Ok(()) => {
                self.report
                    .changes
                    .push(Change::CreatedFolder(path.to_owned()));
                Ok(())
            }
            Err(error) if is_taken(&error) => Ok(()),
            Err(error) => Err(error.into()),
        }
    }

    /// Everything inside has already gone back, so the folder is empty unless something new
    /// was added. Then it stays.
    fn undo_folder(&mut self, path: &Path, source: &Path, details: Option<Item>) -> Outcome<()> {
        if let Some(details) = details {
            win::finish(source, &details, true)?;
        }
        Item::open(path)?
            .delete()
            .map_err(|_| Failure::Item("the folder stays, because it is not empty".into()))?;
        self.report.changes.push(Change::RemovedFolder {
            from: path.to_owned(),
            to: source.to_owned(),
        });
        Ok(())
    }
}

/// Reduces new files and folders to the fewest items. A folder counts as a whole only if it
/// contains nothing that was added later. `created` has contents before their folders.
fn whole_items(created: &[PathBuf]) -> Vec<PathBuf> {
    let mut whole: HashSet<PathBuf> = HashSet::new();
    for path in created {
        let Ok(item) = Item::look(path) else {
            // Already gone.
            continue;
        };
        let mut ours = true;
        if item.is_dir() && !item.link {
            let listed = list(path, &Cancel::default(), |batch| {
                ours &= batch
                    .iter()
                    .all(|entry| whole.contains(&path.join(&entry.name)));
            });
            ours &= listed.is_ok();
        }
        if ours {
            whole.insert(path.clone());
        }
    }
    created
        .iter()
        .filter(|path| whole.contains(*path))
        .filter(|path| !path.parent().is_some_and(|parent| whole.contains(parent)))
        .cloned()
        .collect()
}
