// Copyright (c) 2026 Buddhimal Chamod Madagedara. MIT License.

//! What Windows knows about the program: an entry in the start menu, one in the list of installed
//! apps, and one in the list of default apps. All only for this user.

use std::ffi::OsString;
use std::os::windows::ffi::OsStringExt;
use std::path::{Path, PathBuf};

use apilage_core::old_name;
use apilage_core::provenance::DEVELOPER;
use windows::Win32::System::Com::{
    CLSCTX_INPROC_SERVER, COINIT_APARTMENTTHREADED, CoCreateInstance, CoInitializeEx,
    CoTaskMemFree, IPersistFile, STGM_READ,
};
use windows::Win32::UI::Shell::{
    FOLDERID_Desktop, IShellLinkW, KF_FLAG_DEFAULT, SHCNE_ASSOCCHANGED, SHCNF_IDLIST,
    SHChangeNotify, SHGetKnownFolderPath, ShellLink,
};
use windows::core::{HSTRING, Interface, Result};
use windows_registry::Key;

use crate::files::PROGRAM;

const APPS: &str = r"Software\Microsoft\Windows\CurrentVersion\Uninstall";
pub const SETUP: &str = "apilage-setup.exe";

/// The list of programs that can be chosen under "Default apps".
const REGISTERED: &str = r"Software\RegisteredApplications";
const CLASSES: &str = r"Software\Classes";

/// How Windows knows one of our programs.
pub struct Names {
    own: &'static str,
    program: &'static str,
    /// The class for archives.
    archive: &'static str,
}

const OWN: &str = "APILAGEFile";
pub const NEW: Names = Names {
    own: OWN,
    program: PROGRAM,
    archive: "APILAGEFile.Archive.1",
};
/// The version with the old name, which this one replaces.
pub const OLD: Names = Names {
    own: old_name::NAME,
    program: old_name::PROGRAM,
    archive: old_name::ARCHIVE,
};

impl Names {
    fn about(&self) -> String {
        format!(r"Software\{}", self.own)
    }

    fn archive(&self) -> String {
        format!(r"{CLASSES}\{}", self.archive)
    }

    fn app(&self) -> String {
        format!(r"{APPS}\{}", self.own)
    }

    fn link(&self) -> String {
        format!("{}.lnk", self.own)
    }
}

/// What the program opens like a folder. Windows has no such choice for folders themselves.
const ENDINGS: [&str; 12] = [
    ".zip", ".cbz", ".7z", ".cb7", ".rar", ".cbr", ".tar", ".tgz", ".tbz2", ".txz", ".iso", ".cab",
];

pub fn shortcut(names: &Names) -> Option<PathBuf> {
    let data = PathBuf::from(std::env::var_os("APPDATA")?);
    let menu = data.join(r"Microsoft\Windows\Start Menu\Programs");
    Some(menu.join(names.link()))
}

/// The desktop can be in OneDrive, so only Windows knows its folder.
pub fn desktop_shortcut(names: &Names) -> Option<PathBuf> {
    // SAFETY: Windows gives a null-terminated text, which is freed once.
    unsafe {
        let name = SHGetKnownFolderPath(&FOLDERID_Desktop, KF_FLAG_DEFAULT, None).ok()?;
        let path = PathBuf::from(OsString::from_wide(name.as_wide()));
        CoTaskMemFree(Some(name.0.cast()));
        Some(path.join(names.link()))
    }
}

/// Whether the shortcut starts a program with our name.
pub fn is_ours(shortcut: &Path) -> bool {
    target(shortcut).is_ok_and(|target| target.ends_with(PROGRAM))
}

/// Whether the shortcut starts the program in this folder.
pub fn leads_to(shortcut: &Path, folder: &Path, names: &Names) -> bool {
    let program = folder.join(names.program);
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
/// Whether folders open with the program in this folder.
pub fn opens_folders(root: &Key, folder: &Path, names: &Names) -> bool {
    let program = folder.join(names.program).display().to_string();
    let shell = format!(r"{CLASSES}\Directory\shell");
    let verb = root.open(&shell).and_then(|key| key.get_string(""));
    verb.is_ok_and(|verb| {
        let command = root.open(format!(r"{shell}\{verb}\command"));
        let command = command.and_then(|key| key.get_string(""));
        let start = format!("\"{program}\"").to_lowercase();
        command.is_ok_and(|command| command.to_lowercase().starts_with(&start))
    })
}

pub fn installed_at(root: &Key, names: &Names) -> Option<PathBuf> {
    let key = root.open(names.app()).ok()?;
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
    let key = root.create(NEW.app())?;
    let setup = folder.join(SETUP);
    let text = |path: &Path| path.display().to_string();
    key.set_string("DisplayName", OWN)?;
    key.set_string("DisplayVersion", env!("CARGO_PKG_VERSION"))?;
    key.set_string("Publisher", DEVELOPER)?;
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

pub fn remove_from_apps(root: &Key, names: &Names) -> Result<()> {
    let path = names.app();
    match root.open(&path) {
        Ok(_) => root.remove_tree(&path),
        Err(_) => Ok(()),
    }
}

/// Lets the user choose the program for archives in the settings of Windows. Nothing opens with it
/// before that. See <https://learn.microsoft.com/windows/win32/shell/default-programs>.
pub fn offer_as_default(root: &Key, folder: &Path) -> Result<()> {
    let program = folder.join(PROGRAM).display().to_string();
    let icon = format!("\"{program}\",0");
    let archive = root.create(NEW.archive())?;
    archive.set_string("", "Archive")?;
    archive.create("DefaultIcon")?.set_string("", &icon)?;
    let command = archive.create(r"shell\open\command")?;
    command.set_string("", format!("\"{program}\" \"%1\""))?;

    let about = format!(r"{}\Capabilities", NEW.about());
    let capabilities = root.create(&about)?;
    capabilities.set_string("ApplicationName", OWN)?;
    // Without a description, Windows leaves the program out.
    capabilities.set_string("ApplicationDescription", "File manager")?;
    capabilities.set_string("ApplicationIcon", &icon)?;
    let files = capabilities.create("FileAssociations")?;
    for ending in ENDINGS {
        files.set_string(ending, NEW.archive)?;
    }
    root.create(REGISTERED)?.set_string(OWN, about)
}

pub fn remove_from_defaults(root: &Key, names: &Names) -> Result<()> {
    if let Ok(list) = root.open(REGISTERED)
        && list.get_string(names.own).is_ok()
    {
        // Opened again, because that was only for reading.
        root.create(REGISTERED)?.remove_value(names.own)?;
    }
    for own in [names.about(), names.archive()] {
        if root.open(&own).is_ok() {
            root.remove_tree(&own)?;
        }
    }
    Ok(())
}

/// Windows reads its lists again.
pub fn tell_windows() {
    // SAFETY: this event has no items.
    unsafe { SHChangeNotify(SHCNE_ASSOCCHANGED, SHCNF_IDLIST, None, None) };
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_archives_that_the_program_opens_are_offered() {
        for ending in ENDINGS {
            let name = format!("a{ending}");
            assert!(
                apilage_archive::Format::of(Path::new(&name)).is_some(),
                "{name}"
            );
        }
    }

    #[test]
    #[ignore = "writes to the registry, so it runs only in CI"]
    fn the_offer_is_made_and_taken_back_completely() {
        assert!(std::env::var_os("GITHUB_ACTIONS").is_some());
        const PLACE: &str = r"Software\APILAGEFile setup test";
        let root = windows_registry::CURRENT_USER.create(PLACE).unwrap();
        remove_from_defaults(&root, &NEW).unwrap();
        root.create(REGISTERED)
            .unwrap()
            .set_string("Other", "x")
            .unwrap();
        // The second time is an update.
        for folder in [r"C:\old", r"C:\new one"] {
            offer_as_default(&root, Path::new(folder)).unwrap();
        }
        let about = root.open(REGISTERED).unwrap().get_string(OWN).unwrap();
        let capabilities = root.open(about).unwrap();
        let about = capabilities.get_string("ApplicationDescription");
        assert!(!about.unwrap().is_empty());
        let class = capabilities.open("FileAssociations").unwrap();
        let class = class.get_string(".zip").unwrap();
        let command = format!(r"Software\Classes\{class}\shell\open\command");
        let command = root.open(command).unwrap().get_string("").unwrap();
        assert_eq!(command, r#""C:\new one\apilagefile.exe" "%1""#);

        // The version with the old name has its own entries.
        remove_from_defaults(&root, &OLD).unwrap();
        assert!(root.open(NEW.about()).is_ok() && root.open(NEW.archive()).is_ok());

        let folder = Path::new(r"C:\new one");
        assert!(!opens_folders(&root, folder, &NEW));
        let shell = root.create(format!(r"{CLASSES}\Directory\shell")).unwrap();
        shell.set_string("", "mine").unwrap();
        let command = shell.create(r"mine\command").unwrap();
        let program = folder.join(PROGRAM).display().to_string();
        let line = format!("\"{}\" \"%1\"", program.to_uppercase());
        command.set_string("", line).unwrap();
        assert!(opens_folders(&root, folder, &NEW));
        assert!(!opens_folders(&root, folder, &OLD));
        assert!(!opens_folders(&root, Path::new(r"C:\new"), &NEW));

        remove_from_defaults(&root, &NEW).unwrap();
        assert!(root.open(NEW.about()).is_err() && root.open(NEW.archive()).is_err());
        let list = root.open(REGISTERED).unwrap();
        assert!(list.get_string(OWN).is_err() && list.get_string("Other").is_ok());
        windows_registry::CURRENT_USER.remove_tree(PLACE).unwrap();
    }

    #[test]
    fn shortcuts_lead_to_their_program() {
        let root = tempfile::tempdir().unwrap();
        let root = std::fs::canonicalize(root.path()).unwrap();
        let root = PathBuf::from(root.to_str().unwrap().trim_start_matches(r"\\?\"));
        let (folder, link) = (root.join("app"), root.join("x.lnk"));
        std::fs::create_dir_all(&folder).unwrap();
        std::fs::write(folder.join(PROGRAM), "").unwrap();
        make_shortcut(&link, &folder).unwrap();
        assert!(is_ours(&link) && leads_to(&link, &folder, &NEW));
        assert!(!leads_to(&link, &folder, &OLD));
        assert!(!leads_to(&link, &root, &NEW) && !is_ours(&root.join("none.lnk")));
        std::fs::remove_dir_all(root).unwrap();
    }
}
