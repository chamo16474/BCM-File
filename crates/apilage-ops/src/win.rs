// Copyright (c) 2026 Buddhimal Chamod Madagedara. MIT License.

//! The few Windows calls that change files. Links are never followed here.

use std::ffi::{OsStr, OsString, c_void};
use std::os::windows::ffi::OsStringExt;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU32, Ordering};
use std::time::Duration;

use apilage_fs::path::verbatim;
use windows::Wdk::Storage::FileSystem::{
    FILE_EA_INFORMATION, FileEaInformation, NtQueryInformationFile,
};
use windows::Win32::Foundation::{
    CloseHandle, ERROR_FILE_NOT_FOUND, ERROR_HANDLE_EOF, ERROR_INVALID_FUNCTION,
    ERROR_INVALID_NAME, ERROR_INVALID_PARAMETER, ERROR_NOT_SUPPORTED, ERROR_PATH_NOT_FOUND,
    GENERIC_READ, GENERIC_WRITE, HANDLE,
};
use windows::Win32::Storage::FileSystem::*;
use windows::Win32::System::IO::{DeviceIoControl, IO_STATUS_BLOCK};
use windows::Win32::System::Ioctl::{FSCTL_GET_REPARSE_POINT, FSCTL_SET_REPARSE_POINT};
use windows::Win32::System::SystemServices::{IO_REPARSE_TAG_MOUNT_POINT, IO_REPARSE_TAG_SYMLINK};
use windows::core::{Error, HSTRING, Result};

use crate::control::Control;

/// Attributes that a copy takes over. Others describe the storage, such as "compressed" or
/// "online only".
pub const COPIED_ATTRIBUTES: u32 = FILE_ATTRIBUTE_READONLY.0
    | FILE_ATTRIBUTE_HIDDEN.0
    | FILE_ATTRIBUTE_SYSTEM.0
    | FILE_ATTRIBUTE_ARCHIVE.0
    | FILE_ATTRIBUTE_NOT_CONTENT_INDEXED.0;

fn long(path: &Path) -> Result<HSTRING> {
    verbatim(path).ok_or_else(|| Error::from_hresult(ERROR_INVALID_NAME.to_hresult()))
}

/// Tells whether an item is still the same one, with the same content.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Identity {
    /// Volume and file number. `None` where the file system has none.
    id: Option<FILE_ID_INFO>,
    pub size: u64,
    pub modified: i64,
}

impl Identity {
    pub fn volume(&self) -> Option<u64> {
        self.id.map(|id| id.VolumeSerialNumber)
    }

    /// True for the same item, even through another name or a hard link.
    pub fn is_same_item(&self, other: &Self) -> bool {
        self.id.is_some() && self.id == other.id
    }
}

/// An open file, folder or link. While it is open, nobody can delete, rename or replace it.
pub struct Item {
    handle: HANDLE,
    pub attributes: u32,
    /// A symlink, junction or mount point. OneDrive files are not links.
    pub link: bool,
    pub identity: Identity,
    /// The number of names (hard links) that the content has.
    pub links: u32,
    times: FILE_BASIC_INFO,
}

// SAFETY: a file handle may be used and closed on any thread, and nothing here changes the
// position in the file.
unsafe impl Send for Item {}
// SAFETY: as above. All methods only query through the handle.
unsafe impl Sync for Item {}

impl Drop for Item {
    fn drop(&mut self) {
        // SAFETY: the handle is open and closed only here.
        let _ = unsafe { CloseHandle(self.handle) };
    }
}

impl Item {
    /// Opens the item itself, not what a link points to, with permission to delete it.
    pub fn open(path: &Path) -> Result<Self> {
        Self::open_with(path, DELETE.0 | FILE_READ_ATTRIBUTES.0, FILE_SHARE_READ)
    }

    /// Opens only to read its details. Other programs may do anything with it.
    pub fn look(path: &Path) -> Result<Self> {
        let share = FILE_SHARE_READ | FILE_SHARE_WRITE | FILE_SHARE_DELETE;
        Self::open_with(path, FILE_READ_ATTRIBUTES.0, share)
    }

    fn open_with(path: &Path, access: u32, share: FILE_SHARE_MODE) -> Result<Self> {
        let name = long(path)?;
        // SAFETY: `name` is null-terminated and lives through the call.
        let handle = unsafe {
            CreateFileW(
                &name,
                access,
                share,
                None,
                OPEN_EXISTING,
                // Without the last flag, only looking at an online-only file could
                // download it.
                FILE_FLAG_OPEN_REPARSE_POINT
                    | FILE_FLAG_BACKUP_SEMANTICS
                    | FILE_FLAG_OPEN_NO_RECALL,
                None,
            )
        }?;
        // From here on, `item` closes the handle, also when a query below fails.
        let mut item = Self {
            handle,
            attributes: 0,
            link: false,
            identity: Identity {
                id: None,
                size: 0,
                modified: 0,
            },
            links: 1,
            times: FILE_BASIC_INFO::default(),
        };
        item.times = item.query(FileBasicInfo)?;
        item.attributes = item.times.FileAttributes;
        let standard: FILE_STANDARD_INFO = item.query(FileStandardInfo)?;
        item.links = standard.NumberOfLinks;
        if item.attributes & FILE_ATTRIBUTE_REPARSE_POINT.0 != 0 {
            const NAME_SURROGATE: u32 = 0x2000_0000;
            let tag: FILE_ATTRIBUTE_TAG_INFO = item.query(FileAttributeTagInfo)?;
            item.link = tag.ReparseTag & NAME_SURROGATE != 0;
        }
        item.identity = Identity {
            id: item.query(FileIdInfo).ok(),
            size: u64::try_from(standard.EndOfFile).unwrap_or(0),
            modified: item.times.LastWriteTime,
        };
        Ok(item)
    }

    /// `T` must be the structure that belongs to `class`.
    fn query<T: Default>(&self, class: FILE_INFO_BY_HANDLE_CLASS) -> Result<T> {
        let mut info = T::default();
        // SAFETY: the pointer and size describe `info`, which matches `class`. All these
        // structures consist of integers, so any content is valid.
        unsafe {
            GetFileInformationByHandleEx(
                self.handle,
                class,
                (&raw mut info).cast(),
                size_of::<T>() as u32,
            )
        }?;
        Ok(info)
    }

    /// Whether a file has neither extra data streams nor extended attributes. False if unknown.
    fn is_plain(&self) -> bool {
        // One entry with a short name fits. More of them are an error.
        let mut streams = [0u64; 8];
        // SAFETY: the pointer and size describe the memory, which is aligned for the structure.
        let listed = unsafe {
            GetFileInformationByHandleEx(
                self.handle,
                FileStreamInfo,
                streams.as_mut_ptr().cast(),
                size_of_val(&streams) as u32,
            )
        };
        // SAFETY: Windows has filled it, and any content is valid for these integers.
        let first = unsafe { &*streams.as_ptr().cast::<FILE_STREAM_INFO>() };
        const CONTENT: usize = "::$DATA".len() * size_of::<u16>();
        let one = first.NextEntryOffset == 0 && first.StreamNameLength as usize == CONTENT;
        // <https://learn.microsoft.com/windows-hardware/drivers/ddi/ntifs/nf-ntifs-ntqueryinformationfile>
        let (mut status, mut extended) =
            (IO_STATUS_BLOCK::default(), FILE_EA_INFORMATION::default());
        // SAFETY: the pointers and the size describe the two structures.
        let asked = unsafe {
            NtQueryInformationFile(
                self.handle,
                &mut status,
                (&raw mut extended).cast(),
                size_of::<FILE_EA_INFORMATION>() as u32,
                FileEaInformation,
            )
        };
        listed.is_ok() && one && asked.is_ok() && extended.EaSize == 0
    }

    /// What a copy takes over.
    fn basics(&self) -> FILE_BASIC_INFO {
        let attributes = self.attributes & COPIED_ATTRIBUTES;
        FILE_BASIC_INFO {
            CreationTime: self.times.CreationTime,
            LastAccessTime: self.times.LastAccessTime,
            LastWriteTime: self.times.LastWriteTime,
            ChangeTime: 0,
            // Zero would mean "do not change".
            FileAttributes: if attributes == 0 && !self.is_dir() {
                FILE_ATTRIBUTE_NORMAL.0
            } else {
                attributes
            },
        }
    }

    /// In tenths of microseconds since 1601.
    pub fn created(&self) -> i64 {
        self.times.CreationTime
    }

    pub fn is_dir(&self) -> bool {
        self.attributes & FILE_ATTRIBUTE_DIRECTORY.0 != 0
    }

    /// Deletes exactly this item. A folder must be empty.
    pub fn delete(self) -> Result<()> {
        let info = FILE_DISPOSITION_INFO_EX {
            Flags: FILE_DISPOSITION_INFO_EX_FLAGS(
                FILE_DISPOSITION_FLAG_DELETE.0
                    | FILE_DISPOSITION_FLAG_POSIX_SEMANTICS.0
                    | FILE_DISPOSITION_FLAG_IGNORE_READONLY_ATTRIBUTE.0,
            ),
        };
        let result = set(self.handle, FileDispositionInfoEx, &info);
        let unsupported = [
            ERROR_INVALID_PARAMETER,
            ERROR_NOT_SUPPORTED,
            ERROR_INVALID_FUNCTION,
        ];
        match result {
            Err(error) if unsupported.iter().any(|e| e.to_hresult() == error.code()) => {
                // FAT and some network drives know only the older request.
                let info = FILE_DISPOSITION_INFO { DeleteFile: true };
                set(self.handle, FileDispositionInfo, &info)
            }
            result => result,
        }
    }
}

fn set<T>(handle: HANDLE, class: FILE_INFO_BY_HANDLE_CLASS, info: &T) -> Result<()> {
    // SAFETY: the pointer and size describe `info`, which callers match to `class`.
    unsafe {
        SetFileInformationByHandle(
            handle,
            class,
            std::ptr::from_ref(info).cast(),
            size_of::<T>() as u32,
        )
    }
}

/// True also for a link that points nowhere, and if Windows cannot tell.
pub fn exists(path: &Path) -> bool {
    match Item::look(path) {
        Ok(_) => true,
        Err(error) => ![ERROR_FILE_NOT_FOUND, ERROR_PATH_NOT_FOUND]
            .iter()
            .any(|e| e.to_hresult() == error.code()),
    }
}

/// The drive and file number as text. They stay the same when an item is renamed or moved on
/// its drive. `None` where the file system has no lasting numbers.
pub fn id_text(path: &Path) -> Option<String> {
    let id = Item::look(path).ok()?.identity.id?;
    let file = u128::from_le_bytes(id.FileId.Identifier);
    (file != 0).then(|| format!("{:x}:{file:x}", id.VolumeSerialNumber))
}

/// Finds where the item with this number is now. `old` is on the drive to look at.
pub fn find_id(old: &Path, id: &str) -> Option<std::path::PathBuf> {
    let (volume, file) = id.split_once(':')?;
    let volume = u64::from_str_radix(volume, 16).ok()?;
    let file = u128::from_str_radix(file, 16).ok()?;
    let root = Item::look(old.ancestors().last()?).ok()?;
    // The letter can belong to another drive now.
    if root.identity.volume() != Some(volume) {
        return None;
    }
    let wanted = FILE_ID_DESCRIPTOR {
        dwSize: size_of::<FILE_ID_DESCRIPTOR>() as u32,
        Type: ExtendedFileIdType,
        Anonymous: FILE_ID_DESCRIPTOR_0 {
            ExtendedFileId: FILE_ID_128 {
                Identifier: file.to_le_bytes(),
            },
        },
    };
    let share = FILE_SHARE_READ | FILE_SHARE_WRITE | FILE_SHARE_DELETE;
    let flags =
        FILE_FLAG_BACKUP_SEMANTICS | FILE_FLAG_OPEN_REPARSE_POINT | FILE_FLAG_OPEN_NO_RECALL;
    let mut name = vec![0; 32 * 1024];
    // SAFETY: the drive's handle is open, and the descriptor and buffer are valid for the
    // calls. The new handle is closed once.
    let length = unsafe {
        let access = FILE_READ_ATTRIBUTES.0;
        let found = OpenFileById(root.handle, &wanted, access, share, None, flags).ok()?;
        let length = GetFinalPathNameByHandleW(found, &mut name, FILE_NAME_NORMALIZED);
        let _ = CloseHandle(found);
        length as usize
    };
    let path = OsString::from_wide(name.get(..length).filter(|name| !name.is_empty())?);
    let text = path.to_str()?;
    let path = std::path::PathBuf::from(text.strip_prefix(r"\\?\")?);
    // The Recycle Bin is not a place that the user moved it to.
    let in_bin = path
        .components()
        .any(|part| part.as_os_str().eq_ignore_ascii_case("$Recycle.Bin"));
    (!in_bin).then_some(path)
}

/// True only if the item is missing while its drive is there.
pub fn is_gone(path: &Path) -> bool {
    !exists(path)
        && path
            .ancestors()
            .last()
            .is_some_and(|root| Item::look(root).is_ok())
}

/// Renames or moves on the same drive. Fails if the target exists, or is on another drive.
pub fn rename(from: &Path, to: &Path) -> Result<()> {
    rename_with(from, to, MOVEFILE_WRITE_THROUGH)
}

/// The same, but Windows writes it to the disk when it likes. Only for new copies, whose
/// originals stay.
pub fn rename_soon(from: &Path, to: &Path) -> Result<()> {
    rename_with(from, to, MOVE_FILE_FLAGS(0))
}

fn rename_with(from: &Path, to: &Path, how: MOVE_FILE_FLAGS) -> Result<()> {
    let (from, to) = (long(from)?, long(to)?);
    // SAFETY: both names are null-terminated and live through the call.
    unsafe { MoveFileExW(&from, &to, how) }
}

/// Puts `new` in the place of `old`, which keeps its permissions and other attributes. After
/// an error, the content of `old` still exists: under its own name, or under the name that the
/// error tells.
pub fn replace(old: &Path, new: &Path) -> Result<()> {
    // Without a backup, Windows can fail after the old file is gone and before the new one has
    // its name.
    let backup = backup_name(old);
    let (from, to, kept) = (long(new)?, long(old)?, long(&backup)?);
    // SAFETY: all names are null-terminated and live through the call.
    let replaced = unsafe { ReplaceFileW(&to, &from, &kept, REPLACE_FILE_FLAGS(0), None, None) };
    if let Err(error) = replaced {
        return Err(put_back(old, &backup, error));
    }
    // A virus scanner may hold it for a moment.
    let removed = patiently(|| Item::open(&backup).and_then(Item::delete));
    removed.map_err(|error| {
        let text = format!(
            "the new version is in place, but the old one remains as {}: {}",
            backup.display(),
            error.message()
        );
        Error::new(error.code(), text)
    })
}

fn backup_name(old: &Path) -> PathBuf {
    static NUMBER: AtomicU32 = AtomicU32::new(0);
    let time = std::time::UNIX_EPOCH.elapsed().unwrap_or_default();
    let number = NUMBER.fetch_add(1, Ordering::Relaxed);
    let process = std::process::id();
    old.with_file_name(format!(
        ".apilage-b{:x}-{process:x}-{number:x}.old",
        time.as_nanos()
    ))
}

/// Gives the old file its name again if a failed `replace` has taken it. Returns the error to
/// report.
fn put_back(old: &Path, backup: &Path, error: Error) -> Error {
    if exists(old) || !exists(backup) {
        return error;
    }
    match patiently(|| rename(backup, old)) {
        Ok(()) => error,
        Err(second) => Error::new(
            error.code(),
            format!(
                "{}. The old file is now named {}: {}",
                error.message(),
                backup.display(),
                second.message()
            ),
        ),
    }
}

/// Tries again for two seconds.
fn patiently(mut action: impl FnMut() -> Result<()>) -> Result<()> {
    for _ in 0..20 {
        if action().is_ok() {
            return Ok(());
        }
        std::thread::sleep(Duration::from_millis(100));
    }
    action()
}

pub fn create_folder(path: &Path) -> Result<()> {
    let name = long(path)?;
    // SAFETY: the name is null-terminated and lives through the call.
    unsafe { CreateDirectoryW(&name, None) }
}

/// Creates an empty file. Fails if the name exists.
pub fn create_file(path: &Path) -> Result<()> {
    let name = long(path)?;
    // SAFETY: the name is null-terminated and lives through the call.
    let handle = unsafe {
        CreateFileW(
            &name,
            GENERIC_WRITE.0,
            FILE_SHARE_READ,
            None,
            CREATE_NEW,
            FILE_ATTRIBUTE_NORMAL,
            None,
        )
    }?;
    // SAFETY: opened above and closed once.
    unsafe { CloseHandle(handle) }
}

/// Copies one file with its streams. Fails if the target exists. A link is not followed.
pub fn copy(from: &Path, to: &Path, control: &Control) -> Result<()> {
    struct Context<'a> {
        control: &'a Control,
        seen: u64,
    }

    unsafe extern "system" fn progress(
        message: *const COPYFILE2_MESSAGE,
        context: *const c_void,
    ) -> COPYFILE2_MESSAGE_ACTION {
        // SAFETY: Windows passes a valid message, and the context given below. It is used by
        // no one else during the copy, and Windows reports progress one call at a time.
        let (message, context) = unsafe { (&*message, &mut *context.cast_mut().cast::<Context>()) };
        let mut bytes = 0;
        if message.Type == COPYFILE2_CALLBACK_CHUNK_FINISHED {
            // SAFETY: this is the member that belongs to the message type.
            let total = unsafe { message.Info.ChunkFinished.uliTotalBytesTransferred };
            bytes = total.saturating_sub(context.seen);
            context.seen = total;
        }
        if context.control.advance(bytes) {
            COPYFILE2_PROGRESS_CONTINUE
        } else {
            COPYFILE2_PROGRESS_CANCEL
        }
    }

    let (from, to) = (long(from)?, long(to)?);
    let mut context = Context { control, seen: 0 };
    let parameters = COPYFILE2_EXTENDED_PARAMETERS {
        dwSize: size_of::<COPYFILE2_EXTENDED_PARAMETERS>() as u32,
        dwCopyFlags: COPY_FILE_FAIL_IF_EXISTS | COPY_FILE_COPY_SYMLINK,
        pfCancel: std::ptr::null_mut(),
        pProgressRoutine: Some(progress),
        pvCallbackContext: (&raw mut context).cast(),
    };
    // SAFETY: the names, parameters and context live through the call.
    unsafe { CopyFile2(&from, &to, Some(&parameters)) }
}

/// Sets the OneDrive marks: "pinned" for always kept, "unpinned" for online only.
pub fn set_pinned(path: &Path, pinned: bool) -> Result<()> {
    let marks = FILE_ATTRIBUTE_PINNED.0 | FILE_ATTRIBUTE_UNPINNED.0;
    let mark = if pinned {
        FILE_ATTRIBUTE_PINNED.0
    } else {
        FILE_ATTRIBUTE_UNPINNED.0
    };
    // Windows accepts these here, and ignores all others that only it can change.
    let kept = COPIED_ATTRIBUTES | FILE_ATTRIBUTE_NO_SCRUB_DATA.0;
    let attributes = Item::look(path)?.attributes & !marks & kept;
    set_attributes(path, attributes | mark)
}

pub fn set_attributes(path: &Path, attributes: u32) -> Result<()> {
    // SAFETY: the name is null-terminated and lives through the call.
    unsafe { SetFileAttributesW(&long(path)?, FILE_FLAGS_AND_ATTRIBUTES(attributes)) }
}

/// Creates a link that points to the same place as `from`. Fails if `to` exists.
pub fn copy_link(from: &Path, to: &Path, folder: bool) -> Result<()> {
    // The documented most that a reparse point can hold, and its header.
    const MOST: usize = 16 * 1024;
    const HEADER: usize = 8;
    let open = |path: &Path, access: u32| {
        let name = long(path)?;
        // SAFETY: the name is null-terminated and lives through the call.
        unsafe {
            CreateFileW(
                &name,
                access,
                FILE_SHARE_READ,
                None,
                OPEN_EXISTING,
                FILE_FLAG_OPEN_REPARSE_POINT | FILE_FLAG_BACKUP_SEMANTICS,
                None,
            )
        }
    };
    let mut data = vec![0u8; MOST];
    let mut length = 0;
    let source = open(from, FILE_READ_ATTRIBUTES.0)?;
    // SAFETY: the handle is open, and the buffer has the given size. Closed once.
    let read = unsafe {
        let result = DeviceIoControl(
            source,
            FSCTL_GET_REPARSE_POINT,
            None,
            0,
            Some(data.as_mut_ptr().cast()),
            data.len() as u32,
            Some(&mut length),
            None,
        );
        let _ = CloseHandle(source);
        result
    };
    read?;
    let tag = u32::from_le_bytes([data[0], data[1], data[2], data[3]]);
    if (length as usize) < HEADER
        || ![IO_REPARSE_TAG_SYMLINK, IO_REPARSE_TAG_MOUNT_POINT].contains(&tag)
    {
        return Err(ERROR_NOT_SUPPORTED.into());
    }
    if folder {
        create_folder(to)?;
    } else {
        create_file(to)?;
    }
    let result = open(to, GENERIC_WRITE.0).and_then(|target| {
        // SAFETY: the handle is open, and the buffer holds `length` bytes. Closed once.
        unsafe {
            let result = DeviceIoControl(
                target,
                FSCTL_SET_REPARSE_POINT,
                Some(data.as_ptr().cast()),
                length,
                None,
                0,
                None,
                None,
            );
            let _ = CloseHandle(target);
            result
        }
    });
    if result.is_err() {
        // Empty, and made a moment ago.
        let _ = Item::open(to).and_then(Item::delete);
    }
    result
}

/// Gives a new file the times and attributes of `source`, makes sure that it is complete, and
/// gives it its final name, all through one handle. Every step alone would open it again, which a
/// server answers one after the other. Returns whether it has its name: `false` if the name is
/// taken, or if this place wants the name to be given in another way.
/// <https://learn.microsoft.com/windows/win32/api/winbase/ns-winbase-file_rename_info>
pub fn finish_and_name(part: &Path, source: &Item, target: &Path) -> Result<bool> {
    let copy = Item::open_with(
        part,
        DELETE.0 | FILE_READ_ATTRIBUTES.0 | FILE_WRITE_ATTRIBUTES.0,
        FILE_SHARE_READ,
    )?;
    if copy.identity.size != source.identity.size {
        return Err(Error::new(
            ERROR_HANDLE_EOF.to_hresult(),
            "the file changed while it was copied",
        ));
    }
    set(copy.handle, FileBasicInfo, &source.basics())?;
    give_name(copy.handle, target)
}

/// Returns false if the name is taken, or if this place wants it to be given in another way.
fn give_name(file: HANDLE, target: &Path) -> Result<bool> {
    let name = long(target)?;
    // The structure ends with the first letter of the name. The buffer is aligned for it.
    let start = std::mem::offset_of!(FILE_RENAME_INFO, FileName);
    let bytes = start + (name.len() + 1) * size_of::<u16>();
    let mut buffer = vec![0u64; bytes.div_ceil(size_of::<u64>())];
    let info = buffer.as_mut_ptr().cast::<FILE_RENAME_INFO>();
    // SAFETY: the buffer is zero, so nothing is replaced, and it is long enough for the name and
    // the zero behind it. The handle is open.
    let named = unsafe {
        (*info).FileNameLength = (name.len() * size_of::<u16>()) as u32;
        let place = info.cast::<u8>().add(start).cast::<u16>();
        std::ptr::copy_nonoverlapping(name.as_ptr(), place, name.len());
        SetFileInformationByHandle(file, FileRenameInfo, info.cast(), bytes as u32)
    };
    Ok(named.is_ok())
}

/// How `copy_small` makes sure that a server has everything before the file gets its name.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Care {
    /// Nothing more. For the drives of this computer.
    Usual,
    /// Windows waits for the answer of the server to every write.
    Through,
    /// The file is closed, and opened again to look at its size.
    Again,
}

/// Copies a small file with as few steps as possible: a server answers them one after the other.
/// Returns whether the copy has its final name, or `None` if `copy` has to do it, because the
/// file has more than its content, somebody writes to it, or the place refuses to begin like
/// this. Then nothing was created. `before` runs just before the name is given.
pub fn copy_small(
    from: &Path,
    source: &Item,
    part: &Path,
    target: &Path,
    care: Care,
    before: impl FnOnce(),
) -> Result<Option<bool>> {
    let Some(content) = plain_content(from, source) else {
        return Ok(None);
    };
    let through = match care {
        Care::Through => FILE_FLAG_WRITE_THROUGH,
        _ => FILE_FLAGS_AND_ATTRIBUTES(0),
    };
    let name = long(part)?;
    // SAFETY: the name is null-terminated and lives through the call.
    let created = unsafe {
        CreateFileW(
            &name,
            GENERIC_WRITE.0 | DELETE.0,
            FILE_SHARE_READ,
            None,
            CREATE_NEW,
            FILE_ATTRIBUTE_NORMAL | through,
            None,
        )
    };
    let Ok(copy) = created.map(Handle) else {
        return Ok(None);
    };
    let mut rest = content.as_slice();
    while !rest.is_empty() {
        let mut written = 0;
        // SAFETY: the handle is open, and the memory lives through the call.
        unsafe { WriteFile(copy.0, Some(rest), Some(&mut written), None) }?;
        if written == 0 {
            return Err(Error::from_hresult(ERROR_HANDLE_EOF.to_hresult()));
        }
        rest = &rest[written as usize..];
    }
    if care == Care::Again {
        drop(copy);
        before();
        return finish_and_name(part, source, target).map(Some);
    }
    set(copy.0, FileBasicInfo, &source.basics())?;
    before();
    give_name(copy.0, target).map(Some)
}

struct Handle(HANDLE);

impl Drop for Handle {
    fn drop(&mut self) {
        // SAFETY: the handle is open and closed only here.
        let _ = unsafe { CloseHandle(self.0) };
    }
}

/// Everything that is in the file, if that is all it has, and if it is still what `source` says.
/// Nobody can write to it meanwhile.
fn plain_content(from: &Path, source: &Item) -> Option<Vec<u8>> {
    // Encrypted files need the help of Windows, and online-only ones a download.
    const SPECIAL: u32 = FILE_ATTRIBUTE_ENCRYPTED.0
        | FILE_ATTRIBUTE_SPARSE_FILE.0
        | FILE_ATTRIBUTE_REPARSE_POINT.0
        | FILE_ATTRIBUTE_OFFLINE.0
        | FILE_ATTRIBUTE_RECALL_ON_OPEN.0
        | FILE_ATTRIBUTE_RECALL_ON_DATA_ACCESS.0;
    if source.attributes & SPECIAL != 0 {
        return None;
    }
    let share = FILE_SHARE_READ | FILE_SHARE_DELETE;
    let file = Item::open_with(from, GENERIC_READ.0, share).ok()?;
    if file.identity != source.identity || !file.is_plain() {
        return None;
    }
    let mut content = vec![0; usize::try_from(file.identity.size).ok()?];
    let mut filled = 0;
    while filled < content.len() {
        let mut read = 0;
        let rest = &mut content[filled..];
        // SAFETY: the handle is open, and the memory lives through the call.
        unsafe { ReadFile(file.handle, Some(rest), Some(&mut read), None) }.ok()?;
        if read == 0 {
            return None;
        }
        filled += read as usize;
    }
    Some(content)
}

/// Gives a new file or folder the times and attributes of `source`. With `flush`, a file is
/// also on the disk afterwards.
pub fn finish(path: &Path, source: &Item, flush: bool) -> Result<()> {
    let name = long(path)?;
    let folder = source.is_dir();
    let writes = flush && !folder;
    if writes {
        // A read-only file cannot be opened for writing. The attribute is set again below.
        // SAFETY: the name is null-terminated and lives through the call.
        unsafe { SetFileAttributesW(&name, FILE_ATTRIBUTE_NORMAL) }?;
    }
    // Without the right to write, virus scanners do not read the file again.
    let access = if writes {
        GENERIC_WRITE.0
    } else {
        FILE_WRITE_ATTRIBUTES.0
    };
    // SAFETY: the name is null-terminated and lives through the call.
    let handle = unsafe {
        CreateFileW(
            &name,
            access,
            FILE_SHARE_READ,
            None,
            OPEN_EXISTING,
            FILE_FLAG_OPEN_REPARSE_POINT | FILE_FLAG_BACKUP_SEMANTICS,
            None,
        )
    }?;
    let mut result = set(handle, FileBasicInfo, &source.basics());
    if result.is_ok() && writes {
        // SAFETY: the handle is open for writing.
        result = unsafe { FlushFileBuffers(handle) };
    }
    // SAFETY: opened above and closed once.
    let _ = unsafe { CloseHandle(handle) };
    result
}

/// The path of a stream, whose name is written as `streams` gives it.
pub fn stream_path(path: &Path, stream: &OsStr) -> PathBuf {
    let mut whole = path.as_os_str().to_owned();
    whole.push(stream);
    whole.into()
}

/// The names and sizes of the extra data streams, sorted. Empty for most files.
pub fn streams(path: &Path) -> Result<Vec<(OsString, i64)>> {
    let name = long(path)?;
    let mut data = WIN32_FIND_STREAM_DATA::default();
    // SAFETY: `data` is the structure for this information level.
    let found =
        unsafe { FindFirstStreamW(&name, FindStreamInfoStandard, (&raw mut data).cast(), None) };
    let search = match found {
        Ok(search) => search,
        // A folder without streams, or a drive that has none.
        Err(error)
            if [
                ERROR_HANDLE_EOF,
                ERROR_INVALID_PARAMETER,
                ERROR_NOT_SUPPORTED,
            ]
            .iter()
            .any(|e| e.to_hresult() == error.code()) =>
        {
            return Ok(Vec::new());
        }
        Err(error) => return Err(error),
    };
    let mut streams = Vec::new();
    loop {
        let units = &data.cStreamName;
        let length = units.iter().position(|u| *u == 0).unwrap_or(units.len());
        let name = OsString::from_wide(&units[..length]);
        if name != "::$DATA" {
            streams.push((name, data.StreamSize));
        }
        // SAFETY: the search is open, and `data` is valid.
        if unsafe { FindNextStreamW(search, (&raw mut data).cast()) }.is_err() {
            break;
        }
    }
    // SAFETY: opened above and closed once.
    let _ = unsafe { FindClose(search) };
    streams.sort();
    Ok(streams)
}

#[cfg(test)]
mod tests {
    use std::fs;
    use std::os::windows::fs::OpenOptionsExt;

    use super::*;

    #[test]
    fn a_replaced_file_leaves_nothing_behind_and_a_failure_changes_nothing() {
        let folder = tempfile::tempdir().unwrap();
        let (old, new) = (folder.path().join("x.txt"), folder.path().join("new.part"));
        fs::write(&old, "old").unwrap();
        fs::write(&new, "new").unwrap();
        // Like a virus scanner that reads the new file.
        let mut scanner = fs::OpenOptions::new();
        let scanner = scanner.read(true).share_mode(FILE_SHARE_READ.0);
        let scanner = scanner.open(&new).unwrap();
        assert!(replace(&old, &new).is_err());
        assert_eq!(fs::read_to_string(&old).unwrap(), "old");
        drop(scanner);
        assert_eq!(fs::read_dir(folder.path()).unwrap().count(), 2);
        replace(&old, &new).unwrap();
        assert_eq!(fs::read_to_string(&old).unwrap(), "new");
        assert_eq!(fs::read_dir(folder.path()).unwrap().count(), 1);
    }

    #[test]
    fn a_copy_is_finished_and_named_in_one_go() {
        let folder = tempfile::tempdir().unwrap();
        // Longer than older calls allow.
        let deep = folder.path().join("d".repeat(200)).join("e".repeat(200));
        fs::create_dir_all(long_path(&deep)).unwrap();
        let source = folder.path().join("x.txt");
        fs::write(&source, "text").unwrap();
        let mut permissions = fs::metadata(&source).unwrap().permissions();
        permissions.set_readonly(true);
        fs::set_permissions(&source, permissions).unwrap();
        let item = Item::look(&source).unwrap();
        let part = long_path(&deep.join("x.part"));
        let target = long_path(&deep.join("අ x.txt"));

        fs::write(&part, "text").unwrap();
        assert!(finish_and_name(&part, &item, &target).unwrap());
        assert!(!part.exists());
        assert_eq!(fs::read_to_string(&target).unwrap(), "text");
        let copy = Item::look(&target).unwrap();
        assert_eq!(copy.times.LastWriteTime, item.times.LastWriteTime);
        assert_eq!(copy.created(), item.created());
        assert!(fs::metadata(&target).unwrap().permissions().readonly());

        // A taken name stays what it was, and the copy stays, too.
        fs::write(&part, "next").unwrap();
        assert!(!finish_and_name(&part, &item, &target).unwrap());
        assert_eq!(fs::read_to_string(&target).unwrap(), "text");
        assert!(part.exists());

        // Half a file never gets the name.
        let other = long_path(&deep.join("other.txt"));
        let half = long_path(&deep.join("half.part"));
        fs::write(&half, "te").unwrap();
        assert!(finish_and_name(&half, &item, &other).is_err());
        assert!(!other.exists());
    }

    #[test]
    fn a_small_copy_is_the_same_and_leaves_special_files_to_windows() {
        let folder = tempfile::tempdir().unwrap();
        let path = |name: &str| folder.path().join(name);
        for (number, care) in [Care::Usual, Care::Through, Care::Again]
            .into_iter()
            .enumerate()
        {
            for (size, name) in [(0, "empty"), (300_000, "full")] {
                let (from, to) = (path(name), path(&format!("{name} {number}")));
                let content: Vec<u8> = (0..size).map(|at| (at % 251) as u8).collect();
                fs::write(&from, &content).unwrap();
                let item = Item::look(&from).unwrap();
                let part = path("x.part");
                let named = copy_small(&from, &item, &part, &to, care, || {
                    assert!(part.exists() && !to.exists());
                });
                assert_eq!(named.unwrap(), Some(true), "{care:?}");
                assert!(!part.exists());
                assert_eq!(fs::read(&to).unwrap(), content);
                let copy = Item::look(&to).unwrap();
                assert_eq!(copy.times.LastWriteTime, item.times.LastWriteTime);
                assert_eq!(copy.created(), item.created());
            }
        }
        // A taken name stays, and so does the copy.
        let (from, part) = (path("full"), path("x.part"));
        let item = Item::look(&from).unwrap();
        fs::write(path("taken"), "old").unwrap();
        let named = copy_small(&from, &item, &part, &path("taken"), Care::Usual, || {});
        assert_eq!(named.unwrap(), Some(false));
        assert_eq!(fs::read_to_string(path("taken")).unwrap(), "old");
        fs::remove_file(&part).unwrap();

        let refused = |item: &Item| {
            let named = copy_small(&from, item, &part, &path("new"), Care::Usual, || {});
            assert_eq!(named.unwrap(), None);
            assert!(!part.exists() && !path("new").exists());
        };
        // It is another file by now, or somebody writes to it, or it has more than its content.
        refused(&Item::look(&path("taken")).unwrap());
        let writer = fs::OpenOptions::new().append(true).open(&from).unwrap();
        refused(&item);
        drop(writer);
        fs::write(path("full:Zone.Identifier"), "extra").unwrap();
        refused(&Item::look(&from).unwrap());
    }

    fn long_path(path: &Path) -> std::path::PathBuf {
        format!(r"\\?\{}", path.display()).into()
    }

    #[test]
    fn a_file_that_lost_its_name_gets_it_back() {
        let folder = tempfile::tempdir().unwrap();
        let old = folder.path().join("x.txt");
        let backup = backup_name(&old);
        fs::write(&backup, "old").unwrap();
        let error = || Error::from_hresult(ERROR_NOT_SUPPORTED.to_hresult());
        assert_eq!(put_back(&old, &backup, error()).code(), error().code());
        assert_eq!(fs::read_to_string(&old).unwrap(), "old");
        assert!(!backup.exists());
        // Something with its name is never replaced.
        fs::write(&backup, "older").unwrap();
        put_back(&old, &backup, error());
        assert_eq!(fs::read_to_string(&old).unwrap(), "old");
        assert!(backup.exists());
    }
}
