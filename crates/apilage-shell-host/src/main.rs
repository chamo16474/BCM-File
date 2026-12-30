// Copyright (c) 2026 Buddhimal Chamod Madagedara. MIT License.

//! Loads shell extensions away from the main app. Reads requests from its input, and exits
//! when that closes.

#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod apps;
mod ask;
mod document;
mod facts;
mod menu;
mod network;
mod paste;
mod rar;
mod recycle;
mod share;
mod thumbnail;
mod trash;
mod unpack;

use std::io::{BufRead, Write};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{TryRecvError, channel};

use apilage_core::provenance;
use apilage_shell_host::wire::{MenuItem, Picture, Request, Response};
use windows::Win32::Foundation::{LPARAM, WPARAM};
use windows::Win32::System::Ole::OleInitialize;
use windows::Win32::System::Threading::GetCurrentThreadId;
use windows::Win32::UI::WindowsAndMessaging::{
    DispatchMessageW, GetMessageW, MSG, PM_NOREMOVE, PeekMessageW, PostThreadMessageW,
    TranslateMessage, WM_NULL,
};

fn main() -> windows::core::Result<()> {
    if std::env::args_os().nth(1).is_some_and(|a| a == "--about") {
        println!("APILAGEFile shell host. (c) 2026 {}", provenance::AUTHOR);
        return Ok(());
    }
    if let Some(server) = std::env::var_os(ask::VARIABLE) {
        let question = std::env::args_os().nth(1).unwrap_or_default();
        let answered = ask::run(&server.to_string_lossy(), &question.to_string_lossy());
        std::process::exit(i32::from(!answered));
    }
    let first = std::env::args_os().nth(1).unwrap_or_default();
    let has_password = first == apilage_archive::host::WITH_PASSWORD;
    if first == apilage_archive::host::ARGUMENT || has_password {
        let path = std::env::args_os().nth(2).unwrap_or_default();
        // If the app is gone, there is nobody to tell.
        let _ = unpack::run(std::path::Path::new(&path), has_password);
        return Ok(());
    }
    // SAFETY: first COM call on this thread. It stays initialized until the process ends.
    unsafe { OleInitialize(None)? };
    // Creates the message queue, so that no wake-up is lost.
    // SAFETY: `message` is a valid out pointer.
    unsafe {
        let _ = PeekMessageW(&mut MSG::default(), None, 0, 0, PM_NOREMOVE);
    }
    // SAFETY: takes no arguments.
    let main_thread = unsafe { GetCurrentThreadId() };
    let (sender, requests) = channel();
    std::thread::spawn(move || {
        // SAFETY: only posts a message without content, which wakes the main thread.
        let wake = || unsafe {
            let _ = PostThreadMessageW(main_thread, WM_NULL, WPARAM(0), LPARAM(0));
        };
        // Ends at the first line that is not our protocol, and with it this process.
        let lines = std::io::stdin().lock().lines().map_while(Result::ok);
        for request in lines.map_while(|line| Request::decode(&line)) {
            // The app sends the next request only after the end of the last one, so this always
            // belongs to the request that runs.
            let stop = request == Request::Stop;
            STOP.store(stop, Ordering::Relaxed);
            if stop {
                continue;
            }
            if sender.send(request).is_err() {
                break;
            }
            wake();
        }
        drop(sender);
        wake();
    });
    let mut message = MSG::default();
    loop {
        match requests.try_recv() {
            Ok(request) => handle(request),
            Err(TryRecvError::Disconnected) => return Ok(()),
            // COM needs its messages handled on this thread. Sleeps until there is one.
            // SAFETY: `message` is valid, and is dispatched on the thread that owns it.
            Err(TryRecvError::Empty) => unsafe {
                if GetMessageW(&mut message, None, 0, 0).0 <= 0 {
                    return Ok(());
                }
                let _ = TranslateMessage(&message);
                DispatchMessageW(&message);
            },
        }
    }
}

/// Items handled at once.
const BATCH: usize = 200;

/// The app wants the request that runs to end after its current item.
static STOP: AtomicBool = AtomicBool::new(false);

fn is_stopped() -> bool {
    STOP.load(Ordering::Relaxed)
}

/// Answers after every batch, so that the app sees progress and knows what was done if this
/// process ends in the middle.
fn handle(request: Request) {
    // The app does not ask for these. But OneDrive can free the space of a file at any time.
    if request.reads().is_some_and(thumbnail::is_online_only) {
        send(&Response::Failed("the file is only online".to_owned()));
        send(&Response::Done);
        return;
    }
    match request {
        Request::Stop => return,
        Request::Recycle(paths) => {
            for some in paths.chunks(BATCH).take_while(|_| !is_stopped()) {
                recycle::recycle(some);
            }
        }
        Request::Restore(pairs) => {
            for some in pairs.chunks(BATCH).take_while(|_| !is_stopped()) {
                recycle::restore(some).iter().for_each(send);
            }
        }
        Request::Bin => {
            if let Err(error) = trash::while_busy(|| trash::list(|answer| send(&answer))) {
                send(&Response::Failed(error.message()));
            }
        }
        Request::RemoveFromBin(paths) => {
            for some in paths.chunks(BATCH).take_while(|_| !is_stopped()) {
                let answers = trash::while_busy(|| trash::remove(some));
                answers.iter().for_each(send);
            }
        }
        Request::EmptyBin => {
            if let Err(error) = trash::while_busy(trash::empty) {
                send(&Response::Failed(error.message()));
            }
        }
        Request::Menu(paths) => send_menu(menu::items(false, &paths)),
        Request::FolderMenu(folder) => send_menu(menu::items(true, &[folder])),
        Request::Invoke {
            inside,
            paths,
            id,
            text,
        } => menu::invoke(inside, paths, id, text),
        Request::Apps(ending) => send_menu(apps::list(&ending)),
        Request::OpenIn(app, paths) => apps::open(app, paths),
        Request::Share(paths) => share::show(paths),
        Request::Facts(path) => match facts::read(&path) {
            Ok(facts) => {
                let facts = facts.into_iter();
                facts.for_each(|(name, value)| send(&Response::Fact(name, value)));
            }
            Err(error) => send(&Response::Failed(error.message())),
        },
        Request::Paste(folder) => {
            if let Err(message) = paste::into(&folder) {
                send(&Response::Failed(message));
            }
        }
        Request::Properties(paths) => menu::properties(paths),
        Request::OpenWith(path) => menu::open_with(path),
        Request::Eject(drive) => menu::eject(drive),
        // On its own thread, because it waits, and this one has to handle messages.
        Request::Page(path, page, size) => {
            let work = std::thread::spawn(move || document::page(&path, page, size));
            match work.join() {
                Ok(Ok((pages, picture))) => {
                    send(&Response::Pages(pages));
                    send(&Response::Picture(picture));
                }
                Ok(Err(error)) => send(&Response::Failed(error.message())),
                Err(_) => send(&Response::Failed("it is damaged".to_owned())),
            }
        }
        Request::Thumbnail(path, size) => send_picture(thumbnail::read(&path, size)),
        Request::StoredThumbnail(path, size) => send_picture(thumbnail::stored(&path, size)),
        Request::Icon(path, size) => send_picture(thumbnail::icon(&path, size)),
        Request::AppIcon(ending, size) => send_picture(apps::default_icon(&ending, size)),
        // It can ask for a password, so this thread must go on. The app waits for the answer,
        // and sends nothing else to this process before it.
        Request::MapDrive(mapping) => {
            std::thread::spawn(move || {
                if let Err(error) = network::map(&mapping) {
                    send(&Response::Failed(error.message()));
                }
                send(&Response::Done);
            });
            return;
        }
        Request::Network(action, drive) => {
            std::thread::spawn(move || {
                if let Err(error) = network::run(action, &drive.to_string_lossy()) {
                    send(&Response::Failed(error.message()));
                }
                send(&Response::Done);
            });
            return;
        }
    }
    send(&Response::Done);
}

fn send_menu(items: Result<Vec<MenuItem>, String>) {
    match items {
        Ok(items) => items.into_iter().map(Response::Item).for_each(|r| send(&r)),
        Err(message) => send(&Response::Failed(message)),
    }
}

fn send_picture(picture: windows::core::Result<Picture>) {
    send(&match picture {
        Ok(picture) => Response::Picture(picture),
        Err(error) => Response::Failed(error.message()),
    });
}

fn send(response: &Response) {
    let mut out = std::io::stdout().lock();
    // If the app is gone, the closed input ends this process.
    let _ = writeln!(out, "{}", response.encode()).and_then(|()| out.flush());
}
