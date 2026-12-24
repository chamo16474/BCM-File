// Copyright (c) 2026 Buddhimal Chamod Madagedara. All rights reserved.

//! Drags files from our window to Explorer and other apps.
//!
//! The source never deletes anything here. Explorer normally performs an "optimized
//! move" and removes the originals itself. The product must delete only when both the
//! returned effect and CFSTR_PERFORMEDDROPEFFECT are DROPEFFECT_MOVE.
//! <https://learn.microsoft.com/windows/win32/shell/datascenarios>

use std::path::{Path, PathBuf};

use windows::Win32::Foundation::HWND;
use windows::Win32::System::Com::IDataObject;
use windows::Win32::System::Ole::{
    DROPEFFECT, DROPEFFECT_COPY, DROPEFFECT_LINK, DROPEFFECT_MOVE, IDropSource,
};
use windows::Win32::UI::Shell::Common::ITEMIDLIST;
use windows::Win32::UI::Shell::{
    BHID_DataObject, ILFree, SHCreateShellItemArrayFromIDLists, SHDoDragDrop, SHParseDisplayName,
};
use windows::core::{HSTRING, Result};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Outcome {
    Copied,
    Linked,
    Moved,
    /// Either cancelled, or Explorer moved the files itself. Check the disk to know which.
    NoEffect,
}

/// Runs the modal drag loop. Call on the UI thread after `OleInitialize`, while the mouse
/// button is down, and never while GPUI state is borrowed: the loop dispatches messages.
pub fn run(paths: &[PathBuf]) -> Result<Outcome> {
    let data = data_object(paths)?;
    let allowed = DROPEFFECT_COPY | DROPEFFECT_MOVE | DROPEFFECT_LINK;
    // SAFETY: `data` outlives this blocking call. A null source and window are documented.
    let effect = unsafe { SHDoDragDrop(None::<HWND>, &data, None::<&IDropSource>, allowed) }?;
    Ok(outcome(effect))
}

fn outcome(effect: DROPEFFECT) -> Outcome {
    match effect {
        DROPEFFECT_COPY => Outcome::Copied,
        DROPEFFECT_MOVE => Outcome::Moved,
        DROPEFFECT_LINK => Outcome::Linked,
        _ => Outcome::NoEffect,
    }
}

/// Builds the shell's own data object, so targets get every format Explorer offers.
pub fn data_object(paths: &[PathBuf]) -> Result<IDataObject> {
    let ids = paths
        .iter()
        .map(|path| IdList::parse(path))
        .collect::<Result<Vec<_>>>()?;
    let raw: Vec<*const ITEMIDLIST> = ids.iter().map(|id| id.0.cast_const()).collect();
    // SAFETY: every pointer in `raw` is owned by `ids`, which lives until the end of the call.
    unsafe { SHCreateShellItemArrayFromIDLists(&raw)?.BindToHandler(None, &BHID_DataObject) }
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
