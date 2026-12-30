// Copyright (c) 2026 Buddhimal Chamod Madagedara. All rights reserved.

//! Finds drives and OneDrive folders. Reads the registry and drive types only.

use std::ffi::OsString;
use std::os::windows::ffi::OsStringExt;
use std::path::{Component, Path, PathBuf, Prefix};
use std::sync::{Mutex, PoisonError};
use std::time::{Duration, Instant};

use windows::Win32::Foundation::ERROR_SUCCESS;
use windows::Win32::Storage::FileSystem::{
    GetDiskFreeSpaceExW, GetDriveTypeW, GetLogicalDrives, GetVolumeInformationW,
};
use windows::Win32::System::Com::CoTaskMemFree;
use windows::Win32::System::Diagnostics::Debug::{SEM_FAILCRITICALERRORS, SetThreadErrorMode};
use windows::Win32::System::Registry::{
    HKEY, HKEY_CURRENT_USER, KEY_READ, RRF_RT_REG_SZ, RegCloseKey, RegEnumKeyExW, RegGetValueW,
    RegOpenKeyExW,
};
use windows::Win32::UI::Shell::{
    FOLDERID_Desktop, FOLDERID_Documents, FOLDERID_Downloads, FOLDERID_Music, FOLDERID_Pictures,
    FOLDERID_Videos, KF_FLAG_DONT_VERIFY, SHGetKnownFolderPath,
};
use windows::core::{HSTRING, PWSTR};

use crate::disk;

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
    /// Its name. Empty for network drives, because asking could take long.
    pub label: String,
    pub space: Option<Space>,
    /// A disk in a case of its own. Windows takes it for a part of this PC.
    pub external: bool,
}

/// In bytes. Rounded, so that it does not change all the time.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Space {
    pub free: u64,
    pub total: u64,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Known {
    Desktop,
    Downloads,
    Documents,
    Pictures,
    Music,
    Videos,
}

/// The user's own folders, wherever they are. Does not look at their contents.
pub fn known_folders() -> Vec<(Known, PathBuf)> {
    let folders = [
        (Known::Desktop, FOLDERID_Desktop),
        (Known::Downloads, FOLDERID_Downloads),
        (Known::Documents, FOLDERID_Documents),
        (Known::Pictures, FOLDERID_Pictures),
        (Known::Music, FOLDERID_Music),
        (Known::Videos, FOLDERID_Videos),
    ];
    let find = |id| {
        // SAFETY: `id` is a constant. The text is ours afterwards, and freed once.
        unsafe {
            let text = SHGetKnownFolderPath(&id, KF_FLAG_DONT_VERIFY, None).ok()?;
            let path = OsString::from_wide(text.as_wide());
            CoTaskMemFree(Some(text.as_ptr().cast()));
            Some(PathBuf::from(path))
        }
    };
    let found = folders.into_iter();
    found
        .filter_map(|(kind, id)| Some((kind, find(id)?)))
        .collect()
}

/// Only for drives of this computer, which answer at once.
fn describe(root: &Path) -> (String, Option<Space>) {
    const STEP: u64 = 64 << 20;
    let root = HSTRING::from(root);
    let mut name = [0u16; 261];
    let (mut free, mut total) = (0, 0);
    // SAFETY: the root is null-terminated, and all out pointers are valid. The mode is only
    // changed for this thread: an empty card reader must not show an error window.
    unsafe {
        let _ = SetThreadErrorMode(SEM_FAILCRITICALERRORS, None);
        let named = GetVolumeInformationW(&root, Some(&mut name), None, None, None, None);
        if named.is_err() {
            return (String::new(), None);
        }
        let read = GetDiskFreeSpaceExW(&root, Some(&mut free), Some(&mut total), None);
        let length = name.iter().position(|unit| *unit == 0).unwrap_or(0);
        let space = read.is_ok().then_some(Space {
            free: free / STEP * STEP,
            total,
        });
        (String::from_utf16_lossy(&name[..length]), space)
    }
}

/// Where Windows shows the files of Linux systems.
pub const LINUX: &str = r"\\wsl.localhost";

/// A sync folder, or a Linux system.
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
            let root = PathBuf::from(root);
            let (label, space) = match kind {
                DriveKind::Local | DriveKind::Removable => describe(&root),
                DriveKind::Network | DriveKind::Optical => Default::default(),
            };
            let external = kind == DriveKind::Local && disk::is_external(letter as char);
            Some(Drive {
                root,
                kind,
                label,
                space,
                external,
            })
        })
        .collect();
    for letter in subkeys("Network") {
        let root = PathBuf::from(format!(r"{}:\", letter.to_uppercase()));
        if !drives.iter().any(|drive| drive.root == root) {
            drives.push(Drive {
                root,
                kind: DriveKind::Network,
                label: String::new(),
                space: None,
                external: false,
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
    unc || crate::shares::is_server(path)
        || drives
            .iter()
            .any(|drive| drive.kind == DriveKind::Network && path.starts_with(&drive.root))
}

/// The name that "Google Drive for desktop" gives to its drive.
const GOOGLE: &str = "Google Drive";

impl Drive {
    /// Whether somebody can take it out while the PC runs.
    pub fn is_pluggable(&self) -> bool {
        self.external || matches!(self.kind, DriveKind::Removable | DriveKind::Optical)
    }

    /// Whether the files are on the internet, although Windows takes it for a drive of this PC.
    pub fn is_online(&self) -> bool {
        self.kind == DriveKind::Local && self.label.starts_with(GOOGLE)
    }
}

/// Whether files here may come from the internet when they are read, without a mark on them.
/// Google Drive has no such mark, so nothing on its drive is read without being asked for.
pub fn is_streamed(folder: &Path) -> bool {
    /// Letters can go to other drives, so nothing is remembered for long.
    const REMEMBERED: Duration = Duration::from_secs(20);
    static KNOWN: Mutex<[Option<(Instant, bool)>; 26]> = Mutex::new([None; 26]);
    let Some(Component::Prefix(prefix)) = folder.components().next() else {
        return false;
    };
    let (Prefix::Disk(letter) | Prefix::VerbatimDisk(letter)) = prefix.kind() else {
        return false;
    };
    let place = usize::from(letter.to_ascii_uppercase().wrapping_sub(b'A'));
    let known = |known: &[Option<(Instant, bool)>; 26]| {
        let (time, streamed) = (*known.get(place)?)?;
        (time.elapsed() < REMEMBERED).then_some(streamed)
    };
    let lock = || KNOWN.lock().unwrap_or_else(PoisonError::into_inner);
    if let Some(streamed) = known(&lock()) {
        return streamed;
    }
    let root = PathBuf::from(format!(r"{}:\", letter as char));
    // SAFETY: a null-terminated root path.
    let local = matches!(
        unsafe { GetDriveTypeW(&HSTRING::from(root.as_path())) },
        3 | 6
    );
    let streamed = local && describe(&root).0.starts_with(GOOGLE);
    if let Some(known) = lock().get_mut(place) {
        *known = Some((Instant::now(), streamed));
    }
    streamed
}

/// The folders of Dropbox, which it writes into a file for other programs.
pub fn dropbox_accounts() -> Vec<CloudAccount> {
    let places = ["LOCALAPPDATA", "APPDATA"].into_iter();
    let texts = places.filter_map(|variable| {
        let file = PathBuf::from(std::env::var_os(variable)?).join(r"Dropbox\info.json");
        std::fs::read_to_string(file).ok()
    });
    texts
        .map(|text| dropbox_in(&text))
        .next()
        .unwrap_or_default()
}

fn dropbox_in(text: &str) -> Vec<CloudAccount> {
    let accounts: serde_json::Value = serde_json::from_str(text).unwrap_or_default();
    let accounts = accounts.as_object().into_iter().flatten();
    let folders = accounts.filter_map(|(kind, account)| {
        let folder = PathBuf::from(account.get("path")?.as_str()?);
        let name = match kind.as_str() {
            "business" => "Dropbox - Business",
            _ => "Dropbox",
        };
        folder.is_absolute().then(|| CloudAccount {
            name: name.to_owned(),
            folder,
        })
    });
    folders.collect()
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

/// The Linux systems of this user in the Windows Subsystem for Linux: name and folder. Reads
/// only the registry, because looking into a folder starts the system.
pub fn linux_systems() -> Vec<CloudAccount> {
    linux_systems_in(r"Software\Microsoft\Windows\CurrentVersion\Lxss")
}

fn linux_systems_in(key: &str) -> Vec<CloudAccount> {
    let ids = subkeys(key);
    let names = ids
        .iter()
        .filter_map(|id| value(&format!(r"{key}\{id}"), "DistributionName"));
    let mut systems: Vec<CloudAccount> = names.filter_map(linux_system).collect();
    systems.sort_by(|a, b| a.name.cmp(&b.name));
    systems
}

/// `None` for systems that are only a part of another program.
fn linux_system(name: String) -> Option<CloudAccount> {
    let hidden = name.starts_with("docker-desktop") || name.contains(['\\', '/']);
    (!hidden).then(|| CloudAccount {
        folder: format!(r"{LINUX}\{name}\").into(),
        name,
    })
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
    fn cloud_folders_are_found() {
        let text = r#"{"personal": {"path": "C:\\Users\\me\\Dropbox", "host": 1},
            "business": {"path": "D:\\Work"}, "other": {}, "bad": {"path": "relative"}}"#;
        let mut found = dropbox_in(text);
        found.sort_by(|a, b| a.name.cmp(&b.name));
        assert_eq!(found.len(), 2);
        assert_eq!(found[0].folder, Path::new(r"C:\Users\me\Dropbox"));
        assert_eq!(found[1].name, "Dropbox - Business");
        assert!(dropbox_in("not json").is_empty() && dropbox_in("[1]").is_empty());
        for folder in [r"C:\Windows", r"\\?\C:\Windows", r"\\server\share", "x"] {
            assert!(!is_streamed(Path::new(folder)) && !is_streamed(Path::new(folder)));
        }
        let drive = |label: &str, kind| Drive {
            root: r"G:\".into(),
            kind,
            label: label.to_owned(),
            space: None,
            external: false,
        };
        assert!(drive("Google Drive", DriveKind::Local).is_online());
        assert!(!drive("Data", DriveKind::Local).is_online());
        assert!(!drive("Google Drive", DriveKind::Removable).is_online());
    }

    #[test]
    fn linux_systems_have_a_folder() {
        let folder = |name: &str| linux_system(name.to_owned()).map(|system| system.folder);
        assert_eq!(
            folder("Ubuntu-24.04"),
            Some(r"\\wsl.localhost\Ubuntu-24.04\".into())
        );
        let ubuntu = folder("Ubuntu").unwrap();
        assert!(is_network(&ubuntu, &[]) && ubuntu.parent().is_none());
        assert_eq!(folder("docker-desktop-data"), None);
        assert_eq!(folder(r"..\x"), None);
        assert!(linux_systems_in(r"Software\bcm-files-has-no-such-key").is_empty());
        for system in linux_systems() {
            assert!(is_network(&system.folder, &[]));
        }
    }

    #[test]
    fn finds_the_system_drive_and_network_paths() {
        let drives = drives();
        let system = drives.iter().find(|d| d.root == Path::new(r"C:\"));
        let system = system.unwrap();
        assert_eq!(system.kind, DriveKind::Local);
        let space = system.space.unwrap();
        assert!(space.free <= space.total && space.total > 0);
        assert!(known_folders().iter().all(|(_, path)| path.is_absolute()));
        assert!(!is_network(Path::new(r"C:\x"), &drives));
        assert!(is_network(Path::new(r"\\server\share\x"), &drives));
    }
}
