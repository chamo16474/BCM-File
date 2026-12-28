// Copyright (c) 2026 Buddhimal Chamod Madagedara. All rights reserved.

//! Computers in the network, such as `\\server`, and the folders that they share.
//!
//! For Rust, `\\server` is no full path, because the share is missing. So everything that
//! goes up from a share, or shows its name, has to ask here.

use std::ffi::{OsStr, OsString};
use std::os::windows::ffi::OsStringExt;
use std::path::{Component, Path, PathBuf, Prefix};

use windows::Win32::Foundation::{
    ERROR_BAD_NETPATH, ERROR_HOST_UNREACHABLE, ERROR_MORE_DATA, ERROR_NETWORK_UNREACHABLE,
    ERROR_REM_NOT_LIST, ERROR_SUCCESS, WIN32_ERROR,
};
use windows::Win32::NetworkManagement::NetManagement::{MAX_PREFERRED_LENGTH, NetApiBufferFree};
use windows::Win32::Storage::FileSystem::{
    FILE_ATTRIBUTE_DIRECTORY, NetShareEnum, SHARE_INFO_1, SHARE_TYPE, STYPE_DISKTREE, STYPE_MASK,
    STYPE_SPECIAL,
};
use windows::core::{HSTRING, PWSTR};

use crate::entry::Entry;

/// `RPC_S_SERVER_UNAVAILABLE`, which some servers cause that do not answer.
const NO_RPC_SERVER: WIN32_ERROR = WIN32_ERROR(1722);

/// The Linux systems of this PC look like shares, but no server is behind them.
const LINUX: [&str; 2] = ["wsl.localhost", "wsl$"];

#[derive(Debug, thiserror::Error)]
pub enum ShareError {
    #[error("This computer was not found, or it does not answer.")]
    NotFound,
    #[error("{}", .0.message())]
    Windows(windows::core::Error),
}

impl From<WIN32_ERROR> for ShareError {
    fn from(error: WIN32_ERROR) -> Self {
        match error {
            ERROR_BAD_NETPATH
            | ERROR_REM_NOT_LIST
            | ERROR_NETWORK_UNREACHABLE
            | ERROR_HOST_UNREACHABLE
            | NO_RPC_SERVER => Self::NotFound,
            error => Self::Windows(windows::core::Error::from_hresult(error.to_hresult())),
        }
    }
}

/// The path of a server from what somebody typed, such as `\\AD`, `\\192.168.1.5\` or `//nas`.
/// `None` if it is anything else, also if it names a share.
pub fn server(address: &str) -> Option<PathBuf> {
    let rest = address.strip_prefix(r"\\");
    let rest = rest.or_else(|| address.strip_prefix("//"))?;
    let name = rest.trim_end_matches(['\\', '/']);
    let odd = |c: char| c.is_control() || c.is_whitespace() || r#"\/:*?"<>|"#.contains(c);
    let linux = LINUX.iter().any(|linux| linux.eq_ignore_ascii_case(name));
    let valid = !name.trim_matches('.').is_empty() && !name.contains(odd) && !linux;
    valid.then(|| format!(r"\\{name}").into())
}

/// Whether this is a server itself, not one of its folders.
pub fn is_server(path: &Path) -> bool {
    path.to_str().and_then(server).is_some()
}

/// The server and the name of the share that this path is on.
fn parts(path: &Path) -> Option<(PathBuf, &OsStr)> {
    let Some(Component::Prefix(prefix)) = path.components().next() else {
        return None;
    };
    match prefix.kind() {
        Prefix::UNC(name, share) => Some((server(&format!(r"\\{}", name.to_str()?))?, share)),
        _ => None,
    }
}

/// The server that a path is on, or the path itself if it is one.
pub fn server_of(path: &Path) -> Option<PathBuf> {
    let own = path.to_str().and_then(server);
    own.or_else(|| Some(parts(path)?.0))
}

/// The name of a share, if the path is the share itself and not a folder in it.
pub fn share_name(path: &Path) -> Option<&OsStr> {
    path.parent()
        .is_none()
        .then(|| parts(path))?
        .map(|(_, share)| share)
}

/// Like `Path::parent`, but above a share comes its server, and above that nothing.
pub fn parent(path: &Path) -> Option<PathBuf> {
    if is_server(path) {
        return None;
    }
    match path.parent() {
        Some(parent) => Some(parent.to_owned()),
        None => Some(parts(path)?.0),
    }
}

/// Memory that Windows has allocated for an answer.
struct Answer(*mut u8);

impl Drop for Answer {
    fn drop(&mut self) {
        // SAFETY: Windows allocated it for us, or it is null, which is allowed.
        unsafe { NetApiBufferFree(Some(self.0.cast_const().cast())) };
    }
}

/// Whether Explorer would show the share, too. Printers and the shares for administrators,
/// such as `C$`, are left out. A hidden one still opens when its whole path is typed.
fn is_shown(kind: SHARE_TYPE, name: &str) -> bool {
    kind.0 & STYPE_MASK.0 == STYPE_DISKTREE.0
        && kind.0 & STYPE_SPECIAL.0 == 0
        && !name.ends_with('$')
        // The name comes from another computer and becomes a part of paths.
        && !name.trim_matches('.').is_empty()
        && !name.contains(['\\', '/', ':'])
}

/// The folders that a server shares. Can take half a minute if there is no such computer.
/// <https://learn.microsoft.com/windows/win32/api/lmshare/nf-lmshare-netshareenum>
pub fn shares(server: &Path) -> Result<Vec<Entry>, ShareError> {
    let name = HSTRING::from(server);
    let mut found = Vec::new();
    let mut next = 0;
    loop {
        let mut answer = Answer(std::ptr::null_mut());
        let (mut count, mut total) = (0, 0);
        // SAFETY: the name is null-terminated, and all other pointers are valid for the call.
        let result = unsafe {
            NetShareEnum(
                &name,
                1,
                &mut answer.0,
                MAX_PREFERRED_LENGTH,
                &mut count,
                &mut total,
                Some(&mut next),
            )
        };
        let result = WIN32_ERROR(result);
        if result != ERROR_SUCCESS && result != ERROR_MORE_DATA {
            return Err(result.into());
        }
        if !answer.0.is_null() {
            // SAFETY: level 1 gives an array of `count` of these structures, aligned for them.
            let shares = unsafe {
                std::slice::from_raw_parts(answer.0.cast::<SHARE_INFO_1>(), count as usize)
            };
            found.extend(shares.iter().filter_map(|share| {
                let name = text(share.shi1_netname)?;
                is_shown(share.shi1_type, &name.to_string_lossy()).then(|| folder(name))
            }));
        }
        // An answer without shares would never end.
        if result == ERROR_SUCCESS || count == 0 {
            return Ok(found);
        }
    }
}

fn text(name: PWSTR) -> Option<OsString> {
    // SAFETY: a name in the answer is null-terminated, and the answer still exists.
    (!name.is_null()).then(|| OsString::from_wide(unsafe { name.as_wide() }))
}

fn folder(name: OsString) -> Entry {
    Entry {
        name,
        attributes: FILE_ATTRIBUTE_DIRECTORY.0,
        reparse_tag: 0,
        size: 0,
        modified: 0,
        created: 0,
    }
}

#[cfg(test)]
mod tests {
    use windows::Win32::Storage::FileSystem::{STYPE_IPC, STYPE_PRINTQ};

    use super::*;

    #[test]
    fn a_server_is_known_by_its_address() {
        for (typed, path) in [
            (r"\\AD", r"\\AD"),
            (r"\\192.168.46.56", r"\\192.168.46.56"),
            (r"\\nas.example.com\", r"\\nas.example.com"),
            ("//nas/", r"\\nas"),
        ] {
            assert_eq!(server(typed), Some(path.into()), "{typed}");
            assert!(is_server(Path::new(typed)));
        }
        for other in [
            r"\\server\share",
            r"\\",
            r"\\.",
            r"\\?",
            r"\\?\C:",
            r"\\home:\This PC",
            r"\\sftp:\me@host",
            r"\\two words",
            r"\\wsl.localhost",
            r"C:\",
            "server",
        ] {
            assert_eq!(server(other), None, "{other}");
        }
    }

    #[test]
    fn the_way_up_leads_from_a_folder_to_the_server() {
        let up = |path: &str| parent(Path::new(path));
        assert_eq!(up(r"\\ad\files\x"), Some(r"\\ad\files\".into()));
        assert_eq!(up(r"\\ad\files\"), Some(r"\\ad".into()));
        assert_eq!(up(r"\\ad\files"), Some(r"\\ad".into()));
        for top in [
            r"\\ad",
            r"C:\",
            r"\\home:\This PC",
            r"\\wsl.localhost\Ubuntu\",
        ] {
            assert_eq!(up(top), None, "{top}");
        }
        assert_eq!(up(r"C:\x"), Some(r"C:\".into()));
        // The way down gives a path that Windows understands.
        assert_eq!(Path::new(r"\\ad").join("files"), Path::new(r"\\ad\files"));
        assert_eq!(share_name(Path::new(r"\\ad\files")), Some("files".as_ref()));
        assert_eq!(share_name(Path::new(r"\\ad\files\x")), None);
        assert_eq!(server_of(Path::new(r"\\ad\files\x")), Some(r"\\ad".into()));
        assert_eq!(server_of(Path::new(r"C:\x")), None);
    }

    #[test]
    fn only_shared_folders_are_shown() {
        assert!(is_shown(STYPE_DISKTREE, "Files"));
        assert!(!is_shown(STYPE_DISKTREE, "Hidden$"));
        assert!(!is_shown(STYPE_PRINTQ, "Printer"));
        assert!(!is_shown(STYPE_IPC | STYPE_SPECIAL, "IPC$"));
        assert!(!is_shown(STYPE_DISKTREE | STYPE_SPECIAL, "ADMIN"));
        for odd in ["", "..", r"a\b", "a/b"] {
            assert!(!is_shown(STYPE_DISKTREE, odd), "{odd}");
        }
    }
}
