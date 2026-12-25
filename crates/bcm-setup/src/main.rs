// Copyright (c) 2026 Buddhimal Chamod Madagedara. All rights reserved.
#![windows_subsystem = "windows"]

//! Installs BCM Files for the user who runs it, without administrator rights. The files are a
//! ZIP package at the end of this program.
//!
//! `/silent` asks nothing, `/uninstall` removes the program, and `/folder <path>` uses another
//! folder. The settings of the user always stay.

mod files;
mod windows_entries;

use std::fs::File;
use std::path::{Path, PathBuf};
use std::process::{Command, ExitCode};
use std::time::Duration;

use windows::Win32::UI::WindowsAndMessaging::{
    IDYES, MB_ICONERROR, MB_ICONINFORMATION, MB_ICONQUESTION, MB_OK, MB_YESNO, MESSAGEBOX_STYLE,
    MessageBoxW,
};
use windows::core::{HSTRING, w};
use windows_registry::CURRENT_USER;

use crate::files::PROGRAM;
use crate::windows_entries::SETUP;

#[derive(Debug, Default, PartialEq, Eq)]
struct Order {
    silent: bool,
    uninstall: bool,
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
                "/uninstall" => order.uninstall = true,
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
    unsafe { MessageBoxW(None, &HSTRING::from(text), w!("BCM Files"), style) == IDYES }
}

fn usual_folder() -> Result<PathBuf, String> {
    let data = std::env::var_os("LOCALAPPDATA").ok_or("LOCALAPPDATA is not set")?;
    Ok(PathBuf::from(data).join(r"Programs\BCM Files"))
}

fn install(folder: &Path) -> Result<(), String> {
    let program = std::env::current_exe().map_err(|error| error.to_string())?;
    let package = File::open(program).map_err(|error| error.to_string())?;
    files::install(package, folder)?;
    let names = files::installed(folder).unwrap_or_default();
    let sizes = names.iter().map(|name| folder.join(name).metadata());
    let bytes = sizes.flatten().map(|details| details.len()).sum();
    let entries = || {
        if let Some(shortcut) = windows_entries::shortcut() {
            windows_entries::make_shortcut(&shortcut, folder)?;
        }
        windows_entries::add_to_apps(CURRENT_USER, folder, bytes)
    };
    entries().map_err(|error| format!("The files are installed, but: {}", error.message()))
}

/// A running program cannot remove itself, so a copy of it does the work.
fn hand_over(folder: &Path, silent: bool) -> Result<(), String> {
    let program = std::env::current_exe().map_err(|error| error.to_string())?;
    let copy = std::env::temp_dir().join(format!("bcm-uninstall-{}.exe", std::process::id()));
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
        return Err("BCM Files is not installed here.".to_owned());
    }
    // The program that has started this copy ends right now.
    for _ in 0..50 {
        if !files::is_running(folder) {
            break;
        }
        std::thread::sleep(Duration::from_millis(100));
    }
    if files::is_running(folder) {
        return Err("BCM Files is running. Close it first.".to_owned());
    }
    // Otherwise folders would open with a program that is gone.
    let back = Command::new(folder.join(PROGRAM))
        .arg("--back-to-explorer")
        .status();
    if !back.is_ok_and(|status| status.success()) {
        return Err("Folders could not be given back to File Explorer.".to_owned());
    }
    let empty = files::remove(folder)?;
    if let Some(shortcut) = windows_entries::shortcut() {
        let _ = std::fs::remove_file(shortcut);
    }
    windows_entries::remove_from_apps(CURRENT_USER).map_err(|error| error.message())?;
    Ok(empty)
}

fn run(order: &Order) -> Result<(), String> {
    let quiet = order.silent;
    if !order.uninstall {
        let folder = order.folder.clone().map_or_else(usual_folder, Ok)?;
        let question = format!(
            "Install BCM Files {} for you?\n\n{}\n\nNo administrator is needed. Your settings \
             and files stay as they are.",
            env!("CARGO_PKG_VERSION"),
            folder.display()
        );
        if !quiet && !show(&question, MB_YESNO | MB_ICONQUESTION) {
            return Ok(());
        }
        install(&folder)?;
        let done = "BCM Files is installed. It is in the start menu.\n\nStart it now?";
        if !quiet && show(done, MB_YESNO | MB_ICONINFORMATION) {
            let program = Command::new(folder.join(PROGRAM)).spawn();
            program.map_err(|error| error.to_string())?;
        }
        return Ok(());
    }
    let own = std::env::current_exe().map_err(|error| error.to_string())?;
    let beside = own.parent().ok_or("this program has no folder")?.to_owned();
    let folder = order.folder.clone().unwrap_or(beside);
    if order.copy {
        let empty = uninstall(&folder)?;
        let mut text = "BCM Files was removed. Your settings stay on this computer.".to_owned();
        if !empty {
            text += "\n\nThe folder has files that are not from BCM Files. They stay, too.";
        }
        if !quiet {
            show(&text, MB_OK | MB_ICONINFORMATION);
        }
        return Ok(());
    }
    let question = "Remove BCM Files from this computer? Your files and settings stay.";
    if quiet || show(question, MB_YESNO | MB_ICONQUESTION) {
        hand_over(&folder, quiet)?;
    }
    Ok(())
}

fn main() -> ExitCode {
    let Some(order) = Order::parse(std::env::args_os().skip(1)) else {
        show(
            &format!("{SETUP} [/silent] [/uninstall] [/folder <path>]"),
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
        assert!(order.silent && !order.uninstall);
        assert_eq!(order.folder, Some(r"C:\a b".into()));
        for bad in ["/folder", "--help", "/silent|x"] {
            assert_eq!(parse(bad), None, "{bad}");
        }
    }
}
