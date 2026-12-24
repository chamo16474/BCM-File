// Copyright (c) 2026 Buddhimal Chamod Madagedara. All rights reserved.

//! Loads shell extensions away from the main app. Exits when its input closes.

use std::io::{BufRead, Write};
use std::path::Path;
use std::sync::mpsc::{RecvTimeoutError, channel};
use std::time::Duration;

use bcm_prototypes::shell_menu::ShellMenu;
use bcm_prototypes::wire::{Request, Response};
use windows::Win32::System::Ole::OleInitialize;
use windows::Win32::UI::WindowsAndMessaging::{
    DispatchMessageW, MSG, PM_REMOVE, PeekMessageW, TranslateMessage,
};

fn main() -> windows::core::Result<()> {
    // SAFETY: first COM call on this thread. It stays initialized until the process ends.
    unsafe { OleInitialize(None)? };
    let (sender, requests) = channel();
    std::thread::spawn(move || {
        for line in std::io::stdin().lock().lines().map_while(Result::ok) {
            if sender.send(Request::decode(&line)).is_err() {
                break;
            }
        }
    });
    loop {
        // Windows opened by a command, such as Properties, need their messages handled.
        pump_messages();
        match requests.recv_timeout(Duration::from_millis(10)) {
            Ok(request) => reply(request),
            Err(RecvTimeoutError::Timeout) => {}
            Err(RecvTimeoutError::Disconnected) => return Ok(()),
        }
    }
}

fn reply(request: Option<Request>) {
    let responses = match request {
        Some(Request::Query(path)) => query(&path),
        Some(Request::Invoke { path, id }) => ShellMenu::open(&path)
            .and_then(|menu| {
                // Command IDs are assigned again on every query, after submenus are filled.
                menu.items();
                menu.invoke(id)
            })
            .map(|()| vec![Response::Done]),
        Some(Request::Hang) => loop {
            std::thread::sleep(Duration::from_secs(60));
        },
        Some(Request::Crash) => std::process::abort(),
        None => Ok(vec![Response::Failed("unknown request".to_owned())]),
    }
    .unwrap_or_else(|error| vec![Response::Failed(error.message())]);

    let mut out = std::io::stdout().lock();
    for response in responses {
        if writeln!(out, "{}", response.encode()).is_err() {
            return;
        }
    }
    // If the app is gone, the closed input ends this process.
    let _ = out.flush();
}

fn query(path: &Path) -> windows::core::Result<Vec<Response>> {
    let items = ShellMenu::open(path)?.items();
    Ok(items
        .into_iter()
        .map(Response::Item)
        .chain([Response::Done])
        .collect())
}

fn pump_messages() {
    let mut message = MSG::default();
    // SAFETY: `message` is a valid out pointer, and is dispatched on the thread that owns it.
    unsafe {
        while PeekMessageW(&mut message, None, 0, 0, PM_REMOVE).as_bool() {
            let _ = TranslateMessage(&message);
            DispatchMessageW(&message);
        }
    }
}
