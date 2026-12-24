// Copyright (c) 2026 Buddhimal Chamod Madagedara. All rights reserved.

//! Overwrites files before deleting them. Whether the old content is really gone depends on
//! the drive, and `Medium` says honestly how much that is worth.

use std::fs::{self, OpenOptions};
use std::io::{Seek as _, Write as _};
use std::os::windows::fs::OpenOptionsExt as _;
use std::path::{Path, PathBuf};

use bcm_ops::win::{self, Item};
use windows::Win32::Foundation::CloseHandle;
use windows::Win32::Security::Cryptography::{BCRYPT_USE_SYSTEM_PREFERRED_RNG, BCryptGenRandom};
use windows::Win32::Storage::FileSystem::{
    CreateFileW, FILE_ATTRIBUTE_COMPRESSED, FILE_ATTRIBUTE_NORMAL, FILE_ATTRIBUTE_OFFLINE,
    FILE_ATTRIBUTE_RECALL_ON_DATA_ACCESS, FILE_ATTRIBUTE_SPARSE_FILE, FILE_FLAG_OPEN_REPARSE_POINT,
    FILE_FLAG_WRITE_THROUGH, FILE_FLAGS_AND_ATTRIBUTES, FILE_SHARE_READ, FILE_SHARE_WRITE,
    GetDriveTypeW, OPEN_EXISTING,
};
use windows::Win32::System::IO::DeviceIoControl;
use windows::Win32::System::Ioctl::{
    DEVICE_SEEK_PENALTY_DESCRIPTOR, IOCTL_STORAGE_QUERY_PROPERTY, PropertyStandardQuery,
    STORAGE_PROPERTY_QUERY, StorageDeviceSeekPenaltyProperty,
};
use windows::core::HSTRING;

use crate::pack::{display, long, stream_path};
use crate::{Control, Error, Result};

const BLOCK: usize = 1 << 20;

#[derive(Debug, Default)]
pub struct Shredded {
    pub files: u64,
    pub cancelled: bool,
    /// Items that stay, or were deleted without overwriting, each with the reason.
    pub problems: Vec<String>,
}

/// What a file is stored on.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Medium {
    /// A drive with spinning disks, where overwriting reaches the old content.
    Disk,
    Ssd,
    /// USB sticks and memory cards.
    Flash,
    Network,
    Unknown,
}

impl Medium {
    /// What the user should know before shredding.
    pub fn note(self) -> &'static str {
        match self {
            Self::Disk => {
                "The content is overwritten. Backups, earlier versions and copies made by other \
                 programs are not touched."
            }
            Self::Ssd => {
                "Best effort: this is an SSD, which writes new data to other cells. Parts of the \
                 old content can stay in the drive. Only encryption from the start prevents that."
            }
            Self::Flash => {
                "Best effort: USB sticks and memory cards write new data to other cells, so parts \
                 of the old content can stay."
            }
            Self::Network => {
                "Best effort: the server decides where data is written, and it may keep backups or \
                 earlier versions."
            }
            Self::Unknown => {
                "Best effort: Windows does not say what kind of drive this is, so parts of the old \
                 content can stay."
            }
        }
    }
}

/// Finds out what a path is stored on. This can wait for a slow drive.
pub fn medium(path: &Path) -> Medium {
    let Some(std::path::Component::Prefix(prefix)) = path.components().next() else {
        return Medium::Unknown;
    };
    let letter = match prefix.kind() {
        std::path::Prefix::Disk(letter) | std::path::Prefix::VerbatimDisk(letter) => letter,
        std::path::Prefix::UNC(..) | std::path::Prefix::VerbatimUNC(..) => return Medium::Network,
        _ => return Medium::Unknown,
    };
    let root = HSTRING::from(format!("{}:\\", letter as char));
    // The numbers are documented at GetDriveTypeW.
    // SAFETY: the name lives through the call.
    match unsafe { GetDriveTypeW(&root) } {
        2 => return Medium::Flash,
        4 => return Medium::Network,
        3 => {}
        _ => return Medium::Unknown,
    }
    match has_seek_penalty(letter) {
        Some(true) => Medium::Disk,
        Some(false) => Medium::Ssd,
        None => Medium::Unknown,
    }
}

fn has_seek_penalty(letter: u8) -> Option<bool> {
    let name = HSTRING::from(format!(r"\\.\{}:", letter as char));
    // No access rights are asked for, so this works without administrator rights.
    // SAFETY: the name lives through the call.
    let volume = unsafe {
        CreateFileW(
            &name,
            0,
            FILE_SHARE_READ | FILE_SHARE_WRITE,
            None,
            OPEN_EXISTING,
            FILE_FLAGS_AND_ATTRIBUTES(0),
            None,
        )
    }
    .ok()?;
    let query = STORAGE_PROPERTY_QUERY {
        PropertyId: StorageDeviceSeekPenaltyProperty,
        QueryType: PropertyStandardQuery,
        AdditionalParameters: [0],
    };
    let mut answer = DEVICE_SEEK_PENALTY_DESCRIPTOR::default();
    let mut length = 0;
    // SAFETY: the pointers and sizes describe `query` and `answer`, and the handle is open.
    // It is closed once.
    let result = unsafe {
        let result = DeviceIoControl(
            volume,
            IOCTL_STORAGE_QUERY_PROPERTY,
            Some((&raw const query).cast()),
            size_of_val(&query) as u32,
            Some((&raw mut answer).cast()),
            size_of_val(&answer) as u32,
            Some(&mut length),
            None,
        );
        let _ = CloseHandle(volume);
        result
    };
    result.ok()?;
    (length as usize >= size_of_val(&answer)).then_some(answer.IncursSeekPenalty)
}

/// Says why an item may never be shredded, for example a drive or a folder of Windows.
pub fn refuse(path: &Path) -> Option<String> {
    let folder = |name| std::env::var_os(name).map(PathBuf::from);
    let lower = |path: &Path| PathBuf::from(display(path).to_lowercase());
    let own = lower(path);
    if path.parent().is_none() {
        return Some("a whole drive is not shredded".into());
    }
    let system = [
        "SystemRoot",
        "ProgramFiles",
        "ProgramFiles(x86)",
        "ProgramData",
    ];
    for system in system.into_iter().filter_map(folder) {
        let system = lower(&system);
        if own.starts_with(&system) || system.starts_with(&own) {
            return Some("this belongs to Windows or to a program".into());
        }
    }
    let home = folder("USERPROFILE").is_some_and(|home| lower(&home).starts_with(&own));
    home.then(|| "this holds your whole user folder".into())
}

/// Overwrites and deletes files, and folders with everything in them. Links are removed, but
/// what they point to is never touched.
pub fn shred(paths: &[PathBuf], control: &Control) -> Shredded {
    let mut done = Shredded::default();
    for path in paths {
        if let Some(why) = refuse(path) {
            done.problems.push(format!("{}: {why}", display(path)));
            continue;
        }
        let result = long(path).and_then(|path| tree(&path, &mut done, control));
        match result {
            Ok(()) => {}
            Err(Error::Cancelled) => {
                done.cancelled = true;
                break;
            }
            Err(error) => done.problems.push(format!("{}: {error}", display(path))),
        }
    }
    done
}

fn tree(path: &Path, done: &mut Shredded, control: &Control) -> Result<()> {
    if control.is_cancelled() {
        return Err(Error::Cancelled);
    }
    let item = Item::look(path)?;
    if item.link {
        Item::open(path)?.delete()?;
        return Ok(());
    }
    if !item.is_dir() {
        let note = shred_file(path, control)?;
        done.files += 1;
        if let Some(note) = note {
            done.problems.push(format!("{}: {note}", display(path)));
        }
        return Ok(());
    }
    drop(item);
    // While it is open, nobody can replace the folder with a link.
    let item = Item::open(path)?;
    if item.link {
        return Ok(item.delete()?);
    }
    for entry in fs::read_dir(path)? {
        let inside = entry?.path();
        match tree(&inside, done, control) {
            Ok(()) => {}
            Err(Error::Cancelled) => return Err(Error::Cancelled),
            Err(error) => done.problems.push(format!("{}: {error}", display(&inside))),
        }
    }
    Ok(item.delete()?)
}

/// Returns a note if the file was deleted, but could not be overwritten reliably.
pub(crate) fn shred_file(path: &Path, control: &Control) -> Result<Option<String>> {
    let item = Item::look(path)?;
    if item.link || item.is_dir() {
        return Err(Error::Refused("this is not a file".into()));
    }
    if item.links > 1 {
        // The same content belongs to other names, which must not lose it.
        drop(item);
        Item::open(path)?.delete()?;
        let note = "it has other names (hard links), so only this name was removed";
        return Ok(Some(note.into()));
    }
    let online = FILE_ATTRIBUTE_OFFLINE.0 | FILE_ATTRIBUTE_RECALL_ON_DATA_ACCESS.0;
    if item.attributes & online != 0 {
        drop(item);
        Item::open(path)?.delete()?;
        return Ok(Some("it was only online, and is deleted there".into()));
    }
    let moved = item.attributes & (FILE_ATTRIBUTE_COMPRESSED.0 | FILE_ATTRIBUTE_SPARSE_FILE.0) != 0;
    let identity = item.identity;
    let attributes = item.attributes;
    drop(item);
    if attributes & 1 != 0 {
        win::set_attributes(path, FILE_ATTRIBUTE_NORMAL.0)?;
    }
    for (name, length) in win::streams(path)? {
        let length = u64::try_from(length).unwrap_or(0);
        overwrite(&stream_path(path, &name), length, control)?;
    }
    overwrite(path, identity.size, control)?;
    // The name can be a secret too.
    let mut target = path.to_owned();
    let folder = path.parent().unwrap_or(path);
    let other = folder.join(format!("{:016x}", u64::from_le_bytes(random()?)));
    if win::rename(path, &other).is_ok() {
        target = other;
    }
    Item::open(&target)?.delete()?;
    Ok(moved.then(|| "it was compressed or sparse, so old parts can stay on the drive".into()))
}

fn overwrite(path: &Path, length: u64, control: &Control) -> Result<()> {
    let mut file = OpenOptions::new()
        .write(true)
        .share_mode(0)
        .custom_flags(FILE_FLAG_WRITE_THROUGH.0 | FILE_FLAG_OPEN_REPARSE_POINT.0)
        .open(path)?;
    // One pass of random data. More passes help on no drive of the last twenty years.
    let mut noise = blake3::Hasher::new_keyed(&random()?).finalize_xof();
    let mut block = vec![0; BLOCK];
    file.rewind()?;
    let mut left = length;
    while left > 0 {
        noise.fill(&mut block);
        let most = usize::try_from(left).unwrap_or(BLOCK).min(BLOCK);
        file.write_all(&block[..most])?;
        left -= most as u64;
        if !control.advance(most as u64) {
            return Err(Error::Cancelled);
        }
    }
    file.sync_all()?;
    file.set_len(0)?;
    file.sync_all()?;
    Ok(())
}

fn random<const N: usize>() -> Result<[u8; N]> {
    let mut bytes = [0; N];
    // SAFETY: the buffer is valid for the call.
    unsafe { BCryptGenRandom(None, &mut bytes, BCRYPT_USE_SYSTEM_PREFERRED_RNG) }.ok()?;
    Ok(bytes)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn files_are_overwritten_but_links_and_shared_content_are_not() {
        let guard = tempfile::tempdir().unwrap();
        let root = guard.path();
        let folder = root.join("old");
        fs::create_dir_all(folder.join("deep")).unwrap();
        fs::create_dir(root.join("outside")).unwrap();
        fs::write(root.join("outside/keep.txt"), "keep").unwrap();
        fs::write(folder.join("deep/a.txt"), "secret").unwrap();
        fs::write(folder.join("deep/a.txt:note"), "hidden").unwrap();
        win::set_attributes(&folder.join("deep/a.txt"), 1).unwrap();
        fs::hard_link(root.join("outside/keep.txt"), folder.join("same.txt")).unwrap();
        // A junction needs no special rights.
        let link = folder.join("link");
        let made = std::process::Command::new("cmd")
            .args(["/c", "mklink", "/J"])
            .args([&link, &root.join("outside")])
            .output()
            .unwrap();
        assert!(made.status.success());
        let done = shred(std::slice::from_ref(&folder), &Control::default());
        assert!(!folder.exists(), "{done:?}");
        assert_eq!((done.files, done.problems.len()), (2, 1), "{done:?}");
        assert_eq!(
            fs::read_to_string(root.join("outside/keep.txt")).unwrap(),
            "keep"
        );
        assert_eq!(fs::read_dir(root).unwrap().count(), 1);
    }

    #[test]
    fn the_old_content_is_replaced_in_place() {
        let guard = tempfile::tempdir().unwrap();
        let file = guard.path().join("a.bin");
        let long = BLOCK + 5;
        fs::write(&file, vec![b'x'; long]).unwrap();
        // Another open handle still sees the file after its deletion.
        let stop = Control::default();
        stop.cancel();
        assert!(matches!(
            overwrite(&file, long as u64, &stop),
            Err(Error::Cancelled)
        ));
        let now = fs::read(&file).unwrap();
        assert_eq!(now.len(), long);
        assert!(now[..BLOCK].iter().filter(|byte| **byte == b'x').count() < BLOCK / 100);
    }

    #[test]
    fn important_places_are_refused() {
        let folder = |name: &str| PathBuf::from(std::env::var_os(name).unwrap());
        let windows = folder("SystemRoot");
        let home = folder("USERPROFILE");
        for path in [
            Path::new(r"C:\"),
            &windows,
            &windows.join("System32"),
            &home,
            home.parent().unwrap(),
        ] {
            assert!(refuse(path).is_some(), "{path:?}");
        }
        assert!(refuse(&home.join("Documents")).is_none());
        // Never fails, whatever the machine has.
        let _ = medium(&windows);
        assert_eq!(medium(Path::new(r"\\server\share\x")), Medium::Network);
    }
}
