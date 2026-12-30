// Copyright (c) 2026 Buddhimal Chamod Madagedara. All rights reserved.

//! Connects and disconnects network drives, and signs in to servers. Windows asks for a password if it needs one, and
//! keeps it in its Credential Manager. We never see it.

use std::os::windows::ffi::OsStrExt;
use std::path::{Component, Prefix};

use bcm_shell_host::wire::{Mapping, NetworkAction};
use windows::Win32::Foundation::{
    ERROR_ALREADY_ASSIGNED, ERROR_BAD_DEVICE, ERROR_BAD_NET_NAME, ERROR_CANCELLED,
    ERROR_CONNECTION_UNAVAIL, ERROR_SUCCESS, WIN32_ERROR,
};
use windows::Win32::NetworkManagement::WNet::{
    CONNECT_INTERACTIVE, CONNECT_PROMPT, CONNECT_TEMPORARY, CONNECT_UPDATE_PROFILE, NETRESOURCEW,
    RESOURCETYPE_ANY, RESOURCETYPE_DISK, WNetAddConnection2W, WNetCancelConnection2W,
    WNetGetConnectionW,
};
use windows::core::{Error, HSTRING, PWSTR, Result};

/// Gives a shared folder a drive letter. Windows asks for a password if the server needs one.
/// <https://learn.microsoft.com/windows/win32/api/winnetwk/nf-winnetwk-wnetaddconnection2w>
pub fn map(mapping: &Mapping) -> Result<()> {
    let is_letter = |unit: &u8| unit.is_ascii_uppercase();
    if !matches!(mapping.letter.as_bytes(), [letter, b':'] if is_letter(letter)) {
        return check(ERROR_BAD_DEVICE);
    }
    let prefix = mapping.folder.components().next();
    if !matches!(prefix, Some(Component::Prefix(prefix)) if matches!(prefix.kind(), Prefix::UNC(..)))
    {
        return check(ERROR_BAD_NET_NAME);
    }
    let mut local: Vec<u16> = mapping.letter.encode_utf16().chain([0]).collect();
    let mut remote: Vec<u16> = mapping.folder.as_os_str().encode_wide().collect();
    // Windows does not find a folder whose name ends with it.
    while remote.last() == Some(&u16::from(b'\\')) {
        remote.pop();
    }
    remote.push(0);
    let resource = NETRESOURCEW {
        dwType: RESOURCETYPE_DISK,
        lpLocalName: PWSTR(local.as_mut_ptr()),
        lpRemoteName: PWSTR(remote.as_mut_ptr()),
        ..Default::default()
    };
    let mut how = CONNECT_INTERACTIVE;
    how |= match mapping.lasting {
        true => CONNECT_UPDATE_PROFILE,
        false => CONNECT_TEMPORARY,
    };
    if mapping.other_user {
        how |= CONNECT_PROMPT;
    }
    // SAFETY: both names are null-terminated and live through the call.
    match unsafe { WNetAddConnection2W(&resource, None, None, how) } {
        // Nothing was connected, and the window must not say so.
        ERROR_CANCELLED => Err(Error::from_hresult(ERROR_CANCELLED.to_hresult())),
        result => check(result),
    }
}

/// `drive` is like "Z:", or a server like `\\server` for `SignIn`.
pub fn run(action: NetworkAction, drive: &str) -> Result<()> {
    match action {
        NetworkAction::Reconnect => {
            let mut remote = remote_name(drive)?;
            let mut local: Vec<u16> = drive.encode_utf16().chain([0]).collect();
            let resource = NETRESOURCEW {
                dwType: RESOURCETYPE_DISK,
                lpLocalName: PWSTR(local.as_mut_ptr()),
                lpRemoteName: PWSTR(remote.as_mut_ptr()),
                ..Default::default()
            };
            // SAFETY: both names are null-terminated and live through the call.
            let result = unsafe {
                WNetAddConnection2W(
                    &resource,
                    None,
                    None,
                    CONNECT_INTERACTIVE | CONNECT_UPDATE_PROFILE,
                )
            };
            match result {
                // Windows still has the connection and renews it when it is used.
                ERROR_ALREADY_ASSIGNED => Ok(()),
                result => check(result),
            }
        }
        // Not forced: Windows refuses while files are open, so nothing is lost.
        // SAFETY: the name is null-terminated and lives through the call.
        NetworkAction::Disconnect => check(unsafe {
            WNetCancelConnection2W(&HSTRING::from(drive), CONNECT_UPDATE_PROFILE, false)
        }),
        NetworkAction::SignIn => sign_in(drive),
    }
}

/// Every server has the share `IPC$`. Who is signed in there can use all other shares, too.
fn sign_in(server: &str) -> Result<()> {
    let name = server.strip_prefix(r"\\").unwrap_or_default();
    if name.is_empty() || name.contains(['\\', '/']) {
        return check(ERROR_BAD_NET_NAME);
    }
    let mut remote: Vec<u16> = format!(r"{server}\IPC$")
        .encode_utf16()
        .chain([0])
        .collect();
    let resource = NETRESOURCEW {
        dwType: RESOURCETYPE_ANY,
        lpRemoteName: PWSTR(remote.as_mut_ptr()),
        ..Default::default()
    };
    // The names of this user did not work, or somebody else is meant, so Windows always asks.
    // SAFETY: the name is null-terminated and lives through the call.
    check(unsafe {
        WNetAddConnection2W(&resource, None, None, CONNECT_INTERACTIVE | CONNECT_PROMPT)
    })
}

/// The share that a drive letter stands for, also while it is disconnected.
fn remote_name(drive: &str) -> Result<Vec<u16>> {
    let mut buffer = vec![0u16; 1024];
    let mut length = buffer.len() as u32;
    // SAFETY: `length` is the capacity of the buffer.
    let result = unsafe {
        WNetGetConnectionW(
            &HSTRING::from(drive),
            Some(PWSTR(buffer.as_mut_ptr())),
            &mut length,
        )
    };
    if result != ERROR_CONNECTION_UNAVAIL {
        check(result)?;
    }
    Ok(buffer)
}

fn check(result: WIN32_ERROR) -> Result<()> {
    match result {
        ERROR_SUCCESS | ERROR_CANCELLED => Ok(()),
        error => Err(Error::from_hresult(error.to_hresult())),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_drive_that_is_not_mapped_is_an_error() {
        // Not a drive letter, so no real drive can be meant.
        assert!(run(NetworkAction::Reconnect, "1:").is_err());
        assert!(run(NetworkAction::Disconnect, "1:").is_err());
    }

    #[test]
    fn only_a_shared_folder_gets_a_letter() {
        // These are refused before Windows would do anything.
        for (folder, letter) in [
            (r"\\server\share", "1:"),
            (r"\\server\share", "ZZ"),
            (r"\\server\share", ""),
            (r"\\server", "Z:"),
            (r"C:\Windows", "Z:"),
            ("", "Z:"),
        ] {
            let mapping = Mapping {
                folder: folder.into(),
                letter: letter.to_owned(),
                lasting: false,
                other_user: false,
            };
            assert!(map(&mapping).is_err(), "{folder} {letter}");
        }
    }

    #[test]
    fn only_a_server_can_be_signed_in_to() {
        // These are refused before Windows would ask anything.
        for wrong in ["", "Z:", r"\\", r"\\server\share"] {
            assert!(run(NetworkAction::SignIn, wrong).is_err(), "{wrong}");
        }
    }
}
