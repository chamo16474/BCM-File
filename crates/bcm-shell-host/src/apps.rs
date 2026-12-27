// Copyright (c) 2026 Buddhimal Chamod Madagedara. All rights reserved.

//! The programs that Windows recommends for a type of file, for "Open with", and the icon of
//! the one that opens it.

use std::path::{Path, PathBuf};

use bcm_shell_host::wire::{MenuItem, Picture};
use windows::Win32::Foundation::{E_FAIL, E_NOTIMPL};
use windows::Win32::System::Com::IDataObject;
use windows::Win32::UI::Shell::{
    ASSOC_FILTER_RECOMMENDED, ASSOCF_INIT_IGNOREUNKNOWN, ASSOCF_NOTRUNCATE, ASSOCSTR,
    ASSOCSTR_APPID, ASSOCSTR_EXECUTABLE, AssocQueryStringW, BHID_DataObject, IAssocHandler,
    SHAssocEnumHandlers, SHDefExtractIconW,
};
use windows::Win32::UI::WindowsAndMessaging::HICON;
use windows::core::{Error, HSTRING, PCWSTR, PWSTR, Result};

use crate::facts::owned;
use crate::menu::{item_array, on_own_thread};
use crate::thumbnail;

const MOST: usize = 20;
const ICON: u32 = 32;

fn handlers(ending: &str) -> Result<Vec<IAssocHandler>> {
    let ending = HSTRING::from(format!(".{ending}"));
    let mut found = Vec::new();
    // SAFETY: the text lives through the call. COM is initialized on this thread.
    let list = unsafe { SHAssocEnumHandlers(&ending, ASSOC_FILTER_RECOMMENDED)? };
    while found.len() < MOST {
        let mut next = [None];
        let mut count = 0;
        // SAFETY: both places live through the call.
        unsafe { list.Next(&mut next, Some(&mut count))? };
        match next {
            [Some(handler)] if count == 1 => found.push(handler),
            _ => break,
        }
    }
    Ok(found)
}

/// The place of the program, or the name of an app from the Store.
fn name(handler: &IAssocHandler) -> String {
    // SAFETY: a call without arguments on a live object.
    unsafe { handler.GetName() }.map(owned).unwrap_or_default()
}

fn icon(handler: &IAssocHandler, name: &str) -> Option<Picture> {
    if name.contains('!') {
        let app = PathBuf::from(format!(r"shell:AppsFolder\{name}"));
        return thumbnail::icon(&app, ICON).ok();
    }
    let (mut place, mut index) = (windows::core::PWSTR::null(), 0);
    let mut icon = HICON::default();
    // SAFETY: the pointers are to values that live through the calls. The icon is ours, and
    // `from_icon` releases it.
    unsafe {
        handler.GetIconLocation(&mut place, &mut index).ok()?;
        let place = HSTRING::from(owned(place));
        SHDefExtractIconW(&place, index, 0, Some(&mut icon), None, ICON)
            .ok()
            .ok()?;
        (!icon.is_invalid()).then(|| thumbnail::from_icon(icon).ok())?
    }
}

/// Parts of Windows that open files for something else. Their icons say nothing.
const HOSTS: [&str; 4] = [
    "dllhost.exe",
    "explorer.exe",
    "openwith.exe",
    "rundll32.exe",
];

/// What Windows knows about the program that opens files with this ending. Fails if there is
/// none, instead of answering with the question "How do you want to open this?".
fn about_default(ending: &HSTRING, what: ASSOCSTR) -> Option<String> {
    let mut text = [0u16; 1024];
    let mut length = text.len() as u32;
    let flags = ASSOCF_INIT_IGNOREUNKNOWN | ASSOCF_NOTRUNCATE;
    // SAFETY: `length` is the number of characters in `text`, and both live through the call.
    let result = unsafe {
        let out = Some(PWSTR(text.as_mut_ptr()));
        AssocQueryStringW(flags, what, ending, PCWSTR::null(), out, &mut length)
    };
    let text = text.split(|unit| *unit == 0).next()?;
    (result.is_ok() && !text.is_empty()).then(|| String::from_utf16_lossy(text))
}

/// The icon of the program that opens files with this ending. Fails if there is no program
/// with an icon of its own, because the app has better pictures for that.
pub fn default_icon(ending: &str, size: u32) -> Result<Picture> {
    let ending = HSTRING::from(format!(".{ending}"));
    // Only apps from the Store have a "!" in it.
    if let Some(app) = about_default(&ending, ASSOCSTR_APPID).filter(|app| app.contains('!')) {
        let app = PathBuf::from(format!(r"shell:AppsFolder\{app}"));
        if let Ok(picture) = thumbnail::icon(&app, size) {
            return Ok(picture);
        }
    }
    let program = about_default(&ending, ASSOCSTR_EXECUTABLE).ok_or(E_FAIL)?;
    let program = Path::new(&program);
    let name = program.file_name().unwrap_or_default().to_string_lossy();
    // A program itself is opened by "%1", which is no path. Libraries, such as the old photo
    // viewer, have no icon that says anything.
    let is_program = program
        .extension()
        .is_some_and(|e| e.eq_ignore_ascii_case("exe"));
    if !program.is_absolute() || !is_program || HOSTS.contains(&name.to_lowercase().as_str()) {
        return Err(E_FAIL.into());
    }
    thumbnail::icon(program, size)
}

/// `verb` is what `open` needs.
pub fn list(ending: &str) -> std::result::Result<Vec<MenuItem>, String> {
    let handlers = handlers(ending).map_err(|error| error.message())?;
    let mut items = Vec::new();
    for handler in handlers {
        // SAFETY: a call without arguments on a live object.
        let text = unsafe { handler.GetUIName() }.map(owned);
        let (text, verb) = (text.unwrap_or_default(), name(&handler));
        if !text.is_empty() && !verb.is_empty() {
            items.push(MenuItem {
                id: Some(items.len() as u32),
                depth: 0,
                enabled: true,
                submenu: false,
                icon: icon(&handler, &verb),
                text,
                verb,
            });
        }
    }
    Ok(items)
}

/// Opens files with a program that `list` returned for the type of the first one.
pub fn open(app: String, paths: Vec<PathBuf>) {
    on_own_thread(move || {
        let ending = paths.first().and_then(|path| path.extension());
        let handlers = handlers(&ending.unwrap_or_default().to_string_lossy())?;
        let handler = handlers.iter().find(|handler| name(handler) == app);
        let gone = || Error::new(E_NOTIMPL, "Windows no longer offers this program.");
        let handler = handler.ok_or_else(gone)?;
        // SAFETY: both objects are alive. COM is initialized on this thread.
        unsafe {
            let files: IDataObject = item_array(&paths)?.BindToHandler(None, &BHID_DataObject)?;
            handler.Invoke(&files)
        }
    });
}
