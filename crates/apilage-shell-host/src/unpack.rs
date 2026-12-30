// Copyright (c) 2026 Buddhimal Chamod Madagedara. MIT License.

//! Reads archives with the library that Explorer uses, `archiveint.dll`, for formats that have
//! no good Rust reader: RAR, ISO, CAB and others. It is libarchive, whose functions are
//! documented at <https://github.com/libarchive/libarchive/wiki>. Microsoft does not document
//! the file itself, so a missing library or function is reported instead of assumed.
//!
//! Written in C and fed with files from strangers, it stays in this process, which only writes
//! to its output. See [`apilage_archive::host`] for the protocol.

use std::ffi::{CStr, c_char, c_int, c_void};
use std::io::{self, BufWriter, Read, Write};
use std::path::Path;

use apilage_archive::host::{self, Head};

use crate::rar;
use windows::Win32::Foundation::HMODULE;
use windows::Win32::System::LibraryLoader::{
    GetProcAddress, LOAD_LIBRARY_SEARCH_SYSTEM32, LoadLibraryExW,
};
use windows::core::{HSTRING, PCSTR, PCWSTR, s, w};

type Handle = *mut c_void;

const EOF: c_int = 1;
/// Everything below this means that the entry or the archive cannot be used.
const WARN: c_int = -20;

struct Library {
    new: unsafe extern "C" fn() -> Handle,
    formats: unsafe extern "C" fn(Handle) -> c_int,
    filters: unsafe extern "C" fn(Handle) -> c_int,
    open: unsafe extern "C" fn(Handle, *const u16, usize) -> c_int,
    next: unsafe extern "C" fn(Handle, *mut Handle) -> c_int,
    data: unsafe extern "C" fn(Handle, *mut c_void, usize) -> isize,
    error: unsafe extern "C" fn(Handle) -> *const c_char,
    path_wide: unsafe extern "C" fn(Handle) -> *const u16,
    path: unsafe extern "C" fn(Handle) -> *const c_char,
    hard_link: unsafe extern "C" fn(Handle) -> *const u16,
    kind: unsafe extern "C" fn(Handle) -> u16,
    size: unsafe extern "C" fn(Handle) -> i64,
    modified: unsafe extern "C" fn(Handle) -> i64,
    encrypted: unsafe extern "C" fn(Handle) -> c_int,
}

fn find<F: Copy>(module: HMODULE, name: PCSTR) -> io::Result<F> {
    const { assert!(size_of::<F>() == size_of::<usize>()) };
    // SAFETY: the module stays loaded, and the name is null-terminated.
    let found = unsafe { GetProcAddress(module, name) };
    let found = found.ok_or_else(|| io::Error::other("Windows has another archive library"))?;
    // SAFETY: callers name the type that libarchive documents for the function, and it has the
    // size of a pointer.
    Ok(unsafe { std::mem::transmute_copy(&found) })
}

impl Library {
    fn load() -> io::Result<Self> {
        // SAFETY: the name is null-terminated. Only the system folder is searched.
        let module =
            unsafe { LoadLibraryExW(w!("archiveint.dll"), None, LOAD_LIBRARY_SEARCH_SYSTEM32) };
        let module =
            module.map_err(|_| io::Error::other("This Windows version cannot open this format"))?;
        Ok(Self {
            new: find(module, s!("archive_read_new"))?,
            formats: find(module, s!("archive_read_support_format_all"))?,
            filters: find(module, s!("archive_read_support_filter_all"))?,
            open: find(module, s!("archive_read_open_filename_w"))?,
            next: find(module, s!("archive_read_next_header"))?,
            data: find(module, s!("archive_read_data"))?,
            error: find(module, s!("archive_error_string"))?,
            path_wide: find(module, s!("archive_entry_pathname_w"))?,
            path: find(module, s!("archive_entry_pathname"))?,
            hard_link: find(module, s!("archive_entry_hardlink_w"))?,
            kind: find(module, s!("archive_entry_filetype"))?,
            size: find(module, s!("archive_entry_size"))?,
            modified: find(module, s!("archive_entry_mtime"))?,
            encrypted: find(module, s!("archive_entry_is_encrypted"))?,
        })
    }

    fn message(&self, archive: Handle) -> String {
        // SAFETY: the archive is open. The text is null-terminated and copied at once.
        unsafe {
            let text = (self.error)(archive);
            if text.is_null() {
                return "unknown reason".to_owned();
            }
            CStr::from_ptr(text).to_string_lossy().into_owned()
        }
    }

    fn head(&self, entry: Handle) -> Head {
        // SAFETY: the entry stays valid until the next header is read. Both texts are
        // null-terminated and copied at once.
        unsafe {
            let wide = (self.path_wide)(entry);
            let path = if wide.is_null() {
                let narrow = (self.path)(entry);
                let bytes = if narrow.is_null() {
                    c""
                } else {
                    CStr::from_ptr(narrow)
                };
                bytes.to_string_lossy().into_owned()
            } else {
                String::from_utf16_lossy(PCWSTR(wide).as_wide())
            };
            Head {
                path,
                kind: (self.kind)(entry),
                link: !(self.hard_link)(entry).is_null(),
                size: u64::try_from((self.size)(entry)).unwrap_or(0),
                modified: (self.modified)(entry),
                encrypted: (self.encrypted)(entry) > 0,
            }
        }
    }
}

/// Sends every entry to the output. The other side answers for each whether it wants the data.
pub fn run(path: &Path, has_password: bool) -> io::Result<()> {
    let mut answers = io::stdin();
    if has_password {
        let order = host::read_order(&mut answers)?;
        // The library of Windows cannot decrypt RAR.
        if !order.password.is_empty() && host::is_rar(&mut std::fs::File::open(path)?) {
            return rar::run(path, &order.password, order.only_names);
        }
    }
    let mut out = BufWriter::with_capacity(256 * 1024, io::stdout().lock());
    let result = entries(path, &mut out, &mut answers);
    if let Err(error) = result {
        host::write_end(&mut out, Some(&error.to_string()))?;
    } else {
        host::write_end(&mut out, None)?;
    }
    out.flush()
}

fn entries(path: &Path, out: &mut impl Write, answers: &mut impl Read) -> io::Result<()> {
    let library = Library::load()?;
    let name = HSTRING::from(path);
    // SAFETY: called as libarchive documents it, from one thread only. The archive is not freed,
    // because this process ends right after.
    let archive = unsafe {
        let archive = (library.new)();
        if archive.is_null() {
            return Err(io::Error::other("not enough memory"));
        }
        (library.formats)(archive);
        (library.filters)(archive);
        if (library.open)(archive, name.as_ptr(), 256 * 1024) < WARN {
            return Err(io::Error::other(library.message(archive)));
        }
        archive
    };
    let mut buffer = vec![0_u8; 256 * 1024];
    loop {
        let mut entry = std::ptr::null_mut();
        // SAFETY: the archive is open, and `entry` is a valid out pointer.
        match unsafe { (library.next)(archive, &mut entry) } {
            EOF => return Ok(()),
            code if code < WARN => return Err(io::Error::other(library.message(archive))),
            _ => {}
        }
        host::write_head(out, &library.head(entry))?;
        out.flush()?;
        let mut wanted = [0];
        answers.read_exact(&mut wanted)?;
        if wanted == [0] {
            continue;
        }
        loop {
            // SAFETY: the buffer is valid for its whole length.
            let read = unsafe { (library.data)(archive, buffer.as_mut_ptr().cast(), buffer.len()) };
            match usize::try_from(read) {
                Ok(0) => break host::write_data(out, Ok(&[]))?,
                Ok(read) => host::write_data(out, Ok(&buffer[..read]))?,
                Err(_) => break host::write_data(out, Err(&library.message(archive)))?,
            }
        }
    }
}
