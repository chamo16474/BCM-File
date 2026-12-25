// Copyright (c) 2026 Buddhimal Chamod Madagedara. All rights reserved.

//! Reads and runs Explorer's context menu. Third-party extensions load into this process.

use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use bcm_shell_host::wire::{MenuItem, Picture};
use windows::Win32::Foundation::{E_NOTIMPL, HWND, LPARAM, WPARAM};
use windows::Win32::Graphics::Gdi::HBITMAP;
use windows::Win32::System::Ole::OleInitialize;
use windows::Win32::UI::Shell::Common::ITEMIDLIST;
use windows::Win32::UI::Shell::{
    BHID_SFUIObject, CMF_EXTENDEDVERBS, CMF_NORMAL, CMINVOKECOMMANDINFO, GCS_VERBW, IContextMenu,
    IContextMenu2, ILFree, IShellFolder, IShellItemArray, OAIF_ALLOW_REGISTRATION, OAIF_EXEC,
    OPENASINFO, SHBindToObject, SHCreateShellItemArrayFromIDLists, SHOpenWithDialog,
    SHParseDisplayName,
};
use windows::Win32::UI::WindowsAndMessaging::{
    CreatePopupMenu, DestroyMenu, DispatchMessageW, GetMenuItemCount, GetMenuItemID,
    GetMenuItemInfoW, GetMessageW, HMENU, MB_ICONWARNING, MB_OK, MENUITEMINFOW, MFS_DISABLED,
    MFT_SEPARATOR, MIIM_BITMAP, MIIM_FTYPE, MIIM_ID, MIIM_STATE, MIIM_STRING, MIIM_SUBMENU, MSG,
    MessageBoxW, PM_REMOVE, PeekMessageW, SW_SHOWNORMAL, TranslateMessage, WM_INITMENUPOPUP,
};
use windows::core::{Error, HSTRING, Interface, PCSTR, PCWSTR, PSTR, PWSTR, Result, w};

use crate::thumbnail;

const FIRST_ID: u32 = 1;
const LAST_ID: u32 = 0x7fff;
const MAX_DEPTH: u32 = 4;

/// The app has its own commands for these.
const OWN_VERBS: [&str; 16] = [
    "open",
    "cut",
    "copy",
    "paste",
    "delete",
    "rename",
    "properties",
    "copyaspath",
    "openas",
    "opencontaining",
    "opennewtab",
    "windows.modernshare",
    // In the empty space of a folder.
    "refresh",
    "undo",
    "redo",
    "view",
];

/// The items as Windows wants them.
pub fn item_array(paths: &[PathBuf]) -> Result<IShellItemArray> {
    let ids = paths
        .iter()
        .map(|path| IdList::parse(path))
        .collect::<Result<Vec<_>>>()?;
    let raw: Vec<*const ITEMIDLIST> = ids.iter().map(|id| id.0.cast_const()).collect();
    // SAFETY: every pointer in `raw` is owned by `ids`. COM is initialized on this thread.
    unsafe { SHCreateShellItemArrayFromIDLists(&raw) }
}

struct Menu {
    menu: IContextMenu,
    popup: Popup,
}

impl Menu {
    fn new(menu: IContextMenu) -> Result<Self> {
        // SAFETY: the popup is alive, and the numbers are those that `collect` expects.
        unsafe {
            let popup = Popup(CreatePopupMenu()?);
            let flags = CMF_NORMAL | CMF_EXTENDEDVERBS;
            menu.QueryContextMenu(popup.0, 0, FIRST_ID, LAST_ID, flags)
                .ok()?;
            Ok(Self { menu, popup })
        }
    }

    /// The menu of the empty space in a folder.
    fn inside(folder: &Path) -> Result<Self> {
        let id = IdList::parse(folder)?;
        // SAFETY: `id` is a valid list from Windows. COM is initialized on this thread.
        let menu = unsafe {
            let folder: IShellFolder = SHBindToObject(None, id.0, None)?;
            folder.CreateViewObject(HWND::default())?
        };
        Self::new(menu)
    }

    fn of(inside: bool, paths: &[PathBuf]) -> Result<Self> {
        match paths {
            [folder] if inside => Self::inside(folder),
            _ => Self::open(paths),
        }
    }

    fn open(paths: &[PathBuf]) -> Result<Self> {
        let items = item_array(paths)?;
        // SAFETY: the object is alive. COM is initialized on this thread.
        Self::new(unsafe { items.BindToHandler(None, &BHID_SFUIObject)? })
    }

    /// Also fills submenus. That assigns IDs, so it must run before `invoke`, too.
    fn items(&self) -> Vec<MenuItem> {
        let mut items = Vec::new();
        self.collect(self.popup.0, 0, &mut items);
        items
    }

    fn collect(&self, menu: HMENU, depth: u32, out: &mut Vec<MenuItem>) {
        // SAFETY: `menu` belongs to `self.popup`, which is still alive.
        let count = unsafe { GetMenuItemCount(Some(menu)) };
        for position in 0..u32::try_from(count).unwrap_or(0) {
            let mut text = [0u16; 512];
            let mut info = MENUITEMINFOW {
                cbSize: size_of::<MENUITEMINFOW>() as u32,
                fMask: MIIM_FTYPE | MIIM_ID | MIIM_STRING | MIIM_SUBMENU | MIIM_STATE | MIIM_BITMAP,
                dwTypeData: PWSTR(text.as_mut_ptr()),
                cch: text.len() as u32,
                ..Default::default()
            };
            // SAFETY: `info` points at `text` and states its capacity.
            if unsafe { GetMenuItemInfoW(menu, position, true, &mut info) }.is_err() {
                continue;
            }
            let separator = info.fType.contains(MFT_SEPARATOR);
            let submenu = !info.hSubMenu.is_invalid();
            let text = String::from_utf16_lossy(&text[..(info.cch as usize).min(text.len())]);
            // Submenus have names, too, but some extensions fail when asked for them.
            let verb = match separator {
                true => String::new(),
                false => self.verb(info.wID).unwrap_or_default(),
            };
            let own = !submenu && OWN_VERBS.contains(&verb.as_str());
            if own || (!separator && text.trim().is_empty()) {
                continue;
            }
            let place = out.len();
            out.push(MenuItem {
                id: (!separator && !submenu).then_some(info.wID),
                depth,
                enabled: info.fState.0 & MFS_DISABLED.0 == 0,
                submenu,
                text: plain(&text),
                verb,
                icon: icon(info.hbmpItem),
            });
            if submenu && depth < MAX_DEPTH {
                self.fill_submenu(info.hSubMenu, position);
                self.collect(info.hSubMenu, depth + 1, out);
                // Some look for their items in the background, such as "Send to".
                let mut tries = 0;
                while !out[place + 1..].iter().any(|item| item.enabled) && tries < 8 {
                    tries += 1;
                    pump(Duration::from_millis(25));
                    out.truncate(place + 1);
                    self.fill_submenu(info.hSubMenu, position);
                    self.collect(info.hSubMenu, depth + 1, out);
                }
                // There is nothing to choose, or the app has its own list of programs.
                let mut below = out[place + 1..].iter();
                if !below.any(|item| item.enabled) || self.lists_programs(info.hSubMenu) {
                    out.truncate(place);
                }
            }
        }
    }

    /// Whether this is "Open with", by its last item, "Choose another app".
    fn lists_programs(&self, menu: HMENU) -> bool {
        // SAFETY: `menu` belongs to `self.popup`, which is still alive.
        let ids = unsafe {
            let count = GetMenuItemCount(Some(menu)).max(0);
            (0..count).map(move |at| GetMenuItemID(menu, at))
        };
        let mut verbs = ids.filter_map(|id| self.verb(id));
        verbs.any(|verb| verb == "openas")
    }

    /// The name that does not depend on the language. Many items have none.
    fn verb(&self, id: u32) -> Option<String> {
        let mut verb = [0u16; 128];
        // Submenus can have any number, and extensions crash when asked for a foreign one.
        let offset = (FIRST_ID..=LAST_ID).contains(&id).then(|| id - FIRST_ID)?;
        // SAFETY: the documented way to ask for UTF-16: the buffer is passed as a byte
        // string, with its length in characters.
        let result = unsafe {
            let buffer = PSTR(verb.as_mut_ptr().cast());
            let length = verb.len() as u32 - 1;
            self.menu
                .GetCommandString(offset as usize, GCS_VERBW, None, buffer, length)
        };
        let length = verb.iter().position(|unit| *unit == 0).unwrap_or(0);
        let verb = String::from_utf16_lossy(&verb[..length]).to_lowercase();
        result.is_ok().then_some(verb)
    }

    /// Many extensions add submenu items only when the submenu is about to open.
    fn fill_submenu(&self, submenu: HMENU, position: u32) {
        if let Ok(menu) = self.menu.cast::<IContextMenu2>() {
            // SAFETY: the parameters are those Windows sends with WM_INITMENUPOPUP.
            // An extension may refuse the message; its submenu is then listed as it is.
            let _ = unsafe {
                menu.HandleMenuMsg(
                    WM_INITMENUPOPUP,
                    WPARAM(submenu.0 as usize),
                    LPARAM(position as isize),
                )
            };
        }
    }

    fn invoke(&self, verb: PCSTR) -> Result<()> {
        let info = CMINVOKECOMMANDINFO {
            cbSize: size_of::<CMINVOKECOMMANDINFO>() as u32,
            hwnd: HWND::default(),
            lpVerb: verb,
            nShow: SW_SHOWNORMAL.0,
            ..Default::default()
        };
        // SAFETY: `info` is fully initialized and lives through the call.
        unsafe { self.menu.InvokeCommand(&info) }
    }
}

/// Handles messages for a moment, because extensions need them for work in the background.
fn pump(time: Duration) {
    let end = Instant::now() + time;
    let mut message = MSG::default();
    while Instant::now() < end {
        // SAFETY: `message` is valid, and is dispatched on the thread that owns it.
        unsafe {
            while PeekMessageW(&mut message, None, 0, 0, PM_REMOVE).as_bool() {
                let _ = TranslateMessage(&message);
                DispatchMessageW(&message);
            }
        }
        std::thread::sleep(Duration::from_millis(5));
    }
}

/// Without the "&" that marks the keyboard letter. "&&" stands for a real one.
fn plain(text: &str) -> String {
    let text = text.split('\t').next().unwrap_or_default();
    text.replace("&&", "\0").replace('&', "").replace('\0', "&")
}

/// The pictures of Windows itself are small numbers in place of a bitmap. Those are left out.
fn icon(bitmap: HBITMAP) -> Option<Picture> {
    let number = bitmap.0 as isize;
    let picture = (!(-1..=11).contains(&number)).then(|| thumbnail::pixels(bitmap).ok())??;
    // An extension could offer anything.
    (picture.width <= 64 && picture.height <= 64).then(|| thumbnail::straight(picture))
}

pub fn items(inside: bool, paths: &[PathBuf]) -> std::result::Result<Vec<MenuItem>, String> {
    let menu = Menu::of(inside, paths).map_err(|error| error.message())?;
    Ok(menu.items())
}

/// Runs an item that `items` returned. `text` must still belong to `id`: extensions may
/// have changed since, and running a different command could be harmful.
pub fn invoke(inside: bool, paths: Vec<PathBuf>, id: u32, text: String) {
    on_own_thread(move || {
        let menu = Menu::of(inside, &paths)?;
        let items = menu.items();
        let named = |item: &&MenuItem| item.id.is_some() && item.text == text;
        let mut same = items.iter().filter(named).filter_map(|item| item.id);
        // The app can show a list that it read before, in which the numbers were others.
        let id = match same.clone().any(|other| other == id) {
            true => Some(id),
            false => same.next().filter(|_| same.next().is_none()),
        };
        match id {
            // A small integer means "command offset", as MAKEINTRESOURCE does.
            Some(id) => menu.invoke(PCSTR((id - FIRST_ID) as usize as *const u8)),
            None => Ok(()),
        }
    });
}

pub fn properties(paths: Vec<PathBuf>) {
    on_own_thread(move || {
        let menu = Menu::open(&paths)?;
        menu.items();
        menu.invoke(PCSTR(c"properties".as_ptr().cast()))
    });
}

/// Only for drives where Windows itself offers it. Windows also reports open files.
pub fn eject(drive: PathBuf) {
    on_own_thread(move || {
        let menu = Menu::open(&[drive])?;
        let mut ids = menu.items().into_iter().filter_map(|item| item.id);
        let id = ids.find(|id| menu.verb(*id).as_deref() == Some("eject"));
        match id {
            Some(id) => menu.invoke(PCSTR((id - FIRST_ID) as usize as *const u8)),
            None => Err(Error::new(
                E_NOTIMPL,
                "Windows does not offer to eject this drive.",
            )),
        }
    });
}

pub fn open_with(path: PathBuf) {
    on_own_thread(move || {
        let name = HSTRING::from(path.as_path());
        let info = OPENASINFO {
            pcszFile: PCWSTR(name.as_ptr()),
            pcszClass: PCWSTR::null(),
            oaifInFlags: OAIF_ALLOW_REGISTRATION | OAIF_EXEC,
        };
        // SAFETY: the name lives through the call, which returns when the dialog closes.
        unsafe { SHOpenWithDialog(None, &info) }
    });
}

/// Commands may show windows that stay open, so each one gets a thread with a message loop.
/// It ends with this process.
pub fn on_own_thread(work: impl FnOnce() -> Result<()> + Send + 'static) {
    std::thread::spawn(move || {
        // SAFETY: the first COM call on this thread.
        if unsafe { OleInitialize(None) }.is_err() {
            return;
        }
        if let Err(error) = work() {
            let text = HSTRING::from(error.message());
            // SAFETY: both strings are null-terminated and live through the call.
            unsafe { MessageBoxW(None, &text, w!("BCM Files"), MB_OK | MB_ICONWARNING) };
            return;
        }
        let mut message = MSG::default();
        // SAFETY: `message` is valid, and is dispatched on the thread that owns it.
        unsafe {
            while GetMessageW(&mut message, None, 0, 0).0 > 0 {
                let _ = TranslateMessage(&message);
                DispatchMessageW(&message);
            }
        }
    });
}

struct Popup(HMENU);

impl Drop for Popup {
    fn drop(&mut self) {
        // SAFETY: created by CreatePopupMenu and destroyed once. Submenus go with it.
        let _ = unsafe { DestroyMenu(self.0) };
    }
}

/// An absolute shell item ID list, freed on drop.
struct IdList(*mut ITEMIDLIST);

impl IdList {
    fn parse(path: &Path) -> Result<Self> {
        let mut id = std::ptr::null_mut();
        // SAFETY: `id` is a valid out pointer and the string is null-terminated.
        unsafe { SHParseDisplayName(&HSTRING::from(path), None, &mut id, 0, None)? };
        Ok(Self(id))
    }
}

impl Drop for IdList {
    fn drop(&mut self) {
        // SAFETY: allocated by SHParseDisplayName and freed exactly once.
        unsafe { ILFree(Some(self.0)) };
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn keyboard_marks_are_removed() {
        assert_eq!(plain("&Open\tCtrl+O"), "Open");
        assert_eq!(plain("Cut && &paste"), "Cut & paste");
    }
}
