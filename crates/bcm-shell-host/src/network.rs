// Copyright (c) 2026 Buddhimal Chamod Madagedara. All rights reserved.

//! Connects and disconnects network drives. Windows asks for a password if it needs one, and
//! keeps it in its Credential Manager. We never see it.

use bcm_shell_host::wire::NetworkAction;
use windows::Win32::Foundation::{
    ERROR_ALREADY_ASSIGNED, ERROR_CANCELLED, ERROR_CONNECTION_UNAVAIL, ERROR_SUCCESS, WIN32_ERROR,
};
use windows::Win32::NetworkManagement::WNet::{
    CONNECT_INTERACTIVE, CONNECT_UPDATE_PROFILE, NETRESOURCEW, RESOURCETYPE_DISK,
    WNetAddConnection2W, WNetCancelConnection2W, WNetConnectionDialog, WNetGetConnectionW,
};
use windows::core::{Error, HSTRING, PWSTR, Result};

/// `drive` is like "Z:". Not used for `Map`, where Windows asks for everything.
pub fn run(action: NetworkAction, drive: &str) -> Result<()> {
    match action {
        // Returns 0xFFFFFFFF if the user closes the dialog.
        NetworkAction::Map => {
            // SAFETY: a null owner window is allowed.
            match unsafe { WNetConnectionDialog(Default::default(), RESOURCETYPE_DISK.0) } {
                WIN32_ERROR(u32::MAX) => Ok(()),
                result => check(result),
            }
        }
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
    }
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
}
