// Copyright (c) 2026 Buddhimal Chamod Madagedara. All rights reserved.

//! Loads shell extensions away from the main app. Reads requests from its input, and exits
//! when that closes.

#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod recycle;

use std::io::{BufRead, Write};
use std::sync::mpsc::{RecvTimeoutError, channel};
use std::time::Duration;

use bcm_core::provenance;
use bcm_shell_host::wire::{Request, Response};
use windows::Win32::System::Ole::OleInitialize;
use windows::Win32::UI::WindowsAndMessaging::{
    DispatchMessageW, MSG, PM_REMOVE, PeekMessageW, TranslateMessage,
};

fn main() -> windows::core::Result<()> {
    if std::env::args_os().nth(1).is_some_and(|a| a == "--about") {
        println!("BCM Files shell host. (c) 2026 {}", provenance::AUTHOR);
        return Ok(());
    }
    // SAFETY: first COM call on this thread. It stays initialized until the process ends.
    unsafe { OleInitialize(None)? };
    let (sender, requests) = channel();
    std::thread::spawn(move || {
        // Ends at the first line that is not our protocol, and with it this process.
        let lines = std::io::stdin().lock().lines().map_while(Result::ok);
        for request in lines.map_while(|line| Request::decode(&line)) {
            if sender.send(request).is_err() {
                break;
            }
        }
    });
    loop {
        // COM needs its messages handled on this thread.
        pump_messages();
        match requests.recv_timeout(Duration::from_millis(20)) {
            Ok(request) => handle(request),
            Err(RecvTimeoutError::Timeout) => {}
            Err(RecvTimeoutError::Disconnected) => return Ok(()),
        }
    }
}

/// Items handled at once. The app waits for an answer after each batch.
const BATCH: usize = 200;

/// Answers after every batch, so that the app sees progress and knows what was done if this
/// process ends in the middle.
fn handle(request: Request) {
    match request {
        Request::Recycle(paths) => {
            for some in paths.chunks(BATCH) {
                recycle::recycle(some).iter().for_each(send);
            }
        }
        Request::Restore(pairs) => {
            for some in pairs.chunks(BATCH) {
                recycle::restore(some).iter().for_each(send);
            }
        }
    }
    send(&Response::Done);
}

fn send(response: &Response) {
    let mut out = std::io::stdout().lock();
    // If the app is gone, the closed input ends this process.
    let _ = writeln!(out, "{}", response.encode()).and_then(|()| out.flush());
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
