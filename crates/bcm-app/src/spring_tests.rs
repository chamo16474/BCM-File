// Copyright (c) 2026 Buddhimal Chamod Madagedara. All rights reserved.

//! Holds dragged files over folders, tabs and places until they open, in the whole window.

use std::fs;
use std::path::Path;
use std::time::Duration;

use bcm_core::command::Command;
use gpui::{
    ExternalPaths, FileDropEvent, Modifiers, MouseButton, Pixels, Point, TestAppContext, point, px,
};

use crate::spring::Target;
use crate::window_tests::{Fixture, open};

const LEFT: MouseButton = MouseButton::Left;

impl Fixture<'_> {
    fn pick_up(&mut self, name: &str) {
        let from = self.bounds(name).center();
        self.simulate_mouse_down(from, LEFT, Modifiers::none());
        self.carry(from + point(px(9.), px(3.)));
    }

    fn carry(&mut self, to: Point<Pixels>) {
        self.simulate_mouse_move(to, LEFT, Modifiers::none());
        self.run_until_parked();
    }

    fn put_down(&mut self, at: Point<Pixels>) {
        self.simulate_mouse_up(at, LEFT, Modifiers::none());
        self.run_until_parked();
    }

    fn let_pass(&mut self, milliseconds: u64) {
        self.executor()
            .advance_clock(Duration::from_millis(milliseconds));
        self.run_until_parked();
    }

    fn shows(&mut self, folder: &Path) -> bool {
        self.read(|browser| browser.tab().path == folder)
    }

    fn holds(&mut self) -> Option<Target> {
        self.read(|browser| browser.held().cloned())
    }
}

#[gpui::test]
fn a_folder_opens_when_files_are_held_over_it(cx: &mut TestAppContext) {
    let mut window = open(cx, &["a.txt", "box/inner/", "box/x.txt"]);
    let from = window.root.join("from");
    let target = window.bounds("box").center();
    window.pick_up("a.txt");
    window.carry(target);
    window.let_pass(500);
    assert!(window.holds().is_some() && window.shows(&from));
    // Leaving it gives up, and coming back begins again.
    let away = window.bounds("a.txt").center();
    window.carry(away);
    assert_eq!(window.holds(), None);
    window.let_pass(2000);
    assert!(window.shows(&from));
    window.carry(target);
    window.let_pass(500);
    assert!(window.shows(&from));
    window.let_pass(400);
    assert!(window.shows(&from.join("box")));

    // The next folder is under the mouse, but only a movement counts.
    let inner = window.bounds("inner").center();
    window.carry(target + point(px(1.), px(1.)));
    window.let_pass(2000);
    assert!(window.shows(&from.join("box")));
    window.carry(inner + point(px(20.), px(0.)));
    window.let_pass(900);
    assert!(window.shows(&from.join(r"box\inner")));
    // Dropped as always.
    let list = window.read(|browser| browser.tab().scroll.bounds());
    window.carry(list.center());
    window.put_down(list.center());
    window.wait_for_file(&from.join("box/inner/a.txt"), true);
    assert!(!from.join("a.txt").exists());
}

#[gpui::test]
fn a_held_tab_and_a_part_of_the_path_open(cx: &mut TestAppContext) {
    let mut window = open(cx, &["a.txt", "box/x.txt"]);
    let (root, from) = (window.root.clone(), window.root.join("from"));
    window.go(from.join("box"));
    window.run(Command::NewTab);
    window.go(from.clone());
    window.pick_up("a.txt");
    let tab = window.place("tab-0-0").center();
    window.carry(tab);
    window.let_pass(900);
    assert!(window.shows(&from.join("box")));
    assert_eq!(window.read(|browser| browser.panes[0].active), 0);

    // The tab that is shown already has nothing to open.
    window.carry(tab + point(px(20.), px(0.)));
    assert_eq!(window.holds(), None);

    let name = root.file_name().unwrap().to_string_lossy().into_owned();
    let crumb = window.place(&format!("button-{name}")).center();
    window.carry(crumb);
    window.let_pass(900);
    assert!(window.shows(&root));
    // Escape ends it, and nothing was moved.
    window.simulate_keystrokes("escape");
    let list = window.read(|browser| browser.tab().scroll.bounds());
    window.put_down(list.center());
    window.let_pass(2000);
    assert!(window.shows(&root) && !window.read(|browser| browser.queue.is_busy()));
    assert!(from.join("a.txt").exists() && !root.join("a.txt").exists());
}

#[gpui::test]
fn files_of_other_programs_open_folders_too(cx: &mut TestAppContext) {
    let mut window = open(cx, &["box/x.txt"]);
    let outside = window.root.join("outside.txt");
    fs::write(&outside, "outside").unwrap();
    let from = window.root.join("from");
    let position = window.bounds("box").center();
    let paths = ExternalPaths([outside.clone()].into_iter().collect());
    window.simulate_event(FileDropEvent::Entered {
        position,
        paths: paths.clone(),
    });
    window.simulate_event(FileDropEvent::Pending { position });
    window.let_pass(500);
    // They leave the window, so nothing opens.
    window.simulate_event(FileDropEvent::Exited);
    window.let_pass(2000);
    assert!(window.shows(&from));

    window.simulate_event(FileDropEvent::Entered { position, paths });
    for _ in 0..9 {
        // Windows says this again and again, also when the mouse is still.
        window.simulate_event(FileDropEvent::Pending { position });
        window.let_pass(100);
    }
    assert!(window.shows(&from.join("box")));
    window.simulate_event(FileDropEvent::Submit { position });
    window.wait_for_file(&from.join("box/outside.txt"), true);
}

#[gpui::test]
fn a_dragged_folder_does_not_open_itself(cx: &mut TestAppContext) {
    let mut window = open(cx, &["box/x.txt", "other/y.txt"]);
    let from = window.root.join("from");
    window.pick_up("box");
    assert_eq!(window.holds(), None);
    let place = window.bounds("other").center();
    window.carry(place);
    assert_eq!(
        window.holds(),
        Some(Target::Folder(Some(0), from.join("other")))
    );
    window.simulate_keystrokes("escape");
    assert_eq!(window.holds(), None);
    window.let_pass(2000);
    assert!(window.shows(&from));
}
