// Copyright (c) 2026 Buddhimal Chamod Madagedara. All rights reserved.

//! Reports that something in a folder changed. The caller then lists the folder again.

use std::path::Path;
use std::sync::Arc;

use windows::Win32::Foundation::{CloseHandle, HANDLE, WAIT_OBJECT_0};
use windows::Win32::Storage::FileSystem::{
    FILE_FLAG_OVERLAPPED, FILE_NOTIFY_CHANGE_ATTRIBUTES, FILE_NOTIFY_CHANGE_DIR_NAME,
    FILE_NOTIFY_CHANGE_FILE_NAME, FILE_NOTIFY_CHANGE_LAST_WRITE, FILE_NOTIFY_CHANGE_SIZE,
    ReadDirectoryChangesW,
};
use windows::Win32::System::IO::{CancelIoEx, GetOverlappedResult, OVERLAPPED};
use windows::Win32::System::Threading::{CreateEventW, INFINITE, SetEvent, WaitForMultipleObjects};
use windows::core::PCWSTR;

use crate::listing::{Folder, ListError};

/// Network shares refuse buffers above 64 KB.
const BUFFER_BYTES: usize = 16 * 1024;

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
    pub fn new(path: &Path, changed: impl Fn() + Send + 'static) -> Result<Self, ListError> {
        let folder = Folder::open(path, FILE_FLAG_OVERLAPPED)?;
        let stop = Arc::new(Event::new(true)?);
        let ready = Event::new(false)?;
        let thread_stop = stop.clone();
        std::thread::spawn(move || run(folder, &thread_stop, &ready, changed));
        Ok(Self { stop })
    }
}

impl Drop for Watcher {
    fn drop(&mut self) {
        // SAFETY: the event is open.
        let _ = unsafe { SetEvent(self.stop.0) };
    }
}

fn run(folder: Folder, stop: &Event, ready: &Event, changed: impl Fn()) {
    let filter = FILE_NOTIFY_CHANGE_FILE_NAME
        | FILE_NOTIFY_CHANGE_DIR_NAME
        | FILE_NOTIFY_CHANGE_ATTRIBUTES
        | FILE_NOTIFY_CHANGE_SIZE
        | FILE_NOTIFY_CHANGE_LAST_WRITE;
    let mut buffer = vec![0u32; BUFFER_BYTES / size_of::<u32>()];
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
                BUFFER_BYTES as u32,
                false,
                filter,
                None,
                Some(&mut request),
                None,
            )
        };
        if started.is_err() {
            changed();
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
        changed();
        if result.is_err() {
            return;
        }
    }
}
