// Copyright (c) 2026 Buddhimal Chamod Madagedara. All rights reserved.

//! Which folders of a drive changed since a point in time, from the change journal that Windows
//! keeps for each NTFS drive. Works without administrator rights.
//!
//! `FSCTL_READ_UNPRIVILEGED_USN_JOURNAL` is only in the header `winioctl.h` of the Windows SDK,
//! not in the documentation. What it does was tried out, see ADR 0022.

use std::collections::HashSet;
use std::ffi::OsString;
use std::mem::offset_of;
use std::os::windows::ffi::OsStringExt;
use std::path::{Path, PathBuf};

use windows::Win32::Foundation::{
    CloseHandle, ERROR_JOURNAL_DELETE_IN_PROGRESS, ERROR_JOURNAL_ENTRY_DELETED,
    ERROR_JOURNAL_NOT_ACTIVE, HANDLE,
};
use windows::Win32::Storage::FileSystem::{
    CreateFileW, FILE_ATTRIBUTE_DIRECTORY, FILE_FLAG_BACKUP_SEMANTICS, FILE_FLAG_OPEN_NO_RECALL,
    FILE_FLAG_OPEN_REPARSE_POINT, FILE_ID_DESCRIPTOR, FILE_ID_DESCRIPTOR_0, FILE_ID_INFO,
    FILE_INFO_BY_HANDLE_CLASS, FILE_READ_ATTRIBUTES, FILE_SHARE_DELETE, FILE_SHARE_READ,
    FILE_SHARE_WRITE, FILE_STANDARD_INFO, FileIdInfo, FileIdType, FileStandardInfo, FindClose,
    FindFirstFileNameW, FindNextFileNameW, GetFileInformationByHandleEx, GetFinalPathNameByHandleW,
    GetVolumeInformationByHandleW, OPEN_EXISTING, OpenFileById, VOLUME_NAME_GUID,
};
use windows::Win32::System::IO::DeviceIoControl;
use windows::Win32::System::Ioctl::{
    FSCTL_QUERY_USN_JOURNAL, FSCTL_READ_UNPRIVILEGED_USN_JOURNAL, READ_USN_JOURNAL_DATA_V1,
    USN_JOURNAL_DATA_V0, USN_REASON_FILE_CREATE, USN_REASON_REPARSE_POINT_CHANGE,
    USN_REASON_SECURITY_CHANGE, USN_RECORD_V2,
};
use windows::core::{HSTRING, PWSTR};

use crate::path::verbatim;

const BUFFER_BYTES: usize = 64 * 1024;
/// Each changed file is looked at. With more of them, listing all folders is not slower.
const MOST_FILES: usize = 20_000;

/// A place in the journal of a drive. Everything before it is known.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Position {
    /// The serial number of the drive, because a letter can go to another one.
    pub volume: u64,
    /// The journal gets another number when it is deleted and made again.
    pub journal: u64,
    /// Where the next record will be.
    pub next: i64,
}

#[derive(Debug, thiserror::Error, PartialEq, Eq)]
pub enum Gap {
    #[error("another drive has this path now")]
    OtherDrive,
    #[error("the drive has a new journal")]
    OtherJournal,
    #[error("the journal does not go back far enough")]
    Dropped,
    #[error("too much has changed")]
    TooMuch,
    #[error("the journal cannot be read")]
    Unreadable,
}

/// What changed on a drive.
#[derive(Debug, Default)]
pub struct Changed {
    /// The file numbers of the folders whose content has to be listed again. Some may be gone.
    pub folders: HashSet<u64>,
    /// Everything before this is in `folders`.
    pub until: Position,
}

/// What the records say.
#[derive(Debug, Default)]
struct Records {
    /// In which something changed.
    folders: HashSet<u64>,
    /// Files that were not made since the position.
    files: HashSet<u64>,
    made: HashSet<u64>,
}

struct Handle(HANDLE);

impl Drop for Handle {
    fn drop(&mut self) {
        // SAFETY: the handle is open and closed only here.
        let _ = unsafe { CloseHandle(self.0) };
    }
}

impl Handle {
    fn open(path: &Path) -> Option<Self> {
        let name = verbatim(path)?;
        // SAFETY: `name` is null-terminated and lives through the call.
        let handle = unsafe {
            CreateFileW(
                &name,
                FILE_READ_ATTRIBUTES.0,
                FILE_SHARE_READ | FILE_SHARE_WRITE | FILE_SHARE_DELETE,
                None,
                OPEN_EXISTING,
                FILE_FLAG_BACKUP_SEMANTICS,
                None,
            )
        };
        handle.ok().map(Self)
    }

    /// The numbers of the drive and of the folder.
    fn ids(&self) -> Option<(u64, u64)> {
        let mut info = FILE_ID_INFO::default();
        self.ask(FileIdInfo, &mut info)?;
        // NTFS uses the first half.
        let (id, rest) = info.FileId.Identifier.split_first_chunk::<8>()?;
        let id = u64::from_le_bytes(*id);
        (rest == [0; 8]).then_some((info.VolumeSerialNumber, id))
    }

    /// `T` has to be the structure of this class.
    fn ask<T>(&self, class: FILE_INFO_BY_HANDLE_CLASS, info: &mut T) -> Option<()> {
        // SAFETY: the pointer and the size describe `info`, a structure of plain numbers.
        unsafe {
            GetFileInformationByHandleEx(
                self.0,
                class,
                (&raw mut *info).cast(),
                size_of::<T>() as u32,
            )
        }
        .ok()
    }

    /// Opens a file on the same drive by its number. Never downloads it.
    fn open_file(&self, id: u64) -> Option<Self> {
        let about = FILE_ID_DESCRIPTOR {
            dwSize: size_of::<FILE_ID_DESCRIPTOR>() as u32,
            Type: FileIdType,
            Anonymous: FILE_ID_DESCRIPTOR_0 { FileId: id as i64 },
        };
        // SAFETY: this handle is open, and `about` is complete.
        let file = unsafe {
            OpenFileById(
                self.0,
                &about,
                FILE_READ_ATTRIBUTES.0,
                FILE_SHARE_READ | FILE_SHARE_WRITE | FILE_SHARE_DELETE,
                None,
                FILE_FLAG_OPEN_REPARSE_POINT | FILE_FLAG_OPEN_NO_RECALL,
            )
        };
        file.ok().map(Self)
    }

    /// All folders with a name of this file, if it has several. Nothing if they cannot be found
    /// out, because the file is gone or belongs to somebody else.
    fn folders_of_names(&self) -> Option<Vec<PathBuf>> {
        let mut about = FILE_STANDARD_INFO::default();
        self.ask(FileStandardInfo, &mut about)?;
        if about.NumberOfLinks < 2 {
            return None;
        }
        let mut name = vec![0; LONGEST_PATH];
        // SAFETY: Windows gets the length from the slice.
        let length = unsafe { GetFinalPathNameByHandleW(self.0, &mut name, VOLUME_NAME_GUID) };
        let name = name
            .get(..length as usize)
            .filter(|name| !name.is_empty())?;
        // Like `\\?\Volume{...}\folder\file`. The other names begin after the bracket.
        let volume = name.iter().position(|unit| *unit == u16::from(b'}'))?;
        let folder = |link: &[u16]| {
            let path = OsString::from_wide(&[&name[..=volume], link].concat());
            PathBuf::from(path).parent().map(Path::to_owned)
        };
        let links = Links::of(&HSTRING::from_wide(name))?;
        Some(links.filter_map(|link| folder(&link)).collect())
    }

    fn is_ntfs(&self) -> bool {
        let mut name = [0u16; 32];
        // SAFETY: the name is written into `name`, whose length Windows gets from the slice.
        let result = unsafe {
            GetVolumeInformationByHandleW(self.0, None, None, None, None, Some(&mut name))
        };
        let expected = "NTFS\0".encode_utf16();
        result.is_ok() && expected.zip(name).all(|(a, b)| a == b)
    }

    fn journal(&self) -> windows::core::Result<USN_JOURNAL_DATA_V0> {
        let mut data = USN_JOURNAL_DATA_V0::default();
        let mut length = 0;
        // SAFETY: the pointer and the size describe `data`.
        unsafe {
            DeviceIoControl(
                self.0,
                FSCTL_QUERY_USN_JOURNAL,
                None,
                0,
                Some((&raw mut data).cast()),
                size_of_val(&data) as u32,
                Some(&mut length),
                None,
            )
        }?;
        Ok(data)
    }

    /// Fills the buffer with records and returns the number of bytes.
    fn read(&self, from: Position, buffer: &mut [u64]) -> windows::core::Result<usize> {
        let request = READ_USN_JOURNAL_DATA_V1 {
            StartUsn: from.next,
            ReasonMask: u32::MAX,
            UsnJournalID: from.journal,
            MinMajorVersion: 2,
            MaxMajorVersion: 2,
            ..Default::default()
        };
        let mut length = 0;
        // SAFETY: the pointers and sizes describe `request` and `buffer`.
        unsafe {
            DeviceIoControl(
                self.0,
                FSCTL_READ_UNPRIVILEGED_USN_JOURNAL,
                Some((&raw const request).cast()),
                size_of_val(&request) as u32,
                Some(buffer.as_mut_ptr().cast()),
                size_of_val(buffer) as u32,
                Some(&mut length),
                None,
            )
        }?;
        Ok(length as usize)
    }
}

/// The longest path of Windows, with the zero at the end.
const LONGEST_PATH: usize = 32_768;

/// The names of a file, each as a path from the root of its drive.
struct Links {
    search: HANDLE,
    first: Option<Vec<u16>>,
}

impl Links {
    fn of(file: &HSTRING) -> Option<Self> {
        let mut link = vec![0; LONGEST_PATH];
        let mut length = LONGEST_PATH as u32;
        // SAFETY: `file` is null-terminated, and `length` is the length of `link`.
        let search =
            unsafe { FindFirstFileNameW(file, 0, &mut length, PWSTR(link.as_mut_ptr())) }.ok()?;
        let first = Some(until_zero(link));
        Some(Self { search, first })
    }
}

fn until_zero(mut text: Vec<u16>) -> Vec<u16> {
    let end = text.iter().position(|unit| *unit == 0);
    text.truncate(end.unwrap_or(text.len()));
    text
}

impl Iterator for Links {
    type Item = Vec<u16>;

    fn next(&mut self) -> Option<Vec<u16>> {
        if let Some(first) = self.first.take() {
            return Some(first);
        }
        let mut link = vec![0; LONGEST_PATH];
        let mut length = LONGEST_PATH as u32;
        // SAFETY: the search is open, and `length` is the length of `link`.
        unsafe { FindNextFileNameW(self.search, &mut length, PWSTR(link.as_mut_ptr())) }.ok()?;
        Some(until_zero(link))
    }
}

impl Drop for Links {
    fn drop(&mut self) {
        // SAFETY: the search is open and closed only here.
        let _ = unsafe { FindClose(self.search) };
    }
}

/// The number that the file system gave to this folder.
pub fn folder_id(folder: &Path) -> Option<u64> {
    Some(Handle::open(folder)?.ids()?.1)
}

/// Where the journal of the drive with this folder is now. `None` if there is no journal, or
/// if it is not NTFS. ReFS also has one, with longer numbers, but that could not be tested.
pub fn position(folder: &Path) -> Option<Position> {
    let handle = Handle::open(folder)?;
    let (volume, _) = handle.ids()?;
    let journal = handle.is_ntfs().then(|| handle.journal().ok())??;
    Some(Position {
        volume,
        journal: journal.UsnJournalID,
        next: journal.NextUsn,
    })
}

/// The folders on the drive of `folder` that changed since then. Reads not more than `most`
/// bytes of the journal.
pub fn changed_since(folder: &Path, from: Position, most: i64) -> Result<Changed, Gap> {
    let handle = Handle::open(folder).ok_or(Gap::Unreadable)?;
    let (volume, _) = handle.ids().ok_or(Gap::Unreadable)?;
    if volume != from.volume || !handle.is_ntfs() {
        return Err(Gap::OtherDrive);
    }
    let journal = handle.journal().map_err(|_| Gap::Unreadable)?;
    if journal.UsnJournalID != from.journal {
        return Err(Gap::OtherJournal);
    }
    let end = journal.NextUsn;
    // A position after the end comes from a drive that was set back to an older state.
    if from.next < journal.FirstUsn || from.next > end {
        return Err(Gap::Dropped);
    }
    if end - from.next > most {
        return Err(Gap::TooMuch);
    }
    let mut records = Records::default();
    let mut until = from;
    // The records are aligned to 8 bytes.
    let mut buffer = vec![0u64; BUFFER_BYTES / size_of::<u64>()];
    while until.next < end {
        let length = match handle.read(until, &mut buffer) {
            Ok(length) => length,
            Err(error) => {
                let deleted = [ERROR_JOURNAL_ENTRY_DELETED, ERROR_JOURNAL_NOT_ACTIVE];
                let deleted = deleted.map(|error| error.to_hresult());
                let ending = ERROR_JOURNAL_DELETE_IN_PROGRESS.to_hresult();
                return Err(match error.code() {
                    code if deleted.contains(&code) || code == ending => Gap::Dropped,
                    _ => Gap::Unreadable,
                });
            }
        };
        let next = parse(&buffer, length, &mut records).ok_or(Gap::Unreadable)?;
        // Without progress, not all records were seen.
        if next <= until.next {
            return Err(Gap::Unreadable);
        }
        until.next = next;
    }
    let Records {
        mut folders,
        files,
        made,
    } = records;
    // The journal names only one folder for a file with several names, and not always the one
    // through which it was changed. New names have a record of their own.
    let files: Vec<u64> = files.difference(&made).copied().collect();
    if files.len() > MOST_FILES {
        return Err(Gap::TooMuch);
    }
    for id in files {
        let names = handle
            .open_file(id)
            .and_then(|file| file.folders_of_names());
        let others = names.into_iter().flatten();
        folders.extend(others.filter_map(|folder| folder_id(&folder)));
    }
    Ok(Changed { folders, until })
}

/// Takes the folders out of the records, and returns where the next ones start. `None` if the
/// records are not in the form that we know.
fn parse(buffer: &[u64], length: usize, records: &mut Records) -> Option<i64> {
    // Up to the name, which is left out.
    const RECORD: usize = offset_of!(USN_RECORD_V2, FileName);
    let base = buffer.as_ptr().cast::<u8>();
    if length < size_of::<i64>() || length > size_of_val(buffer) {
        return None;
    }
    let mut at = size_of::<i64>();
    while at < length {
        if at + size_of::<USN_RECORD_V2>() > length {
            return None;
        }
        // SAFETY: the whole structure is inside the filled part of `buffer`, checked above.
        let record = unsafe { base.add(at).cast::<USN_RECORD_V2>().read_unaligned() };
        if record.MajorVersion != 2 || (record.RecordLength as usize) < RECORD {
            return None;
        }
        records.folders.insert(record.ParentFileReferenceNumber);
        let id = record.FileReferenceNumber;
        // With other rights or another target, the content of the folder itself can differ.
        let inside = USN_REASON_SECURITY_CHANGE | USN_REASON_REPARSE_POINT_CHANGE;
        if record.FileAttributes & FILE_ATTRIBUTE_DIRECTORY.0 == 0 {
            match record.Reason & USN_REASON_FILE_CREATE {
                0 => records.files.insert(id),
                _ => records.made.insert(id),
            };
        } else if record.Reason & inside != 0 {
            records.folders.insert(id);
        }
        at += record.RecordLength as usize;
    }
    Some(buffer[0] as i64)
}

#[cfg(test)]
mod tests {
    use super::*;

    const MOST: i64 = 1 << 30;

    /// The names of the folders in which `change` changed something.
    fn changed(root: &Path, names: &[&str], change: impl FnOnce()) -> Vec<String> {
        let known = names.iter().map(|name| (folder_id(&root.join(name)), name));
        let known: Vec<_> = known.collect();
        let from = position(root).expect("the temporary folder is on NTFS and has a journal");
        change();
        let changed = changed_since(root, from, MOST).unwrap();
        assert!(changed.until.next > from.next);
        let of_ours = known.iter().filter(|(id, _)| {
            let id = id.expect("every folder has a number");
            changed.folders.contains(&id)
        });
        of_ours.map(|(_, name)| (**name).to_owned()).collect()
    }

    #[test]
    fn a_folder_is_reported_when_its_content_changed() {
        let guard = tempfile::tempdir().unwrap();
        let root = guard.path();
        let all = ["", "a", "b", "a/in"];
        for name in all {
            std::fs::create_dir_all(root.join(name)).unwrap();
        }
        let file = root.join("a/file");
        let on = |change: &dyn Fn()| changed(root, &all, change);
        assert_eq!(on(&|| std::fs::write(&file, "x").unwrap()), ["a"]);
        assert_eq!(on(&|| std::fs::write(&file, "xyz").unwrap()), ["a"]);
        let moved = root.join("b/file");
        assert_eq!(on(&|| std::fs::rename(&file, &moved).unwrap()), ["a", "b"]);
        assert_eq!(on(&|| std::fs::remove_file(&moved).unwrap()), ["b"]);
        let folder = || std::fs::rename(root.join("a/in"), root.join("b/in")).unwrap();
        assert_eq!(on(&folder), ["a", "b"]);
    }

    #[test]
    fn all_folders_of_a_file_with_several_names_are_reported() {
        let guard = tempfile::tempdir().unwrap();
        let root = guard.path();
        let all = ["", "a", "b", "c"];
        for name in all {
            std::fs::create_dir_all(root.join(name)).unwrap();
        }
        std::fs::write(root.join("a/one"), "x").unwrap();
        for other in ["b/two", "three"] {
            std::fs::hard_link(root.join("a/one"), root.join(other)).unwrap();
        }
        let write = || std::fs::write(root.join("b/two"), "xyz").unwrap();
        assert_eq!(changed(root, &all, write), ["", "a", "b"]);
    }

    #[test]
    fn a_file_that_may_not_be_read_is_reported_too() {
        let guard = tempfile::tempdir().unwrap();
        let root = guard.path();
        std::fs::create_dir(root.join("a")).unwrap();
        let file = root.join("a/file");
        std::fs::write(&file, "x").unwrap();
        let rights = |file: &Path, change: &str| {
            // Everyone, by the number that is the same in every language. Only the content:
            // `(R)` would also keep the owner from renaming it.
            let mut command = std::process::Command::new("icacls");
            let done = command.arg(file).args([change, "*S-1-1-0:(RD)"]).output();
            assert!(done.unwrap().status.success());
        };
        rights(&file, "/deny");
        assert!(std::fs::read(&file).is_err());
        let other = root.join("a/other");
        let rename = || std::fs::rename(&file, &other).unwrap();
        assert_eq!(changed(root, &["", "a"], rename), ["a"]);
        std::fs::remove_file(other).unwrap();
    }

    #[test]
    fn nothing_is_guessed_when_the_journal_cannot_tell() {
        let guard = tempfile::tempdir().unwrap();
        let root = guard.path();
        let now = position(root).unwrap();
        let since = |position| changed_since(root, position, MOST).map(|_| ()).unwrap_err();
        let other = |change: fn(&mut Position)| {
            let mut other = now;
            change(&mut other);
            since(other)
        };
        assert_eq!(other(|p| p.volume ^= 1), Gap::OtherDrive);
        assert_eq!(other(|p| p.journal ^= 1), Gap::OtherJournal);
        assert_eq!(other(|p| p.next = -1), Gap::Dropped);
        assert_eq!(other(|p| p.next += 1 << 50), Gap::Dropped);
        std::fs::write(root.join("file"), "x").unwrap();
        assert_eq!(changed_since(root, now, 1).unwrap_err(), Gap::TooMuch);
        let gone = changed_since(&root.join("no"), now, MOST);
        assert_eq!(gone.unwrap_err(), Gap::Unreadable);
        assert_eq!(folder_id(&root.join("no")), None);
        assert_eq!(position(Path::new("no path")), None);
    }

    #[test]
    fn records_in_another_form_are_refused() {
        let mut buffer = vec![0u64; 32];
        buffer[0] = 77;
        let mut records = Records::default();
        assert_eq!(parse(&buffer, 8, &mut records), Some(77));
        assert_eq!(parse(&buffer, 4, &mut records), None);
        assert_eq!(parse(&buffer, 1000, &mut records), None);
        // A length of zero would never end, and version 3 has longer numbers.
        assert_eq!(parse(&buffer, 100, &mut records), None);
        buffer[1] = 64 | (2 << 32);
        (buffer[2], buffer[3]) = (2, 5);
        assert_eq!(parse(&buffer, 72, &mut records), Some(77));
        assert!(records.folders.contains(&5) && records.files.contains(&2));
        buffer[1] = 64 | (3 << 32);
        assert_eq!(parse(&buffer, 72, &mut records), None);
        assert_eq!(parse(&buffer, 40, &mut records), None);
    }
}
