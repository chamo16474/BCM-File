// Copyright (c) 2026 Buddhimal Chamod Madagedara. All rights reserved.

//! What Windows knows about the program: an entry in the start menu, and one in the list of
//! installed apps. Both only for this user.

use std::path::{Path, PathBuf};

use bcm_core::provenance::AUTHOR;
use windows::Win32::System::Com::{
    CLSCTX_INPROC_SERVER, COINIT_APARTMENTTHREADED, CoCreateInstance, CoInitializeEx, IPersistFile,
};
use windows::Win32::UI::Shell::{IShellLinkW, ShellLink};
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
