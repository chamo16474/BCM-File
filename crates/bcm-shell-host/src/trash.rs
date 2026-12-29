// Copyright (c) 2026 Buddhimal Chamod Madagedara. All rights reserved.

//! What is in the Recycle Bin, and deleting from it for good. Only documented interfaces are
//! used: the folder `FOLDERID_RecycleBinFolder` with the properties of its items, and
//! `SHEmptyRecycleBinW`. <https://devblogs.microsoft.com/oldnewthing/20140421-00/?p=1183>
//! names the properties for where an item was and when it was deleted.

use std::path::{Path, PathBuf};
use std::sync::mpsc::{RecvTimeoutError, channel};
use std::time::Duration;

use bcm_shell_host::wire::{BinItem, Refusal, Response};
use windows::Win32::Foundation::PROPERTYKEY;
use windows::Win32::Storage::EnhancedStorage::{PKEY_ItemNameDisplay, PKEY_Size};
use windows::Win32::Storage::FileSystem::{GetDriveTypeW, GetLogicalDrives};
use windows::Win32::System::SystemServices::{SFGAO_FOLDER, SFGAO_STREAM};
use windows::Win32::System::WindowsProgramming::{DRIVE_FIXED, DRIVE_REMOVABLE};
use windows::Win32::UI::Shell::PropertiesSystem::PSGetPropertyKeyFromName;
use windows::Win32::UI::Shell::{
    BHID_EnumItems, FILEOPERATION_FLAGS, FOLDERID_RecycleBinFolder, IEnumShellItems, IShellItem,
    IShellItem2, KF_FLAG_DEFAULT, SHERB_NOCONFIRMATION, SHERB_NOPROGRESSUI, SHERB_NOSOUND,
    SHEmptyRecycleBinW, SHGetKnownFolderItem, SHQUERYRBINFO, SHQueryRecycleBinW, SIGDN_FILESYSPATH,
};
use windows::core::{HSTRING, Interface, PCWSTR, Result, w};

use crate::facts::owned;
use crate::recycle::{forget_record, item, name, perform};

/// The app gives up a host that is silent for much longer than this.
const SIGN_OF_LIFE: Duration = Duration::from_secs(5);

/// Tells the app that this process still works, while Windows does something long.
pub fn while_busy<T>(work: impl FnOnce() -> T) -> T {
    let (ended, wait) = channel::<()>();
    std::thread::scope(|scope| {
        scope.spawn(move || {
            while wait.recv_timeout(SIGN_OF_LIFE) == Err(RecvTimeoutError::Timeout) {
                crate::send(&Response::Busy);
            }
        });
        let value = work();
        drop(ended);
        value
    })
}

/// Sends every item, and then the drives whose Recycle Bin cannot be read.
pub fn list(mut each: impl FnMut(Response)) -> Result<()> {
    let keys = Keys::find()?;
    // SAFETY: COM is initialized on this thread, and the GUIDs are constants of Windows.
    let items: IEnumShellItems = unsafe {
        let folder: IShellItem =
            SHGetKnownFolderItem(&FOLDERID_RecycleBinFolder, KF_FLAG_DEFAULT, None)?;
        folder.BindToHandler(None, &BHID_EnumItems)?
    };
    let mut unread = 0;
    loop {
        let mut next = [None];
        // SAFETY: the array has room for the one item that is asked for.
        unsafe { items.Next(&mut next, None) }?;
        let Some(item) = next[0].take() else {
            break;
        };
        match describe(&item, &keys) {
            Ok(item) => each(Response::InBin(item)),
            Err(_) => unread += 1,
        }
    }
    if unread > 0 {
        each(Response::Unreadable {
            place: PathBuf::new(),
            message: format!("{unread} items cannot be read"),
        });
    }
    for (drive, message) in unreadable_drives() {
        each(Response::Unreadable {
            place: drive,
            message,
        });
    }
    Ok(())
}

struct Keys {
    from: PROPERTYKEY,
    deleted: PROPERTYKEY,
}

impl Keys {
    fn find() -> Result<Self> {
        let find = |name: PCWSTR| {
            let mut key = PROPERTYKEY::default();
            // SAFETY: the name is null-terminated, and the key is a valid out pointer.
            unsafe { PSGetPropertyKeyFromName(name, &mut key) }.map(|()| key)
        };
        Ok(Self {
            from: find(w!("System.Recycle.DeletedFrom"))?,
            deleted: find(w!("System.Recycle.DateDeleted"))?,
        })
    }
}

fn describe(item: &IShellItem, keys: &Keys) -> Result<BinItem> {
    let bin = name(item, SIGDN_FILESYSPATH)?;
    let item: IShellItem2 = item.cast()?;
    // SAFETY: the object is alive, and all keys are valid.
    unsafe {
        let from = owned(item.GetString(&keys.from)?);
        let mut shown = owned(item.GetString(&PKEY_ItemNameDisplay)?);
        // Explorer can be set to hide endings. The name in the bin keeps them.
        if let Some(ending) = bin.extension().map(|ending| ending.to_string_lossy()) {
            let ending = format!(".{ending}");
            if !shown.to_lowercase().ends_with(&ending.to_lowercase()) {
                shown += &ending;
            }
        }
        let deleted = item.GetFileTime(&keys.deleted)?;
        let kind = item.GetAttributes(SFGAO_FOLDER | SFGAO_STREAM)?;
        Ok(BinItem {
            original: Path::new(&from).join(shown),
            deleted: u64::from(deleted.dwHighDateTime) << 32 | u64::from(deleted.dwLowDateTime),
            // Not every item knows its size.
            size: item.GetUInt64(&PKEY_Size).unwrap_or(0),
            // The shell also calls archives folders, but those are streams too.
            folder: kind.contains(SFGAO_FOLDER) && !kind.contains(SFGAO_STREAM),
            bin,
        })
    }
}

/// Windows leaves these out without a word.
fn unreadable_drives() -> Vec<(PathBuf, String)> {
    // SAFETY: takes no arguments.
    let present = unsafe { GetLogicalDrives() };
    let letters = (0..26u8).filter(|letter| present & (1 << letter) != 0);
    letters
        .filter_map(|letter| {
            let root = PathBuf::from(format!("{}:\\", (b'A' + letter) as char));
            // SAFETY: the name is null-terminated and lives through the call.
            let kind = unsafe { GetDriveTypeW(&HSTRING::from(root.as_path())) };
            if kind != DRIVE_FIXED && kind != DRIVE_REMOVABLE {
                return None;
            }
            match std::fs::read_dir(&root) {
                Ok(_) => {}
                // Such as a card reader without a card.
                Err(_) if kind == DRIVE_REMOVABLE => return None,
                Err(error) => return Some((root, error.to_string())),
            }
            let error = count(Some(&root)).err()?;
            // A drive where nothing was deleted yet has no bin.
            let exists = root.join("$Recycle.Bin").symlink_metadata().is_ok();
            exists.then(|| (root, error.message()))
        })
        .collect()
}

/// How many items are in the bin of a drive, or of all drives.
fn count(root: Option<&Path>) -> Result<i64> {
    let root = root.map(HSTRING::from);
    let mut info = SHQUERYRBINFO {
        cbSize: size_of::<SHQUERYRBINFO>() as u32,
        ..Default::default()
    };
    let name = root
        .as_ref()
        .map_or(PCWSTR::null(), |root| PCWSTR(root.as_ptr()));
    // SAFETY: the name is null or null-terminated, and the structure knows its size.
    unsafe { SHQueryRecycleBinW(name, &mut info) }?;
    Ok(info.i64NumItems)
}

/// Deletes items of the bin for good. Refuses everything that is not in a bin.
pub fn remove(paths: &[PathBuf]) -> Vec<Response> {
    let refused = |path: &Path, message: &str| {
        Response::Refused(Refusal {
            path: path.to_owned(),
            no_bin: false,
            message: message.to_owned(),
        })
    };
    let found: Vec<_> = paths
        .iter()
        .map(|path| match is_in_bin(path) {
            true => item(path),
            false => Err("this is not in the Recycle Bin".to_owned()),
        })
        .collect();
    let result = match found.iter().any(std::result::Result::is_ok) {
        // Without `FOFX_RECYCLEONDELETE`, it is deleted for good. That is what was confirmed.
        true => perform(FILEOPERATION_FLAGS(0), |operation| {
            for item in found.iter().flatten() {
                // SAFETY: both objects are valid and live through the operation.
                unsafe { operation.DeleteItem(item, None) }?;
            }
            Ok(())
        }),
        false => Ok(()),
    };
    let answers = paths.iter().zip(&found).map(|(path, found)| match found {
        Err(message) => refused(path, message),
        Ok(_) if path.symlink_metadata().is_err() => {
            forget_record(path);
            Response::Removed(path.clone())
        }
        Ok(_) => match &result {
            Err(message) => refused(path, message),
            Ok(()) => refused(path, "Windows did not delete it"),
        },
    });
    answers.collect()
}

/// Such as `C:\$Recycle.Bin\S-1-5-21-1\$RABC123.txt`, and nothing above or below it.
fn is_in_bin(path: &Path) -> bool {
    let parts: Vec<String> = path
        .components()
        .map(|part| part.as_os_str().to_string_lossy().to_lowercase())
        .collect();
    let [drive, root, bin, owner, name] = &parts[..] else {
        return false;
    };
    drive.len() == 2
        && drive.ends_with(':')
        && root == "\\"
        && bin == "$recycle.bin"
        && owner.starts_with("s-")
        && name.starts_with("$r")
}

/// Deletes everything in the bins of all drives for good.
pub fn empty() -> Result<()> {
    let all = SHERB_NOCONFIRMATION | SHERB_NOPROGRESSUI | SHERB_NOSOUND;
    // SAFETY: null means all drives, and no window is needed without questions.
    let result = unsafe { SHEmptyRecycleBinW(None, PCWSTR::null(), all) };
    match result {
        // Windows also calls it an error when there is nothing to delete.
        Err(_) if count(None).is_ok_and(|count| count == 0) => Ok(()),
        result => result,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_items_of_a_recycle_bin_are_deleted() {
        for good in [
            r"C:\$Recycle.Bin\S-1-5-21-1\$RABC123.txt",
            r"d:\$RECYCLE.BIN\S-1-5-21-1\$R1",
        ] {
            assert!(is_in_bin(Path::new(good)), "{good}");
        }
        for bad in [
            r"C:\Users\a.txt",
            r"C:\$Recycle.Bin",
            r"C:\$Recycle.Bin\S-1-5-21-1",
            r"C:\$Recycle.Bin\S-1-5-21-1\$I1.txt",
            r"C:\$Recycle.Bin\S-1-5-21-1\$R1\inside.txt",
            r"C:\$Recycle.Bin\S-1-5-21-1\..",
            r"C:\x\$Recycle.Bin\S-1-5-21-1\$R1",
            r"\\server\$Recycle.Bin\S-1-5-21-1\$R1",
        ] {
            assert!(!is_in_bin(Path::new(bad)), "{bad}");
        }
        // A real file is refused before Windows is even asked.
        let place = tempfile::tempdir().unwrap();
        let file = place.path().join("$Rkeep.txt");
        std::fs::write(&file, "keep").unwrap();
        let answers = remove(std::slice::from_ref(&file));
        assert!(
            matches!(&answers[..], [Response::Refused(_)]),
            "{answers:?}"
        );
        assert!(file.exists());
    }
}
