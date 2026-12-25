// Copyright (c) 2026 Buddhimal Chamod Madagedara. All rights reserved.

//! The dialog of Windows that sends files to people, nearby devices and apps.

use std::path::PathBuf;

use windows::ApplicationModel::DataTransfer::{DataRequestedEventArgs, DataTransferManager};
use windows::Foundation::TypedEventHandler;
use windows::Storage::{IStorageItem, StorageFile};
use windows::Win32::Foundation::{E_FAIL, RECT};
use windows::Win32::UI::Shell::IDataTransferManagerInterop;
use windows::Win32::UI::WindowsAndMessaging::{
    CreateWindowExW, GetForegroundWindow, GetWindowRect, SetForegroundWindow, WS_EX_TOOLWINDOW,
    WS_EX_TOPMOST, WS_POPUP, WS_VISIBLE,
};
use windows::core::{AgileReference, Error, HSTRING, Interface, Result, factory, w};
use windows_collections::IIterable;

use crate::menu::on_own_thread;

/// Opening a file for Windows waits, which a thread that shows windows must not do.
fn items(paths: Vec<PathBuf>) -> Result<Vec<Option<IStorageItem>>> {
    let work = move || {
        let open = |path: &PathBuf| -> Result<AgileReference<IStorageItem>> {
            let name = HSTRING::from(path.as_path());
            let file = StorageFile::GetFileFromPathAsync(&name)?.join()?;
            AgileReference::new(&file.cast()?)
        };
        paths.iter().map(open).collect::<Result<Vec<_>>>()
    };
    let done = std::thread::spawn(work).join();
    let items = done.unwrap_or_else(|_| Err(Error::from(E_FAIL)))?;
    items.iter().map(|item| item.resolve().map(Some)).collect()
}

pub fn show(paths: Vec<PathBuf>) {
    on_own_thread(move || {
        let name = paths.first().and_then(|path| path.file_name());
        let mut title = name.unwrap_or_default().to_os_string();
        if paths.len() > 1 {
            title.push(format!(" + {}", paths.len() - 1));
        }
        let title = HSTRING::from(title);
        let items: IIterable<IStorageItem> = items(paths)?.into();
        let items = AgileReference::new(&items)?;
        // The dialog needs a window of this process. It appears over the middle of the app.
        // SAFETY: all names live through the calls, and `place` is a valid out pointer.
        let window = unsafe {
            let mut place = RECT::default();
            // Without it, the dialog appears at the corner of the screen.
            let _ = GetWindowRect(GetForegroundWindow(), &mut place);
            let (x, y) = (
                (place.left + place.right) / 2,
                (place.top + place.bottom) / 2,
            );
            let looks = WS_EX_TOOLWINDOW | WS_EX_TOPMOST;
            let style = WS_POPUP | WS_VISIBLE;
            let window = CreateWindowExW(
                looks,
                w!("STATIC"),
                w!("BCM Files"),
                style,
                x,
                y,
                1,
                1,
                None,
                None,
                None,
                None,
            )?;
            let _ = SetForegroundWindow(window);
            window
        };
        let interop = factory::<DataTransferManager, IDataTransferManagerInterop>()?;
        // SAFETY: the window is alive and belongs to this thread, which handles its messages.
        let manager: DataTransferManager = unsafe { interop.GetForWindow(window)? };
        manager.DataRequested(&TypedEventHandler::new(
            move |_, request: windows::core::Ref<'_, DataRequestedEventArgs>| {
                let data = request.ok()?.Request()?.Data()?;
                data.Properties()?.SetTitle(&title)?;
                data.SetStorageItemsReadOnly(&items.resolve()?)
            },
        ))?;
        // SAFETY: as above.
        unsafe { interop.ShowShareUIForWindow(window) }
    });
}
