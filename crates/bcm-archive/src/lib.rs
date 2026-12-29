// Copyright (c) 2026 Buddhimal Chamod Madagedara. All rights reserved.

//! Reads, extracts, tests, creates and changes archives. See ADR 0006.
//!
//! Everything here may block, so none of it may be called on the UI thread. Nothing here ever
//! replaces an existing file, except [`change`], which swaps an archive for its checked new
//! version.

mod create;
mod extract;
pub mod host;
mod names;
mod read;
mod win;

use std::path::Path;
use std::time::SystemTime;

pub use bcm_ops::Control;
pub use create::{New, change, create};
pub use extract::{Extraction, extract};
pub use names::{children, inside};
pub use read::{Tested, list, test};

#[derive(Debug, thiserror::Error)]
pub enum Error {
    #[error("This archive is protected by a password")]
    PasswordNeeded,
    #[error("The password is wrong")]
    WrongPassword,
    /// Old formats cannot tell these two apart.
    #[error("The password is wrong, or the archive is damaged")]
    WrongOrDamaged,
    #[error("Cancelled")]
    Cancelled,
    #[error("There is not enough free space")]
    NoSpace,
    #[error("The archive is damaged: {0}")]
    Damaged(String),
    #[error("{0}")]
    Refused(String),
    #[error("{0}")]
    Io(#[from] std::io::Error),
}

impl Error {
    /// True if another password may help.
    pub fn is_about_password(&self) -> bool {
        matches!(
            self,
            Self::PasswordNeeded | Self::WrongPassword | Self::WrongOrDamaged
        )
    }
}

pub type Result<T, E = Error> = std::result::Result<T, E>;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Format {
    Zip,
    SevenZip,
    Tar,
    TarGz,
    /// Read by the archive library of Windows: RAR, ISO, CAB and other tar compressions.
    Windows,
}

impl Format {
    /// By file name. `None` for files that are not opened as archives, such as Office files.
    pub fn of(path: &Path) -> Option<Self> {
        let name = path.file_name()?.to_string_lossy().to_lowercase();
        let ends = |list: &[&str]| list.iter().any(|end| name.ends_with(end));
        if ends(&[".zip", ".cbz"]) {
            Some(Self::Zip)
        } else if ends(&[".7z", ".cb7"]) {
            Some(Self::SevenZip)
        } else if ends(&[".tar"]) {
            Some(Self::Tar)
        } else if ends(&[".tar.gz", ".tgz"]) {
            Some(Self::TarGz)
        } else if ends(&[
            ".rar", ".cbr", ".iso", ".cab", ".tar.bz2", ".tbz2", ".tar.xz", ".txz", ".tar.zst",
        ]) {
            Some(Self::Windows)
        } else {
            None
        }
    }

    pub fn can_change(self) -> bool {
        matches!(self, Self::Zip | Self::SevenZip)
    }
}

/// The name of an archive without its ending, such as `photos` for `photos.tar.gz`.
pub fn stem(path: &Path) -> String {
    let name = path.file_name().unwrap_or_default().to_string_lossy();
    let stem = name.rsplit_once('.').map_or(&*name, |(stem, _)| stem);
    let stem = match stem
        .len()
        .checked_sub(4)
        .and_then(|at| stem.split_at_checked(at))
    {
        Some((start, end)) if end.eq_ignore_ascii_case(".tar") => start,
        _ => stem,
    };
    if stem.trim_matches('.').is_empty() {
        "Archive".into()
    } else {
        stem.into()
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Kind {
    Folder,
    File,
    /// Symbolic or hard link. Never extracted: it could lead outside the destination.
    Link,
    /// A path that leads outside the archive, or a device. Never extracted.
    Unsafe,
}

/// One entry of an archive.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Item {
    /// Parts separated by `/`, each a valid Windows name. Never absolute, never with `..`.
    pub path: String,
    pub kind: Kind,
    pub size: u64,
    pub modified: Option<SystemTime>,
    pub encrypted: bool,
}

impl Item {
    pub fn name(&self) -> &str {
        self.path.rsplit('/').next().unwrap_or(&self.path)
    }
}

#[cfg(test)]
mod tests;
