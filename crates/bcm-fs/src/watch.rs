// Copyright (c) 2026 Buddhimal Chamod Madagedara. All rights reserved.

//! Reports that something in a folder changed. The caller then lists the folder again.

use std::ffi::OsString;
use std::os::windows::ffi::OsStringExt;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::mpsc::Sender;

use windows::Win32::Foundation::{CloseHandle, HANDLE, WAIT_OBJECT_0};
use windows::Win32::Storage::FileSystem::{
    FILE_FLAG_OVERLAPPED, FILE_NOTIFY_CHANGE_ATTRIBUTES, FILE_NOTIFY_CHANGE_DIR_NAME,
    FILE_NOTIFY_CHANGE_FILE_NAME, FILE_NOTIFY_CHANGE_LAST_WRITE, FILE_NOTIFY_CHANGE_SIZE,
    GetDriveTypeW, ReadDirectoryChangesW,
};
use windows::Win32::System::IO::{CancelIoEx, GetOverlappedResult, OVERLAPPED};
use windows::Win32::System::Threading::{CreateEventW, INFINITE, SetEvent, WaitForMultipleObjects};
use windows::core::{HSTRING, PCWSTR};

use crate::arrange::is_unfinished;
use crate::listing::{Folder, ListError};

/// Network shares refuse buffers above 64 KB.
const BUFFER_BYTES: usize = 16 * 1024;
/// For everything below a folder of a local drive, where a program can change thousands of files
/// at once. Windows forgets all changes when they do not fit.
const LARGE_BUFFER_BYTES: usize = 1024 * 1024;

/// Stops watching when dropped. Does not wait, because a lost share can delay the thread.
pub struct Watcher {
    stop: Arc<Event>,
}

struct Event(HANDLE);

// SAFETY: event handles may be used from any thread.
unsafe impl Send for Event {}
// SAFETY: setting and waiting need no exclusive access.
unsafe impl Sync for Event {}

// SAFETY: a file handle may be used from any thread.
unsafe impl Send for Folder {}

impl Event {
    fn new(manual_reset: bool) -> windows::core::Result<Self> {
        // SAFETY: no pointers are passed.
        unsafe { CreateEventW(None, manual_reset, false, PCWSTR::null()) }.map(Self)
    }
}

impl Drop for Event {
    fn drop(&mut self) {
        // SAFETY: the handle is open and closed only here.
        let _ = unsafe { CloseHandle(self.0) };
    }
}

impl Watcher {
    /// `changed` runs on the watcher's thread. Watching ends when the folder is no longer
    /// available, for example after it was deleted. `changed` is called once more then.
    ///
    /// Files that this program is still writing do not count. Nobody sees them, and a large one
    /// would have a busy server list the folder again and again. Their final name counts.
    pub fn new(path: &Path, changed: impl Fn() + Send + 'static) -> Result<Self, ListError> {
        Self::start(path, false, BUFFER_BYTES, move |bytes| {
            if !bytes
                .and_then(names)
                .is_some_and(|names| only_unfinished(&names))
            {
                changed();
            }
        })
    }

    /// Also watches everything below the folder, and names what changed, relative to it.
    /// `None` means that there were too many changes to name them, or that watching ended.
    pub fn recursive(
        path: &Path,
        changed: impl Fn(Option<Vec<PathBuf>>) + Send + 'static,
    ) -> Result<Self, ListError> {
        let size = match is_local(path) {
            true => LARGE_BUFFER_BYTES,
            false => BUFFER_BYTES,
        };
        Self::start(path, true, size, move |bytes| {
            changed(bytes.and_then(names))
        })
    }

    fn start(
        path: &Path,
        recursive: bool,
        size: usize,
        changed: impl Fn(Option<&[u32]>) + Send + 'static,
    ) -> Result<Self, ListError> {
        let folder = Folder::open(path, FILE_FLAG_OVERLAPPED)?;
        let stop = Arc::new(Event::new(true)?);
        let ready = Event::new(false)?;
        let thread_stop = stop.clone();
        let (watching, begun) = std::sync::mpsc::channel();
        std::thread::spawn(move || {
            run(
                folder,
                &thread_stop,
                &ready,
                (recursive, size),
                watching,
                changed,
            );
        });
        // Windows remembers changes only from the first request on. The caller lists the folder
        // next, so a change after the listing must not come before that request.
        let _ = begun.recv();
        Ok(Self { stop })
    }
}

impl Drop for Watcher {
    fn drop(&mut self) {
        // SAFETY: the event is open.
        let _ = unsafe { SetEvent(self.stop.0) };
    }
}

/// Whether all of these are files that this program is still writing.
pub fn only_unfinished(names: &[PathBuf]) -> bool {
    names
        .iter()
        .all(|name| is_unfinished(&name.to_string_lossy()))
}

/// Whether the folder is on a drive of this PC, removable (2) or fixed (3).
fn is_local(path: &Path) -> bool {
    let Some(root) = path.ancestors().last().filter(|root| root.has_root()) else {
        return false;
    };
    // SAFETY: the name is null-terminated.
    matches!(unsafe { GetDriveTypeW(&HSTRING::from(root)) }, 2 | 3)
}

/// Reads a list of `FILE_NOTIFY_INFORMATION`: the distance to the next one, the action, the
/// length of the name in bytes, and the name in UTF-16.
fn names(buffer: &[u32]) -> Option<Vec<PathBuf>> {
    const HEADER: usize = 3;
    let mut names = Vec::new();
    let mut rest = buffer;
    loop {
        let (next, length) = (*rest.first()? as usize, *rest.get(2)? as usize);
        let units: Vec<u16> = rest[HEADER..]
            .iter()
            .flat_map(|pair| [*pair as u16, (*pair >> 16) as u16])
            .take(length / 2)
            .collect();
        names.push(OsString::from_wide(&units).into());
        if next == 0 {
            return Some(names);
        }
        // Windows aligns every entry to four bytes.
        rest = rest.get(next / size_of::<u32>()..)?;
    }
}

fn run(
    folder: Folder,
    stop: &Event,
    ready: &Event,
    (recursive, size): (bool, usize),
    watching: Sender<()>,
    changed: impl Fn(Option<&[u32]>),
) {
    let mut watching = Some(watching);
    let filter = FILE_NOTIFY_CHANGE_FILE_NAME
        | FILE_NOTIFY_CHANGE_DIR_NAME
        | FILE_NOTIFY_CHANGE_ATTRIBUTES
        | FILE_NOTIFY_CHANGE_SIZE
        | FILE_NOTIFY_CHANGE_LAST_WRITE;
    let mut buffer = vec![0u32; size / size_of::<u32>()];
    loop {
        let mut request = OVERLAPPED {
            hEvent: ready.0,
            ..Default::default()
        };
        // SAFETY: `buffer` and `request` stay alive until the request has ended, which is
        // awaited below on every path.
        let started = unsafe {
            ReadDirectoryChangesW(
                folder.0,
                buffer.as_mut_ptr().cast(),
                size as u32,
                recursive,
                filter,
                None,
                Some(&mut request),
                None,
            )
        };
        // Closes the channel, which is the signal.
        drop(watching.take());
        if started.is_err() {
            changed(None);
            return;
        }
        // SAFETY: both events are open.
        let signal = unsafe { WaitForMultipleObjects(&[stop.0, ready.0], false, INFINITE) };
        let stopping = signal == WAIT_OBJECT_0;
        let mut bytes = 0;
        // SAFETY: `request` is the pending request on this handle. Waiting for its result
        // ends Windows' use of `buffer`, also after cancelling.
        let result = unsafe {
            if stopping {
                let _ = CancelIoEx(folder.0, Some(&request));
            }
            GetOverlappedResult(folder.0, &request, &mut bytes, true)
        };
        if stopping {
            return;
        }
        // Zero bytes means too many changes to list, which still means "changed".
        let units = (bytes as usize).div_ceil(size_of::<u32>());
        changed((result.is_ok() && bytes > 0).then(|| &buffer[..units]));
        if result.is_err() {
            return;
        }
    }
}
