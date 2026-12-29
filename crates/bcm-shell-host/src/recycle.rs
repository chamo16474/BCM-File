// Copyright (c) 2026 Buddhimal Chamod Madagedara. All rights reserved.

//! Moves items to the Recycle Bin and back.
//!
//! Windows deletes permanently, without an error, what cannot be recycled. It announces that
//! in `PreDeleteItem`, where `TSF_DELETE_RECYCLE_IF_POSSIBLE` is then missing. Returning an
//! error there stops the deletion.
//! <https://learn.microsoft.com/windows/win32/api/shobjidl_core/nf-shobjidl_core-ifileoperationprogresssink-predeleteitem>

use std::cell::RefCell;
use std::collections::HashSet;
use std::ffi::OsString;
use std::os::windows::ffi::OsStringExt;
use std::path::{Path, PathBuf};
use std::rc::Rc;

use bcm_shell_host::wire::{Refusal, Response};
use windows::Win32::Foundation::E_ABORT;
use windows::Win32::System::Com::{CLSCTX_ALL, CoCreateInstance, CoTaskMemFree};
use windows::Win32::UI::Shell::{
    FILEOPERATION_FLAGS, FOF_NO_CONNECTED_ELEMENTS, FOF_NO_UI, FOF_RENAMEONCOLLISION,
    FOFX_RECYCLEONDELETE, FileOperation, IFileOperation, IFileOperationProgressSink,
    IFileOperationProgressSink_Impl, IShellItem, SHCreateItemFromParsingName, SIGDN,
    SIGDN_DESKTOPABSOLUTEPARSING, SIGDN_FILESYSPATH, TSF_DELETE_RECYCLE_IF_POSSIBLE,
};
use windows::core::{HRESULT, HSTRING, PCWSTR, Ref, Result, implement};

use crate::{is_stopped, send};

/// Moves all items in as few operations as possible, because each one takes Windows about a
/// second. Every item is answered as soon as its result is known. If the app stops this, the
/// items that were not reached stay as they are and have no answer.
pub fn recycle(paths: &[PathBuf]) {
    let mut items = Vec::new();
    for path in paths {
        match item(path) {
            Ok(item) => items.push((path, item)),
            Err(message) => send(&refused(path, false, message)),
        }
    }
    while !items.is_empty() && !is_stopped() {
        let seen = Rc::new(RefCell::new(Seen::default()));
        let sink: IFileOperationProgressSink = Sink(seen.clone()).into();
        let result = perform(FOFX_RECYCLEONDELETE, |operation| {
            for (_, item) in &items {
                // SAFETY: both objects are valid and live through the operation.
                unsafe { operation.DeleteItem(item, &sink) }?;
            }
            Ok(())
        });
        let seen = seen.take();
        let before = items.len();
        items.retain(|(path, _)| {
            if seen.no_bin.as_ref().is_some_and(|p| p.starts_with(path)) {
                let message = "it cannot go to the Recycle Bin".to_owned();
                send(&refused(path, true, message));
                return false;
            }
            // The others were not reached, because an earlier item stopped the operation.
            !seen.finished.contains(*path)
        });
        if items.len() == before && !is_stopped() {
            let message = result
                .err()
                .unwrap_or("Windows did not delete it".to_owned());
            for (path, _) in items.drain(..) {
                send(&refused(path, false, message.clone()));
            }
        }
    }
}

/// Moves items from their name in the Recycle Bin back to where they were.
pub fn restore(pairs: &[(PathBuf, PathBuf)]) -> Vec<Response> {
    let sources: Vec<_> = pairs
        .iter()
        .map(|(bin, original)| find_for_restore(bin, original))
        .collect();
    let result = if sources.iter().any(std::result::Result::is_ok) {
        // If a name is taken in the meantime, Windows chooses another one.
        perform(FOF_RENAMEONCOLLISION, |operation| {
            for (source, folder, name) in sources.iter().flatten() {
                // SAFETY: all objects and the name are valid and live through the operation.
                unsafe { operation.MoveItem(source, folder, name, None) }?;
            }
            Ok(())
        })
    } else {
        Ok(())
    };
    let answers = pairs.iter().zip(&sources).map(|((bin, original), source)| {
        let message = match (source, &result) {
            (Err(message), _) => message.clone(),
            (Ok(_), _) if original.symlink_metadata().is_ok() => {
                forget_record(bin);
                return Response::Restored(original.clone());
            }
            (Ok(_), Err(message)) => message.clone(),
            (Ok(_), Ok(())) => "Windows did not put it back under its name".to_owned(),
        };
        refused(original, false, message)
    });
    answers.collect()
}

/// Removes the small file with the original path that belongs to a restored item: `$I123.txt`
/// for `$R123.txt`. Windows leaves it behind when an item is moved out by its path.
pub fn forget_record(bin: &Path) {
    let in_bin = bin
        .components()
        .any(|part| part.as_os_str().eq_ignore_ascii_case("$Recycle.Bin"));
    let id = bin
        .file_name()
        .and_then(|name| name.to_str()?.strip_prefix("$R"));
    if let (true, Some(id), Err(_)) = (in_bin, id, bin.symlink_metadata()) {
        // Harmless if it stays: Explorer does not show it.
        let _ = std::fs::remove_file(bin.with_file_name(format!("$I{id}")));
    }
}

/// The item in the bin, the folder it goes to, and its name there.
fn find_for_restore(
    bin: &Path,
    original: &Path,
) -> std::result::Result<(IShellItem, IShellItem, HSTRING), String> {
    let (Some(folder), Some(name)) = (original.parent(), original.file_name()) else {
        return Err("this is not a full path".to_owned());
    };
    if original.symlink_metadata().is_ok() {
        return Err("something with this name already exists there".to_owned());
    }
    let folder = item(folder)?;
    // SAFETY: the name is null-terminated and lives through the call.
    let source: IShellItem = unsafe { SHCreateItemFromParsingName(&HSTRING::from(bin), None) }
        .map_err(|_| "it is no longer in the Recycle Bin".to_owned())?;
    Ok((source, folder, HSTRING::from(name)))
}

/// Errors of single items do not stop the others.
pub fn perform(
    flags: FILEOPERATION_FLAGS,
    add: impl Fn(&IFileOperation) -> Result<()>,
) -> std::result::Result<(), String> {
    let run = || -> Result<()> {
        let flags = flags | FOF_NO_UI | FOF_NO_CONNECTED_ELEMENTS;
        // SAFETY: COM is initialized on this thread, and all arguments are valid.
        unsafe {
            let operation: IFileOperation = CoCreateInstance(&FileOperation, None, CLSCTX_ALL)?;
            operation.SetOperationFlags(flags)?;
            add(&operation)?;
            operation.PerformOperations()
        }
    };
    run().map_err(|error| error.message())
}

/// The shell changes some names, for example it drops a dot at the end. That could be another
/// existing file, so only an exact match is accepted.
pub fn item(path: &Path) -> std::result::Result<IShellItem, String> {
    // SAFETY: the name is null-terminated and lives through the call.
    let item: IShellItem = unsafe { SHCreateItemFromParsingName(&HSTRING::from(path), None) }
        .map_err(|error| error.message())?;
    let same = name(&item, SIGDN_FILESYSPATH)
        .is_ok_and(|found| found.to_string_lossy() == path.to_string_lossy());
    if same {
        Ok(item)
    } else {
        Err("the Windows shell cannot handle this name".to_owned())
    }
}

pub fn name(item: &IShellItem, kind: SIGDN) -> Result<PathBuf> {
    // SAFETY: the shell returns a null-terminated string, which is freed once.
    unsafe {
        let text = item.GetDisplayName(kind)?;
        let path = OsString::from_wide(text.as_wide()).into();
        CoTaskMemFree(Some(text.0.cast()));
        Ok(path)
    }
}

fn refused(path: &Path, no_bin: bool, message: String) -> Response {
    Response::Refused(Refusal {
        path: path.to_owned(),
        no_bin,
        message,
    })
}

#[derive(Default)]
struct Seen {
    /// Stopped the operation, because Windows would have deleted this permanently.
    no_bin: Option<PathBuf>,
    /// Items that have their answer.
    finished: HashSet<PathBuf>,
}

#[implement(IFileOperationProgressSink)]
struct Sink(Rc<RefCell<Seen>>);

impl IFileOperationProgressSink_Impl for Sink_Impl {
    fn PreDeleteItem(&self, flags: u32, item: Ref<IShellItem>) -> Result<()> {
        if is_stopped() {
            return Err(E_ABORT.into());
        }
        if flags & TSF_DELETE_RECYCLE_IF_POSSIBLE.0 as u32 == 0 {
            self.0.borrow_mut().no_bin = name(item.ok()?, SIGDN_FILESYSPATH).ok();
            return Err(E_ABORT.into());
        }
        Ok(())
    }

    fn PostDeleteItem(
        &self,
        _: u32,
        item: Ref<IShellItem>,
        result: HRESULT,
        new: Ref<IShellItem>,
    ) -> Result<()> {
        let path = name(item.ok()?, SIGDN_FILESYSPATH)?;
        let mut seen = self.0.borrow_mut();
        // A deletion that `PreDeleteItem` has stopped is also reported as a failed one.
        let stopped = result.is_err() && is_stopped();
        if stopped || seen.no_bin.as_ref().is_some_and(|p| p.starts_with(&path)) {
            return Ok(());
        }
        let bin = match (result.ok(), new.as_ref()) {
            (Err(error), _) => Err(error.message()),
            (Ok(()), Some(new)) => name(new, SIGDN_DESKTOPABSOLUTEPARSING)
                .map_err(|error| format!("it is in the Recycle Bin, but: {}", error.message())),
            // Must not happen. If it does, do not claim that the item can be restored.
            (Ok(()), None) => Err("Windows removed it, but not to the Recycle Bin".to_owned()),
        };
        send(&match bin {
            Ok(bin) => Response::Recycled {
                original: path.clone(),
                bin,
            },
            Err(message) => refused(&path, false, message),
        });
        seen.finished.insert(path);
        Ok(())
    }

    fn StartOperations(&self) -> Result<()> {
        Ok(())
    }
    fn FinishOperations(&self, _: HRESULT) -> Result<()> {
        Ok(())
    }
    fn PreRenameItem(&self, _: u32, _: Ref<IShellItem>, _: &PCWSTR) -> Result<()> {
        Ok(())
    }
    fn PostRenameItem(
        &self,
        _: u32,
        _: Ref<IShellItem>,
        _: &PCWSTR,
        _: HRESULT,
        _: Ref<IShellItem>,
    ) -> Result<()> {
        Ok(())
    }
    fn PreMoveItem(
        &self,
        _: u32,
        _: Ref<IShellItem>,
        _: Ref<IShellItem>,
        _: &PCWSTR,
    ) -> Result<()> {
        Ok(())
    }
    fn PostMoveItem(
        &self,
        _: u32,
        _: Ref<IShellItem>,
        _: Ref<IShellItem>,
        _: &PCWSTR,
        _: HRESULT,
        _: Ref<IShellItem>,
    ) -> Result<()> {
        Ok(())
    }
    fn PreCopyItem(
        &self,
        _: u32,
        _: Ref<IShellItem>,
        _: Ref<IShellItem>,
        _: &PCWSTR,
    ) -> Result<()> {
        Ok(())
    }
    fn PostCopyItem(
        &self,
        _: u32,
        _: Ref<IShellItem>,
        _: Ref<IShellItem>,
        _: &PCWSTR,
        _: HRESULT,
        _: Ref<IShellItem>,
    ) -> Result<()> {
        Ok(())
    }
    fn PreNewItem(&self, _: u32, _: Ref<IShellItem>, _: &PCWSTR) -> Result<()> {
        Ok(())
    }
    fn PostNewItem(
        &self,
        _: u32,
        _: Ref<IShellItem>,
        _: &PCWSTR,
        _: &PCWSTR,
        _: u32,
        _: HRESULT,
        _: Ref<IShellItem>,
    ) -> Result<()> {
        Ok(())
    }
    fn UpdateProgress(&self, _: u32, _: u32) -> Result<()> {
        Ok(())
    }
    fn ResetTimer(&self) -> Result<()> {
        Ok(())
    }
    fn PauseTimer(&self) -> Result<()> {
        Ok(())
    }
    fn ResumeTimer(&self) -> Result<()> {
        Ok(())
    }
}
