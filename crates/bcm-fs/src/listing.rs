// Copyright (c) 2026 Buddhimal Chamod Madagedara. All rights reserved.

//! Lists a folder in batches. Attributes, sizes and times come from the listing itself, so
//! no file is opened and nothing is downloaded from OneDrive.

use std::ffi::OsString;
use std::mem::offset_of;
use std::os::windows::ffi::OsStringExt;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

use windows::Win32::Foundation::{
    CloseHandle, ERROR_ACCESS_DENIED, ERROR_FILE_NOT_FOUND, ERROR_NO_MORE_FILES,
    ERROR_PATH_NOT_FOUND, HANDLE, WIN32_ERROR,
};
use windows::Win32::Storage::FileSystem::{
    CreateFileW, FILE_ATTRIBUTE_OFFLINE, FILE_ATTRIBUTE_REPARSE_POINT, FILE_FLAG_BACKUP_SEMANTICS,
    FILE_FLAGS_AND_ATTRIBUTES, FILE_FULL_DIR_INFO, FILE_ID_BOTH_DIR_INFO,
    FILE_INFO_BY_HANDLE_CLASS, FILE_LIST_DIRECTORY, FILE_SHARE_DELETE, FILE_SHARE_READ,
    FILE_SHARE_WRITE, FileFullDirectoryInfo, FileIdBothDirectoryInfo, GetFileInformationByHandleEx,
    OPEN_EXISTING,
};

use crate::entry::Entry;
use crate::path::verbatim;

/// The first batch is one buffer, so this also sets how soon the first rows appear.
const BUFFER_BYTES: usize = 64 * 1024;

#[derive(Debug, thiserror::Error)]
pub enum ListError {
    #[error("cancelled")]
    Cancelled,
    #[error("{0} is not a full path")]
    NotAbsolute(PathBuf),
    #[error("{}", .0.message())]
    Windows(#[from] windows::core::Error),
}

impl ListError {
    fn is_one_of(&self, codes: &[WIN32_ERROR]) -> bool {
        let Self::Windows(error) = self else {
            return false;
        };
        codes.iter().any(|code| error.code() == code.to_hresult())
    }

    /// The folder is not there any more.
    pub fn is_gone(&self) -> bool {
        self.is_one_of(&[ERROR_FILE_NOT_FOUND, ERROR_PATH_NOT_FOUND])
    }

    /// The user may not see the content.
    pub fn is_denied(&self) -> bool {
        self.is_one_of(&[ERROR_ACCESS_DENIED])
    }
}

/// Shared stop flag. Leaving a folder cancels its pending work.
#[derive(Clone, Debug, Default)]
pub struct Cancel(Arc<AtomicBool>);

impl Cancel {
    pub fn cancel(&self) {
        self.0.store(true, Ordering::Relaxed);
    }

    pub fn is_cancelled(&self) -> bool {
        self.0.load(Ordering::Relaxed)
    }
}

/// Calls `batch` for every group of entries. The special names `.` and `..` are left out.
pub fn list(
    path: &Path,
    cancel: &Cancel,
    mut batch: impl FnMut(Vec<Entry>),
) -> Result<(), ListError> {
    let only_entries = |found: Vec<(Entry, u64)>| found.into_iter().map(|(entry, _)| entry);
    read_folder::<FILE_FULL_DIR_INFO>(path, cancel, |found| batch(only_entries(found).collect()))
}

/// Like `list`, with the number that the file system gave to each item. It is zero where the
/// file system has no such numbers.
pub fn list_with_ids(
    path: &Path,
    cancel: &Cancel,
    mut batch: impl FnMut(Vec<(Entry, u64)>),
) -> Result<(), ListError> {
    let mut some = false;
    let result = read_folder::<FILE_ID_BOTH_DIR_INFO>(path, cancel, |found| {
        some = true;
        batch(found);
    });
    match result {
        // Not every file system and server knows this kind of listing.
        Err(ListError::Windows(_)) if !some => list(path, cancel, |found| {
            batch(found.into_iter().map(|entry| (entry, 0)).collect())
        }),
        result => result,
    }
}

/// One of the forms in which Windows lists a folder.
trait Info: Copy {
    const CLASS: FILE_INFO_BY_HANDLE_CLASS;
    const NAME: usize;
    /// Where the next one is, and the length of the name in bytes.
    fn lengths(&self) -> (u32, u32);
    fn entry(&self, name: OsString) -> (Entry, u64);
}

/// Both structures have the same fields, but not at the same places.
macro_rules! info {
    ($info:ty, $class:expr, $id:expr) => {
        impl Info for $info {
            const CLASS: FILE_INFO_BY_HANDLE_CLASS = $class;
            const NAME: usize = offset_of!($info, FileName);

            fn lengths(&self) -> (u32, u32) {
                (self.NextEntryOffset, self.FileNameLength)
            }

            fn entry(&self, name: OsString) -> (Entry, u64) {
                let reparse = self.FileAttributes & FILE_ATTRIBUTE_REPARSE_POINT.0 != 0;
                let id: fn(&Self) -> i64 = $id;
                let entry = Entry {
                    name,
                    attributes: self.FileAttributes,
                    // For reparse points this field holds the tag ([MS-FSCC] 2.4.14 and 2.4.17).
                    reparse_tag: if reparse { self.EaSize } else { 0 },
                    size: u64::try_from(self.EndOfFile).unwrap_or(0),
                    modified: self.LastWriteTime,
                    created: self.CreationTime,
                };
                (entry, id(self) as u64)
            }
        }
    };
}

info!(FILE_FULL_DIR_INFO, FileFullDirectoryInfo, |_| 0);
info!(FILE_ID_BOTH_DIR_INFO, FileIdBothDirectoryInfo, |info| info
    .FileId);

fn read_folder<T: Info>(
    path: &Path,
    cancel: &Cancel,
    mut batch: impl FnMut(Vec<(Entry, u64)>),
) -> Result<(), ListError> {
    let streamed = crate::places::is_streamed(path);
    let folder = Folder::open(path, FILE_FLAGS_AND_ATTRIBUTES(0))?;
    // u64 gives the 8-byte alignment that the entries need.
    let mut buffer = vec![0u64; BUFFER_BYTES / size_of::<u64>()];
    loop {
        if cancel.is_cancelled() {
            return Err(ListError::Cancelled);
        }
        // SAFETY: the handle is open, and the pointer and size describe `buffer`.
        let result = unsafe {
            GetFileInformationByHandleEx(
                folder.0,
                T::CLASS,
                buffer.as_mut_ptr().cast(),
                BUFFER_BYTES as u32,
            )
        };
        match result {
            Ok(()) => {
                let mut entries = parse::<T>(&buffer);
                if streamed {
                    let entries = entries.iter_mut().map(|(entry, _)| entry);
                    for entry in entries.filter(|entry| !entry.is_dir()) {
                        entry.attributes |= FILE_ATTRIBUTE_OFFLINE.0;
                    }
                }
                batch(entries);
            }
            Err(error) if error.code() == ERROR_NO_MORE_FILES.to_hresult() => return Ok(()),
            Err(error) => return Err(error.into()),
        }
    }
}

fn parse<T: Info>(buffer: &[u64]) -> Vec<(Entry, u64)> {
    let base = buffer.as_ptr().cast::<u8>();
    let capacity = size_of_val(buffer);
    let mut entries = Vec::with_capacity(capacity / 128);
    let mut offset = 0;
    while offset + size_of::<T>() <= capacity {
        // SAFETY: the whole structure is inside `buffer`, checked above.
        let info = unsafe { base.add(offset).cast::<T>().read_unaligned() };
        let (next, bytes) = info.lengths();
        let bytes = bytes as usize;
        if offset + T::NAME + bytes > capacity {
            break;
        }
        // SAFETY: the name lies inside `buffer`, checked above. Windows aligns entries to
        // 8 bytes and the name offset is even, so the name is aligned for u16.
        let name = unsafe {
            std::slice::from_raw_parts(base.add(offset + T::NAME).cast::<u16>(), bytes / 2)
        };
        if name != [b'.' as u16] && name != [b'.' as u16; 2] {
            entries.push(info.entry(OsString::from_wide(name)));
        }
        if next == 0 {
            break;
        }
        offset += next as usize;
    }
    entries
}

/// An open folder. Other programs may still change, rename and delete it.
pub(crate) struct Folder(pub(crate) HANDLE);

impl Folder {
    pub(crate) fn open(path: &Path, flags: FILE_FLAGS_AND_ATTRIBUTES) -> Result<Self, ListError> {
        let name = verbatim(path).ok_or_else(|| ListError::NotAbsolute(path.to_owned()))?;
        // SAFETY: `name` is null-terminated and lives through the call.
        let handle = unsafe {
            CreateFileW(
                &name,
                FILE_LIST_DIRECTORY.0,
                FILE_SHARE_READ | FILE_SHARE_WRITE | FILE_SHARE_DELETE,
                None,
                OPEN_EXISTING,
                FILE_FLAG_BACKUP_SEMANTICS | flags,
                None,
            )
        }?;
        Ok(Self(handle))
    }
}

impl Drop for Folder {
    fn drop(&mut self) {
        // SAFETY: the handle is open and closed only here.
        let _ = unsafe { CloseHandle(self.0) };
    }
}
