// Copyright (c) 2026 Buddhimal Chamod Madagedara. All rights reserved.

//! Drops our data object on Explorer's own folder drop handler, inside a temporary folder.
//! Moving the mouse is left to a manual test.

use std::path::Path;
use std::time::{Duration, Instant};

use bcm_prototypes::drag_out::data_object;
use windows::Win32::Foundation::POINTL;
use windows::Win32::System::Ole::{
    DROPEFFECT_COPY, DROPEFFECT_MOVE, DROPEFFECT_NONE, IDropTarget, OleInitialize,
};
use windows::Win32::System::SystemServices::{
    MK_CONTROL, MK_LBUTTON, MK_SHIFT, MODIFIERKEYS_FLAGS,
};
use windows::Win32::UI::Shell::{BHID_SFUIObject, IShellItem, SHCreateItemFromParsingName};
use windows::Win32::UI::WindowsAndMessaging::{
    DispatchMessageW, MSG, PM_REMOVE, PeekMessageW, TranslateMessage,
};
use windows::core::HSTRING;

const NAMES: [&str; 2] = ["plain.txt", "සිංහල தமிழ் 😀.txt"];

#[test]
fn explorer_copies_with_control_held() {
    drop_files(MK_CONTROL, true);
}

#[test]
fn explorer_moves_with_shift_held() {
    drop_files(MK_SHIFT, false);
}

fn drop_files(keys: MODIFIERKEYS_FLAGS, source_remains: bool) {
    let root = tempfile::tempdir().unwrap();
    let (from, to) = (root.path().join("from"), root.path().join("to"));
    std::fs::create_dir(&from).unwrap();
    std::fs::create_dir(&to).unwrap();
    let paths = NAMES.map(|name| from.join(name));
    for path in &paths {
        std::fs::write(path, path.as_os_str().as_encoded_bytes()).unwrap();
    }

    // SAFETY: OLE is initialized first, on this test's own thread, and all objects are valid.
    unsafe {
        OleInitialize(None).unwrap();
        let folder: IShellItem =
            SHCreateItemFromParsingName(&HSTRING::from(to.as_path()), None).unwrap();
        let target: IDropTarget = folder.BindToHandler(None, &BHID_SFUIObject).unwrap();
        let mut effect = DROPEFFECT_COPY | DROPEFFECT_MOVE;
        let (data, point) = (data_object(&paths).unwrap(), POINTL::default());
        target
            .DragEnter(&data, keys | MK_LBUTTON, point, &mut effect)
            .unwrap();
        assert_ne!(effect, DROPEFFECT_NONE, "Explorer refused the files");
        target.Drop(&data, keys, point, &mut effect).unwrap();
        println!("reported effect: {effect:?}");
    }

    let finished = || {
        NAMES.iter().all(|name| {
            let content = std::fs::read(to.join(name)).unwrap_or_default();
            content == from.join(name).as_os_str().as_encoded_bytes()
                && from.join(name).exists() == source_remains
        })
    };
    assert!(
        wait_for(finished),
        "from: {:?}, to: {:?}",
        list(&from),
        list(&to)
    );
}

/// The shell may finish the transfer after the drop returns, and needs a message loop.
fn wait_for(condition: impl Fn() -> bool) -> bool {
    let deadline = Instant::now() + Duration::from_secs(15);
    while Instant::now() < deadline {
        if condition() {
            return true;
        }
        let mut message = MSG::default();
        // SAFETY: `message` is a valid out pointer used only on this thread.
        unsafe {
            while PeekMessageW(&mut message, None, 0, 0, PM_REMOVE).as_bool() {
                let _ = TranslateMessage(&message);
                DispatchMessageW(&message);
            }
        }
        std::thread::sleep(Duration::from_millis(10));
    }
    false
}

fn list(dir: &Path) -> Vec<std::ffi::OsString> {
    let entries = std::fs::read_dir(dir).unwrap();
    entries.map(|entry| entry.unwrap().file_name()).collect()
}
