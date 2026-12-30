// Copyright (c) 2026 Buddhimal Chamod Madagedara. MIT License.

//! Reads the real context menu, but runs nothing from it.

use std::time::Duration;

use apilage_shell_host::{HostError, Request, Response, ShellClient};

#[test]
fn the_windows_menu_is_read_without_the_commands_we_have() {
    let folder = tempfile::tempdir().unwrap();
    let folder = std::fs::canonicalize(folder.path()).unwrap();
    let folder = std::path::PathBuf::from(folder.to_str().unwrap().trim_start_matches(r"\\?\"));
    let files = [folder.join("a.txt"), folder.join("b සිංහල.txt")];
    for file in &files {
        std::fs::write(file, "x").unwrap();
    }
    let exe = env!("CARGO_BIN_EXE_apilage-shell-host").into();
    let mut client = ShellClient::new(exe, Duration::from_secs(60));
    for paths in [vec![files[0].clone()], files.to_vec(), vec![folder.clone()]] {
        let mut items = Vec::new();
        let request = Request::Menu(paths);
        let result = client.call(&request, |answer| {
            if let Response::Item(item) = answer {
                items.push(item);
            }
        });
        assert_eq!(result, Ok(()));
        assert!(items.iter().any(|item| item.id.is_some()), "{items:?}");
        for own in ["Cut", "Copy", "Delete", "Rename", "Properties"] {
            assert!(
                !items.iter().any(|item| item.text == own),
                "{own}: {items:?}"
            );
        }
    }
    // The empty space of a folder has its own menu, with new files of all types.
    let mut verbs = Vec::new();
    let result = client.call(&Request::FolderMenu(folder.clone()), |answer| {
        if let Response::Item(item) = answer {
            verbs.push(item.verb);
        }
    });
    assert_eq!(result, Ok(()));
    assert!(verbs.iter().any(|verb| verb == "new"), "{verbs:?}");
    let missing = Request::Menu(vec![folder.join("missing")]);
    let result = client.call(&missing, |_| {});
    assert!(matches!(result, Err(HostError::Shell(_))));
}

#[test]
#[ignore = "uses the real clipboard, so it runs only in CI"]
fn what_explorer_copied_is_pasted() {
    use std::sync::mpsc::{TryRecvError, channel};
    use windows::Win32::System::Com::IDataObject;
    use windows::Win32::System::Ole::{OleInitialize, OleSetClipboard, OleUninitialize};
    use windows::Win32::UI::Shell::{BHID_DataObject, IShellItem, SHCreateItemFromParsingName};
    use windows::Win32::UI::WindowsAndMessaging::{DispatchMessageW, MSG, PM_REMOVE, PeekMessageW};
    use windows::core::HSTRING;
    assert!(std::env::var_os("GITHUB_ACTIONS").is_some());
    let guard = tempfile::tempdir().unwrap();
    let root = std::fs::canonicalize(guard.path()).unwrap();
    let root = std::path::PathBuf::from(root.to_str().unwrap().trim_start_matches(r"\\?\"));
    let (from, to) = (root.join("from"), root.join("to"));
    std::fs::create_dir_all(from.join("DCIM/inner")).unwrap();
    std::fs::create_dir(&to).unwrap();
    std::fs::write(from.join("DCIM/inner/a සිංහල.jpg"), "picture").unwrap();
    let (ready, is_ready) = channel();
    let (stop, stopped) = channel::<()>();
    let source = from.join("DCIM");
    let explorer = std::thread::spawn(move || {
        // SAFETY: OLE is initialized first on this thread, and ended after all objects.
        unsafe {
            OleInitialize(None).unwrap();
            let item: IShellItem =
                SHCreateItemFromParsingName(&HSTRING::from(source.as_path()), None).unwrap();
            let data: IDataObject = item.BindToHandler(None, &BHID_DataObject).unwrap();
            OleSetClipboard(&data).unwrap();
            ready.send(()).unwrap();
            // Like Explorer, it has the data until somebody asks for them, so it must go on
            // answering.
            let mut message = MSG::default();
            while stopped.try_recv() == Err(TryRecvError::Empty) {
                while PeekMessageW(&mut message, None, 0, 0, PM_REMOVE).as_bool() {
                    DispatchMessageW(&message);
                }
                std::thread::sleep(Duration::from_millis(5));
            }
            OleSetClipboard(None).unwrap();
            drop((data, item));
            OleUninitialize();
        }
    });
    is_ready.recv().unwrap();
    let exe = env!("CARGO_BIN_EXE_apilage-shell-host").into();
    let mut client = ShellClient::new(exe, Duration::from_secs(60));
    let result = client.call(&Request::Paste(to.clone()), |_| {});
    drop(stop);
    explorer.join().unwrap();
    assert_eq!(result, Ok(()));
    let copy = std::fs::read_to_string(to.join("DCIM/inner/a සිංහල.jpg")).unwrap();
    assert_eq!(copy, "picture");
    assert!(from.join("DCIM/inner/a සිංහල.jpg").exists());
}

/// The titles of all windows that can be seen.
fn windows() -> Vec<(isize, String)> {
    use windows::Win32::Foundation::{HWND, LPARAM};
    use windows::Win32::UI::WindowsAndMessaging::{EnumWindows, GetWindowTextW, IsWindowVisible};
    unsafe extern "system" fn add(window: HWND, list: LPARAM) -> windows::core::BOOL {
        let mut text = [0u16; 256];
        // SAFETY: `list` is the vector below, which lives through the call.
        unsafe {
            if IsWindowVisible(window).as_bool() {
                let length = GetWindowTextW(window, &mut text) as usize;
                let title = String::from_utf16_lossy(&text[..length]);
                (*(list.0 as *mut Vec<(isize, String)>)).push((window.0 as isize, title));
            }
        }
        true.into()
    }
    let mut list: Vec<(isize, String)> = Vec::new();
    // SAFETY: the function above fits, and only runs during this call.
    unsafe { EnumWindows(Some(add), LPARAM(&raw mut list as isize)) }.unwrap();
    list
}

#[test]
#[ignore = "opens windows on the screen, so it runs only in CI"]
fn properties_and_open_with_appear() {
    assert!(std::env::var_os("GITHUB_ACTIONS").is_some());
    let folder = tempfile::tempdir().unwrap();
    let file = folder.path().join("sample file.unknown-type");
    std::fs::write(&file, "x").unwrap();
    let exe = env!("CARGO_BIN_EXE_apilage-shell-host").into();
    let mut client = ShellClient::new(exe, Duration::from_secs(60));
    let mut appears = |request: Request, title: &str| {
        let before = windows();
        client.call(&request, |_| {}).unwrap();
        let started = std::time::Instant::now();
        loop {
            let now = windows();
            let mut new = now.iter().filter(|window| !before.contains(window));
            if new.any(|(_, text)| text.contains(title)) {
                return;
            }
            let late = started.elapsed() > Duration::from_secs(30);
            assert!(!late, "{request:?}: {now:?}");
            std::thread::sleep(Duration::from_millis(100));
        }
    };
    appears(Request::Properties(vec![file.clone()]), "sample file");
    let running = || {
        let list = std::process::Command::new("tasklist").output().unwrap();
        let list = String::from_utf8_lossy(&list.stdout).to_lowercase();
        list.contains("openwith.exe") || list.contains("pickerhost.exe")
    };
    let before = windows();
    assert!(!running());
    client.call(&Request::OpenWith(file), |_| {}).unwrap();
    let started = std::time::Instant::now();
    while !running() && !windows().iter().any(|window| !before.contains(window)) {
        let late = started.elapsed() > Duration::from_secs(30);
        let list = std::process::Command::new("tasklist").output().unwrap();
        let list = String::from_utf8_lossy(&list.stdout).into_owned();
        assert!(!late, "{:?} {list}", windows());
        std::thread::sleep(Duration::from_millis(200));
    }
}

#[test]
#[ignore = "runs a command of Windows, so it runs only in CI"]
fn a_command_of_the_windows_menu_runs() {
    assert!(std::env::var_os("GITHUB_ACTIONS").is_some());
    let folder = tempfile::tempdir().unwrap();
    let root = std::fs::canonicalize(folder.path()).unwrap();
    let root = std::path::PathBuf::from(root.to_str().unwrap().trim_start_matches(r"\\?\"));
    let file = root.join("a.txt");
    std::fs::write(&file, "x").unwrap();
    let exe = env!("CARGO_BIN_EXE_apilage-shell-host").into();
    let mut client = ShellClient::new(exe, Duration::from_secs(60));
    let mut items = Vec::new();
    let paths = vec![file];
    let request = Request::Menu(paths.clone());
    let result = client.call(&request, |answer| {
        if let Response::Item(item) = answer {
            items.push(item);
        }
    });
    assert_eq!(result, Ok(()));
    let item = items
        .iter()
        .find(|item| item.text == "Create shortcut")
        .unwrap_or_else(|| panic!("{items:?}"));
    let made = || std::fs::read_dir(&root).unwrap().count() == 2;
    let mut run = |text: &str| {
        let (paths, id, text) = (paths.clone(), item.id.unwrap(), text.to_owned());
        let request = Request::Invoke {
            inside: false,
            paths,
            id,
            text,
        };
        client.call(&request, |_| {}).unwrap();
        std::thread::sleep(Duration::from_secs(3));
    };
    // The number belongs to another text now, so nothing may happen.
    run("Something else");
    assert!(!made());
    run("Create shortcut");
    assert!(made());
}
