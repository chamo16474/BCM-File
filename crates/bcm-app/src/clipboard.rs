// Copyright (c) 2026 Buddhimal Chamod Madagedara. All rights reserved.

//! Files on the Windows clipboard, in the format that Explorer uses. Another program can
//! hold the clipboard for a while, so run these calls on a background thread.

use std::ffi::OsString;
use std::os::windows::ffi::{OsStrExt, OsStringExt};
use std::path::PathBuf;
use std::time::Duration;

use windows::Win32::Foundation::{GlobalFree, HANDLE, HGLOBAL, HWND};
use windows::Win32::System::DataExchange::{
    CloseClipboard, EmptyClipboard, GetClipboardData, GetClipboardSequenceNumber,
    IsClipboardFormatAvailable, OpenClipboard, RegisterClipboardFormatW, SetClipboardData,
};
use windows::Win32::System::Memory::{
    GMEM_MOVEABLE, GlobalAlloc, GlobalLock, GlobalSize, GlobalUnlock,
};
use windows::Win32::System::Ole::{CF_HDROP, CF_UNICODETEXT, DROPEFFECT_COPY, DROPEFFECT_MOVE};
use windows::Win32::UI::Shell::CFSTR_SHELLIDLIST;
use windows::Win32::UI::WindowsAndMessaging::{
    CreateWindowExW, DestroyWindow, HWND_MESSAGE, WINDOW_EX_STYLE, WINDOW_STYLE,
};
use windows::core::{Error, Result, w};

/// The size of the `DROPFILES` structure in front of the paths.
const HEADER: usize = 20;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Files {
    pub paths: Vec<PathBuf>,
    /// They are moved, not copied, when pasted.
    pub cut: bool,
}

/// The open clipboard. Nobody else can use it until this is dropped.
struct Clipboard(HWND);

impl Clipboard {
    fn open() -> Result<Self> {
        // Setting data needs an owner window. This one is invisible and receives nothing.
        // SAFETY: "STATIC" is a system class, and all other values are documented defaults.
        let window = unsafe {
            CreateWindowExW(
                WINDOW_EX_STYLE(0),
                w!("STATIC"),
                None,
                WINDOW_STYLE(0),
                0,
                0,
                0,
                0,
                Some(HWND_MESSAGE),
                None,
                None,
                None,
            )
        }?;
        let mut tries = 0;
        loop {
            // SAFETY: the window was created above, on this thread.
            match unsafe { OpenClipboard(Some(window)) } {
                Ok(()) => return Ok(Self(window)),
                // Another program is using it right now.
                Err(_) if tries < 20 => {
                    tries += 1;
                    std::thread::sleep(Duration::from_millis(25));
                }
                Err(error) => {
                    // SAFETY: created above, on this thread.
                    let _ = unsafe { DestroyWindow(window) };
                    return Err(error);
                }
            }
        }
    }

    fn set(&self, format: u32, bytes: &[u8]) -> Result<()> {
        // SAFETY: the block has the size of `bytes`, and is unlocked before it is handed over.
        // Windows owns it after success, so it is freed here only after a failure.
        unsafe {
            let block = GlobalAlloc(GMEM_MOVEABLE, bytes.len())?;
            let target = GlobalLock(block);
            let result = if target.is_null() {
                Err(Error::from_thread())
            } else {
                std::ptr::copy_nonoverlapping(bytes.as_ptr(), target.cast(), bytes.len());
                // Reports an error also when it worked and nothing is locked any more.
                let _ = GlobalUnlock(block);
                SetClipboardData(format, Some(HANDLE(block.0))).map(drop)
            };
            if result.is_err() {
                let _ = GlobalFree(Some(block));
            }
            result
        }
    }

    fn get(&self, format: u32) -> Option<Vec<u8>> {
        // SAFETY: the clipboard stays open during the copy, so the block stays valid.
        unsafe {
            IsClipboardFormatAvailable(format).ok()?;
            let block = HGLOBAL(GetClipboardData(format).ok()?.0);
            let source = GlobalLock(block);
            if source.is_null() {
                return None;
            }
            let bytes = std::slice::from_raw_parts(source.cast::<u8>(), GlobalSize(block)).to_vec();
            let _ = GlobalUnlock(block);
            Some(bytes)
        }
    }
}

impl Drop for Clipboard {
    fn drop(&mut self) {
        // SAFETY: opened and created by `open`, on this thread.
        unsafe {
            let _ = CloseClipboard();
            let _ = DestroyWindow(self.0);
        }
    }
}

fn effect_format() -> u32 {
    // SAFETY: the name is null-terminated. The number stays the same until sign-out.
    unsafe { RegisterClipboardFormatW(w!("Preferred DropEffect")) }
}

pub fn put(files: &Files) -> Result<()> {
    let clipboard = Clipboard::open()?;
    // SAFETY: the clipboard is open.
    unsafe { EmptyClipboard() }?;
    let effect = if files.cut {
        DROPEFFECT_MOVE
    } else {
        DROPEFFECT_COPY
    };
    // First the effect: files without it would be copied although they were cut.
    clipboard.set(effect_format(), &effect.0.to_le_bytes())?;
    clipboard.set(CF_HDROP.0.into(), &encode(&files.paths))
}

/// Puts a secret on the clipboard, but not into its history and not onto other devices.
pub fn put_secret(text: &str) -> Result<()> {
    let clipboard = Clipboard::open()?;
    // SAFETY: the clipboard is open.
    unsafe { EmptyClipboard() }?;
    // Documented under "Cloud Clipboard and Clipboard History Formats". Set before the text,
    // so that it is never there without them.
    for name in [
        w!("ExcludeClipboardContentFromMonitorProcessing"),
        w!("CanIncludeInClipboardHistory"),
        w!("CanUploadToCloudClipboard"),
    ] {
        // SAFETY: the name is null-terminated.
        let format = unsafe { RegisterClipboardFormatW(name) };
        clipboard.set(format, &0u32.to_le_bytes())?;
    }
    let units = text.encode_utf16().chain([0]);
    let bytes: Vec<u8> = units.flat_map(u16::to_le_bytes).collect();
    clipboard.set(CF_UNICODETEXT.0.into(), &bytes)
}

/// The files on the clipboard, and a number that changes when the clipboard does.
pub fn get() -> Result<Option<(Files, u32)>> {
    let clipboard = Clipboard::open()?;
    // SAFETY: takes no arguments.
    let number = unsafe { GetClipboardSequenceNumber() };
    let paths = clipboard
        .get(CF_HDROP.0.into())
        .and_then(|bytes| decode(&bytes))
        .filter(|paths| !paths.is_empty());
    let effect = clipboard.get(effect_format()).unwrap_or_default();
    let cut = effect
        .first_chunk::<4>()
        .is_some_and(|effect| u32::from_le_bytes(*effect) & DROPEFFECT_MOVE.0 != 0);
    Ok(paths.map(|paths| (Files { paths, cut }, number)))
}

/// Changes whenever anything is put on the clipboard. Reads only a number, so it never waits.
pub fn number() -> u32 {
    if cfg!(test) {
        // Other programs use the real one meanwhile.
        return 1;
    }
    // SAFETY: takes no arguments.
    unsafe { GetClipboardSequenceNumber() }
}

/// Whether there is something that can be pasted into a folder. Does not open the clipboard, so
/// nobody has to wait and every thread may ask.
pub fn has_files() -> bool {
    if cfg!(test) {
        // The clipboard of the user is none of the business of a test.
        return true;
    }
    // SAFETY: takes only a number, and the clipboard need not be open.
    let files = unsafe { IsClipboardFormatAvailable(u32::from(CF_HDROP.0)) };
    files.is_ok() || has_windows_items()
}

/// Whether there are items without paths, such as those of a phone in Explorer.
pub fn has_windows_items() -> bool {
    // SAFETY: the name is null-terminated, and the clipboard need not be open.
    unsafe {
        let format = RegisterClipboardFormatW(CFSTR_SHELLIDLIST);
        IsClipboardFormatAvailable(format).is_ok()
    }
}

/// Empties the clipboard after cut files were moved, unless it has changed since.
pub fn clear(number: u32) -> Result<()> {
    let _clipboard = Clipboard::open()?;
    // SAFETY: the clipboard is open.
    unsafe {
        if GetClipboardSequenceNumber() == number {
            EmptyClipboard()?;
        }
    }
    Ok(())
}

/// The `DROPFILES` structure: offset of the paths, a point (unused), and "paths are UTF-16".
/// Each path ends with a zero, and one more zero ends the list.
pub fn encode(paths: &[PathBuf]) -> Vec<u8> {
    let mut bytes = vec![0; HEADER];
    bytes[..4].copy_from_slice(&(HEADER as u32).to_le_bytes());
    bytes[16..20].copy_from_slice(&1u32.to_le_bytes());
    for path in paths {
        let units = path.as_os_str().encode_wide().chain([0]);
        bytes.extend(units.flat_map(u16::to_le_bytes));
    }
    bytes.extend([0, 0]);
    bytes
}

/// `None` if it is damaged, or in the old format that is not Unicode.
pub fn decode(bytes: &[u8]) -> Option<Vec<PathBuf>> {
    let number = |at: usize| -> Option<u32> {
        let part = bytes.get(at..at + 4)?;
        Some(u32::from_le_bytes(part.try_into().ok()?))
    };
    if number(16)? == 0 {
        return None;
    }
    let units: Vec<u16> = bytes
        .get(number(0)? as usize..)?
        .as_chunks()
        .0
        .iter()
        .map(|pair| u16::from_le_bytes(*pair))
        .collect();
    let paths = units
        .split(|unit| *unit == 0)
        .take_while(|path| !path.is_empty())
        .map(|path| PathBuf::from(OsString::from_wide(path)));
    Some(paths.collect())
}

#[cfg(test)]
mod tests {
    use windows::Win32::System::StationsAndDesktops::{
        CreateDesktopW, CreateWindowStationW, DESKTOP_CONTROL_FLAGS, SetProcessWindowStation,
        SetThreadDesktop,
    };

    use super::*;

    fn files(cut: bool) -> Files {
        let odd = OsString::from_wide(&[67, 58, 92, 0xD800, 0x0DC1]);
        let paths = vec![
            r"C:\a b\c.txt".into(),
            r"\\server\share\x".into(),
            odd.into(),
        ];
        Files { paths, cut }
    }

    #[test]
    fn paths_survive_and_damaged_data_is_refused() {
        let paths = files(false).paths;
        let bytes = encode(&paths);
        assert_eq!(decode(&bytes), Some(paths));
        assert_eq!(decode(&bytes[..10]), None);
        let mut damaged = bytes.clone();
        damaged[..4].copy_from_slice(&u32::MAX.to_le_bytes());
        assert_eq!(decode(&damaged), None);
    }

    const CHILD: &str = "BCM_TEST_CLIPBOARD_CHILD";

    /// Runs only as a child of the test below.
    #[test]
    fn clipboard_child() {
        if std::env::var_os(CHILD).is_none() {
            return;
        }
        const ALL_ACCESS: u32 = 0x000F_037F;
        const DESKTOP_ALL_ACCESS: u32 = 0x000F_01FF;
        // Each window station has its own clipboard, so this one is empty and private.
        // SAFETY: valid names and flags. Everything lives until this process ends.
        unsafe {
            let station = CreateWindowStationW(None, 0, ALL_ACCESS, None).unwrap();
            SetProcessWindowStation(station).unwrap();
            let desktop = CreateDesktopW(
                w!("test"),
                None,
                None,
                DESKTOP_CONTROL_FLAGS(0),
                DESKTOP_ALL_ACCESS,
                None,
            )
            .unwrap();
            SetThreadDesktop(desktop).unwrap();
        }
        assert_eq!(get().unwrap(), None);
        for cut in [false, true] {
            put(&files(cut)).unwrap();
            let (read, _) = get().unwrap().unwrap();
            assert_eq!(read, files(cut));
        }
        let (_, number) = get().unwrap().unwrap();
        put(&files(true)).unwrap();
        clear(number).unwrap();
        let (_, number) = get().unwrap().expect("a newer content must stay");
        clear(number).unwrap();
        assert_eq!(get().unwrap(), None);
        println!("private clipboard worked");
    }

    /// Runs a script in the way that clipboard programs need, and gives its output.
    fn powershell(script: &str) -> String {
        let output = std::process::Command::new("powershell")
            .args(["-NoProfile", "-STA", "-Command", script])
            .output()
            .unwrap();
        let errors = String::from_utf8_lossy(&output.stderr);
        assert!(output.status.success() && errors.is_empty(), "{errors}");
        String::from_utf8_lossy(&output.stdout).trim().to_owned()
    }

    #[test]
    #[ignore = "uses the real clipboard, so it runs only in CI"]
    fn other_programs_understand_our_clipboard_and_we_theirs() {
        assert!(std::env::var_os("GITHUB_ACTIONS").is_some());
        let folder = tempfile::tempdir().unwrap();
        let folder = std::fs::canonicalize(folder.path()).unwrap();
        let folder = PathBuf::from(folder.to_str().unwrap().trim_start_matches(r"\\?\"));
        let paths = vec![folder.join("a b.txt"), folder.join("c.txt")];
        for path in &paths {
            std::fs::write(path, "x").unwrap();
        }
        let (cut, sent) = (true, paths.clone());
        put(&Files { paths: sent, cut }).unwrap();
        let script = "Add-Type -AssemblyName System.Windows.Forms; $d = [Windows.Forms.Clipboard]::GetDataObject(); [Windows.Forms.Clipboard]::GetFileDropList(); [int]$d.GetData('Preferred DropEffect').ReadByte()";
        let seen = powershell(script);
        let lines: Vec<&str> = seen.lines().map(str::trim).collect();
        let expected = [paths[0].to_str().unwrap(), paths[1].to_str().unwrap(), "2"];
        assert_eq!(lines, expected);

        let path = paths[1].display();
        powershell(&format!("Set-Clipboard -LiteralPath '{path}'"));
        let (files, _) = get().unwrap().unwrap();
        assert_eq!((files.paths, files.cut), (vec![paths[1].clone()], false));
    }

    #[test]
    fn files_go_through_the_clipboard() {
        let output = std::process::Command::new(std::env::current_exe().unwrap())
            .args(["clipboard_child", "--nocapture", "--test-threads=1"])
            .env(CHILD, "1")
            .output()
            .unwrap();
        let text = String::from_utf8_lossy(&output.stdout);
        assert!(output.status.success(), "{text}");
        assert!(text.contains("private clipboard worked"), "{text}");
    }
}
