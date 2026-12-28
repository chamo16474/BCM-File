// Copyright (c) 2026 Buddhimal Chamod Madagedara. All rights reserved.

//! Lossless conversion to the `\\?\` form, which allows long paths and names that end in a
//! dot or a space. `GetFullPathName` is avoided because it silently strips those.

use std::ffi::OsString;
use std::path::{Component, Path, Prefix};

use std::fs::File;

use windows::Win32::Storage::FileSystem::FILE_FLAG_OPEN_NO_RECALL;
use windows::core::HSTRING;

/// Opens a file for reading. Fails instead of downloading a file that is only online.
pub fn open_without_download(path: &Path) -> std::io::Result<File> {
    use std::os::windows::fs::OpenOptionsExt;
    let long = verbatim(path).ok_or(std::io::ErrorKind::InvalidInput)?;
    File::options()
        .read(true)
        .custom_flags(FILE_FLAG_OPEN_NO_RECALL.0)
        .open(OsString::from(&long))
}

/// Returns `None` unless the path is absolute on a drive or a network share.
pub fn verbatim(path: &Path) -> Option<HSTRING> {
    let mut components = path.components();
    let Some(Component::Prefix(prefix)) = components.next() else {
        return None;
    };
    let mut out = match prefix.kind() {
        Prefix::Verbatim(_) | Prefix::VerbatimDisk(_) | Prefix::VerbatimUNC(..) => {
            return Some(HSTRING::from(path));
        }
        Prefix::Disk(letter) => OsString::from(format!(r"\\?\{}:", letter as char)),
        Prefix::UNC(server, share) => {
            let mut out = OsString::from(r"\\?\UNC\");
            out.push(server);
            out.push(r"\");
            out.push(share);
            out
        }
        Prefix::DeviceNS(_) => return None,
    };
    if components.next() != Some(Component::RootDir) {
        return None;
    }
    let mut names = Vec::new();
    for component in components {
        match component {
            Component::Normal(name) => names.push(name),
            Component::ParentDir => {
                names.pop();
            }
            Component::CurDir | Component::RootDir | Component::Prefix(_) => {}
        }
    }
    for name in &names {
        out.push(r"\");
        out.push(name);
    }
    if names.is_empty() {
        out.push(r"\");
    }
    Some(HSTRING::from(out))
}

/// The drive, share or server a path is on, used to choose its worker.
pub fn root(path: &Path) -> Option<OsString> {
    match path.components().next()? {
        Component::Prefix(prefix) => Some(prefix.as_os_str().to_ascii_uppercase()),
        _ => crate::shares::server_of(path).map(|server| server.as_os_str().to_ascii_uppercase()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn text(path: &str) -> Option<String> {
        verbatim(Path::new(path)).map(|p| p.to_string_lossy())
    }

    #[test]
    fn converts_drives_and_shares_without_loss() {
        for (from, to) in [
            (r"C:\", r"\\?\C:\"),
            (r"C:\a/b\..\c", r"\\?\C:\a\c"),
            (r"C:\ends with dot.", r"\\?\C:\ends with dot."),
            (r"C:\ends with space \x", r"\\?\C:\ends with space \x"),
            (r"\\server\share\x", r"\\?\UNC\server\share\x"),
            (r"\\server\share", r"\\?\UNC\server\share\"),
            (r"\\?\C:\x", r"\\?\C:\x"),
        ] {
            assert_eq!(text(from).as_deref(), Some(to), "{from}");
        }
    }

    #[test]
    fn refuses_relative_and_device_paths() {
        for path in ["x", "C:x", r"\x", r"\\.\PhysicalDrive0"] {
            assert_eq!(text(path), None, "{path}");
        }
    }
}
