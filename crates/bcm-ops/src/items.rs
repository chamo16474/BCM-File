// Copyright (c) 2026 Buddhimal Chamod Madagedara. All rights reserved.

//! Creates and renames single items. These calls may block.

use std::ffi::OsStr;
use std::os::windows::ffi::OsStrExt;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU32, Ordering};
use std::time::Duration;

use windows::Win32::Foundation::{
    ERROR_ACCESS_DENIED, ERROR_ALREADY_EXISTS, ERROR_FILE_EXISTS, ERROR_SHARING_VIOLATION,
};

use crate::win;

#[derive(Debug, PartialEq, Eq, thiserror::Error)]
pub enum ItemError {
    #[error("{0}")]
    Name(&'static str),
    #[error("Something with this name already exists here")]
    Taken,
    /// An administrator might be allowed to do it.
    #[error("{0}")]
    Denied(String),
    #[error("{0}")]
    Windows(String),
}

impl From<windows::core::Error> for ItemError {
    fn from(error: windows::core::Error) -> Self {
        if [ERROR_ALREADY_EXISTS, ERROR_FILE_EXISTS]
            .iter()
            .any(|taken| taken.to_hresult() == error.code())
        {
            Self::Taken
        } else if error.code() == ERROR_ACCESS_DENIED.to_hresult() {
            Self::Denied(error.message())
        } else {
            Self::Windows(error.message())
        }
    }
}

/// Refuses new names that Windows does not allow, or that other apps could not open.
pub fn check_name(name: &OsStr) -> Result<(), ItemError> {
    const DEVICES: [&str; 6] = ["CON", "PRN", "AUX", "NUL", "CONIN$", "CONOUT$"];
    let units: Vec<u16> = name.encode_wide().collect();
    let has = |wanted: &str| {
        units
            .iter()
            .any(|unit| wanted.encode_utf16().any(|w| w == *unit))
    };
    let text = name.to_string_lossy();
    if text.is_empty() {
        return Err(ItemError::Name("The name is empty"));
    }
    if has(r#"\/:*?"<>|"#) || units.iter().any(|unit| *unit < 32) {
        return Err(ItemError::Name(
            r#"A name cannot contain \ / : * ? " < > | or control characters"#,
        ));
    }
    if text.ends_with(['.', ' ']) {
        return Err(ItemError::Name("A name cannot end with a dot or a space"));
    }
    if units.len() > 255 {
        return Err(ItemError::Name("A name can have at most 255 characters"));
    }
    let stem = text.split('.').next().unwrap_or_default().trim_end();
    let stem = stem.to_uppercase();
    let numbered = ["COM", "LPT"].iter().any(|port| {
        stem.strip_prefix(port)
            .is_some_and(|n| n.chars().count() == 1 && "123456789¹²³".contains(n))
    });
    if numbered || DEVICES.contains(&stem.as_str()) {
        return Err(ItemError::Name("Windows reserves this name for a device"));
    }
    Ok(())
}

pub fn create_folder(parent: &Path, name: &OsStr) -> Result<PathBuf, ItemError> {
    check_name(name)?;
    let path = parent.join(name);
    win::create_folder(&path)?;
    Ok(path)
}

/// Creates an empty file. Fails if the name is taken.
pub fn create_file(parent: &Path, name: &OsStr) -> Result<PathBuf, ItemError> {
    check_name(name)?;
    let path = parent.join(name);
    win::create_file(&path)?;
    Ok(path)
}

/// Gives an item another name in the same folder. Never replaces anything.
pub fn rename(path: &Path, name: &OsStr) -> Result<PathBuf, ItemError> {
    check_name(name)?;
    let Some(parent) = path.parent() else {
        return Err(ItemError::Name("A drive cannot be renamed here"));
    };
    let target = parent.join(name);
    win::rename(path, &target)?;
    Ok(target)
}

/// A name for an unfinished file or folder, which the lists do not show. Never the same twice,
/// because several tasks can work in one folder, also from several computers. `kind` says what
/// made it.
pub fn part_name(kind: char) -> String {
    static NUMBER: AtomicU32 = AtomicU32::new(0);
    let time = std::time::UNIX_EPOCH.elapsed().unwrap_or_default();
    let number = NUMBER.fetch_add(1, Ordering::Relaxed);
    let process = std::process::id();
    format!(
        ".bcm-{kind}{:x}-{process:x}-{number:x}.part",
        time.as_nanos()
    )
}

/// Virus scanners and the search of Windows open new files for a moment, and then they, and
/// the folders around them, cannot be renamed.
fn rename_new(from: &Path, to: &Path) -> windows::core::Result<()> {
    const TRIES: u32 = 20;
    let mut tries = 0;
    loop {
        let result = win::rename(from, to);
        let busy = result.as_ref().is_err_and(|error| {
            let busy = [ERROR_ACCESS_DENIED, ERROR_SHARING_VIOLATION];
            busy.iter().any(|known| known.to_hresult() == error.code())
        });
        if !busy || tries == TRIES {
            return result;
        }
        tries += 1;
        std::thread::sleep(Duration::from_millis(100));
    }
}

/// Moves an item into a folder of the same drive. If the name is taken, `name (2)` and so on is
/// used, so that nothing is ever replaced.
pub fn move_to_free_name(path: &Path, folder: &Path, name: &OsStr) -> Result<PathBuf, ItemError> {
    check_name(name)?;
    let whole = Path::new(name);
    let extension = if path.is_dir() {
        None
    } else {
        whole.extension()
    };
    let stem = if extension.is_some() {
        whole.file_stem().unwrap_or(name)
    } else {
        name
    };
    for number in 1..10_000 {
        let mut free = stem.to_owned();
        if number > 1 {
            free.push(format!(" ({number})"));
        }
        if let Some(extension) = extension {
            free.push(".");
            free.push(extension);
        }
        let target = folder.join(free);
        match rename_new(path, &target).map_err(ItemError::from) {
            Ok(()) => return Ok(target),
            Err(ItemError::Taken) => {}
            Err(error) => return Err(error),
        }
    }
    Err(ItemError::Taken)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_new_folder_with_a_busy_file_is_renamed_a_moment_later() {
        let folder = tempfile::tempdir().unwrap();
        let new = folder.path().join("new.part");
        std::fs::create_dir(&new).unwrap();
        std::fs::write(new.join("a.txt"), "x").unwrap();
        let busy = std::fs::File::open(new.join("a.txt")).unwrap();
        assert!(win::rename(&new, &folder.path().join("x")).is_err());
        let scanner = std::thread::spawn(move || {
            std::thread::sleep(Duration::from_millis(300));
            drop(busy);
        });
        let target = move_to_free_name(&new, folder.path(), "ready".as_ref()).unwrap();
        assert_eq!(target, folder.path().join("ready"));
        scanner.join().unwrap();
    }

    #[test]
    fn unfinished_files_never_share_a_name() {
        let names: std::collections::HashSet<_> = (0..1000).map(|_| part_name('x')).collect();
        assert_eq!(names.len(), 1000);
        for name in names {
            assert_eq!(check_name(name.as_ref()), Ok(()));
            // This is how the lists know what to leave out.
            assert!(name.starts_with(".bcm-") && name.ends_with(".part"));
        }
    }

    #[test]
    fn names_are_checked() {
        for good in [
            "a",
            "a b.txt",
            ".gitignore",
            "සිංහල",
            "console",
            "COM10",
            "COMA",
            "LPT",
        ] {
            assert_eq!(check_name(good.as_ref()), Ok(()), "{good}");
        }
        for bad in [
            "", "a/b", r"a\b", r"..\x", "..", ".", "a:b", "a\n", "a.", "a ", "con", "NUL.txt",
            "com1", "LPT¹.x",
        ] {
            assert!(check_name(bad.as_ref()).is_err(), "{bad:?}");
        }
        assert!(check_name("x".repeat(255).as_ref()).is_ok());
        assert!(check_name("x".repeat(256).as_ref()).is_err());
    }

    #[test]
    fn items_are_created_and_renamed_but_never_replaced() {
        let folder = tempfile::tempdir().unwrap();
        let folder = folder.path();
        let file = create_file(folder, "a.txt".as_ref()).unwrap();
        std::fs::write(&file, "content").unwrap();
        assert_eq!(create_file(folder, "A.TXT".as_ref()), Err(ItemError::Taken));
        create_folder(folder, "sub".as_ref()).unwrap();
        for taken in [
            create_folder(folder, "a.txt".as_ref()),
            create_folder(folder, "sub".as_ref()),
            rename(&file, "sub".as_ref()),
            rename(&folder.join("sub"), "a.txt".as_ref()),
        ] {
            assert_eq!(taken, Err(ItemError::Taken));
        }
        // Only the case changes.
        let renamed = rename(&file, "A.txt".as_ref()).unwrap();
        let names: Vec<_> = std::fs::read_dir(folder)
            .unwrap()
            .map(|entry| entry.unwrap().file_name())
            .collect();
        assert_eq!(names, ["A.txt", "sub"]);
        assert_eq!(std::fs::read(renamed).unwrap(), b"content");
        assert!(rename(&folder.join("missing"), "x".as_ref()).is_err());
    }
}
