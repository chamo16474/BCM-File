// Copyright (c) 2026 Buddhimal Chamod Madagedara. All rights reserved.

//! What Windows knows about the program: an entry in the start menu, and one in the list of
//! installed apps. Both only for this user.

use std::ffi::OsString;
use std::os::windows::ffi::OsStringExt;
use std::path::{Path, PathBuf};

use bcm_core::provenance::AUTHOR;
use windows::Win32::System::Com::{
    CLSCTX_INPROC_SERVER, COINIT_APARTMENTTHREADED, CoCreateInstance, CoInitializeEx,
    CoTaskMemFree, IPersistFile, STGM_READ,
};
use windows::Win32::UI::Shell::{
    FOLDERID_Desktop, IShellLinkW, KF_FLAG_DEFAULT, SHGetKnownFolderPath, ShellLink,
};
use windows::core::{HSTRING, Interface, Result};
use windows_registry::Key;

use crate::files::PROGRAM;

const APPS: &str = r"Software\Microsoft\Windows\CurrentVersion\Uninstall";
const OWN: &str = "BCM Files";
pub const SETUP: &str = "bcm-setup.exe";

pub fn shortcut() -> Option<PathBuf> {
    let data = PathBuf::from(std::env::var_os("APPDATA")?);
    Some(data.join(r"Microsoft\Windows\Start Menu\Programs\BCM Files.lnk"))
}

/// The desktop can be in OneDrive, so only Windows knows its folder.
pub fn desktop_shortcut() -> Option<PathBuf> {
    // SAFETY: Windows gives a null-terminated text, which is freed once.
    unsafe {
        let name = SHGetKnownFolderPath(&FOLDERID_Desktop, KF_FLAG_DEFAULT, None).ok()?;
        let path = PathBuf::from(OsString::from_wide(name.as_wide()));
        CoTaskMemFree(Some(name.0.cast()));
        Some(path.join("BCM Files.lnk"))
    }
}

/// Whether the shortcut starts a program with our name.
pub fn is_ours(shortcut: &Path) -> bool {
    target(shortcut).is_ok_and(|target| target.ends_with(PROGRAM))
}

/// Whether the shortcut starts the program in this folder.
pub fn leads_to(shortcut: &Path, folder: &Path) -> bool {
    let program = folder.join(PROGRAM);
    target(shortcut).is_ok_and(|target| target.as_os_str().eq_ignore_ascii_case(&program))
}

fn target(shortcut: &Path) -> Result<PathBuf> {
    let mut path = [0u16; 1024];
    // SAFETY: as in `make_shortcut`. The buffer is given with its size.
    unsafe {
        let _ = CoInitializeEx(None, COINIT_APARTMENTTHREADED);
        let link: IShellLinkW = CoCreateInstance(&ShellLink, None, CLSCTX_INPROC_SERVER)?;
        let file: IPersistFile = link.cast()?;
        file.Load(&HSTRING::from(shortcut), STGM_READ)?;
        link.GetPath(&mut path, std::ptr::null_mut(), 0)?;
    }
    let length = path.iter().position(|unit| *unit == 0).unwrap_or(0);
    Ok(OsString::from_wide(&path[..length]).into())
}

/// Where the list of apps says that it is installed.
pub fn installed_at(root: &Key) -> Option<PathBuf> {
    let key = root.open(format!(r"{APPS}\{OWN}")).ok()?;
    key.get_string("InstallLocation").ok().map(PathBuf::from)
}

pub fn make_shortcut(at: &Path, folder: &Path) -> Result<()> {
    let program = HSTRING::from(folder.join(PROGRAM).as_path());
    // SAFETY: all texts are null-terminated and live through the calls. COM is initialized on
    // this thread first, and stays so until the process ends.
    unsafe {
        let _ = CoInitializeEx(None, COINIT_APARTMENTTHREADED);
        let link: IShellLinkW = CoCreateInstance(&ShellLink, None, CLSCTX_INPROC_SERVER)?;
        link.SetPath(&program)?;
        link.SetWorkingDirectory(&HSTRING::from(folder))?;
        link.SetDescription(&HSTRING::from("File manager"))?;
        let file: IPersistFile = link.cast()?;
        file.Save(&HSTRING::from(at), true)
    }
}

/// `root` is the part of the registry that belongs to the user.
pub fn add_to_apps(root: &Key, folder: &Path, bytes: u64) -> Result<()> {
    let key = root.create(format!(r"{APPS}\{OWN}"))?;
    let setup = folder.join(SETUP);
    let text = |path: &Path| path.display().to_string();
    key.set_string("DisplayName", OWN)?;
    key.set_string("DisplayVersion", env!("CARGO_PKG_VERSION"))?;
    key.set_string("Publisher", AUTHOR)?;
    key.set_string("InstallLocation", text(folder))?;
    key.set_string("DisplayIcon", text(&folder.join(PROGRAM)))?;
    key.set_string(
        "UninstallString",
        format!("\"{}\" /uninstall", text(&setup)),
    )?;
    key.set_u32("EstimatedSize", u32::try_from(bytes / 1024).unwrap_or(0))?;
    key.set_u32("NoModify", 1)?;
    key.set_u32("NoRepair", 1)
}

pub fn remove_from_apps(root: &Key) -> Result<()> {
    let path = format!(r"{APPS}\{OWN}");
    match root.open(&path) {
        Ok(_) => root.remove_tree(&path),
        Err(_) => Ok(()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn shortcuts_lead_to_their_program() {
        let root = tempfile::tempdir().unwrap();
        let root = std::fs::canonicalize(root.path()).unwrap();
        let root = PathBuf::from(root.to_str().unwrap().trim_start_matches(r"\\?\"));
        let (folder, link) = (root.join("app"), root.join("x.lnk"));
        std::fs::create_dir_all(&folder).unwrap();
        std::fs::write(folder.join(PROGRAM), "").unwrap();
        make_shortcut(&link, &folder).unwrap();
        assert!(is_ours(&link) && leads_to(&link, &folder));
        assert!(!leads_to(&link, &root) && !is_ours(&root.join("none.lnk")));
        std::fs::remove_dir_all(root).unwrap();
    }
}
