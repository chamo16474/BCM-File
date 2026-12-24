// Copyright (c) 2026 Buddhimal Chamod Madagedara. All rights reserved.

//! Runs one operation, item by item. The order of steps is what keeps the data safe:
//! nothing is removed before its replacement or copy is complete under its final name.

use std::ffi::{OsStr, OsString};
use std::io;
use std::path::{Path, PathBuf};

use bcm_fs::listing::{Cancel, ListError, list};
use windows::Win32::Foundation::{
    ERROR_ALREADY_EXISTS, ERROR_FILE_EXISTS, ERROR_NOT_SAME_DEVICE, ERROR_REQUEST_ABORTED,
    WIN32_ERROR,
};

use crate::control::Control;
use crate::journal::Journal;
use crate::win::{self, Identity, Item};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    Copy,
    Move,
    /// Not undoable. The Recycle Bin is not part of this crate.
    DeletePermanently,
    /// Takes back the changes in `Operation::undo`.
    Undo,
}

#[derive(Clone, Debug)]
pub struct Operation {
    pub kind: Kind,
    pub sources: Vec<PathBuf>,
    /// The folder that receives the items. Not used when deleting or undoing.
    pub destination: PathBuf,
    /// Only for `Kind::Undo`.
    pub undo: Vec<Change>,
}

impl Operation {
    pub fn new(kind: Kind, sources: Vec<PathBuf>, destination: PathBuf) -> Self {
        Self {
            kind,
            sources,
            destination,
            undo: Vec::new(),
        }
    }

    pub fn undoing(changes: Vec<Change>) -> Self {
        Self {
            kind: Kind::Undo,
            sources: Vec::new(),
            destination: PathBuf::new(),
            undo: changes,
        }
    }
}

/// Helps to choose between two files.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Details {
    pub size: u64,
    /// In 100-nanosecond steps since 1601.
    pub modified: i64,
}

impl Details {
    fn of(item: &Item) -> Self {
        Self {
            size: item.identity.size,
            modified: item.identity.modified,
        }
    }
}

/// A file is in the way. Folders with the same name are merged without asking.
#[derive(Debug)]
pub struct Conflict<'a> {
    pub source: &'a Path,
    pub existing: &'a Path,
    pub source_details: Details,
    pub existing_details: Details,
    /// False if only one of them is a folder.
    pub can_replace: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Choice {
    Skip,
    KeepBoth,
    Replace,
    Cancel,
}

/// Something that was done, in order. Used to undo it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Change {
    Created(PathBuf),
    CreatedFolder(PathBuf),
    Moved {
        from: PathBuf,
        to: PathBuf,
    },
    /// The empty source folder after a move, and the folder that has its content now.
    RemovedFolder {
        from: PathBuf,
        to: PathBuf,
    },
    /// An older file at this path was deleted to make room.
    Replaced(PathBuf),
    Deleted(PathBuf),
}

impl Change {
    pub fn paths(&self) -> Vec<&Path> {
        match self {
            Self::Created(path)
            | Self::CreatedFolder(path)
            | Self::Replaced(path)
            | Self::Deleted(path) => vec![path],
            Self::Moved { from, to } | Self::RemovedFolder { from, to } => vec![from, to],
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Problem {
    pub path: PathBuf,
    pub message: String,
}

#[derive(Debug, Default)]
pub struct Report {
    pub changes: Vec<Change>,
    pub skipped: Vec<PathBuf>,
    /// Items that were not copied, moved or deleted. Their sources are untouched.
    pub failed: Vec<Problem>,
    /// Items that are complete, except for the detail described.
    pub warnings: Vec<Problem>,
    /// After an undo: new files that should go to the Recycle Bin.
    pub unwanted: Vec<PathBuf>,
    pub cancelled: bool,
}

/// Points at which tests interrupt an operation.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Step {
    Copied,
    Finished,
    BackedUp,
    Placed,
    Confirmed,
    SourceDeleted,
    FolderCreated,
}

/// Settings that only tests change.
#[derive(Default)]
pub struct Options<'a> {
    /// Treats every move as a move to another drive.
    pub never_rename: bool,
    pub on_step: Option<&'a dyn Fn(Step)>,
}

pub(crate) enum Failure {
    /// Stops the whole operation.
    Cancelled,
    /// Stops this item only.
    Item(String),
}

impl From<windows::core::Error> for Failure {
    fn from(error: windows::core::Error) -> Self {
        if is(&error, ERROR_REQUEST_ABORTED) {
            Self::Cancelled
        } else {
            Self::Item(error.message())
        }
    }
}

impl From<io::Error> for Failure {
    fn from(error: io::Error) -> Self {
        Self::Item(error.to_string())
    }
}

impl From<ListError> for Failure {
    fn from(error: ListError) -> Self {
        Self::Item(error.to_string())
    }
}

pub(crate) type Outcome<T> = Result<T, Failure>;

fn is(error: &windows::core::Error, code: WIN32_ERROR) -> bool {
    error.code() == code.to_hresult()
}

pub(crate) fn is_taken(error: &windows::core::Error) -> bool {
    is(error, ERROR_ALREADY_EXISTS) || is(error, ERROR_FILE_EXISTS)
}

fn fail<T>(message: &str) -> Outcome<T> {
    Err(Failure::Item(message.to_owned()))
}

pub(crate) struct Run<'a> {
    kind: Kind,
    journal: Journal,
    control: &'a Control,
    ask: &'a mut dyn FnMut(&Conflict) -> Choice,
    options: &'a Options<'a>,
    pub(crate) report: Report,
    /// A temporary file or an old version could not be removed or put back.
    left_behind: bool,
}

/// Runs until everything is done, failed or cancelled. Blocks, so call it on its own thread.
/// `ask` is called on the same thread. Errors only if the journal cannot be written.
pub fn run(
    operation: &Operation,
    journals: &Path,
    control: &Control,
    ask: &mut dyn FnMut(&Conflict) -> Choice,
    options: &Options,
) -> io::Result<Report> {
    let mut run = Run {
        // Undoing a move is a move.
        kind: match operation.kind {
            Kind::Undo => Kind::Move,
            kind => kind,
        },
        journal: Journal::create(journals)?,
        control,
        ask,
        options,
        report: Report::default(),
        left_behind: false,
    };
    if operation.kind == Kind::Undo {
        run.undo(&operation.undo);
    }
    for source in &operation.sources {
        let result = match source.file_name() {
            // A drive or share is never copied, moved or deleted as a whole.
            None => fail("this is a drive, not a file or folder"),
            Some(_) if operation.kind == Kind::DeletePermanently => run.delete(source),
            Some(name) => run.transfer_top(source, &operation.destination, name),
        };
        if run.note(source, result).is_err() {
            run.report.cancelled = true;
            break;
        }
    }
    // A journal that stays is what `recover` works from later.
    if !run.left_behind {
        run.journal.finish()?;
    }
    Ok(run.report)
}

impl Run<'_> {
    fn step(&self, step: Step) {
        if let Some(on_step) = self.options.on_step {
            on_step(step);
        }
    }

    /// Records a failed item. `Err` means that the whole operation stops.
    pub(crate) fn note(&mut self, path: &Path, result: Outcome<()>) -> Result<(), ()> {
        match result {
            Ok(()) => Ok(()),
            Err(Failure::Cancelled) => Err(()),
            Err(Failure::Item(message)) => {
                self.report.failed.push(Problem {
                    path: path.to_owned(),
                    message,
                });
                Ok(())
            }
        }
    }

    fn check_cancelled(&self) -> Outcome<()> {
        // Zero bytes: only waits while paused.
        if self.control.advance(0) {
            Ok(())
        } else {
            Err(Failure::Cancelled)
        }
    }

    // ---- Copy and move ----

    fn transfer_top(&mut self, source: &Path, folder: &Path, name: &OsStr) -> Outcome<()> {
        let item = Item::look(source)?;
        if item.is_dir() && !item.link {
            // Compares file numbers, so another spelling of the path is found too.
            for ancestor in folder.ancestors() {
                if Item::look(ancestor).is_ok_and(|a| a.identity.is_same_item(&item.identity)) {
                    return fail("a folder cannot be copied or moved into itself");
                }
            }
        }
        self.transfer(source, &folder.join(name))
    }

    pub(crate) fn transfer(&mut self, source: &Path, target: &Path) -> Outcome<()> {
        self.check_cancelled()?;
        let item = Item::look(source)?;
        if self.kind == Kind::Move
            && Item::look(target).is_ok_and(|there| there.identity.is_same_item(&item.identity))
        {
            // Windows would report success for moving something to where it already is.
            self.report.skipped.push(source.to_owned());
            return Ok(());
        }
        if self.kind == Kind::Move && !self.options.never_rename {
            match win::rename(source, target) {
                Ok(()) => {
                    self.step(Step::Placed);
                    self.moved(source, target);
                    return Ok(());
                }
                Err(error) if is(&error, ERROR_NOT_SAME_DEVICE) || is_taken(&error) => {}
                Err(error) => return Err(error.into()),
            }
        }
        if item.link {
            return match Item::look(target) {
                Ok(_) => fail("a link is not replaced, and something has the same name"),
                Err(_) => fail("links cannot be copied to another place yet"),
            };
        }
        if item.is_dir() {
            self.transfer_folder(source, &item, target)
        } else {
            self.transfer_file(source, &item, target)
        }
    }

    fn moved(&mut self, from: &Path, to: &Path) {
        self.report.changes.push(Change::Moved {
            from: from.to_owned(),
            to: to.to_owned(),
        });
    }

    fn transfer_folder(&mut self, source: &Path, item: &Item, target: &Path) -> Outcome<()> {
        let mut target = target.to_owned();
        let created = loop {
            match win::create_folder(&target) {
                Ok(()) => break true,
                Err(error) if is_taken(&error) => {}
                Err(error) => return Err(error.into()),
            }
            let existing = Item::look(&target)?;
            let same = existing.identity.is_same_item(&item.identity);
            if existing.is_dir() && !existing.link && !same {
                break false;
            }
            // Copying a folder beside itself always makes a second one.
            let choice = if same {
                Choice::KeepBoth
            } else {
                (self.ask)(&Conflict {
                    source,
                    existing: &target,
                    source_details: Details::of(item),
                    existing_details: Details::of(&existing),
                    can_replace: false,
                })
            };
            match choice {
                Choice::KeepBoth => target = free_name(&target),
                Choice::Skip => {
                    self.report.skipped.push(source.to_owned());
                    return Ok(());
                }
                Choice::Replace => return fail("a file is not replaced by a folder"),
                Choice::Cancel => return Err(Failure::Cancelled),
            }
        };
        if created {
            self.report
                .changes
                .push(Change::CreatedFolder(target.clone()));
            self.step(Step::FolderCreated);
        }
        let mut names = Vec::new();
        list(source, &Cancel::default(), |batch| {
            names.extend(batch.into_iter().map(|entry| entry.name));
        })?;
        for name in names {
            let child = source.join(&name);
            let result = self.transfer(&child, &target.join(&name));
            self.note(&child, result).map_err(|()| Failure::Cancelled)?;
        }
        if created && let Err(error) = win::finish(&target, item) {
            self.warn(&target, format!("dates not kept: {}", error.message()));
        }
        self.compare_streams(source, &target);
        if self.kind == Kind::Move {
            // Fails if anything is left inside, for example a skipped or a new file. Then the
            // folder has to stay.
            let left = Item::open(source).and_then(Item::delete);
            if left.is_ok() {
                self.step(Step::SourceDeleted);
                self.report.changes.push(Change::RemovedFolder {
                    from: source.to_owned(),
                    to: target,
                });
            } else if self.report.failed.is_empty() && self.report.skipped.is_empty() {
                self.warn(
                    source,
                    "the empty source folder could not be removed".into(),
                );
            }
        }
        Ok(())
    }

    fn transfer_file(&mut self, source: &Path, item: &Item, target: &Path) -> Outcome<()> {
        let folder = target.parent().unwrap_or(target).to_owned();
        // With this, a move that ran into an existing name still needs no copy.
        let rename = self.kind == Kind::Move
            && !self.options.never_rename
            && Item::look(&folder)?.identity.is_same_drive(&item.identity);
        // Ask before copying, so that nobody waits for a file that is then skipped.
        let mut target = target.to_owned();
        let mut replace = self.settle(source, item, &mut target)?;
        if replace.is_none() {
            return Ok(());
        }
        let ready = if rename {
            source.to_owned()
        } else {
            self.copy_beside(source, item, &folder)?
        };
        // The name may have been taken during the copy. The rename itself notices that.
        let placed = loop {
            let result = match replace {
                Some(true) => self.place_instead(&ready, &target),
                _ => win::rename(&ready, &target).map_err(PlaceError::Windows),
            };
            match result {
                Ok(()) => break Ok(true),
                Err(PlaceError::Windows(error)) if is_taken(&error) => {
                    match self.settle(source, item, &mut target) {
                        Ok(None) => break Ok(false),
                        Ok(again) => replace = again,
                        Err(failure) => break Err(failure),
                    }
                }
                Err(PlaceError::Windows(error)) => break Err(error.into()),
                Err(PlaceError::Journal(error)) => break Err(error.into()),
            }
        };
        if !matches!(placed, Ok(true)) {
            if !rename {
                self.discard(&ready);
            }
            return placed.map(drop);
        }
        self.step(Step::Placed);
        if replace == Some(true) {
            self.report.changes.push(Change::Replaced(target.clone()));
        }
        if self.kind == Kind::Copy {
            self.report.changes.push(Change::Created(target));
            return Ok(());
        }
        if !rename {
            // Opening fails while another program writes to it, and the details show whether
            // one did since the copy began.
            let deleted = Item::open(source)
                .map_err(|error| error.message())
                .and_then(|now| {
                    if now.identity == item.identity {
                        now.delete().map_err(|error| error.message())
                    } else {
                        Err("it changed during the copy".to_owned())
                    }
                });
            if let Err(message) = deleted {
                self.report.changes.push(Change::Created(target));
                let message = format!("copied, but the original was kept: {message}");
                self.warn(source, message);
                return Ok(());
            }
            self.step(Step::SourceDeleted);
        }
        self.moved(source, &target);
        Ok(())
    }

    /// Decides what to do if `target` exists, and changes it to a free name for "keep both".
    /// `Some(true)` means replace, `Some(false)` means the name is free, `None` means skip.
    fn settle(
        &mut self,
        source: &Path,
        item: &Item,
        target: &mut PathBuf,
    ) -> Outcome<Option<bool>> {
        if !win::exists(target) {
            return Ok(Some(false));
        }
        let existing = Item::look(target)?;
        if existing.identity.is_same_item(&item.identity) {
            // Replacing a file with itself would destroy it.
            if self.kind == Kind::Move {
                self.report.skipped.push(source.to_owned());
                return Ok(None);
            }
            *target = free_name(target);
            return Ok(Some(false));
        }
        let can_replace = !existing.is_dir() && !existing.link;
        let existing_details = Details::of(&existing);
        drop(existing);
        let choice = (self.ask)(&Conflict {
            source,
            existing: target,
            source_details: Details::of(item),
            existing_details,
            can_replace,
        });
        match choice {
            Choice::Replace if can_replace => Ok(Some(true)),
            Choice::Replace => fail("a folder or link is not replaced by a file"),
            Choice::KeepBoth => {
                *target = free_name(target);
                Ok(Some(false))
            }
            Choice::Skip => {
                self.report.skipped.push(source.to_owned());
                Ok(None)
            }
            Choice::Cancel => Err(Failure::Cancelled),
        }
    }

    /// Makes a complete, checked copy under a temporary name.
    fn copy_beside(&mut self, source: &Path, item: &Item, folder: &Path) -> Outcome<PathBuf> {
        let part = self.journal.temporary(folder)?;
        let copied = win::copy(source, &part, self.control)
            .map_err(Failure::from)
            .and_then(|()| {
                self.step(Step::Copied);
                win::finish(&part, item)?;
                let (copy, now) = (Item::look(&part)?, Item::look(source)?);
                if now.identity != item.identity || copy.identity.size != item.identity.size {
                    return fail("the file changed while it was copied");
                }
                self.step(Step::Finished);
                Ok(())
            });
        if let Err(failure) = copied {
            self.discard(&part);
            return Err(failure);
        }
        self.compare_streams(source, &part);
        Ok(part)
    }

    /// Puts `ready` in the place of an existing file, which survives until that has worked.
    fn place_instead(&mut self, ready: &Path, target: &Path) -> Result<(), PlaceError> {
        let backup = self.journal.backup(target).map_err(PlaceError::Journal)?;
        win::rename(target, &backup).map_err(PlaceError::Windows)?;
        self.step(Step::BackedUp);
        if let Err(error) = win::rename(ready, target) {
            if let Err(second) = win::rename(&backup, target) {
                self.left_behind = true;
                self.warn(
                    target,
                    format!(
                        "the old file is now named {}: {}",
                        backup.display(),
                        second.message()
                    ),
                );
            }
            return Err(PlaceError::Windows(error));
        }
        self.step(Step::Confirmed);
        // The new file is in place. What follows only tidies up, so it is no failure.
        let removed = self
            .journal
            .replaced(&backup)
            .map_err(|error| error.to_string())
            .and_then(|()| {
                Item::open(&backup)
                    .and_then(Item::delete)
                    .map_err(|error| error.message())
            });
        if let Err(message) = removed {
            self.left_behind = true;
            let message = format!("the old file remains as {}: {message}", backup.display());
            self.warn(target, message);
        }
        Ok(())
    }

    fn discard(&mut self, part: &Path) {
        if win::exists(part)
            && let Err(error) = Item::open(part).and_then(Item::delete)
        {
            self.left_behind = true;
            self.warn(
                part,
                format!("unfinished copy not removed: {}", error.message()),
            );
        }
    }

    fn compare_streams(&mut self, source: &Path, copy: &Path) {
        // `Zone.Identifier` and similar. FAT drives, for example, cannot store them.
        match (win::streams(source), win::streams(copy)) {
            (Ok(before), Ok(after)) => {
                let lost: Vec<_> = before
                    .iter()
                    .filter(|stream| !after.contains(stream))
                    .map(|(name, _)| name.to_string_lossy().into_owned())
                    .collect();
                if !lost.is_empty() {
                    self.warn(source, format!("extra data not kept: {}", lost.join(", ")));
                }
            }
            (Ok(before), Err(_)) if before.is_empty() => {}
            _ => self.warn(source, "extra data could not be compared".into()),
        }
    }

    pub(crate) fn warn(&mut self, path: &Path, message: String) {
        self.report.warnings.push(Problem {
            path: path.to_owned(),
            message,
        });
    }

    // ---- Delete ----

    fn delete(&mut self, path: &Path) -> Outcome<()> {
        self.check_cancelled()?;
        // Stays open until the end, so nobody can put a link in the place of this folder.
        let item = Item::open(path)?;
        if item.is_dir() && !item.link {
            let mut names = Vec::new();
            list(path, &Cancel::default(), |batch| {
                names.extend(batch.into_iter().map(|entry| entry.name));
            })?;
            let failed = self.report.failed.len();
            for name in names {
                let child = path.join(name);
                let result = self.delete(&child);
                self.note(&child, result).map_err(|()| Failure::Cancelled)?;
            }
            if self.report.failed.len() > failed {
                return fail("not empty, because something inside could not be deleted");
            }
        }
        item.delete()?;
        self.step(Step::SourceDeleted);
        self.report.changes.push(Change::Deleted(path.to_owned()));
        Ok(())
    }
}

enum PlaceError {
    Windows(windows::core::Error),
    Journal(io::Error),
}

/// "a.txt" becomes "a (2).txt", or the next number that is free.
fn free_name(path: &Path) -> PathBuf {
    let stem = path.file_stem().unwrap_or_default();
    for number in 2u32.. {
        let mut name = OsString::from(stem);
        name.push(format!(" ({number})"));
        if let Some(extension) = path.extension() {
            name.push(".");
            name.push(extension);
        }
        let candidate = path.with_file_name(name);
        if !win::exists(&candidate) {
            return candidate;
        }
    }
    path.to_owned()
}

impl Identity {
    fn is_same_drive(&self, other: &Self) -> bool {
        self.volume().is_some() && self.volume() == other.volume()
    }
}
