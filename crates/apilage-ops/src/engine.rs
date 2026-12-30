// Copyright (c) 2026 Buddhimal Chamod Madagedara. MIT License.

//! Runs one operation, item by item. The order of steps is what keeps the data safe:
//! nothing is removed before its replacement or copy is complete under its final name.

use std::collections::{HashMap, HashSet};
use std::ffi::{OsStr, OsString};
use std::io;
use std::path::{Path, PathBuf};
use std::sync::OnceLock;
use std::sync::atomic::{AtomicUsize, Ordering};

use apilage_fs::disk::Disk;
use apilage_fs::listing::{Cancel, ListError, list};
use apilage_fs::path::root;
use windows::Win32::Foundation::{
    ERROR_ACCESS_DENIED, ERROR_ALREADY_EXISTS, ERROR_FILE_EXISTS, ERROR_LOCK_VIOLATION,
    ERROR_NOT_SAME_DEVICE, ERROR_PRIVILEGE_NOT_HELD, ERROR_REQUEST_ABORTED,
    ERROR_SHARING_VIOLATION, WIN32_ERROR,
};

use crate::control::Control;
use crate::journal::Journal;
use crate::users::programs_using;
use crate::verify::same_content;
use crate::win::{self, Care, Identity, Item};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    Copy,
    Move,
    /// Not undoable. The Recycle Bin is not part of this crate.
    DeletePermanently,
    /// Takes back the changes in `Operation::undo`.
    Undo,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Operation {
    pub kind: Kind,
    pub sources: Vec<PathBuf>,
    /// The folder that receives the items. Not used when deleting or undoing.
    pub destination: PathBuf,
    /// Full new paths of the sources, one for each. Only for moves that rules have planned.
    pub targets: Vec<PathBuf>,
    /// Only for `Kind::Undo`.
    pub undo: Vec<Change>,
    /// Reads every copy again and compares it with its original.
    pub verify: bool,
    /// Set if this goes on with an operation that was interrupted.
    pub resumed: bool,
}

impl Operation {
    pub fn new(kind: Kind, sources: Vec<PathBuf>, destination: PathBuf) -> Self {
        Self {
            kind,
            sources,
            destination,
            targets: Vec::new(),
            undo: Vec::new(),
            verify: false,
            resumed: false,
        }
    }

    pub fn undoing(changes: Vec<Change>) -> Self {
        Self {
            kind: Kind::Undo,
            sources: Vec::new(),
            destination: PathBuf::new(),
            targets: Vec::new(),
            undo: changes,
            verify: false,
            resumed: false,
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
    pub(crate) fn of(item: &Item) -> Self {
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
    /// Windows refused it. An administrator might be allowed to do it.
    pub denied: bool,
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
    /// After an undo: changes that were not taken back, in their old order.
    pub remaining: Vec<Change>,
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

/// Settings of the caller.
#[derive(Default)]
pub struct Options<'a> {
    /// Treats every move as a move to another drive.
    pub never_rename: bool,
    pub on_step: Option<&'a dyn Fn(Step)>,
    /// Called with the final name before a new copy gets it. Several threads call it at once.
    pub before_name: Option<&'a (dyn Fn(&Path) + Sync)>,
    /// Asks Windows which programs use a file that cannot be opened.
    pub name_programs: bool,
    /// Treats every drive as one of this kind.
    pub disk: Option<Disk>,
}

pub(crate) enum Failure {
    /// Stops the whole operation.
    Cancelled,
    /// Stops this item only.
    Item(String),
    /// Like `Item`: another program uses the file.
    InUse(String),
    /// Like `Item`: Windows does not allow it to this user.
    Denied(String),
}

impl From<windows::core::Error> for Failure {
    fn from(error: windows::core::Error) -> Self {
        if is(&error, ERROR_REQUEST_ABORTED) {
            Self::Cancelled
        } else if is(&error, ERROR_SHARING_VIOLATION) || is(&error, ERROR_LOCK_VIOLATION) {
            Self::InUse(error.message())
        } else if is(&error, ERROR_ACCESS_DENIED) {
            Self::Denied(error.message())
        } else if is(&error, ERROR_PRIVILEGE_NOT_HELD) {
            Self::Item(
                "Windows lets only administrators create symbolic links, unless its developer \
                 mode is on"
                    .to_owned(),
            )
        } else {
            Self::Item(error.message())
        }
    }
}

impl From<io::Error> for Failure {
    fn from(error: io::Error) -> Self {
        if error.kind() == io::ErrorKind::PermissionDenied {
            return Self::Denied(error.to_string());
        }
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

/// A file that is ready to be copied or moved, with everything asked and decided.
struct Job {
    source: PathBuf,
    item: Item,
    target: PathBuf,
    /// Replace the file at the target, if it is still this one.
    replace: Option<Identity>,
    /// It only needs a new name on the same drive.
    rename: bool,
}

/// What to do about the name of a target.
enum Settled {
    Free,
    /// The user has agreed to lose exactly this file.
    Replace(Identity),
    Skip,
    /// The run that was interrupted has copied it.
    Done,
}

/// What became of a file with content.
enum Copied {
    /// It only needs another name, so nothing was copied.
    NotNeeded,
    /// Complete, under this temporary name.
    Ready(PathBuf),
    /// Complete, and it already has its final name.
    InPlace,
}

/// A copy under its temporary or final name.
struct Made {
    /// What could not be kept.
    warnings: Vec<String>,
    /// It has its final name already.
    placed: bool,
    /// Nobody has asked the server yet whether it has everything.
    unseen: bool,
}

/// From this number on, a list of the folder is quicker than looking at every new file.
const LISTED: usize = 8;

/// Files up to this size cost more time for their names and dates than for their content.
const SMALL: u64 = 1 << 20;
/// How many files of a folder are prepared together.
const BATCH: usize = 256;
/// The same for a copy, which prepares the files of several folders together. Windows adds
/// names to one folder strictly one after the other, so only several folders are fast.
const HELD: usize = 1024;
/// A file can change while it waits for a long copy before it, so not too much waits.
const HELD_BYTES: u64 = 256 << 20;
/// From this number on, listing the destination once is quicker than asking for every name.
pub(crate) const MANY: usize = 64;
/// How many files are copied at the same time.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct AtOnce {
    small: usize,
    large: usize,
}

impl AtOnce {
    fn on(disk: Disk) -> Self {
        let (small, large) = match disk {
            // Two files at once make the head of a hard disk jump between them, and a USB stick
            // has to sort out what belongs together.
            Disk::Hard | Disk::Flash => (1, 1),
            Disk::Unknown => (2, 1),
            // Every step waits for the answer of the server, and meanwhile others can go on.
            Disk::Network => (16, 2),
            Disk::Ssd => (8, 4),
            Disk::Nvme => (16, 4),
        };
        Self { small, large }
    }

    /// The slower side decides.
    fn both(self, other: Self) -> Self {
        Self {
            small: self.small.min(other.small),
            large: self.large.min(other.large),
        }
    }
}

/// How often it is asked again about a file that changes before it can be replaced.
const MOST_CHANGES: u32 = 5;

/// A folder whose files may still be waiting. It gets its dates after them.
struct Filled {
    source: PathBuf,
    item: Item,
    target: PathBuf,
    created: bool,
}

pub(crate) struct Run<'a> {
    verify: bool,
    resumed: bool,
    kind: Kind,
    journal: Journal,
    control: &'a Control,
    ask: &'a mut dyn FnMut(&Conflict) -> Choice,
    options: &'a Options<'a>,
    pub(crate) report: Report,
    /// Prepared files of a copy, with their targets in lower case and their size together.
    held: Vec<Job>,
    held_names: HashSet<String>,
    held_bytes: u64,
    filled: Vec<Filled>,
    /// The names in the folders that something is copied to, in lower case, as far as they are
    /// known. A new folder has none. It only saves questions to a server: a name that was taken
    /// since then is still noticed when a copy gets it.
    names: HashMap<String, HashSet<String>>,
    /// What is known about the drives and servers so far.
    disks: HashMap<Option<OsString>, AtOnce>,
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
        verify: operation.verify,
        resumed: operation.resumed,
        // Undoing a move is a move.
        kind: match operation.kind {
            Kind::Undo => Kind::Move,
            kind => kind,
        },
        journal: Journal::begin(journals, operation)?,
        control,
        ask,
        options,
        report: Report::default(),
        held: Vec::new(),
        held_names: HashSet::new(),
        held_bytes: 0,
        filled: Vec::new(),
        names: HashMap::new(),
        disks: HashMap::new(),
        left_behind: false,
    };
    if operation.kind == Kind::Undo {
        run.undo(&operation.undo);
    }
    if operation.kind == Kind::Copy && operation.sources.len() >= MANY {
        run.learn_names(&operation.destination);
    }
    for (at, source) in operation.sources.iter().enumerate() {
        let result = match source.file_name() {
            // A drive or share is never copied, moved or deleted as a whole.
            None => fail("this is a drive, not a file or folder"),
            Some(_) if operation.kind == Kind::DeletePermanently => run.delete(source),
            Some(name) => match operation.targets.get(at) {
                Some(target) => run.transfer_to(source, target),
                None => run.transfer_top(source, &operation.destination, name),
            },
        };
        if run.note(source, result).is_err() {
            run.report.cancelled = true;
            break;
        }
    }
    if !run.report.cancelled && run.copy_held().is_err() {
        run.report.cancelled = true;
    }
    // A journal that stays is what `recover` works from later.
    if !run.left_behind {
        let path = run.journal.path().to_owned();
        if let Err(error) = run.journal.finish() {
            // Everything is done, and that must be known. `recover` removes the journal later.
            run.report.warnings.push(Problem {
                path,
                message: format!("done, but the journal could not be removed: {error}"),
                denied: false,
            });
        }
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
            Err(failure) => {
                let denied = matches!(failure, Failure::Denied(_));
                let message = match failure {
                    Failure::InUse(message) if self.options.name_programs => in_use(path, message),
                    Failure::InUse(message) => message,
                    Failure::Item(message) | Failure::Denied(message) => message,
                    Failure::Cancelled => return Err(()),
                };
                self.report.failed.push(Problem {
                    path: path.to_owned(),
                    message,
                    denied,
                });
                Ok(())
            }
        }
    }

    fn learn_names(&mut self, folder: &Path) {
        let mut names = HashSet::new();
        let listed = list(folder, &Cancel::default(), |batch| {
            names.extend(batch.iter().map(|entry| name_key(Path::new(&entry.name))));
        });
        if listed.is_ok() {
            self.names.insert(name_key(folder), names);
        }
    }

    /// Whether nothing had this name when its folder was listed or created.
    fn is_known_free(&self, target: &Path) -> bool {
        let folder = target.parent().map(name_key);
        let names = folder.and_then(|folder| self.names.get(&folder));
        let name = target.file_name().map(|name| name_key(Path::new(name)));
        names
            .zip(name)
            .is_some_and(|(names, name)| !names.contains(&name))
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
        if self.resumed
            && self.kind == Kind::Move
            && win::is_gone(source)
            && win::exists(&folder.join(name))
        {
            // It was moved before the interruption.
            return Ok(());
        }
        let item = Item::look(source)?;
        if item.is_dir() && !item.link {
            // Compares file numbers, so another spelling of the path is found too.
            for ancestor in folder.ancestors() {
                if Item::look(ancestor).is_ok_and(|a| a.identity.is_same_item(&item.identity)) {
                    return fail("a folder cannot be copied or moved into itself");
                }
            }
            // Some network drives have no file numbers.
            if item.identity.volume().is_none() && is_inside(folder, source) {
                return fail("a folder cannot be copied or moved into itself");
            }
        }
        let target = folder.join(name);
        if self.kind != Kind::Move {
            return self.transfer(source, &target);
        }
        if item.is_dir() {
            // A file that waits could be inside this folder.
            self.copy_held()?;
        }
        drop(item);
        // Several files of a selection go to another drive at the same time.
        match self.prepare(source, &target)? {
            Some(job) => self.hold(job),
            None => Ok(()),
        }
    }

    pub(crate) fn transfer(&mut self, source: &Path, target: &Path) -> Outcome<()> {
        match self.prepare(source, target)? {
            Some(job) if self.kind == Kind::Copy => self.hold(job),
            Some(job) => {
                let copied = self.copy_all(std::slice::from_ref(&job)).pop();
                self.place(job, copied.unwrap_or(Err(Failure::Cancelled)))
            }
            None => Ok(()),
        }
    }

    /// Keeps a prepared file until there are enough to copy many at the same time.
    fn hold(&mut self, job: Job) -> Outcome<()> {
        self.held_bytes += job.item.identity.size;
        self.held_names.insert(name_key(&job.target));
        let large = match self.held_bytes >= HELD_BYTES {
            true => self.at_once(std::slice::from_ref(&job)).large,
            false => 0,
        };
        self.held.push(job);
        // Files that are all copied at once do not wait for each other, whatever their size.
        if self.held.len() >= HELD || (large > 0 && self.held.len() >= large) {
            self.copy_held()?;
        }
        Ok(())
    }

    /// How many of these files may be copied at the same time.
    fn at_once(&mut self, jobs: &[Job]) -> AtOnce {
        let mut result = AtOnce::on(self.options.disk.unwrap_or(Disk::Nvme));
        if self.options.disk.is_some() {
            return result;
        }
        for path in jobs.iter().flat_map(|job| [&job.source, &job.target]) {
            let disk = self.disks.entry(root(path));
            result = result.both(*disk.or_insert_with(|| AtOnce::on(Disk::of(path))));
        }
        result
    }

    fn is_on_server(&self, jobs: &[Job]) -> bool {
        let Some(job) = jobs.first() else {
            return false;
        };
        self.options.disk.unwrap_or_else(|| Disk::of(&job.target)) == Disk::Network
    }

    /// Copies all files that wait, and then finishes their folders. Fails only if cancelled.
    fn copy_held(&mut self) -> Outcome<()> {
        self.held_names.clear();
        self.held_bytes = 0;
        let jobs = std::mem::take(&mut self.held);
        self.copy_and_place(jobs)?;
        // Inner folders come first, because they were filled first.
        for folder in std::mem::take(&mut self.filled) {
            self.finish_folder(&folder);
        }
        Ok(())
    }

    fn finish_folder(&mut self, folder: &Filled) {
        let target = &folder.target;
        if folder.created
            && let Err(error) = win::finish(target, &folder.item, false)
        {
            self.warn(target, format!("dates not kept: {}", error.message()));
        }
        if let Some(warning) = lost_streams(&folder.source, target) {
            self.warn(&folder.source, warning);
        }
    }

    /// Copies or moves the content of a folder. Small files are copied at the same time, but
    /// they get their final names one after the other.
    fn transfer_many(&mut self, items: &[(PathBuf, PathBuf)]) -> Outcome<()> {
        if self.kind == Kind::Copy {
            for (source, target) in items {
                let result = self.transfer(source, target);
                self.note(source, result).map_err(|()| Failure::Cancelled)?;
            }
            return Ok(());
        }
        for items in items.chunks(BATCH) {
            let mut jobs = Vec::new();
            for (source, target) in items {
                match self.prepare(source, target) {
                    Ok(job) => jobs.extend(job),
                    Err(failure) => self
                        .note(source, Err(failure))
                        .map_err(|()| Failure::Cancelled)?,
                }
            }
            self.copy_and_place(jobs)?;
        }
        Ok(())
    }

    fn copy_and_place(&mut self, jobs: Vec<Job>) -> Outcome<()> {
        let copies = self.copy_all(&jobs);
        let mut cancelled = false;
        for (job, copied) in jobs.into_iter().zip(copies) {
            if cancelled {
                match copied {
                    Ok(Copied::Ready(part)) => self.discard(&part),
                    Ok(Copied::InPlace) => {
                        self.report.changes.push(Change::Created(job.target));
                    }
                    _ => {}
                }
                continue;
            }
            let source = job.source.clone();
            let result = self.place(job, copied);
            cancelled = self.note(&source, result).is_err();
        }
        match cancelled {
            true => Err(Failure::Cancelled),
            false => Ok(()),
        }
    }

    /// Decides what to do with an item. Folders, links and items that only need another name
    /// are finished here. What is left is a file with content to copy.
    fn prepare(&mut self, source: &Path, target: &Path) -> Outcome<Option<Job>> {
        self.check_cancelled()?;
        let item = Item::look(source)?;
        if self.kind == Kind::Move
            && Item::look(target).is_ok_and(|there| there.identity.is_same_item(&item.identity))
        {
            // Windows would report success for moving something to where it already is.
            self.report.skipped.push(source.to_owned());
            return Ok(None);
        }
        if self.kind == Kind::Move && !self.options.never_rename {
            match win::rename(source, target) {
                Ok(()) => {
                    self.step(Step::Placed);
                    self.moved(source, target);
                    return Ok(None);
                }
                Err(error) if is(&error, ERROR_NOT_SAME_DEVICE) || is_taken(&error) => {}
                Err(error) => return Err(error.into()),
            }
        }
        if item.is_dir() && !item.link {
            return self.transfer_folder(source, item, target).map(|()| None);
        }
        let folder = target.parent().unwrap_or(target);
        // With this, a move that ran into an existing name still needs no copy.
        let rename = self.kind == Kind::Move
            && !self.options.never_rename
            && Item::look(folder)?.identity.is_same_drive(&item.identity);
        // Ask before copying, so that nobody waits for a file that is then skipped.
        let mut target = target.to_owned();
        if self.held_names.contains(&name_key(&target)) {
            // A file with this name is about to appear, so there is a question to ask.
            self.copy_held()?;
        }
        let settled = match self.kind == Kind::Copy && self.is_known_free(&target) {
            true => Settled::Free,
            false => self.settle(source, &item, &mut target)?,
        };
        let replace = match settled {
            Settled::Free => None,
            Settled::Replace(existing) => Some(existing),
            Settled::Skip => return Ok(None),
            Settled::Done => {
                self.control.advance(item.identity.size);
                if self.kind == Kind::Move && self.remove_source(source, &item, &target) {
                    self.moved(source, &target);
                }
                return Ok(None);
            }
        };
        Ok(Some(Job {
            source: source.to_owned(),
            item,
            target,
            replace,
            rename,
        }))
    }

    fn moved(&mut self, from: &Path, to: &Path) {
        self.report.changes.push(Change::Moved {
            from: from.to_owned(),
            to: to.to_owned(),
        });
    }

    fn transfer_folder(&mut self, source: &Path, item: Item, target: &Path) -> Outcome<()> {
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
                    source_details: Details::of(&item),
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
            self.names.insert(name_key(&target), HashSet::new());
            self.step(Step::FolderCreated);
        }
        let mut names = Vec::new();
        list(source, &Cancel::default(), |batch| {
            names.extend(batch.into_iter().map(|entry| entry.name));
        })?;
        let items: Vec<_> = names
            .iter()
            .map(|name| (source.join(name), target.join(name)))
            .collect();
        self.transfer_many(&items)?;
        let folder = Filled {
            source: source.to_owned(),
            item,
            target,
            created,
        };
        if self.kind == Kind::Copy {
            self.filled.push(folder);
            return Ok(());
        }
        self.finish_folder(&folder);
        let target = folder.target;
        drop(folder.item);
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

    /// Gives a finished copy its final name, and removes the source of a move after that.
    fn place(&mut self, job: Job, copied: Outcome<Copied>) -> Outcome<()> {
        let Job {
            source,
            item,
            mut target,
            mut replace,
            rename,
        } = job;
        let (source, item) = (source.as_path(), &item);
        let ready = match copied? {
            Copied::NotNeeded => source.to_owned(),
            Copied::Ready(part) => part,
            Copied::InPlace => {
                self.step(Step::Placed);
                self.report.changes.push(Change::Created(target));
                return Ok(());
            }
        };
        // The name may have been taken during the copy. The rename itself notices that.
        let mut changed = 0;
        let placed = loop {
            let result = match &replace {
                Some(agreed) => self.place_instead(&ready, item, &target, agreed),
                _ if self.kind == Kind::Copy => {
                    win::rename_soon(&ready, &target).map_err(PlaceError::Windows)
                }
                _ => win::rename(&ready, &target).map_err(PlaceError::Windows),
            };
            match result {
                Ok(()) => break Ok(true),
                Err(PlaceError::Windows(error)) if !is_taken(&error) => {
                    break Err(error.into());
                }
                // "Replace" for all questions would go on for as long as something writes to it.
                Err(PlaceError::Changed) if changed == MOST_CHANGES => {
                    break fail("another program keeps changing the file that is there");
                }
                Err(error @ (PlaceError::Windows(_) | PlaceError::Changed)) => {
                    changed += u32::from(matches!(error, PlaceError::Changed));
                    match self.settle(source, item, &mut target) {
                        // The next run finds the source of a move, and compares again.
                        Ok(Settled::Skip | Settled::Done) => break Ok(false),
                        Ok(Settled::Free) => replace = None,
                        Ok(Settled::Replace(existing)) => replace = Some(existing),
                        Err(failure) => break Err(failure),
                    }
                }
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
        if replace.is_some() {
            self.report.changes.push(Change::Replaced(target.clone()));
        }
        if self.kind == Kind::Copy {
            self.report.changes.push(Change::Created(target));
            return Ok(());
        }
        if !rename && !self.remove_source(source, item, &target) {
            return Ok(());
        }
        self.moved(source, &target);
        Ok(())
    }

    /// The last step of a move to another drive, after the copy is complete. Returns false if
    /// the original had to stay.
    fn remove_source(&mut self, source: &Path, item: &Item, target: &Path) -> bool {
        // Opening fails while another program writes to it, and the details show whether one
        // did since the copy began.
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
            self.report.changes.push(Change::Created(target.to_owned()));
            let message = format!("copied, but the original was kept: {message}");
            self.warn(source, message);
            return false;
        }
        self.step(Step::SourceDeleted);
        true
    }

    /// True if the interrupted run has made `existing` from `source`.
    fn is_done(&self, source: &Path, item: &Item, target: &Path, existing: &Item) -> Outcome<bool> {
        if !self.resumed {
            return Ok(false);
        }
        let files = [item, existing];
        if files.iter().any(|one| one.is_dir() || one.link)
            || Details::of(item) != Details::of(existing)
        {
            return Ok(false);
        }
        // Size and date are not enough. An older file can have the same ones by chance, and then
        // nobody would hear that it was not replaced. And after a power failure, Windows may not
        // have written everything.
        match same_content(source, target, self.control)? {
            // Deleting the original must not lose its extra data either.
            Some(same) => {
                Ok(same && (self.kind != Kind::Move || lost_streams(source, target).is_none()))
            }
            None => Err(Failure::Cancelled),
        }
    }

    /// Decides what to do if `target` exists, and changes it to a free name for "keep both".
    fn settle(&mut self, source: &Path, item: &Item, target: &mut PathBuf) -> Outcome<Settled> {
        if !win::exists(target) {
            return Ok(Settled::Free);
        }
        let existing = Item::look(target)?;
        if existing.identity.is_same_item(&item.identity) {
            // Replacing a file with itself would destroy it.
            if self.kind == Kind::Move {
                self.report.skipped.push(source.to_owned());
                return Ok(Settled::Skip);
            }
            *target = free_name(target);
            return Ok(Settled::Free);
        }
        if self.is_done(source, item, target, &existing)? {
            return Ok(Settled::Done);
        }
        let identity = existing.identity;
        let can_replace = !existing.is_dir() && !existing.link && !item.link;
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
            Choice::Replace if can_replace => Ok(Settled::Replace(identity)),
            Choice::Replace => fail("a folder or link is not replaced by a file"),
            Choice::KeepBoth => {
                *target = free_name(target);
                Ok(Settled::Free)
            }
            Choice::Skip => {
                self.report.skipped.push(source.to_owned());
                Ok(Settled::Skip)
            }
            Choice::Cancel => Err(Failure::Cancelled),
        }
    }

    /// Makes complete, checked copies under temporary names. Those that replace nothing get
    /// their final names at once, if these are still free. Answers in the order of `jobs`.
    fn copy_all(&mut self, jobs: &[Job]) -> Vec<Outcome<Copied>> {
        let mut parts = Vec::with_capacity(jobs.len());
        for job in jobs {
            let folder = job.target.parent().unwrap_or(&job.target);
            parts.push(if job.rename {
                Ok(None)
            } else {
                self.journal.temporary(folder).map(Some)
            });
        }
        let at_once = self.at_once(jobs);
        let (control, verify) = (self.control, self.verify);
        let before_name = self.options.before_name;
        // Before a source is deleted, its copy must be on the disk. The originals of a copy
        // stay, so waiting for the disk would only make it slow.
        let flush = self.kind != Kind::Copy;
        // Many files of one folder on a server are looked at together afterwards.
        let on_server = self.is_on_server(jobs);
        let mut in_folder = HashMap::new();
        for job in jobs.iter().filter(|_| on_server) {
            *in_folder.entry(job.target.parent()).or_insert(0) += 1;
        }
        let care = |job: &Job| match in_folder.get(&job.target.parent()) {
            Some(1..LISTED) => Care::Again,
            _ => Care::Usual,
        };
        let work = |index: usize| match &parts[index] {
            Ok(Some(part)) => {
                let job = &jobs[index];
                let quick = (job.item.identity.size <= SMALL).then(|| care(job));
                let made = copy_checked(job, part, control, verify, flush, quick, before_name);
                made.map(|made| Made {
                    unseen: made.unseen && on_server,
                    ..made
                })
            }
            _ => Ok(Made {
                warnings: Vec::new(),
                placed: false,
                unseen: false,
            }),
        };
        let (mut small, large): (Vec<_>, Vec<_>) =
            (0..jobs.len()).partition(|&index| jobs[index].item.identity.size <= SMALL);
        if at_once.small > 1 {
            // The first file of every folder, then the second of every folder, and so on.
            let mut counts = HashMap::new();
            small.sort_by_cached_key(|&index| {
                let count = counts.entry(jobs[index].target.parent()).or_insert(0);
                *count += 1;
                *count
            });
        }
        let results: Vec<OnceLock<Outcome<Made>>> = jobs.iter().map(|_| OnceLock::new()).collect();
        for (files, threads) in [(small, at_once.small), (large, at_once.large)] {
            let next = AtomicUsize::new(0);
            let copy_some = || {
                while let Some(&index) = files.get(next.fetch_add(1, Ordering::Relaxed)) {
                    let _ = results[index].set(work(index));
                }
            };
            std::thread::scope(|scope| {
                for _ in 1..threads.min(files.len()) {
                    scope.spawn(copy_some);
                }
                copy_some();
            });
        }
        let mut results: Vec<Outcome<Made>> = results
            .into_iter()
            .map(|result| result.into_inner().unwrap_or(Err(Failure::Cancelled)))
            .collect();
        refuse_incomplete(jobs, &mut results);
        let mut finished = Vec::with_capacity(jobs.len());
        for ((job, part), result) in jobs.iter().zip(parts).zip(results) {
            let part = match part {
                Ok(part) => part,
                Err(error) => {
                    finished.push(Err(error.into()));
                    continue;
                }
            };
            finished.push(match (result, part) {
                (Ok(_), None) => Ok(Copied::NotNeeded),
                (
                    Ok(Made {
                        warnings, placed, ..
                    }),
                    Some(part),
                ) => {
                    self.step(Step::Copied);
                    self.step(Step::Finished);
                    for warning in warnings {
                        self.warn(&job.source, warning);
                    }
                    Ok(match placed {
                        true => Copied::InPlace,
                        false => Copied::Ready(part),
                    })
                }
                (Err(failure), part) => {
                    if let Some(part) = part {
                        self.discard(&part);
                    }
                    Err(failure)
                }
            });
        }
        finished
    }

    /// Puts `ready` in the place of an existing file, which survives until that has worked.
    /// Only the file that the user has `agreed` to lose is replaced.
    fn place_instead(
        &mut self,
        ready: &Path,
        source: &Item,
        target: &Path,
        agreed: &Identity,
    ) -> Result<(), PlaceError> {
        if self.kind == Kind::Copy && !source.link {
            // The old file is deleted below, so the new one must be on the disk before.
            win::finish(ready, source, true).map_err(PlaceError::Windows)?;
        }
        // The copy may have taken long, and the file at the target may be a new one by now.
        if !Item::look(target).is_ok_and(|there| there.identity == *agreed) {
            return Err(PlaceError::Changed);
        }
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
        let removed = Item::open(&backup)
            .map_err(|error| error.message())
            .and_then(|old| {
                // While it is open, nobody can write to it, so this is the last word.
                if old.identity != *agreed {
                    return Err("it changed at the last moment".to_owned());
                }
                let noted = self.journal.replaced(&backup);
                noted.map_err(|error| error.to_string())?;
                old.delete().map_err(|error| error.message())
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

    pub(crate) fn warn(&mut self, path: &Path, message: String) {
        self.report.warnings.push(Problem {
            path: path.to_owned(),
            message,
            denied: false,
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

/// Names that differ only in the size of letters are the same in most folders.
fn name_key(path: &Path) -> String {
    path.to_string_lossy().to_lowercase()
}

/// A server answers before it has the content, and Windows tells nobody if the rest got lost on its
/// way. So the sizes are compared once the files are closed. An incomplete one is removed: its name
/// would promise more than it holds.
fn refuse_incomplete(jobs: &[Job], results: &mut [Outcome<Made>]) {
    let mut folders: HashMap<&Path, Vec<usize>> = HashMap::new();
    for (index, result) in results.iter().enumerate() {
        if result.as_ref().is_ok_and(|made| made.unseen)
            && let Some(folder) = jobs[index].target.parent()
        {
            folders.entry(folder).or_default().push(index);
        }
    }
    for (folder, new) in folders {
        let mut sizes = HashMap::new();
        let listed = list(folder, &Cancel::default(), |batch| {
            sizes.extend(
                batch
                    .iter()
                    .map(|entry| (name_key(Path::new(&entry.name)), entry.size)),
            );
        });
        for index in new {
            let job = &jobs[index];
            if let Err(error) = &listed {
                let text = format!("copied, but the server did not confirm it: {error}");
                results[index] = Err(Failure::Item(text));
                continue;
            }
            let name = job.target.file_name().unwrap_or_default();
            let wanted = job.item.identity.size;
            if sizes.get(&name_key(Path::new(name))) == Some(&wanted) {
                continue;
            }
            // Unless it is ours, with its two dates, somebody else has changed it since then.
            if let Ok(there) = Item::open(&job.target)
                && there.identity.size != wanted
                && there.identity.modified == job.item.identity.modified
                && there.created() == job.item.created()
            {
                let _ = there.delete();
            }
            results[index] = Err(Failure::Item(
                "the server did not receive the whole file".to_owned(),
            ));
        }
    }
}

/// Copies one file or link. Small ones go the quick way, with this care. Runs on several threads
/// at once.
fn copy_checked(
    job: &Job,
    part: &Path,
    control: &Control,
    verify: bool,
    flush: bool,
    quick: Option<Care>,
    before_name: Option<&(dyn Fn(&Path) + Sync)>,
) -> Outcome<Made> {
    let (source, item) = (job.source.as_path(), &job.item);
    // A move needs more steps, in their order. Giving the name fails if it is taken.
    let early = !flush && job.replace.is_none();
    let named = || {
        if let Some(before) = before_name {
            before(&job.target);
        }
        early && win::rename_soon(part, &job.target).is_ok()
    };
    let mut warnings = Vec::new();
    if item.link {
        if !control.advance(0) {
            return Err(Failure::Cancelled);
        }
        win::copy_link(source, part, item.is_dir())?;
        if let Err(error) = win::finish(part, item, flush) {
            warnings.push(format!("dates not kept: {}", error.message()));
        }
        return Ok(Made {
            warnings,
            placed: named(),
            unseen: false,
        });
    }
    if let Some(care) = quick.filter(|_| early && !verify) {
        if !control.advance(0) {
            return Err(Failure::Cancelled);
        }
        let before = || {
            if let Some(before) = before_name {
                before(&job.target);
            }
        };
        if let Some(placed) = win::copy_small(source, item, part, &job.target, care, before)? {
            control.advance(item.identity.size);
            return Ok(Made {
                warnings,
                placed,
                unseen: placed && care == Care::Usual,
            });
        }
    }
    win::copy(source, part, control)?;
    if verify {
        match same_content(source, part, control)? {
            Some(true) => {}
            Some(false) => return fail("the copy was damaged on its way, so it was removed"),
            None => return Err(Failure::Cancelled),
        }
    }
    if Item::look(source)?.identity != item.identity {
        return fail(CHANGED);
    }
    warnings.extend(lost_streams(source, part));
    if early {
        if let Some(before) = before_name {
            before(&job.target);
        }
        // Another program, such as a virus scanner, can be in the way of this for a moment. Then
        // the single steps below do it.
        if let Ok(placed) = win::finish_and_name(part, item, &job.target) {
            return Ok(Made {
                warnings,
                placed,
                unseen: false,
            });
        }
    }
    win::finish(part, item, flush)?;
    if Item::look(part)?.identity.size != item.identity.size {
        return fail(CHANGED);
    }
    Ok(Made {
        warnings,
        placed: named(),
        unseen: false,
    })
}

const CHANGED: &str = "the file changed while it was copied";

/// `Zone.Identifier` and similar. FAT drives, for example, cannot store them.
fn lost_streams(source: &Path, copy: &Path) -> Option<String> {
    let before = win::streams(source);
    if before.as_ref().is_ok_and(Vec::is_empty) {
        return None;
    }
    match (before, win::streams(copy)) {
        (Ok(before), Ok(after)) => {
            let lost: Vec<_> = before
                .iter()
                .filter(|stream| !after.contains(stream))
                .map(|(name, _)| name.to_string_lossy().into_owned())
                .collect();
            (!lost.is_empty()).then(|| format!("extra data not kept: {}", lost.join(", ")))
        }
        _ => Some("extra data could not be compared".to_owned()),
    }
}

/// Adds which programs use the file, if Windows knows.
fn in_use(path: &Path, message: String) -> String {
    let programs = programs_using(path);
    if programs.is_empty() {
        message
    } else {
        format!("in use by {}", programs.join(", "))
    }
}

enum PlaceError {
    Windows(windows::core::Error),
    Journal(io::Error),
    /// The file at the target is not the one that the user has agreed to replace.
    Changed,
}

/// Compares paths, for drives whose items have no numbers.
fn is_inside(folder: &Path, source: &Path) -> bool {
    match (std::fs::canonicalize(folder), std::fs::canonicalize(source)) {
        (Ok(folder), Ok(source)) => folder.starts_with(source),
        _ => Path::new(&name_key(folder)).starts_with(name_key(source)),
    }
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_slower_side_decides_how_many_files_are_copied_at_once() {
        let nvme = AtOnce::on(Disk::Nvme);
        assert!(nvme.small > 1 && nvme.large > 1);
        for one in [Disk::Hard, Disk::Flash] {
            let one = AtOnce::on(one);
            assert_eq!((one.small, one.large), (1, 1));
            assert_eq!((nvme.both(one), one.both(nvme)), (one, one));
        }
    }

    #[test]
    fn a_file_that_a_server_has_only_in_part_is_no_copy() {
        let root = tempfile::tempdir().unwrap();
        let (from, to) = (root.path().join("from"), root.path().join("to"));
        std::fs::create_dir(&from).unwrap();
        std::fs::create_dir(&to).unwrap();
        let names = ["whole", "half", "gone", "changed"];
        let job = |name: &str| {
            let source = from.join(name);
            std::fs::write(&source, "content").unwrap();
            // Otherwise the file of somebody else could be from the same tick of the clock.
            let earlier = std::time::SystemTime::now() - std::time::Duration::from_secs(3600);
            let file = std::fs::File::options().write(true).open(&source).unwrap();
            file.set_modified(earlier).unwrap();
            drop(file);
            Job {
                item: Item::look(&source).unwrap(),
                target: to.join(name),
                source,
                replace: None,
                rename: false,
            }
        };
        let jobs = names.map(job);
        for (job, content) in jobs.iter().zip(["content", "con", "", "by others"]) {
            std::fs::write(&job.target, content).unwrap();
            if content != "by others" {
                win::finish(&job.target, &job.item, false).unwrap();
            }
        }
        std::fs::remove_file(to.join("gone")).unwrap();
        let made = |_| {
            Ok(Made {
                warnings: Vec::new(),
                placed: true,
                unseen: true,
            })
        };
        let mut results = names.map(made);
        refuse_incomplete(&jobs, &mut results);
        assert_eq!(
            results.each_ref().map(|result| result.is_ok()),
            [true, false, false, false]
        );
        // Only our own half file is removed.
        let left = ["whole", "half", "changed"].map(|name| to.join(name).exists());
        assert_eq!(left, [true, false, true]);

        // Without an answer, nothing is called a copy.
        let mut results = names.map(made);
        std::fs::remove_dir_all(&to).unwrap();
        refuse_incomplete(&jobs, &mut results);
        assert!(results.iter().all(|result| result.is_err()));
    }

    #[test]
    fn a_folder_in_itself_is_found_by_its_path() {
        let root = tempfile::tempdir().unwrap();
        let work = root.path().join("Work");
        std::fs::create_dir_all(work.join("backup")).unwrap();
        std::fs::create_dir(root.path().join("Work 2")).unwrap();
        for (folder, expected) in [
            ("Work", true),
            (r"WORK\backup", true),
            (r"Work 2\..\work\backup", true),
            ("Work 2", false),
            ("", false),
        ] {
            assert_eq!(is_inside(&root.path().join(folder), &work), expected);
        }
        // Also if Windows cannot say more about them.
        let (missing, below) = (Path::new(r"C:\no such"), Path::new(r"c:\NO SUCH\x"));
        assert!(is_inside(below, missing) && !is_inside(missing, below));
    }
}
