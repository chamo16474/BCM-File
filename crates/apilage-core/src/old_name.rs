// Copyright (c) 2026 Buddhimal Chamod Madagedara. MIT License.

//! The program had another name until 2026-12-31. The old names are only here, and only to find
//! what that version has left: settings, passwords, locked files and unfinished work.

use std::path::{Path, PathBuf};

pub const NAME: &str = "BCM Files";
pub const PROGRAM: &str = "bcm-files.exe";
/// The verb for folders in the registry.
pub const VERB: &str = "bcm-files";
/// The class for archives in the registry.
pub const ARCHIVE: &str = "BCMFiles.Archive.1";
/// The start of the files that belong to the program.
pub const MAGIC: [u8; 4] = *b"BCMF";
/// The start of the names of unfinished files.
pub const PART: &str = ".bcm-";
pub const JOURNAL: &str = "bcmj";
pub const LOCKED: &str = "bcmlock";
pub const INDEX: &str = "names.bcmi";
/// Beside the portable program.
pub const PORTABLE: &str = "BCM Files data";
/// The journals of the helper for administrators.
pub const HELPER: &str = "bcm-files-";

/// Gives the folder of the old version its new name, unless there is a new one already. Returns
/// the folder to use. That is the old one if it cannot be renamed now, for example because the old
/// version is running. The next start tries again.
pub fn take_over(old: &Path, new: PathBuf) -> PathBuf {
    if new.exists() || !old.is_dir() || std::fs::rename(old, &new).is_ok() {
        return new;
    }
    old.to_owned()
}

#[cfg(test)]
mod tests {
    use std::fs;

    use super::*;

    #[test]
    fn the_folder_of_the_old_version_is_used_and_never_replaces_the_new_one() {
        let root = tempfile::tempdir().unwrap();
        let (old, new) = (root.path().join(NAME), root.path().join("new"));
        assert_eq!(take_over(&old, new.clone()), new);
        assert!(!new.exists());

        fs::create_dir(&old).unwrap();
        fs::write(old.join("settings.toml"), "mine").unwrap();
        // As long as the old version has a file open in it, it stays where it is.
        let open = fs::File::open(old.join("settings.toml")).unwrap();
        assert_eq!(take_over(&old, new.clone()), old);
        drop(open);
        assert_eq!(take_over(&old, new.clone()), new);
        assert!(!old.exists());

        fs::create_dir(&old).unwrap();
        assert_eq!(take_over(&old, new.clone()), new);
        assert!(old.exists());
        assert_eq!(
            fs::read_to_string(new.join("settings.toml")).unwrap(),
            "mine"
        );
    }
}
