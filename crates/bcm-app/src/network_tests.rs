// Copyright (c) 2026 Buddhimal Chamod Madagedara. All rights reserved.

//! Uses the whole window with real network folders. The computer shares a temporary folder
//! with itself, which needs an administrator, so all of this runs only in CI.

use std::fs;
use std::path::PathBuf;
use std::process::Command as Process;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use bcm_core::command::Command;
use bcm_shell_host::ShellClient;
use gpui::TestAppContext;

use crate::browser::Overlay;
use crate::operations::Reply;
use crate::tab::LoadState;
use crate::window_tests::{Fixture, open, position};

const DRIVE: &str = "X:";

fn net(arguments: &[&str]) {
    let output = Process::new("net").args(arguments).output().unwrap();
    let text = String::from_utf8_lossy(&output.stderr);
    assert!(output.status.success(), "net {arguments:?}: {text}");
}

/// Shares the folder "from" of the window until it is dropped.
struct Share {
    name: &'static str,
    folder: PathBuf,
}

impl Share {
    fn new(name: &'static str, folder: PathBuf) -> Self {
        assert!(std::env::var_os("GITHUB_ACTIONS").is_some());
        let share = Self { name, folder };
        share.start();
        share
    }

    fn start(&self) {
        let what = format!("{}={}", self.name, self.folder.display());
        net(&["share", &what, "/grant:everyone,full"]);
    }

    fn stop(&self) {
        net(&["share", self.name, "/delete", "/y"]);
    }

    fn path(&self) -> PathBuf {
        format!(r"\\localhost\{}", self.name).into()
    }
}

impl Drop for Share {
    fn drop(&mut self) {
        let _ = Process::new("net")
            .args(["share", self.name, "/delete", "/y"])
            .output();
    }
}

/// Removes the drive letter, also if the test failed.
struct Mapped;

impl Drop for Mapped {
    fn drop(&mut self) {
        let _ = Process::new("net")
            .args(["use", DRIVE, "/delete", "/y"])
            .output();
    }
}

fn go(window: &mut Fixture, path: PathBuf) {
    let browser = window.browser.clone();
    window.update(|window, cx| {
        browser.update(cx, |browser, cx| browser.navigate(path, window, cx));
    });
}

/// The real program for the work of the Windows shell.
fn use_shell_host(window: &mut Fixture) {
    let test = std::env::current_exe().unwrap();
    let mut places = test
        .ancestors()
        .map(|folder| folder.join("bcm-shell-host.exe"));
    let host = places.find(|path| path.is_file()).unwrap();
    let client = || {
        let client = ShellClient::new(host.clone(), Duration::from_secs(60));
        Arc::new(Mutex::new(client))
    };
    let browser = window.browser.clone();
    window.update(|_, cx| {
        browser.update(cx, |browser, _| {
            browser.network_shell = client();
            browser.shell = client();
        });
    });
}

#[gpui::test]
#[ignore = "shares a folder, which needs an administrator, so it runs only in CI"]
fn a_share_is_browsed_searched_and_warns_before_deleting(cx: &mut TestAppContext) {
    let mut window = open(cx, &["one.txt", "deep/two report.txt"]);
    let from = window.root.join("from");
    let share = Share::new("bcmtest1", from.clone());
    use_shell_host(&mut window);
    go(&mut window, share.path());
    window.wait("the files of the share", |browser| {
        position(browser, "one.txt").is_some() && browser.tab().state == LoadState::Ready
    });
    // A change by another computer appears.
    fs::write(from.join("new.txt"), "new").unwrap();
    window.wait("the new file", |browser| {
        position(browser, "new.txt").is_some()
    });

    window.run(Command::SearchHere);
    window.simulate_input("report");
    window.wait("the file in a subfolder", |browser| {
        let mut results = browser.finder.results.iter();
        !browser.finder.running
            && results.any(|result| result.found.entry.name == *"two report.txt")
    });
    window.simulate_keystrokes("escape");

    // Windows has no Recycle Bin there, so nothing may happen before the warning.
    window.select("one.txt");
    window.run(Command::Delete);
    window.wait("the warning", |browser| browser.overlay == Overlay::Delete);
    assert!(from.join("one.txt").exists());
    let lines = window.read(|browser| browser.dialog().unwrap().lines);
    for part in ["Recycle Bin", "cannot be undone", "network location"] {
        assert!(lines.iter().any(|line| line.contains(part)), "{lines:?}");
    }
    let browser = window.browser.clone();
    window.update(|window, cx| {
        browser.update(cx, |browser, cx| browser.reply(Reply::Delete, window, cx));
    });
    window.wait_for_file(&from.join("one.txt"), false);
    assert!(from.join("deep/two report.txt").exists());
}

#[gpui::test]
#[ignore = "shares a folder, which needs an administrator, so it runs only in CI"]
fn a_server_lists_its_shares(cx: &mut TestAppContext) {
    let mut window = open(cx, &["one.txt"]);
    let from = window.root.join("from");
    let share = Share::new("bcmtest3", from.clone());
    go(&mut window, r"\\localhost".into());
    window.wait("the share", |browser| {
        position(browser, "bcmtest3").is_some()
    });
    // Hidden shares, such as C$, are not listed.
    let hidden = |browser: &crate::browser::Browser| position(browser, "C$").is_some();
    assert!(!window.read(hidden));
    window.select("bcmtest3");
    window.run(Command::Delete);
    assert!(from.join("one.txt").exists());
    assert_eq!(window.read(|browser| browser.overlay), Overlay::None);
    window.run(Command::Open);
    let path = share.path();
    window.wait("the file in the share", move |browser| {
        browser.tab().path == path && position(browser, "one.txt").is_some()
    });
    window.run(Command::Up);
    window.wait("the server", |browser| {
        browser.tab().path == *r"\\localhost" && position(browser, "bcmtest3").is_some()
    });
}

#[gpui::test]
#[ignore = "maps a network drive, so it runs only in CI"]
fn a_mapped_drive_goes_offline_comes_back_and_is_disconnected(cx: &mut TestAppContext) {
    let mut window = open(cx, &["one.txt"]);
    let share = Share::new("bcmtest2", window.root.join("from"));
    use_shell_host(&mut window);
    let path = share.path();
    net(&["use", DRIVE, path.to_str().unwrap(), "/persistent:yes"]);
    let _mapped = Mapped;
    let known = |browser: &crate::browser::Browser| {
        let mut drives = browser.drives.iter();
        drives.any(|drive| {
            drive.root == std::path::Path::new(r"X:\")
                && drive.kind == bcm_fs::places::DriveKind::Network
        })
    };
    window.wait("the drive in the sidebar", known);
    go(&mut window, r"X:\".into());
    window.wait("the files of the drive", |browser| {
        position(browser, "one.txt").is_some() && browser.tab().state == LoadState::Ready
    });

    share.stop();
    window.run(Command::Refresh);
    window.wait("the error", |browser| {
        matches!(browser.tab().state, LoadState::Failed(_))
    });
    assert!(window.debug_bounds("button-Reconnect").is_some());
    share.start();
    window.run(Command::ReconnectDrive);
    window.wait("the files after reconnecting", |browser| {
        position(browser, "one.txt").is_some() && browser.tab().state == LoadState::Ready
    });

    window.run(Command::DisconnectDrive);
    window.wait("the end of the drive", |browser| !known(browser));
    let message = window.read(|browser| browser.message.clone());
    assert_eq!(message.as_deref(), Some("X: is disconnected."));
}

#[gpui::test]
#[ignore = "asks an address in the network that does not answer, so it runs only in CI"]
fn a_dead_server_does_not_delay_another_folder(cx: &mut TestAppContext) {
    assert!(std::env::var_os("GITHUB_ACTIONS").is_some());
    let mut window = open(cx, &["box/inside.txt"]);
    let inside = window.root.join("from/box");
    // A private address without a computer.
    go(&mut window, r"\\10.255.255.1\share".into());
    assert_eq!(
        window.read(|browser| browser.tab().state.clone()),
        LoadState::Loading
    );
    window.run(Command::NewTab);
    let started = Instant::now();
    go(&mut window, inside);
    window.wait("the other folder", |browser| {
        position(browser, "inside.txt").is_some()
    });
    let time = started.elapsed();
    assert!(time < Duration::from_secs(2), "{time:?}");
    // The first tab says so, and does not stay empty without a reason.
    window.wait("the message about the server", |browser| {
        let tabs = browser.panes.iter().flat_map(|pane| &pane.tabs);
        let mut dead = tabs.filter(|tab| tab.path.starts_with(r"\\10.255.255.1\share"));
        dead.any(|tab| matches!(tab.state, LoadState::Slow | LoadState::Failed(_)))
    });
}
