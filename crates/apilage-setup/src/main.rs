// Copyright (c) 2026 Buddhimal Chamod Madagedara. MIT License.
#![windows_subsystem = "windows"]

//! Installs APILAGEFile for the user who runs it, without administrator rights. The files are a
//! ZIP package at the end of this program.
//!
//! `/silent` asks nothing, `/desktop` adds a shortcut there without asking, `/uninstall` removes
//! the program, and `/folder <path>` uses another folder. `/classic` shows the plain wizard of
//! Windows, if our own window is not drawn well. The settings of the user always stay.

mod files;
mod window;
mod windows_entries;
mod wizard;

use std::fs::File;
use std::path::{Path, PathBuf};
use std::process::{Command, ExitCode};
use std::sync::Arc;
use std::time::Duration;

use apilage_core::old_name;
use apilage_core::provenance::AUTHOR;
use windows::Win32::UI::HiDpi::{
    DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2, SetProcessDpiAwarenessContext,
};
use windows::Win32::UI::WindowsAndMessaging::{
    IDYES, MB_ICONERROR, MB_ICONINFORMATION, MB_ICONQUESTION, MB_OK, MB_YESNO, MESSAGEBOX_STYLE,
    MessageBoxW,
};
use windows::core::{HSTRING, w};
use windows_registry::{CURRENT_USER, LOCAL_MACHINE};

use crate::files::PROGRAM;
use crate::windows_entries::{NEW, Names, OLD, SETUP};
use crate::wizard::{Choice, Wizard};

#[derive(Debug, Default, PartialEq, Eq)]
struct Order {
    silent: bool,
    desktop: bool,
    uninstall: bool,
    classic: bool,
    /// Set by ourselves: this is the copy that can remove the original.
    copy: bool,
    folder: Option<PathBuf>,
}

impl Order {
    fn parse(mut values: impl Iterator<Item = std::ffi::OsString>) -> Option<Self> {
        let mut order = Self::default();
        while let Some(value) = values.next() {
            match value.to_str()? {
                "/silent" => order.silent = true,
                "/desktop" => order.desktop = true,
                "/uninstall" => order.uninstall = true,
                "/classic" => order.classic = true,
                "/copy" => order.copy = true,
                "/folder" => order.folder = Some(std::path::absolute(values.next()?).ok()?),
                _ => return None,
            }
        }
        Some(order)
    }
}

fn show(text: &str, style: MESSAGEBOX_STYLE) -> bool {
    // SAFETY: both texts are null-terminated and live through the call.
    unsafe { MessageBoxW(None, &HSTRING::from(text), w!("APILAGEFile"), style) == IDYES }
}

fn usual_folder() -> Result<PathBuf, String> {
    let data = std::env::var_os("LOCALAPPDATA").ok_or("LOCALAPPDATA is not set")?;
    Ok(PathBuf::from(data).join(r"Programs\APILAGEFile"))
}

/// This program itself, which has the files at its end.
fn package() -> Result<File, String> {
    let program = std::env::current_exe().map_err(|error| error.to_string())?;
    File::open(program).map_err(|error| error.to_string())
}

/// Windows 10 22H2 is the oldest version that the program is made for.
fn note_for_old_windows() -> Option<String> {
    const OLDEST: u32 = 19045;
    let key = LOCAL_MACHINE
        .open(r"SOFTWARE\Microsoft\Windows NT\CurrentVersion")
        .ok()?;
    let build: u32 = key.get_string("CurrentBuildNumber").ok()?.parse().ok()?;
    (build < OLDEST).then(|| {
        "This version of Windows is older than Windows 10 22H2. APILAGEFile may not work on it."
            .to_owned()
    })
}

/// A program without a window would go on with its old files, and nobody could close it. One
/// with a window ends when that is closed. If it does not work, what follows tells it.
fn end_background(folder: &Path, program: &str) {
    let mut command = Command::new(folder.join(program));
    let _ = command.arg("--end-background").status();
}

/// Waits a moment until programs that are ending have ended.
fn is_closed(folder: &Path) -> bool {
    for _ in 0..50 {
        if !files::is_running(folder) {
            return true;
        }
        std::thread::sleep(Duration::from_millis(100));
    }
    !files::is_running(folder)
}

/// Where the version with the old name is installed.
fn old_version() -> Option<PathBuf> {
    windows_entries::installed_at(CURRENT_USER, &OLD)
        .filter(|folder| files::installed(folder).is_some())
}

/// Otherwise there would be two of the same program. Folders that have opened with the old one
/// open with the new one then.
fn replace_old_version(old: &Path, folder: &Path) -> Result<(), String> {
    if windows_entries::opens_folders(CURRENT_USER, old, &OLD) {
        let over = Command::new(folder.join(PROGRAM))
            .arg("--instead-of-explorer")
            .status();
        if !over.is_ok_and(|status| status.success()) {
            return Err("Folders still open with it.".to_owned());
        }
    }
    let same = std::fs::canonicalize(old).ok() == std::fs::canonicalize(folder).ok();
    let desktop = own_desktop_shortcut(old, &OLD);
    if !same {
        files::remove(old)?;
    }
    remove_entries(desktop, &OLD)
}

/// Only if it starts the program in this folder.
fn own_desktop_shortcut(folder: &Path, names: &Names) -> Option<PathBuf> {
    windows_entries::desktop_shortcut(names)
        .filter(|shortcut| windows_entries::leads_to(shortcut, folder, names))
}

fn remove_entries(desktop: Option<PathBuf>, names: &Names) -> Result<(), String> {
    let shortcuts = [desktop, windows_entries::shortcut(names)];
    for shortcut in shortcuts.into_iter().flatten() {
        let _ = std::fs::remove_file(shortcut);
    }
    let offer = windows_entries::remove_from_defaults(CURRENT_USER, names);
    windows_entries::tell_windows();
    let apps = windows_entries::remove_from_apps(CURRENT_USER, names);
    offer.and(apps).map_err(|error| error.message())
}

fn install(choice: &Choice, progress: &dyn Fn(u32)) -> Result<(), String> {
    let folder = &choice.folder;
    let old = old_version();
    if let Some(old) = &old {
        end_background(old, old_name::PROGRAM);
        if !is_closed(old) {
            return Err(format!(
                "{} is running, the version with the old name. Close it first.",
                old_name::NAME
            ));
        }
    }
    files::install(package()?, folder, progress)?;
    end_background(folder, PROGRAM);
    let names = files::installed(folder).unwrap_or_default();
    let sizes = names.iter().map(|name| folder.join(name).metadata());
    let bytes = sizes.flatten().map(|details| details.len()).sum();
    let entries = || {
        if let Some(shortcut) = windows_entries::shortcut(&NEW) {
            windows_entries::make_shortcut(&shortcut, folder)?;
        }
        if let Some(shortcut) = windows_entries::desktop_shortcut(&NEW).filter(|_| choice.desktop) {
            // Something else with this name belongs to the user.
            if !shortcut.exists() || windows_entries::is_ours(&shortcut) {
                windows_entries::make_shortcut(&shortcut, folder)?;
            }
        }
        windows_entries::add_to_apps(CURRENT_USER, folder, bytes)?;
        windows_entries::offer_as_default(CURRENT_USER, folder)
    };
    let result = entries();
    windows_entries::tell_windows();
    result.map_err(|error| format!("The files are installed, but: {}", error.message()))?;
    match old {
        Some(old) => replace_old_version(&old, folder).map_err(|error| {
            format!(
                "The files are installed, but {} is still there, too. {error}",
                old_name::NAME
            )
        }),
        None => Ok(()),
    }
}

/// A running program cannot remove itself, so a copy of it does the work.
fn hand_over(folder: &Path, silent: bool) -> Result<(), String> {
    let program = std::env::current_exe().map_err(|error| error.to_string())?;
    let copy = std::env::temp_dir().join(format!("apilage-uninstall-{}.exe", std::process::id()));
    std::fs::copy(program, &copy).map_err(|error| error.to_string())?;
    let mut command = Command::new(copy);
    command.args(["/uninstall", "/copy", "/folder"]).arg(folder);
    if silent {
        command.arg("/silent");
    }
    // Any folder but the one that is removed.
    command.current_dir(std::env::temp_dir());
    command.spawn().map_err(|error| error.to_string())?;
    Ok(())
}

fn uninstall(folder: &Path) -> Result<bool, String> {
    if files::installed(folder).is_none() {
        return Err("APILAGEFile is not installed here.".to_owned());
    }
    end_background(folder, PROGRAM);
    // The program that has started this copy ends right now.
    if !is_closed(folder) {
        return Err("APILAGEFile is running. Close it first.".to_owned());
    }
    // Otherwise folders would open with a program that is gone.
    let back = Command::new(folder.join(PROGRAM))
        .arg("--back-to-explorer")
        .status();
    if !back.is_ok_and(|status| status.success()) {
        return Err("Folders could not be given back to File Explorer.".to_owned());
    }
    let desktop = own_desktop_shortcut(folder, &NEW);
    let empty = files::remove(folder)?;
    remove_entries(desktop, &NEW)?;
    Ok(empty)
}

fn install_with_wizard(folder: PathBuf, is_update: bool, classic: bool) -> Result<(), String> {
    let (license, bytes) = files::describe(package()?).map_err(|error| {
        format!("This setup program is not complete. Download it again.\n\n{error}")
    })?;
    let desktop = match is_update {
        true => windows_entries::desktop_shortcut(&NEW).is_some_and(|shortcut| shortcut.exists()),
        false => true,
    };
    // The user can choose another folder in the wizard.
    let used = Arc::new(std::sync::Mutex::new(folder.clone()));
    let place = used.clone();
    let wizard = Wizard {
        version: env!("CARGO_PKG_VERSION"),
        author: AUTHOR,
        choice: Choice { folder, desktop },
        is_update,
        replaces_old_name: old_version().is_some(),
        license,
        bytes,
        note: note_for_old_windows(),
        install: Arc::new(move |choice, progress| {
            place
                .lock()
                .unwrap_or_else(|lock| lock.into_inner())
                .clone_from(&choice.folder);
            install(choice, progress)
        }),
    };
    // Very old graphics cannot draw our own window. Then Windows draws one.
    let own = (!classic)
        .then(|| window::show(wizard.clone()).ok())
        .flatten();
    let start = match own {
        Some(start) => start,
        None => wizard::show(wizard).map_err(|error| error.message())?,
    };
    if start == Some(true) {
        let folder = used.lock().unwrap_or_else(|lock| lock.into_inner()).clone();
        let program = Command::new(folder.join(PROGRAM))
            .current_dir(&folder)
            .spawn();
        program.map_err(|error| error.to_string())?;
    }
    Ok(())
}

fn run(order: &Order) -> Result<(), String> {
    let quiet = order.silent;
    if !order.uninstall {
        // A new version goes to where the old one is.
        let before = windows_entries::installed_at(CURRENT_USER, &NEW)
            .filter(|folder| files::installed(folder).is_some());
        let known = order.folder.clone().or(before);
        let folder = known.map_or_else(usual_folder, Ok)?;
        let is_update = files::installed(&folder).is_some();
        if quiet {
            let had = old_version().and_then(|old| own_desktop_shortcut(&old, &OLD));
            let desktop = order.desktop || had.is_some();
            return install(&Choice { folder, desktop }, &|_| {});
        }
        return install_with_wizard(folder, is_update, order.classic);
    }
    let own = std::env::current_exe().map_err(|error| error.to_string())?;
    let beside = own.parent().ok_or("this program has no folder")?.to_owned();
    let folder = order.folder.clone().unwrap_or(beside);
    if order.copy {
        let empty = uninstall(&folder)?;
        let mut text = "APILAGEFile was removed. Your settings stay on this computer.".to_owned();
        if !empty {
            text += "\n\nThe folder has files that are not from APILAGEFile. They stay, too.";
        }
        if !quiet {
            show(&text, MB_OK | MB_ICONINFORMATION);
        }
        return Ok(());
    }
    let question = "Remove APILAGEFile from this computer? Your files and settings stay.";
    if quiet || show(question, MB_YESNO | MB_ICONQUESTION) {
        hand_over(&folder, quiet)?;
    }
    Ok(())
}

fn main() -> ExitCode {
    // SAFETY: called before any window. Without it, the pages would be blurred on sharp screens.
    let _ = unsafe { SetProcessDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2) };
    let Some(order) = Order::parse(std::env::args_os().skip(1)) else {
        show(
            &format!("{SETUP} [/silent] [/desktop] [/uninstall] [/classic] [/folder <path>]"),
            MB_OK | MB_ICONINFORMATION,
        );
        return ExitCode::from(2);
    };
    match run(&order) {
        Ok(()) => ExitCode::SUCCESS,
        Err(error) => {
            if !order.silent {
                show(&error, MB_OK | MB_ICONERROR);
            }
            ExitCode::FAILURE
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn orders_are_read_and_unknown_ones_refused() {
        let parse = |text: &str| Order::parse(text.split('|').map(Into::into));
        let order = parse(r"/silent|/folder|C:\a b").unwrap();
        assert!(order.silent && !order.uninstall && !order.desktop && !order.classic);
        assert!(parse("/classic").unwrap().classic);
        assert_eq!(order.folder, Some(r"C:\a b".into()));
        for bad in ["/folder", "--help", "/silent|x"] {
            assert_eq!(parse(bad), None, "{bad}");
        }
    }
}
