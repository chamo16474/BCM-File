// Copyright (c) 2026 Buddhimal Chamod Madagedara. All rights reserved.

//! Copies what Explorer has put on the clipboard. Items on a phone have no paths, so only
//! Windows itself can read them.

use std::path::Path;

use windows::Win32::System::Com::{CLSCTX_ALL, CoCreateInstance};
use windows::Win32::System::Ole::OleGetClipboard;
use windows::Win32::UI::Shell::{FOF_NOCONFIRMMKDIR, FileOperation, IFileOperation};

use crate::recycle::item;

/// Windows shows its own progress, and asks when something goes wrong. The folder is empty and
/// belongs to the app, so nothing can be replaced. Cut items are only copied, too.
pub fn into(folder: &Path) -> Result<(), String> {
    let folder = item(folder)?;
    let run = || -> windows::core::Result<bool> {
        // SAFETY: OLE is initialized on this thread, and all objects live through the calls.
        unsafe {
            let data = OleGetClipboard()?;
            let operation: IFileOperation = CoCreateInstance(&FileOperation, None, CLSCTX_ALL)?;
            operation.SetOperationFlags(FOF_NOCONFIRMMKDIR)?;
            operation.CopyItems(&data, &folder)?;
            operation.PerformOperations()?;
            Ok(operation.GetAnyOperationsAborted()?.as_bool())
        }
    };
    match run() {
        Ok(false) => Ok(()),
        Ok(true) => Err("some items were skipped or stopped".to_owned()),
        Err(error) => Err(error.message()),
    }
}
