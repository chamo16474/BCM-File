// Copyright (c) 2026 Buddhimal Chamod Madagedara. MIT License.

//! Uses the whole window with real network folders. The computer shares a temporary folder
//! with itself, which needs an administrator, so all of this runs only in CI.

use std::fs;
use std::io::Write as _;
use std::path::PathBuf;
use std::process::Command as Process;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use apilage_core::command::Command;
use apilage_ops::{Choice, Job, Kind, Operation, Phase};
use apilage_shell_host::ShellClient;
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
struct Mapped(&'static str);

impl Drop for Mapped {
    fn drop(&mut self) {
        let _ = Process::new("net")
            .args(["use", self.0, "/delete", "/y"])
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
        .map(|folder| folder.join("apilage-shell-host.exe"));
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
    let share = Share::new("apilagetest1", from.clone());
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
    let share = Share::new("apilagetest3", from.clone());
    go(&mut window, r"\\localhost".into());
    window.wait("the share", |browser| {
        position(browser, "apilagetest3").is_some()
    });
    // Hidden shares, such as C$, are not listed.
    let hidden = |browser: &crate::browser::Browser| position(browser, "C$").is_some();
    assert!(!window.read(hidden));
    window.select("apilagetest3");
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
        browser.tab().path == *r"\\localhost" && position(browser, "apilagetest3").is_some()
    });
}

#[gpui::test]
#[ignore = "maps a network drive, so it runs only in CI"]
fn a_mapped_drive_goes_offline_comes_back_and_is_disconnected(cx: &mut TestAppContext) {
    let mut window = open(cx, &["one.txt"]);
    let share = Share::new("apilagetest2", window.root.join("from"));
    use_shell_host(&mut window);
    let path = share.path();
    net(&["use", DRIVE, path.to_str().unwrap(), "/persistent:yes"]);
    let _mapped = Mapped(DRIVE);
    let known = |browser: &crate::browser::Browser| {
        let mut drives = browser.drives.iter();
        drives.any(|drive| {
            drive.root == std::path::Path::new(r"X:\")
                && drive.kind == apilage_fs::places::DriveKind::Network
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
#[ignore = "maps a network drive, so it runs only in CI"]
fn a_shared_folder_becomes_a_drive_with_the_menu(cx: &mut TestAppContext) {
    let mut window = open(cx, &["one.txt"]);
    let share = Share::new("apilagetest4", window.root.join("from"));
    use_shell_host(&mut window);
    go(&mut window, share.path());
    window.wait("the files of the share", |browser| {
        position(browser, "one.txt").is_some()
    });
    let path = share.path();
    assert_eq!(
        window.read(|browser| browser.special_look(&path)),
        Some("shared-folder")
    );
    window.run(Command::MapDrive);
    assert_eq!(window.read(|browser| browser.overlay), Overlay::Form);
    let _mapped = Mapped("Z:");
    // Everything is filled in: the folder that is shown, and the last free letter.
    window.fill(&[]);
    window.wait("the message", |browser| {
        browser.message.as_deref() == Some("Z: is connected.")
    });
    window.wait("the drive", |browser| {
        let mut drives = browser.drives.iter();
        drives.any(|drive| {
            drive.root == std::path::Path::new(r"Z:\")
                && drive.label.starts_with("apilagetest4")
                && drive
                    .target
                    .as_ref()
                    .is_some_and(|target| target.as_os_str().eq_ignore_ascii_case(&path))
        })
    });
    go(&mut window, r"Z:\".into());
    window.wait("the files of the drive", |browser| {
        browser.tab().path == *r"Z:\" && position(browser, "one.txt").is_some()
    });
}

/// Small files and a large one, as a user copies them, while the window shows the folder.
#[gpui::test]
#[ignore = "shares a folder, which needs an administrator, so it runs only in CI"]
fn a_copy_to_a_share_is_complete_and_keeps_the_rows(cx: &mut TestAppContext) {
    const SMALL: usize = 500;
    let mut window = open(cx, &["one.txt"]);
    let (work, to) = (window.root.join("work"), window.root.join("to"));
    fs::create_dir(&work).unwrap();
    for index in 0..SMALL {
        fs::write(
            work.join(format!("{index}.txt")),
            "x".repeat(index * 40 + 1),
        )
        .unwrap();
    }
    let large: Vec<u8> = (0..64 << 20).map(|at: u32| (at / 7) as u8).collect();
    fs::write(work.join("large.bin"), &large).unwrap();
    fs::write(to.join("here.txt"), "here").unwrap();
    let share = Share::new("apilagetest5", to.clone());
    go(&mut window, share.path());
    window.wait("the files of the share", |browser| {
        position(browser, "here.txt").is_some()
    });

    let operation = Operation::new(Kind::Copy, vec![work.clone()], share.path());
    let started = Instant::now();
    let job = add(&mut window, operation);
    window.wait("the end of the copy", |browser| {
        let tab = browser.tab();
        assert!(position(browser, "here.txt").is_some(), "{:?}", tab.state);
        job.phase().is_over()
    });
    let ours = started.elapsed();
    window.wait("the new folder", |browser| {
        position(browser, "work").is_some()
    });
    assert_eq!(fs::read_dir(to.join("work")).unwrap().count(), SMALL + 1);
    assert!(fs::read(to.join("work/large.bin")).unwrap() == large);
    for index in 0..SMALL {
        let copy = fs::metadata(to.join(format!("work/{index}.txt"))).unwrap();
        assert_eq!(copy.len(), index as u64 * 40 + 1);
    }

    let started = Instant::now();
    let robocopy = Process::new("robocopy")
        .arg(&work)
        .arg(share.path().join("other"))
        .args(["/E", "/MT:16", "/NFL", "/NDL", "/NJH", "/NJS", "/NP"])
        .output()
        .unwrap();
    // Up to 7 means that it worked.
    assert!(robocopy.status.code().unwrap() < 8);
    let theirs = started.elapsed();
    // Straight to the output, so that GitHub shows it with the result of the run.
    let _ = writeln!(
        std::io::stdout(),
        "\n::notice::{SMALL} files and 64 MB to a share: {ours:?}, robocopy /MT:16 {theirs:?}"
    );
}

#[gpui::test]
#[ignore = "shares a folder, which needs an administrator, so it runs only in CI"]
fn a_share_that_ends_during_a_move_loses_nothing(cx: &mut TestAppContext) {
    const FILES: usize = 40;
    let mut window = open(cx, &["one.txt"]);
    let (work, to) = (window.root.join("work"), window.root.join("to"));
    fs::create_dir(&work).unwrap();
    for index in 0..FILES {
        fs::write(
            work.join(format!("{index}.bin")),
            vec![index as u8; 4 << 20],
        )
        .unwrap();
    }
    let share = Share::new("apilagetest6", to.clone());
    let operation = Operation::new(Kind::Move, vec![work.clone()], share.path());
    let job = add(&mut window, operation);
    window.wait("the first files", |_| {
        job.phase().is_over() || fs::read_dir(to.join("work")).is_ok_and(|files| files.count() > 3)
    });
    share.stop();
    window.wait("the end of the move", |_| {
        if matches!(job.phase(), Phase::Asking(_)) {
            job.answer(Choice::Skip, true);
        }
        job.phase().is_over()
    });
    // Every file is complete in at least one of the two folders.
    for index in 0..FILES {
        let name = format!("{index}.bin");
        let whole = [work.join(&name), to.join("work").join(&name)]
            .iter()
            .any(|path| fs::read(path).is_ok_and(|bytes| bytes == vec![index as u8; 4 << 20]));
        assert!(whole, "{name}");
    }
}

fn add(window: &mut Fixture, operation: Operation) -> Arc<Job> {
    let browser = window.browser.clone();
    window.update(|window, cx| {
        browser.update(cx, |this, cx| this.add_operation(operation, window, cx))
    })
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
