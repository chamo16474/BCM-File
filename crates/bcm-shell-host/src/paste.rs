// Copyright (c) 2026 Buddhimal Chamod Madagedara. All rights reserved.

//! Copies what Explorer has put on the clipboard. Items on a phone have no paths, so only
//! Windows itself can read them.

use std::path::Path;

use windows::Win32::System::Com::{CLSCTX_ALL, CoCreateInstance, IDataObject};
use windows::Win32::System::Ole::OleGetClipboard;
use windows::Win32::UI::Shell::{
    FOF_NOCONFIRMMKDIR, FileOperation, IFileOperation, IShellItemArray,
    SHCreateShellItemArrayFromDataObject,
};

use crate::recycle::item;

/// Windows shows its own progress, and asks when something goes wrong. The folder is empty and
/// belongs to the app, so nothing can be replaced. Cut items are only copied, too.
pub fn into(folder: &Path) -> Result<(), String> {
    // SAFETY: OLE is initialized on this thread.
    let data = unsafe { OleGetClipboard() }.map_err(|error| error.message())?;
    copy(&data, folder)
}

fn copy(data: &IDataObject, folder: &Path) -> Result<(), String> {
    let folder = item(folder)?;
    let run = || -> windows::core::Result<bool> {
        // SAFETY: OLE is initialized on this thread, and all objects live through the calls.
        unsafe {
            // Reads the items themselves, which have no path on a phone.
            let items: IShellItemArray = SHCreateShellItemArrayFromDataObject(data)?;
            let operation: IFileOperation = CoCreateInstance(&FileOperation, None, CLSCTX_ALL)?;
            operation.SetOperationFlags(FOF_NOCONFIRMMKDIR)?;
            operation.CopyItems(&items, &folder)?;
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

#[cfg(test)]
mod tests {
    use windows::Win32::System::Ole::{OleInitialize, OleUninitialize};
    use windows::Win32::UI::Shell::BHID_DataObject;

    use super::*;

    /// With the same kind of object that Explorer puts on the clipboard, but without the
    /// clipboard, which belongs to the user.
    #[test]
    fn items_of_the_shell_are_copied() {
        let guard = tempfile::tempdir().unwrap();
        let root = std::fs::canonicalize(guard.path()).unwrap();
        let root = std::path::PathBuf::from(root.to_str().unwrap().trim_start_matches(r"\\?\"));
        let (from, to) = (root.join("DCIM"), root.join("to"));
        std::fs::create_dir_all(from.join("inner")).unwrap();
        std::fs::create_dir(&to).unwrap();
        std::fs::write(from.join("inner/a සිංහල.jpg"), "picture").unwrap();
        // SAFETY: OLE is initialized first on this thread, and ended after all objects.
        unsafe {
            OleInitialize(None).unwrap();
            let data: IDataObject = item(&from)
                .unwrap()
                .BindToHandler(None, &BHID_DataObject)
                .unwrap();
            assert_eq!(copy(&data, &to), Ok(()));
            drop(data);
            OleUninitialize();
        }
        let read = |place: &Path| std::fs::read_to_string(place.join("inner/a සිංහල.jpg"));
        assert_eq!(read(&to.join("DCIM")).unwrap(), "picture");
        assert_eq!(read(&from).unwrap(), "picture");
    }
}
