// Copyright (c) 2026 Buddhimal Chamod Madagedara. All rights reserved.

//! Starts other programs. These calls may block, so run them on a background thread.

use std::ffi::OsString;
use std::io::{Error, ErrorKind, Result};
use std::os::windows::process::CommandExt;
use std::path::{Path, PathBuf};
use std::process::Command;

use bcm_core::settings::CustomButton;

/// Opens a file with its default app. Explorer does the work, so third-party shell
/// extensions are not loaded into this process.
pub fn open(file: &Path) -> Result<()> {
    Command::new(windows_folder()?.join("explorer.exe"))
        .raw_arg(quoted(file)?)
        .spawn()
        .map(drop)
}

/// Opens the page of the Windows settings that removes temporary files.
pub fn storage_settings() -> Result<()> {
    Command::new(windows_folder()?.join("explorer.exe"))
        .arg("ms-settings:storagesense")
        .spawn()
        .map(drop)
}

/// Opens the page of the Windows settings with the switch for transparency.
pub fn color_settings() -> Result<()> {
    Command::new(windows_folder()?.join("explorer.exe"))
        .arg("ms-settings:personalization-colors")
        .spawn()
        .map(drop)
}

/// Opens a page in the user's browser. Only for addresses that are written in this program.
pub fn web_page(address: &'static str) -> Result<()> {
    Command::new(windows_folder()?.join("explorer.exe"))
        .arg(address)
        .spawn()
        .map(drop)
}

/// Opens Windows Terminal in a folder, or PowerShell if Terminal is not installed.
pub fn terminal(folder: &Path) -> Result<()> {
    // The folder is passed as the working directory, because Windows Terminal gives some
    // characters that are valid in names, such as ";", a special meaning in arguments.
    let terminal = Command::new("wt.exe")
        .args(["-d", "."])
        .current_dir(folder)
        .spawn();
    match terminal {
        Err(error) if error.kind() == ErrorKind::NotFound => {
            const CREATE_NEW_CONSOLE: u32 = 0x10;
            let shell = r"System32\WindowsPowerShell\v1.0\powershell.exe";
            Command::new(windows_folder()?.join(shell))
                .current_dir(folder)
                .creation_flags(CREATE_NEW_CONSOLE)
                .spawn()
                .map(drop)
        }
        result => result.map(drop),
    }
}

/// Starts the program of a toolbar button. No command line is put together as text, so names
/// of files cannot add arguments or commands.
pub fn program(button: &CustomButton, folder: &Path, files: &[PathBuf]) -> Result<()> {
    Command::new(&button.program)
        .args(arguments(&button.arguments, folder, files))
        .current_dir(folder)
        .spawn()
        .map(drop)
}

fn arguments(arguments: &[String], folder: &Path, files: &[PathBuf]) -> Vec<OsString> {
    let mut result = Vec::new();
    for argument in arguments {
        match argument.as_str() {
            "{files}" => result.extend(files.iter().map(|file| file.clone().into_os_string())),
            "{folder}" => result.push(folder.as_os_str().to_owned()),
            other => result.push(other.into()),
        }
    }
    result
}

fn windows_folder() -> Result<PathBuf> {
    std::env::var_os("SystemRoot")
        .map(PathBuf::from)
        .ok_or_else(|| Error::new(ErrorKind::NotFound, "SystemRoot is not set"))
}

/// Windows names cannot contain quotes, so a quoted path cannot be split or extended.
fn quoted(path: &Path) -> Result<OsString> {
    if !path.is_absolute() || path.as_os_str().to_string_lossy().contains('"') {
        return Err(Error::new(ErrorKind::InvalidInput, "not a full path"));
    }
    let mut text = OsString::from("\"");
    text.push(path);
    text.push("\"");
    Ok(text)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn placeholders_stay_whole_arguments() {
        let given = ["-x", "{files}", "{folder}"].map(str::to_owned);
        let files = [
            PathBuf::from(r"C:\a b.txt"),
            PathBuf::from(r"C:\-y {folder}.txt"),
        ];
        let result = arguments(&given, Path::new(r"C:\f"), &files);
        let expected = ["-x", r"C:\a b.txt", r"C:\-y {folder}.txt", r"C:\f"];
        assert_eq!(result, expected);
    }

    #[test]
    fn only_full_paths_without_quotes_are_accepted() {
        let quote = |path: &str| quoted(Path::new(path)).ok();
        assert_eq!(quote(r"C:\a b, c.txt"), Some(r#""C:\a b, c.txt""#.into()));
        assert_eq!(quote(r"/select,C:\"), None);
        assert_eq!(quote(r#"C:\a" /x "b"#), None);
    }
}
