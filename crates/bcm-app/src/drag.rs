// Copyright (c) 2026 Buddhimal Chamod Madagedara. All rights reserved.

//! Dragging files inside the window, to other programs, and from them.
//!
//! Inside the window GPUI does the dragging. When the pointer leaves the window, a Windows
//! drag takes over. We never delete the originals ourselves then: a target that moves files,
//! such as Explorer, does that on its own.
//! <https://learn.microsoft.com/windows/win32/shell/datascenarios>

use std::path::{Path, PathBuf};

use bcm_fs::shares::is_server;
use bcm_ops::Kind;
use gpui::{App, Context, DragMoveEvent, Render, SharedString, Window, div, prelude::*, px};
use gpui_component::ActiveTheme;
use windows::Win32::Foundation::{GlobalFree, HGLOBAL};
use windows::Win32::System::Com::{
    DVASPECT_CONTENT, FORMATETC, IDataObject, STGMEDIUM, STGMEDIUM_0, TYMED_HGLOBAL,
};
use windows::Win32::System::Memory::{GMEM_MOVEABLE, GlobalAlloc, GlobalLock, GlobalUnlock};
use windows::Win32::System::Ole::{
    CF_HDROP, DROPEFFECT_COPY, DROPEFFECT_LINK, DROPEFFECT_MOVE, IDropSource,
};
use windows::Win32::UI::Input::KeyboardAndMouse::{GetAsyncKeyState, VK_CONTROL, VK_SHIFT};
use windows::Win32::UI::Shell::{SHCreateDataObject, SHDoDragDrop};
use windows::core::{Error, Result};

use crate::archives::Place;
use crate::browser::Browser;
use crate::clipboard::encode;
use crate::operations::items_text;
use crate::remote;

/// What GPUI drags. The paths are in `Browser::dragged`.
#[derive(Clone, Copy, Debug)]
pub struct Dragged;

/// Where files are dragged from. Another folder can be open by now.
pub struct Source {
    pub folder: PathBuf,
    pub archive: Option<Place>,
    /// Other programs may have them.
    leaves: bool,
}

/// A tab that is dragged to another place, by its number.
#[derive(Clone, Copy, Debug)]
pub struct DraggedTab(pub u64);

/// Follows the pointer.
pub struct Ghost(SharedString);

impl Ghost {
    pub fn new(text: SharedString) -> Self {
        Self(text)
    }
}

impl Render for Ghost {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        div()
            .px_3()
            .py_1()
            .rounded(px(6.))
            .border_1()
            .border_color(cx.theme().primary)
            .bg(cx.theme().popover)
            .text_color(cx.theme().foreground)
            .text_sm()
            .child(self.0.clone())
    }
}

/// Whether both paths are on the same drive or share.
fn same_drive(a: &Path, b: &Path) -> bool {
    let drive = |path: &Path| {
        path.components()
            .next()
            .map(|first| first.as_os_str().to_ascii_lowercase())
    };
    drive(a).is_some() && drive(a) == drive(b)
}

/// Like Explorer: moves on the same drive and copies to another, unless a key says otherwise.
fn kind_of_drop(sources: &[PathBuf], target: &Path, control: bool, shift: bool) -> Kind {
    match (control, shift) {
        (true, _) => Kind::Copy,
        (false, true) => Kind::Move,
        _ if sources.iter().all(|source| same_drive(source, target)) => Kind::Move,
        _ => Kind::Copy,
    }
}

impl Browser {
    pub fn start_drag(&mut self, cx: &mut App) -> gpui::Entity<Ghost> {
        self.dragged = self.tab().marked_paths();
        let folder = &self.tab().path;
        // Other programs cannot read what is inside an archive or on a server. And none should
        // move everything out of a share.
        let archive = self.tab().archive.clone();
        let stays = archive.is_some() || remote::is_remote(folder) || is_server(folder);
        self.dragged_from = Some(Source {
            folder: folder.clone(),
            archive,
            leaves: !stays,
        });
        self.spring.release();
        self.pressed_name = None;
        let text = format!(
            "{}. Hold Ctrl to copy, Shift to move",
            items_text(self.dragged.len())
        );
        cx.new(|_| Ghost(text.into()))
    }

    /// Hands the files over to Windows when the pointer leaves the window.
    pub fn on_drag_move(
        &mut self,
        event: &DragMoveEvent<Dragged>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if event.bounds.contains(&event.event.position) || self.dragged.is_empty() {
            return;
        }
        let source = self.dragged_from.as_ref().filter(|source| source.leaves);
        let Some(source) = source.map(|source| source.folder.clone()) else {
            return;
        };
        cx.stop_active_drag(window);
        let paths = std::mem::take(&mut self.dragged);
        // The Windows drag handles window messages until the button is released, so it must
        // start after this handler has returned and nothing here is in use.
        cx.spawn(async move |this, cx| {
            if let Err(error) = drag_to_windows(&paths) {
                tracing::warn!("dragging: {error}");
            }
            let _ = this.update(cx, |this, cx| this.refresh(&[source], cx));
        })
        .detach();
    }

    pub fn dropped_inside(&mut self, target: &Path, window: &mut Window, cx: &mut Context<Self>) {
        let keys = window.modifiers();
        let sources = std::mem::take(&mut self.dragged);
        self.drop_files(sources, target, (keys.control, keys.shift), window, cx);
    }

    pub fn dropped_from_outside(
        &mut self,
        sources: &[PathBuf],
        target: &Path,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        // GPUI does not pass on the keys of a drag from another program.
        // SAFETY: takes only the number of the key. The highest bit means "down".
        let down = |key| unsafe { GetAsyncKeyState(key) } < 0;
        let keys = (down(i32::from(VK_CONTROL.0)), down(i32::from(VK_SHIFT.0)));
        self.drop_files(sources.to_vec(), target, keys, window, cx);
    }

    fn drop_files(
        &mut self,
        mut sources: Vec<PathBuf>,
        target: &Path,
        (control, shift): (bool, bool),
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let mut kind = kind_of_drop(&sources, target, control, shift);
        let elsewhere =
            remote::is_remote(target) || sources.iter().any(|path| remote::is_remote(path));
        if !shift && (elsewhere || self.archive_at(target).is_some()) {
            kind = Kind::Copy;
        }
        // Dropping a folder on itself, or a file where it already is, means nothing.
        sources.retain(|source| {
            source != target && (kind == Kind::Copy || source.parent() != Some(target))
        });
        if !sources.is_empty() {
            self.send(kind, sources, target.to_owned(), window, cx);
        }
    }
}

/// Runs until the mouse button is released. Reads nothing from the disk.
fn drag_to_windows(paths: &[PathBuf]) -> Result<()> {
    let data = data_object(paths)?;
    let effects = DROPEFFECT_COPY | DROPEFFECT_MOVE | DROPEFFECT_LINK;
    // SAFETY: GPUI has initialized OLE on this thread, and `data` outlives the call. Windows
    // supplies the drop source.
    unsafe { SHDoDragDrop(None, &data, None::<&IDropSource>, effects) }.map(drop)
}

/// Holds the paths in the same form as the clipboard does.
fn data_object(paths: &[PathBuf]) -> Result<IDataObject> {
    let bytes = encode(paths);
    // SAFETY: the block has the size of `bytes` and is unlocked before it is handed over. The
    // data object owns it after success, because of `true`.
    unsafe {
        let data: IDataObject = SHCreateDataObject(None, None, None)?;
        let block = GlobalAlloc(GMEM_MOVEABLE, bytes.len())?;
        let start = GlobalLock(block);
        if start.is_null() {
            let error = Error::from_thread();
            let _ = GlobalFree(Some(block));
            return Err(error);
        }
        std::ptr::copy_nonoverlapping(bytes.as_ptr(), start.cast(), bytes.len());
        // Reports an error also when it worked and nothing is locked any more.
        let _ = GlobalUnlock(block);
        let result = data.SetData(&FILES, &medium(block), true);
        if result.is_err() {
            let _ = GlobalFree(Some(block));
        }
        result.map(|()| data)
    }
}

const FILES: FORMATETC = FORMATETC {
    cfFormat: CF_HDROP.0,
    ptd: std::ptr::null_mut(),
    dwAspect: DVASPECT_CONTENT.0,
    lindex: -1,
    tymed: TYMED_HGLOBAL.0 as u32,
};

fn medium(block: HGLOBAL) -> STGMEDIUM {
    STGMEDIUM {
        tymed: TYMED_HGLOBAL.0 as u32,
        u: STGMEDIUM_0 { hGlobal: block },
        pUnkForRelease: std::mem::ManuallyDrop::new(None),
    }
}

#[cfg(test)]
mod tests {
    use windows::Win32::System::Memory::GlobalSize;
    use windows::Win32::System::Ole::{OleInitialize, OleUninitialize, ReleaseStgMedium};

    use super::*;
    use crate::clipboard::decode;

    #[test]
    fn drops_move_on_the_same_drive_and_copy_to_another() {
        let sources = [PathBuf::from(r"C:\a"), r"c:\b\c".into()];
        let kind = |target: &str, control, shift| {
            kind_of_drop(&sources, Path::new(target), control, shift)
        };
        assert_eq!(kind(r"C:\to", false, false), Kind::Move);
        assert_eq!(kind(r"C:\to", true, false), Kind::Copy);
        assert_eq!(kind(r"D:\", false, false), Kind::Copy);
        assert_eq!(kind(r"\\server\share", false, false), Kind::Copy);
        assert_eq!(kind(r"D:\", false, true), Kind::Move);
    }

    #[test]
    fn other_programs_get_the_paths() {
        let paths = vec![PathBuf::from(r"C:\a b\සිංහල.txt"), r"\\server\x\y".into()];
        // SAFETY: OLE is initialized on this thread first. The medium is read while it is
        // valid and released once.
        unsafe {
            OleInitialize(None).unwrap();
            let data = data_object(&paths).unwrap();
            let mut medium = data.GetData(&FILES).unwrap();
            let block = medium.u.hGlobal;
            let start = GlobalLock(block).cast::<u8>();
            let bytes = std::slice::from_raw_parts(start, GlobalSize(block)).to_vec();
            let _ = GlobalUnlock(block);
            ReleaseStgMedium(&mut medium);
            drop(data);
            OleUninitialize();
            assert_eq!(decode(&bytes), Some(paths));
        }
    }
}
