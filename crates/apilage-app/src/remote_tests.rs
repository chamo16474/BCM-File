// Copyright (c) 2026 Buddhimal Chamod Madagedara. MIT License.

//! Uses folders on a "server" in the window: the SFTP server of OpenSSH that comes with Git,
//! without a network, on temporary folders.

use std::fs;
use std::path::PathBuf;
use std::sync::Arc;

use apilage_core::command::Command;
use apilage_core::settings::Settings;
use apilage_remote::{Client, Server};
use gpui::TestAppContext;

use crate::browser::Overlay;
use crate::operations::Reply;
use crate::remote::{is_remote, look_of, text_of, works};
use crate::window_tests::{Fixture, open_with};

/// The first pane shows "from" as a folder on a server.
fn open_server<'a>(cx: &'a mut TestAppContext, files: &[&str]) -> Option<(Fixture<'a>, PathBuf)> {
    let programs = PathBuf::from(std::env::var_os("ProgramFiles")?);
    let program = programs.join(r"Git\usr\lib\ssh\sftp-server.exe");
    if !program.is_file() {
        eprintln!("Git is not installed, so nothing was tested");
        return None;
    }
    let mut fixture = open_with(cx, files, Settings::default());
    let local = fixture
        .root
        .join("from")
        .to_str()
        .unwrap()
        .replace('\\', "/");
    let there = format!("/{}{}", local[..1].to_lowercase(), &local[2..]);
    let browser = fixture.browser.clone();
    fixture.update(|_, cx| {
        browser.update(cx, |browser, _| {
            browser.remote.connect = Arc::new(move |_: &Server, _: &str| {
                Client::start(std::process::Command::new(&program))
            });
        });
    });
    let address = format!("sftp://me@test{there}");
    fixture.update(|window, cx| {
        browser.update(cx, |browser, cx| {
            browser.connect_to(&address, window, cx).unwrap();
        });
    });
    let count = files.len();
    fixture.wait("the folder on the server", |browser| {
        is_remote(&browser.tab().path) && browser.tab().shown.order.len() == count
    });
    let folder = fixture.read(|browser| browser.tab().path.clone());
    assert_eq!(text_of(&folder), address);
    Some((fixture, folder))
}

#[gpui::test]
fn a_server_is_browsed_and_changed(cx: &mut TestAppContext) {
    let Some((mut fixture, folder)) = open_server(cx, &["a.txt", "b.txt", "sub/c.txt"]) else {
        return;
    };
    let from = fixture.root.join("from");
    let title = fixture.read(|browser| browser.tab().title());
    assert_eq!(title, "from");
    // Only the server itself has a picture of its own.
    assert_eq!(look_of(&folder), None);
    let server = folder.ancestors().filter_map(look_of).collect::<Vec<_>>();
    assert_eq!(server, ["server"]);

    // Rename and new folder, with a name that is taken first.
    fixture.select("a.txt");
    fixture.run(Command::Rename);
    fixture.simulate_input("b");
    fixture.simulate_keystrokes("enter");
    fixture.wait("the refusal", |browser| browser.name_problem.is_some());
    fixture.simulate_input("x");
    fixture.simulate_keystrokes("enter");
    fixture.wait("the new name", |browser| {
        crate::window_tests::position(browser, "bx.txt").is_some()
    });
    assert_eq!(
        fs::read_to_string(from.join("bx.txt")).unwrap(),
        "text of a.txt"
    );
    fixture.run(Command::NewFolder);
    fixture.simulate_input("made");
    fixture.simulate_keystrokes("enter");
    fixture.wait("the new folder", |browser| {
        crate::window_tests::position(browser, "made").is_some()
    });
    assert!(from.join("made").is_dir());

    // Into a folder, and back up to it.
    fixture.select("sub");
    fixture.run(Command::Open);
    fixture.wait("the inner folder", |browser| {
        browser.tab().path.ends_with("sub") && browser.tab().shown.order.len() == 1
    });
    fixture.run(Command::Up);
    fixture.wait("the outer folder", |browser| {
        browser.tab().shown.order.len() == 4
    });
    let name = fixture.read(|browser| browser.tab().selected_name());
    assert_eq!(name, Some("sub".into()));
    assert_eq!(fixture.read(|browser| browser.tab().path.clone()), folder);

    // Deleting asks first, because there is no Recycle Bin.
    fixture.run(Command::Delete);
    assert_eq!(fixture.read(|browser| browser.overlay), Overlay::Confirm);
    assert!(from.join("sub").exists());
    let browser = fixture.browser.clone();
    fixture.update(|window, cx| browser.update(cx, |b, cx| b.reply(Reply::Yes, window, cx)));
    fixture.wait("the end", |browser| {
        browser.tasks.is_empty() && browser.tab().shown.order.len() == 3
    });
    assert!(!from.join("sub").exists() && from.join("b.txt").exists());
}

#[gpui::test]
fn files_are_copied_from_and_to_a_server(cx: &mut TestAppContext) {
    let Some((mut fixture, folder)) = open_server(cx, &["a.txt", "sub/c.txt"]) else {
        return;
    };
    let (from, to) = (fixture.root.join("from"), fixture.root.join("to"));
    fixture.run(Command::SelectAll);
    fixture.run(Command::CopyToOtherPane);
    fixture.wait("the copies", |browser| {
        browser.tasks.is_empty() && browser.message.is_some()
    });
    let message = fixture.read(|browser| browser.message.clone()).unwrap();
    assert_eq!(message, "Copied 2 files.");
    assert_eq!(
        fs::read_to_string(to.join("a.txt")).unwrap(),
        "text of a.txt"
    );
    assert_eq!(
        fs::read_to_string(to.join("sub/c.txt")).unwrap(),
        "text of sub/c.txt"
    );

    // Back to the server, where the name is taken.
    fs::write(to.join("a.txt"), "changed").unwrap();
    fixture.run(Command::SwitchPane);
    fixture.wait("the copy in the list", |browser| {
        browser.tab().shown.order.len() == 2
    });
    fixture.select("a.txt");
    fixture.run(Command::CopyToOtherPane);
    fixture.wait("the copy on the server", |browser| {
        browser.tasks.is_empty() && browser.message.is_some()
    });
    assert_eq!(
        fs::read_to_string(from.join("a.txt")).unwrap(),
        "text of a.txt"
    );
    assert_eq!(
        fs::read_to_string(from.join("a (2).txt")).unwrap(),
        "changed"
    );

    // Moving is refused, and changes nothing.
    fixture.run(Command::MoveToOtherPane);
    assert!(to.join("a.txt").exists());
    let message = fixture.read(|browser| browser.message.clone()).unwrap();
    assert!(message.contains("not moved"), "{message}");
    // So are tools of the local pane that would need the other one.
    fixture.run(Command::CompareFolders);
    assert_eq!(fixture.read(|browser| browser.overlay), Overlay::None);
    assert!(is_remote(&folder));
}

#[gpui::test]
fn copy_and_paste_work_on_a_server(cx: &mut TestAppContext) {
    let Some((mut fixture, _)) = open_server(cx, &["a.txt", "sub/c.txt"]) else {
        return;
    };
    let to = fixture.root.join("to");
    // Cutting is refused with the reason, and remembers nothing.
    fixture.select("a.txt");
    fixture.run(Command::Cut);
    let message = fixture.read(|browser| browser.message.clone()).unwrap();
    assert!(message.contains("not moved"), "{message}");
    assert!(fixture.read(|browser| browser.copied.is_none()));

    fixture.run(Command::SelectAll);
    fixture.run(Command::Copy);
    let message = fixture.read(|browser| browser.message.clone()).unwrap();
    assert_eq!(message, "Ready to paste in APILAGEFile: 2 items");
    fixture.run(Command::SwitchPane);
    fixture.run(Command::Paste);
    assert_eq!(fixture.wait_for_tasks(), "Copied 2 files.");
    let read = |name: &str| fs::read_to_string(to.join(name)).unwrap();
    assert_eq!(read("a.txt"), "text of a.txt");
    assert_eq!(read("sub/c.txt"), "text of sub/c.txt");
    // It can be pasted again, and replaces nothing.
    fixture.run(Command::Paste);
    assert_eq!(fixture.wait_for_tasks(), "Copied 2 files.");
    assert_eq!(read("a (2).txt"), "text of a.txt");
}

#[gpui::test]
fn nothing_else_touches_a_server(cx: &mut TestAppContext) {
    let Some((mut fixture, _)) = open_server(cx, &["a.txt"]) else {
        return;
    };
    fixture.select("a.txt");
    for command in Command::ALL {
        if works(*command) {
            continue;
        }
        fixture.run(*command);
        let (overlay, message) = fixture.read(|b| (b.overlay, b.message.clone()));
        assert_eq!(overlay, Overlay::None, "{command:?}");
        assert!(message.is_some(), "{command:?}");
    }
    assert_eq!(fs::read_dir(fixture.root.join("from")).unwrap().count(), 1);
    // The preview does not download it.
    fixture.run(Command::QuickPreview);
    fixture.wait("the note", |browser| {
        matches!(browser.preview.content(), crate::picture::Content::Note(text) if text.contains("online"))
    });
}

#[gpui::test]
fn a_server_that_is_not_there_is_reported(cx: &mut TestAppContext) {
    let mut fixture = open_with(cx, &["a.txt"], Settings::default());
    let browser = fixture.browser.clone();
    fixture.update(|window, cx| {
        browser.update(cx, |browser, cx| {
            assert!(browser.connect_to("nonsense", window, cx).is_err());
            browser.connect_to("me@nowhere", window, cx).unwrap();
        });
    });
    fixture.wait("the message", |browser| {
        browser
            .message
            .as_ref()
            .is_some_and(|text| text.starts_with("Not connected"))
    });
    // The folder that was shown is still there.
    assert!(!is_remote(
        &fixture.read(|browser| browser.tab().path.clone())
    ));
}
