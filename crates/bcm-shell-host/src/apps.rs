// Copyright (c) 2026 Buddhimal Chamod Madagedara. All rights reserved.

//! The programs that Windows recommends for a type of file, for "Open with".

use std::path::PathBuf;

use bcm_shell_host::wire::{MenuItem, Picture};
use windows::Win32::Foundation::E_NOTIMPL;
use windows::Win32::System::Com::IDataObject;
use windows::Win32::UI::Shell::{
    ASSOC_FILTER_RECOMMENDED, BHID_DataObject, IAssocHandler, SHAssocEnumHandlers,
    SHDefExtractIconW,
};
use windows::Win32::UI::WindowsAndMessaging::HICON;
use windows::core::{Error, HSTRING, Result};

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
