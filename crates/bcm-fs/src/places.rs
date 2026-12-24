// Copyright (c) 2026 Buddhimal Chamod Madagedara. All rights reserved.

//! Finds drives and OneDrive folders. Reads the registry and drive types only.

use std::path::{Component, Path, PathBuf, Prefix};

use windows::Win32::Foundation::ERROR_SUCCESS;
use windows::Win32::Storage::FileSystem::{GetDriveTypeW, GetLogicalDrives};
use windows::Win32::System::Registry::{
    HKEY, HKEY_CURRENT_USER, KEY_READ, RRF_RT_REG_SZ, RegCloseKey, RegEnumKeyExW, RegGetValueW,
    RegOpenKeyExW,
};
use windows::core::{HSTRING, PWSTR};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DriveKind {
    Local,
    Removable,
    Network,
    Optical,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Drive {
    pub root: PathBuf,
    pub kind: DriveKind,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CloudAccount {
    /// "OneDrive - Personal" or the name of the organization.
    pub name: String,
    pub folder: PathBuf,
}

/// Lists drive letters, including mapped drives that are disconnected at the moment.
pub fn drives() -> Vec<Drive> {
    // SAFETY: no arguments.
    let mask = unsafe { GetLogicalDrives() };
    let mut drives: Vec<Drive> = (b'A'..=b'Z')
        .filter(|letter| mask & (1 << (letter - b'A')) != 0)
        .filter_map(|letter| {
            let root = format!(r"{}:\", letter as char);
            // SAFETY: a null-terminated root path.
            let kind = match unsafe { GetDriveTypeW(&HSTRING::from(&root)) } {
                2 => DriveKind::Removable,
                3 | 6 => DriveKind::Local,
                4 => DriveKind::Network,
                5 => DriveKind::Optical,
                _ => return None,
            };
            Some(Drive {
                root: root.into(),
                kind,
            })
        })
        .collect();
    for letter in subkeys("Network") {
        let root = PathBuf::from(format!(r"{}:\", letter.to_uppercase()));
        if !drives.iter().any(|drive| drive.root == root) {
            drives.push(Drive {
                root,
                kind: DriveKind::Network,
            });
        }
    }
    drives.sort_by(|a, b| a.root.cmp(&b.root));
    drives
}

pub fn is_network(path: &Path, drives: &[Drive]) -> bool {
    let unc = matches!(
        path.components().next(),
        Some(Component::Prefix(p))
            if matches!(p.kind(), Prefix::UNC(..) | Prefix::VerbatimUNC(..))
    );
    unc || drives
        .iter()
        .any(|drive| drive.kind == DriveKind::Network && path.starts_with(&drive.root))
}

/// Work and personal accounts that have a sync folder on this PC.
pub fn onedrive_accounts() -> Vec<CloudAccount> {
    const ACCOUNTS: &str = r"Software\Microsoft\OneDrive\Accounts";
    let mut accounts: Vec<CloudAccount> = subkeys(ACCOUNTS)
        .iter()
        .filter_map(|id| {
            let key = format!(r"{ACCOUNTS}\{id}");
            let name = value(&key, "DisplayName");
            Some(CloudAccount {
                name: format!("OneDrive - {}", name.as_deref().unwrap_or("Personal")),
                folder: value(&key, "UserFolder")?.into(),
            })
        })
        .collect();
    accounts.sort_by(|a, b| a.name.cmp(&b.name));
    accounts
}

fn subkeys(path: &str) -> Vec<String> {
    let mut key = HKEY::default();
    // SAFETY: a null-terminated path and a valid out pointer. Opened for reading only.
    let opened = unsafe {
        RegOpenKeyExW(
            HKEY_CURRENT_USER,
            &HSTRING::from(path),
            None,
            KEY_READ,
            &mut key,
        )
    };
    if opened != ERROR_SUCCESS {
        return Vec::new();
    }
    let mut names = Vec::new();
    for index in 0.. {
        // Registry key names have at most 255 characters.
        let mut buffer = [0u16; 256];
        let mut length = buffer.len() as u32;
        // SAFETY: `length` is the capacity of `buffer` in characters.
        let status = unsafe {
            RegEnumKeyExW(
                key,
                index,
                Some(PWSTR(buffer.as_mut_ptr())),
                &mut length,
                None,
                None,
                None,
                None,
            )
        };
        if status != ERROR_SUCCESS {
            break;
        }
        names.push(String::from_utf16_lossy(&buffer[..length as usize]));
    }
    // SAFETY: opened above and closed once.
    let _ = unsafe { RegCloseKey(key) };
    names
}

/// `None` if the value is missing or empty.
fn value(key: &str, name: &str) -> Option<String> {
    let mut buffer = [0u16; 1024];
    let mut size = size_of_val(&buffer) as u32;
    // SAFETY: `size` is the byte length of `buffer`. The result is null-terminated.
    let status = unsafe {
        RegGetValueW(
            HKEY_CURRENT_USER,
            &HSTRING::from(key),
            &HSTRING::from(name),
            RRF_RT_REG_SZ,
            None,
            Some(buffer.as_mut_ptr().cast()),
            Some(&mut size),
        )
    };
    let text = buffer.split(|unit| *unit == 0).next()?;
    (status == ERROR_SUCCESS && !text.is_empty()).then(|| String::from_utf16_lossy(text))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn finds_the_system_drive_and_network_paths() {
        let drives = drives();
        let system = drives.iter().find(|d| d.root == Path::new(r"C:\"));
        assert_eq!(system.unwrap().kind, DriveKind::Local);
        assert!(!is_network(Path::new(r"C:\x"), &drives));
        assert!(is_network(Path::new(r"\\server\share\x"), &drives));
    }
}
