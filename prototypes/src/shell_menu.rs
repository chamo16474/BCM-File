// Copyright (c) 2026 Buddhimal Chamod Madagedara. All rights reserved.

//! Reads and runs Explorer's context menu. Third-party extensions load into the calling
//! process, so only `proto-shell-host` may use this module.

use std::path::Path;

use windows::Win32::Foundation::{HWND, LPARAM, WPARAM};
use windows::Win32::UI::Shell::{
    BHID_SFUIObject, CMF_NORMAL, CMINVOKECOMMANDINFO, IContextMenu, IContextMenu2, IShellItem,
    SHCreateItemFromParsingName,
};
use windows::Win32::UI::WindowsAndMessaging::{
    CreatePopupMenu, DestroyMenu, GetMenuItemCount, GetMenuItemInfoW, HMENU, MENUITEMINFOW,
    MFT_SEPARATOR, MIIM_FTYPE, MIIM_ID, MIIM_STRING, MIIM_SUBMENU, SW_SHOWNORMAL, WM_INITMENUPOPUP,
};
use windows::core::{HSTRING, Interface, PCSTR, PWSTR, Result};

use crate::wire::MenuItem;

const FIRST_ID: u32 = 1;
const LAST_ID: u32 = 0x7fff;
const MAX_DEPTH: u32 = 4;

pub struct ShellMenu {
    menu: IContextMenu,
    popup: Popup,
}

impl ShellMenu {
    /// The thread must be a single-threaded COM apartment.
    pub fn open(path: &Path) -> Result<Self> {
        // SAFETY: COM is initialized by the caller; all arguments are owned and valid.
        unsafe {
            let item: IShellItem = SHCreateItemFromParsingName(&HSTRING::from(path), None)?;
            let menu: IContextMenu = item.BindToHandler(None, &BHID_SFUIObject)?;
            let popup = Popup(CreatePopupMenu()?);
            menu.QueryContextMenu(popup.0, 0, FIRST_ID, LAST_ID, CMF_NORMAL)
                .ok()?;
            Ok(Self { menu, popup })
        }
    }

    pub fn items(&self) -> Vec<MenuItem> {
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
                fMask: MIIM_FTYPE | MIIM_ID | MIIM_STRING | MIIM_SUBMENU,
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
            out.push(MenuItem {
                id: (!separator && !submenu).then_some(info.wID),
                depth,
                text: String::from_utf16_lossy(&text[..(info.cch as usize).min(text.len())]),
            });
            if submenu && depth < MAX_DEPTH {
                self.fill_submenu(info.hSubMenu, position);
                self.collect(info.hSubMenu, depth + 1, out);
            }
        }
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

    pub fn invoke(&self, id: u32) -> Result<()> {
        let info = CMINVOKECOMMANDINFO {
            cbSize: size_of::<CMINVOKECOMMANDINFO>() as u32,
            hwnd: HWND::default(),
            // A small integer here means "command offset", as MAKEINTRESOURCE does.
            lpVerb: PCSTR((id - FIRST_ID) as usize as *const u8),
            nShow: SW_SHOWNORMAL.0,
            ..Default::default()
        };
        // SAFETY: `info` is fully initialized and lives through the call.
        unsafe { self.menu.InvokeCommand(&info) }
    }
}

struct Popup(HMENU);

impl Drop for Popup {
    fn drop(&mut self) {
        // SAFETY: created by CreatePopupMenu and destroyed once. Submenus go with it.
        let _ = unsafe { DestroyMenu(self.0) };
    }
}
