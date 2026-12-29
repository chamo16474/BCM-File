// Copyright (c) 2026 Buddhimal Chamod Madagedara. All rights reserved.

//! Files that are only online, in the window. The mark "offline" stands in for the cloud,
//! because only a driver can set the one that OneDrive uses. Both count the same here.

use std::fs;
use std::path::Path;

use bcm_core::command::Command;
use gpui::{Modifiers, TestAppContext};

use crate::browser::{Browser, Overlay};
use crate::picture::Content;
use crate::window_tests::{Fixture, open, position};

const BUTTON: &str = "button-Download and show preview";

fn mark(file: &Path, mark: &str) {
    let mut program = std::process::Command::new("attrib");
    assert!(program.arg(mark).arg(file).status().unwrap().success());
}

fn is_online(browser: &Browser, name: &str) -> Option<bool> {
    let entry = browser.tab().entry(position(browser, name)?)?;
    Some(entry.is_online_only())
}

fn shows(browser: &Browser, wanted: &str) -> bool {
    matches!(browser.preview.content(), Content::Text(lines) if lines[0] == wanted)
}

/// Time for everything that a selection can start.
fn rest(window: &mut Fixture) {
    let started = std::time::Instant::now();
    window.wait("a moment", |_| started.elapsed().as_millis() > 400);
    window.update(|window, _| window.refresh());
    window.run_until_parked();
}

fn press(window: &mut Fixture, button: &'static str) {
    let place = window.debug_bounds(button).unwrap();
    window.simulate_click(place.center(), Modifiers::none());
    window.run_until_parked();
}

#[gpui::test]
fn a_file_that_is_only_online_is_read_only_after_a_press(cx: &mut TestAppContext) {
    let mut window = open(cx, &["a.txt", "b.txt", "c.exe"]);
    let file = window.root.join("from/a.txt");
    mark(&file, "+o");
    mark(&window.root.join("from/c.exe"), "+o");
    window.run(Command::Refresh);
    window.wait("the marks", |browser| {
        is_online(browser, "a.txt") == Some(true) && is_online(browser, "c.exe") == Some(true)
    });
    window.run(Command::TogglePreview);
    window.select("a.txt");
    rest(&mut window);
    // The icon of the type, a quiet line and what the list knows, but no content.
    assert!(window.read(|browser| matches!(browser.preview.content(), Content::Empty)));
    assert!(window.debug_bounds("only-online").is_some());
    assert!(window.debug_bounds("symbol-a.txt").is_some());
    assert!(window.debug_bounds("detail-Size").is_some());

    // Neither the arrow keys nor the large preview read it.
    window.simulate_keystrokes("down");
    window.wait("the other file", |browser| shows(browser, "text of b.txt"));
    window.run_until_parked();
    assert!(window.debug_bounds("only-online").is_none());
    window.simulate_keystrokes("up space");
    assert_eq!(window.read(|browser| browser.overlay), Overlay::Preview);
    rest(&mut window);
    assert!(window.read(|browser| matches!(browser.preview.content(), Content::Empty)));
    window.simulate_keystrokes("space");
    window.run_until_parked();

    press(&mut window, BUTTON);
    window.wait("the preview", |browser| shows(browser, "text of a.txt"));
    rest(&mut window);
    assert!(window.debug_bounds("only-online").is_none());

    // The button is gone, but the keys still work. That counts only once, because its space
    // can be freed again.
    window.simulate_keystrokes("down");
    window.wait("the other file", |browser| shows(browser, "text of b.txt"));
    window.select("a.txt");
    rest(&mut window);
    assert!(window.read(|browser| matches!(browser.preview.content(), Content::Empty)));
    assert!(window.debug_bounds(BUTTON).is_some());

    // When the file is on the device, the list says so and the preview follows by itself.
    mark(&file, "-o");
    window.run(Command::Refresh);
    window.wait("the preview", |browser| shows(browser, "text of a.txt"));
}

#[gpui::test]
fn files_that_are_only_online_have_icons_and_no_new_pictures(cx: &mut TestAppContext) {
    let names = ["a.exe", "b.lnk", "c.ico", "d.docx", "e.jpg"];
    let mut window = open(cx, &names);
    // Local, it would get a thumbnail.
    let picture = window.root.join("from/f.png");
    image::RgbImage::from_pixel(40, 40, image::Rgb([0u8, 200, 0]))
        .save(&picture)
        .unwrap();
    for name in names.iter().chain(&["f.png"]) {
        mark(&window.root.join("from").join(name), "+o");
    }
    window.run(Command::Refresh);
    window.wait("the marks", |browser| {
        let mut all = names.iter().chain(&["f.png"]);
        all.all(|name| is_online(browser, name) == Some(true))
    });
    for view in [Command::ViewDetails, Command::ViewGrid] {
        window.run(view);
        rest(&mut window);
        for symbol in [
            "symbol-a.exe",
            "symbol-b.lnk",
            "symbol-c.ico",
            "symbol-d.docx",
            "symbol-e.jpg",
            "symbol-f.png",
        ] {
            assert!(window.debug_bounds(symbol).is_some(), "{view:?} {symbol}");
        }
        assert!(window.debug_bounds("thumbnail-f.png").is_none());
    }

    // After a refresh, the missing picture is asked for again.
    mark(&picture, "-o");
    window.run(Command::Refresh);
    window.wait("the picture", |browser| {
        let entry = browser.tab().entry(position(browser, "f.png").unwrap());
        let folder = &browser.tab().path;
        browser.thumbnail(folder, entry.unwrap(), 96.).is_some()
    });
    assert!(fs::metadata(&picture).is_ok());
}
