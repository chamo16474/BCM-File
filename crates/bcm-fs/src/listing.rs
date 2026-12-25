// Copyright (c) 2026 Buddhimal Chamod Madagedara. All rights reserved.

//! Lists a folder in batches. Attributes, sizes and times come from the listing itself, so
//! no file is opened and nothing is downloaded from OneDrive.

use std::ffi::OsString;
use std::mem::offset_of;
use std::os::windows::ffi::OsStringExt;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

use windows::Win32::Foundation::{CloseHandle, ERROR_NO_MORE_FILES, HANDLE};
use windows::Win32::Storage::FileSystem::{
    CreateFileW, FILE_ATTRIBUTE_OFFLINE, FILE_ATTRIBUTE_REPARSE_POINT, FILE_FLAG_BACKUP_SEMANTICS,
    FILE_FLAGS_AND_ATTRIBUTES, FILE_FULL_DIR_INFO, FILE_LIST_DIRECTORY, FILE_SHARE_DELETE,
    FILE_SHARE_READ, FILE_SHARE_WRITE, FileFullDirectoryInfo, GetFileInformationByHandleEx,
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
                FileFullDirectoryInfo,
                buffer.as_mut_ptr().cast(),
                BUFFER_BYTES as u32,
            )
        };
        match result {
            Ok(()) => {
                let mut entries = parse(&buffer);
                if streamed {
                    for entry in entries.iter_mut().filter(|entry| !entry.is_dir()) {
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

fn parse(buffer: &[u64]) -> Vec<Entry> {
    let base = buffer.as_ptr().cast::<u8>();
    let capacity = size_of_val(buffer);
    let name_offset = offset_of!(FILE_FULL_DIR_INFO, FileName);
    let mut entries = Vec::with_capacity(capacity / 128);
    let mut offset = 0;
    while offset + size_of::<FILE_FULL_DIR_INFO>() <= capacity {
        // SAFETY: the whole structure is inside `buffer`, checked above.
        let info = unsafe {
            base.add(offset)
                .cast::<FILE_FULL_DIR_INFO>()
                .read_unaligned()
        };
        let bytes = info.FileNameLength as usize;
        if offset + name_offset + bytes > capacity {
            break;
        }
        // SAFETY: the name lies inside `buffer`, checked above. Windows aligns entries to
        // 8 bytes and the name offset is even, so the name is aligned for u16.
        let name = unsafe {
            std::slice::from_raw_parts(base.add(offset + name_offset).cast::<u16>(), bytes / 2)
        };
        if name != [b'.' as u16] && name != [b'.' as u16; 2] {
            let reparse = info.FileAttributes & FILE_ATTRIBUTE_REPARSE_POINT.0 != 0;
            entries.push(Entry {
                name: OsString::from_wide(name),
                attributes: info.FileAttributes,
                // For reparse points this field holds the tag ([MS-FSCC] 2.4.14).
                reparse_tag: if reparse { info.EaSize } else { 0 },
                size: u64::try_from(info.EndOfFile).unwrap_or(0),
                modified: info.LastWriteTime,
                created: info.CreationTime,
            });
        }
        if info.NextEntryOffset == 0 {
            break;
        }
        offset += info.NextEntryOffset as usize;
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
