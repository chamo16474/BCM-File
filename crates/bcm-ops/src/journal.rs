// Copyright (c) 2026 Buddhimal Chamod Madagedara. All rights reserved.

//! Remembers unfinished work, so that a crash leaves nothing broken behind.
//!
//! One file per operation: the `BCMF` header, then records. A record is its length, a
//! checksum, and its content. Every record is on the disk before the step it describes.

use std::ffi::OsString;
use std::fs::{File, OpenOptions};
use std::io::{self, Read, Write};
use std::os::windows::ffi::{OsStrExt, OsStringExt};
use std::os::windows::fs::OpenOptionsExt;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU32, Ordering};
use std::time::{Duration, SystemTime};

use bcm_core::file_header;
use bcm_fs::listing::{Cancel, list};
use windows::Win32::System::SystemInformation::GetTickCount64;

use crate::engine::{Kind, Operation, Resume};
use crate::win;

/// 2: with what the operation was about, so that it can go on.
const VERSION: u32 = 2;
/// The same without that.
const OLD: u32 = 1;
const EXTENSION: &str = "bcmj";

#[derive(Clone, Debug, PartialEq, Eq)]
enum Record {
    /// Temporary files of this operation may exist in this folder.
    Folder(PathBuf),
    /// The file at the first path is about to be renamed to the second, to be replaced.
    Backup(PathBuf, PathBuf),
    /// The replacement for this backup is in place, so the backup is no longer needed.
    Replaced(PathBuf),
    /// What the user wanted. Comes first.
    Begun(Operation),
}

pub struct Journal {
    file: File,
    path: PathBuf,
    id: String,
    next: u32,
    folder: Option<PathBuf>,
}

/// What `recover` did.
#[derive(Debug, Default, PartialEq, Eq)]
pub struct Recovered {
    /// Files that were being replaced and are back under their own name.
    pub restored: Vec<PathBuf>,
    /// Old versions kept beside a file, because it is not certain that the file is complete.
    pub kept: Vec<PathBuf>,
    /// Unfinished copies that were removed.
    pub removed: usize,
    /// Can go on now. Everything they have finished is complete.
    pub unfinished: Vec<Operation>,
    /// Could not be handled now. Their journal is kept, so the next start tries again.
    pub failed: Vec<PathBuf>,
}

impl Journal {
    pub fn create(folder: &Path) -> io::Result<Self> {
        static COUNTER: AtomicU32 = AtomicU32::new(0);
        std::fs::create_dir_all(folder)?;
        let time = std::time::UNIX_EPOCH.elapsed().unwrap_or_default();
        let count = COUNTER.fetch_add(1, Ordering::Relaxed);
        let id = format!("{:x}-{:x}-{count:x}", time.as_nanos(), std::process::id());
        let path = folder.join(format!("{id}.{EXTENSION}"));
        // Nobody else may open it, which tells `recover` that the operation still runs.
        let mut file = OpenOptions::new()
            .write(true)
            .create_new(true)
            .share_mode(0)
            .open(&path)?;
        file.write_all(&file_header::encode(VERSION))?;
        file.sync_all()?;
        Ok(Self {
            file,
            path,
            id,
            next: 0,
            folder: None,
        })
    }

    /// Like `create`, and notes what the operation is about.
    pub(crate) fn begin(folder: &Path, operation: &Operation) -> io::Result<Self> {
        let mut journal = Self::create(folder)?;
        // A copy beside its original has a new name, which a second run would not find.
        let beside = operation
            .sources
            .iter()
            .any(|source| source.parent() == Some(&operation.destination));
        // Rules have a target for each file, which is not noted. They make a new plan next time.
        let known = operation.targets.is_empty() && !beside;
        if matches!(operation.kind, Kind::Copy | Kind::Move) && known {
            journal.write(&Record::Begun(operation.clone()))?;
        }
        Ok(journal)
    }

    /// A name in `folder` for an unfinished file.
    pub(crate) fn temporary(&mut self, folder: &Path) -> io::Result<PathBuf> {
        if self.folder.as_deref() != Some(folder) {
            self.write(&Record::Folder(folder.to_owned()))?;
            self.folder = Some(folder.to_owned());
        }
        Ok(folder.join(self.name("part")))
    }

    /// A name beside `original`, which is about to be renamed to it.
    pub(crate) fn backup(&mut self, original: &Path) -> io::Result<PathBuf> {
        let backup = original.with_file_name(self.name("old"));
        self.write(&Record::Backup(original.to_owned(), backup.clone()))?;
        Ok(backup)
    }

    pub(crate) fn replaced(&mut self, backup: &Path) -> io::Result<()> {
        self.write(&Record::Replaced(backup.to_owned()))
    }

    pub(crate) fn path(&self) -> &Path {
        &self.path
    }

    /// Removes the journal. Call only when nothing is unfinished.
    pub fn finish(self) -> io::Result<()> {
        drop(self.file);
        std::fs::remove_file(self.path)
    }

    fn name(&mut self, extension: &str) -> String {
        self.next += 1;
        format!("{}{}.{extension}", prefix(&self.id), self.next)
    }

    fn write(&mut self, record: &Record) -> io::Result<()> {
        let content = encode(record);
        let mut bytes = Vec::with_capacity(content.len() + 8);
        bytes.extend((content.len() as u32).to_le_bytes());
        bytes.extend(checksum(&content).to_le_bytes());
        bytes.extend(content);
        self.file.write_all(&bytes)?;
        self.file.sync_data()
    }
}

/// Cleans up after operations that were interrupted. Skips operations that still run.
pub fn recover(folder: &Path) -> io::Result<Recovered> {
    let mut result = Recovered::default();
    let files = match std::fs::read_dir(folder) {
        Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(result),
        files => files?,
    };
    for file in files {
        let path = file?.path();
        if path
            .extension()
            .is_none_or(|extension| extension != EXTENSION)
        {
            continue;
        }
        let Some(id) = path.file_stem().and_then(|stem| stem.to_str()) else {
            continue;
        };
        let mut bytes = Vec::new();
        let opened = OpenOptions::new().read(true).share_mode(0).open(&path);
        let Ok(mut file) = opened else {
            continue;
        };
        let written = file.metadata().and_then(|about| about.modified()).ok();
        // A problem with one journal must not stop the others.
        if file.read_to_end(&mut bytes).is_err() {
            result.failed.push(path);
            continue;
        }
        drop(file);
        let version = file_header::decode(&bytes);
        if bytes.len() >= file_header::LEN && !matches!(version, Some(OLD | VERSION)) {
            // Not ours, or from a newer version that knows how to handle it.
            continue;
        }
        let failed_before = result.failed.len();
        let records = records(&bytes);
        undo_unfinished(id, &records, &mut result);
        if result.failed.len() != failed_before {
            continue;
        }
        if std::fs::remove_file(&path).is_err() {
            result.failed.push(path);
        } else if let Some(Record::Begun(operation)) = records.first() {
            result.unfinished.push(Operation {
                // Copies from before a start of Windows stay in doubt until one run has gone
                // through all of them.
                resume: match operation.resume {
                    Some(Resume::Compare) => operation.resume,
                    _ => Some(resume_after(written, SystemTime::now(), up_time())),
                },
                ..operation.clone()
            });
        }
    }
    Ok(result)
}

fn up_time() -> Duration {
    // SAFETY: no arguments.
    Duration::from_millis(unsafe { GetTickCount64() })
}

/// Whether Windows was started after the journal was written. In doubt it was.
fn resume_after(written: Option<SystemTime>, now: SystemTime, up: Duration) -> Resume {
    /// The clock of the computer can be set while it runs.
    const DOUBT: Duration = Duration::from_secs(300);
    let started = now.checked_sub(up).and_then(|time| time.checked_add(DOUBT));
    match (written, started) {
        (Some(written), Some(started)) if written > started && written <= now => Resume::Trust,
        _ => Resume::Compare,
    }
}

fn undo_unfinished(id: &str, records: &[Record], result: &mut Recovered) {
    for record in records {
        match record {
            Record::Folder(folder) => remove_temporary(id, folder, result),
            Record::Backup(original, backup) => {
                if !win::exists(backup) {
                    // Never renamed, already put back, or already removed. Unless the drive
                    // is missing: then the next start must look again.
                    if !win::is_gone(backup) {
                        result.failed.push(original.clone());
                    }
                    continue;
                }
                let finished = records.contains(&Record::Replaced(backup.clone()));
                if finished {
                    if win::Item::open(backup).and_then(win::Item::delete).is_err() {
                        result.failed.push(backup.clone());
                    }
                } else if !win::exists(original) {
                    match win::rename(backup, original) {
                        Ok(()) => result.restored.push(original.clone()),
                        Err(_) => result.failed.push(original.clone()),
                    }
                } else {
                    result.kept.push(backup.clone());
                }
            }
            Record::Replaced(_) | Record::Begun(_) => {}
        }
    }
}

fn remove_temporary(id: &str, folder: &Path, result: &mut Recovered) {
    if win::is_gone(folder) {
        return;
    }
    let start = prefix(id);
    let mut names = Vec::new();
    let listed = list(folder, &Cancel::default(), |batch| {
        names.extend(batch.into_iter().map(|entry| entry.name).filter(|name| {
            name.to_str()
                .is_some_and(|name| name.starts_with(&start) && name.ends_with(".part"))
        }));
    });
    if listed.is_err() {
        result.failed.push(folder.to_owned());
    }
    for name in names {
        let path = folder.join(name);
        match win::Item::open(&path).and_then(win::Item::delete) {
            Ok(()) => result.removed += 1,
            Err(_) => result.failed.push(path),
        }
    }
}

fn prefix(id: &str) -> String {
    format!(".bcm-{id}-")
}

fn encode(record: &Record) -> Vec<u8> {
    let (mut out, paths): (_, Vec<&Path>) = match record {
        Record::Folder(folder) => (vec![1], vec![folder]),
        Record::Backup(original, backup) => (vec![2], vec![original, backup]),
        Record::Replaced(backup) => (vec![3], vec![backup]),
        Record::Begun(operation) => {
            let moves = u8::from(operation.kind == Kind::Move);
            let compare = u8::from(operation.resume == Some(Resume::Compare));
            let sources = operation.sources.iter().map(PathBuf::as_path);
            (
                vec![4, moves, u8::from(operation.verify), compare],
                std::iter::once(operation.destination.as_path())
                    .chain(sources)
                    .collect(),
            )
        }
    };
    for path in paths {
        let units: Vec<u16> = path.as_os_str().encode_wide().collect();
        out.extend((units.len() as u32).to_le_bytes());
        out.extend(units.iter().flat_map(|unit| unit.to_le_bytes()));
    }
    out
}

fn decode(content: &[u8]) -> Option<Record> {
    let (kind, mut rest) = content.split_first()?;
    let mut flags = [0; 3];
    if *kind == 4 {
        let (head, after) = rest.split_first_chunk::<3>()?;
        (flags, rest) = (*head, after);
    }
    let mut path = || {
        let (length, after) = rest.split_first_chunk::<4>()?;
        let length = u32::from_le_bytes(*length) as usize;
        let (units, after) = after.split_at_checked(length.checked_mul(2)?)?;
        rest = after;
        let units: Vec<u16> = units
            .as_chunks()
            .0
            .iter()
            .map(|pair| u16::from_le_bytes(*pair))
            .collect();
        Some(PathBuf::from(OsString::from_wide(&units)))
    };
    Some(match kind {
        1 => Record::Folder(path()?),
        2 => Record::Backup(path()?, path()?),
        3 => Record::Replaced(path()?),
        4 => {
            let kind = match flags[0] {
                0 => Kind::Copy,
                1 => Kind::Move,
                _ => return None,
            };
            let destination = path()?;
            // The checksum was right, so these are all.
            let sources = std::iter::from_fn(path).collect();
            let mut operation = Operation::new(kind, sources, destination);
            operation.verify = flags[1] == 1;
            operation.resume = (flags[2] == 1).then_some(Resume::Compare);
            Record::Begun(operation)
        }
        _ => return None,
    })
}

/// Stops at the first damaged record. It is the last one, cut off by the crash, and its step
/// was never started.
fn records(file: &[u8]) -> Vec<Record> {
    let mut rest = file.get(file_header::LEN..).unwrap_or_default();
    let mut records = Vec::new();
    while let Some((head, after)) = rest.split_first_chunk::<8>() {
        let length = u32::from_le_bytes([head[0], head[1], head[2], head[3]]) as usize;
        let sum = u32::from_le_bytes([head[4], head[5], head[6], head[7]]);
        let Some((content, after)) = after.split_at_checked(length) else {
            break;
        };
        let Some(record) = decode(content).filter(|_| checksum(content) == sum) else {
            break;
        };
        records.push(record);
        rest = after;
    }
    records
}

/// FNV-1a. Detects a record that was cut off, not a deliberate change.
fn checksum(bytes: &[u8]) -> u32 {
    bytes.iter().fold(0x811c_9dc5, |sum, byte| {
        (sum ^ u32::from(*byte)).wrapping_mul(0x0100_0193)
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[path = "../../../tests/common/mod.rs"]
    mod common;

    #[test]
    fn records_survive_and_a_cut_off_end_is_ignored() {
        // The lone surrogate is a valid Windows name, but not valid Unicode.
        let odd = PathBuf::from(OsString::from_wide(&[67, 58, 92, 0xD800, 0x0DC1]));
        let sources = vec![odd.clone(), r"C:\c".into()];
        let mut operation = Operation::new(Kind::Move, sources, r"D:\to".into());
        operation.verify = true;
        operation.resume = Some(Resume::Compare);
        let all = [
            Record::Begun(operation),
            Record::Folder(odd.clone()),
            Record::Backup(odd.clone(), r"C:\b".into()),
            Record::Replaced(r"C:\b".into()),
        ];
        let folder = tempfile::tempdir().unwrap();
        let mut journal = Journal::create(folder.path()).unwrap();
        for record in &all {
            journal.write(record).unwrap();
        }
        let path = journal.path.clone();
        drop(journal);
        let bytes = std::fs::read(path).unwrap();
        assert_eq!(records(&bytes), all);
        for length in 0..bytes.len() {
            let read = records(&bytes[..length]);
            assert_eq!(read, all[..read.len()]);
            assert!(read.len() < all.len());
        }
    }

    #[test]
    fn a_journal_that_cannot_be_removed_does_not_stop_the_others() {
        let folder = tempfile::tempdir().unwrap();
        let journals = folder.path().join("journal");
        let mut parts = Vec::new();
        for _ in 0..2 {
            let mut journal = Journal::create(&journals).unwrap();
            let part = journal.temporary(folder.path()).unwrap();
            std::fs::write(&part, "x").unwrap();
            parts.push(part);
        }
        let icacls = |arguments: &[&str]| {
            let mut command = std::process::Command::new("icacls");
            let done = command.arg(&journals).args(arguments).output().unwrap();
            assert!(done.status.success());
        };
        // Nobody (S-1-1-0 is everyone) may delete the journals.
        icacls(&["/deny", "*S-1-1-0:(OI)(CI)(DE,DC)"]);
        let recovered = common::without_privileges(|| recover(&journals));
        icacls(&["/remove:d", "*S-1-1-0", "/T"]);
        let recovered = recovered.unwrap();
        assert_eq!((recovered.removed, recovered.failed.len()), (2, 2));
        assert!(parts.iter().all(|part| !part.exists()));
        // Now it works, and there is nothing left to do.
        assert_eq!(recover(&journals).unwrap(), Recovered::default());
        assert_eq!(std::fs::read_dir(&journals).unwrap().count(), 0);
    }

    #[test]
    fn copies_are_trusted_only_if_windows_has_not_ended_since() {
        let minutes = |count: u64| Duration::from_secs(count * 60);
        let now = SystemTime::now();
        let ago = |count| Some(now - minutes(count));
        assert_eq!(resume_after(ago(10), now, minutes(60)), Resume::Trust);
        // Before the start of Windows, too close to it, or not known.
        for written in [ago(70), ago(58), None, Some(now + minutes(9))] {
            assert_eq!(resume_after(written, now, minutes(60)), Resume::Compare);
        }
    }

    #[test]
    fn copies_in_doubt_stay_in_doubt_after_a_second_crash() {
        let folder = tempfile::tempdir().unwrap();
        for (before, after) in [
            (None, Resume::Trust),
            (Some(Resume::Trust), Resume::Trust),
            (Some(Resume::Compare), Resume::Compare),
        ] {
            let sources = vec![folder.path().join("a")];
            let mut operation = Operation::new(Kind::Copy, sources, folder.path().join("to"));
            operation.resume = before;
            let written = Journal::begin(folder.path(), &operation).unwrap();
            drop(written);
            let unfinished = recover(folder.path()).unwrap().unfinished;
            // Windows may have started only minutes ago, and then nothing is trusted.
            let expected = match up_time() > Duration::from_secs(600) {
                true => after,
                false => Resume::Compare,
            };
            assert_eq!(unfinished.len(), 1);
            assert_eq!(unfinished[0].resume, Some(expected), "{before:?}");
        }
    }

    #[test]
    fn rules_are_cleaned_up_but_not_offered_again() {
        let folder = tempfile::tempdir().unwrap();
        let journals = folder.path().join("journal");
        // Not beside each other, so this is only about the targets.
        let sources = vec![folder.path().join("from/a")];
        let mut operation = Operation::new(Kind::Move, sources, folder.path().join("to"));
        operation.targets = vec![folder.path().join("to/b")];
        let mut journal = Journal::begin(&journals, &operation).unwrap();
        let part = journal.temporary(folder.path()).unwrap();
        std::fs::write(&part, "x").unwrap();
        drop(journal);
        let recovered = recover(&journals).unwrap();
        assert_eq!((recovered.removed, recovered.unfinished.len()), (1, 0));
        assert!(!part.exists());
    }

    #[test]
    fn journals_of_the_version_before_are_cleaned_up_too() {
        let folder = tempfile::tempdir().unwrap();
        let journals = folder.path().join("journal");
        let mut journal = Journal::create(&journals).unwrap();
        let part = journal.temporary(folder.path()).unwrap();
        std::fs::write(&part, "x").unwrap();
        let path = journal.path.clone();
        drop(journal);
        let mut bytes = std::fs::read(&path).unwrap();
        bytes[..file_header::LEN].copy_from_slice(&file_header::encode(OLD));
        std::fs::write(&path, bytes).unwrap();
        let recovered = recover(&journals).unwrap();
        assert_eq!((recovered.removed, recovered.unfinished.len()), (1, 0));
        assert!(!part.exists() && !path.exists());
    }

    #[test]
    fn a_running_operation_is_left_alone() {
        let folder = tempfile::tempdir().unwrap();
        let mut journal = Journal::create(&folder.path().join("journal")).unwrap();
        let part = journal.temporary(folder.path()).unwrap();
        std::fs::write(&part, "x").unwrap();
        let journals = folder.path().join("journal");
        assert_eq!(recover(&journals).unwrap(), Recovered::default());
        assert!(part.exists());
        drop(journal);
        assert_eq!(recover(&journals).unwrap().removed, 1);
        assert!(!part.exists());
        assert_eq!(std::fs::read_dir(&journals).unwrap().count(), 0);
    }
}
