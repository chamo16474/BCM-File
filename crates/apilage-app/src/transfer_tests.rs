// Copyright (c) 2026 Buddhimal Chamod Madagedara. MIT License.

//! Copying and moving in the whole window: the list of names that exist, and going on after an
//! interruption. On real files in temporary folders.

use std::fs;
use std::path::PathBuf;

use apilage_core::command::Command;
use apilage_ops::{Choice, Kind, Operation};
use gpui::{Modifiers, TestAppContext};

use crate::browser::Overlay;
use crate::operations::Reply;
use crate::window_tests::{Fixture, open};

impl Fixture<'_> {
    fn path(&self, name: &str) -> PathBuf {
        self.root.join(name)
    }

    pub fn reply(&mut self, reply: Reply) {
        let browser = self.browser.clone();
        self.update(|window, cx| browser.update(cx, |this, cx| this.reply(reply, window, cx)));
        self.run_until_parked();
    }
}

#[gpui::test]
fn all_names_that_exist_are_asked_about_at_once(cx: &mut TestAppContext) {
    let mut window = open(cx, &["a.txt", "b.txt", "c.txt", "d.txt"]);
    let (from, to) = (window.path("from"), window.path("to"));
    for name in ["a.txt", "b.txt", "c.txt"] {
        fs::write(to.join(name), "old").unwrap();
    }
    window.run(Command::SelectAll);
    window.run(Command::CopyToOtherPane);
    window.wait("the list", |browser| browser.overlay == Overlay::Conflicts);
    // Nothing has happened yet, not even to the file that is in nobody's way.
    assert!(!to.join("d.txt").exists());
    let answers = |browser: &crate::browser::Browser| {
        let choosing = browser.choosing.as_ref();
        choosing.map(|choosing| choosing.answers.clone())
    };
    let (both, skip, replace) = (Choice::KeepBoth, Choice::Skip, Choice::Replace);
    assert_eq!(window.read(answers), Some(vec![both; 3]));

    // Escape is no answer.
    window.simulate_keystrokes("escape");
    assert_eq!(window.read(|browser| browser.overlay), Overlay::Conflicts);
    // By keyboard: the second one is skipped, and the third one replaced.
    window.simulate_keystrokes("down right down left");
    assert_eq!(window.read(answers), Some(vec![both, skip, replace]));
    // By mouse: the first one goes on to "Skip".
    let button = window.place("conflict-answer-0").center();
    window.simulate_click(button, Modifiers::none());
    assert_eq!(window.read(answers), Some(vec![skip, skip, replace]));

    window.reply(Reply::Begin);
    window.wait("the end", |browser| !browser.queue.is_busy());
    let read = |name: &str| fs::read_to_string(to.join(name)).unwrap();
    assert_eq!([read("a.txt"), read("b.txt")], ["old", "old"]);
    assert_eq!(read("c.txt"), "text of c.txt");
    assert_eq!(read("d.txt"), "text of d.txt");
    assert_eq!(fs::read_dir(&to).unwrap().count(), 4);
    assert_eq!(fs::read_dir(&from).unwrap().count(), 4);
}

#[gpui::test]
fn stopping_at_the_list_changes_nothing(cx: &mut TestAppContext) {
    let mut window = open(cx, &["a.txt", "b.txt"]);
    let to = window.path("to");
    for name in ["a.txt", "b.txt"] {
        fs::write(to.join(name), "old").unwrap();
    }
    window.run(Command::SelectAll);
    window.run(Command::MoveToOtherPane);
    window.wait("the list", |browser| browser.overlay == Overlay::Conflicts);
    window.reply(Reply::ForEach(Choice::Replace));
    window.reply(Reply::StopJob);
    window.wait("the end", |browser| !browser.queue.is_busy());
    for name in ["a.txt", "b.txt"] {
        assert_eq!(fs::read_to_string(to.join(name)).unwrap(), "old");
        assert!(window.path("from").join(name).exists());
    }
    assert_eq!(window.read(|browser| browser.overlay), Overlay::None);
}

#[gpui::test]
fn an_interrupted_copy_goes_on_only_after_a_question(cx: &mut TestAppContext) {
    let mut window = open(cx, &["a.txt", "b.txt"]);
    let (from, to) = (window.path("from"), window.path("to"));
    // The interruption came after the first file. `fs::copy` keeps the date.
    fs::copy(from.join("a.txt"), to.join("a.txt")).unwrap();
    let sources = vec![from.join("a.txt"), from.join("b.txt")];
    let mut operation = Operation::new(Kind::Copy, sources, to.clone());
    operation.resumed = true;
    let browser = window.browser.clone();
    window.update(|window, cx| {
        browser.update(cx, |this, cx| {
            this.offer_to_go_on(vec![operation], window, cx)
        });
    });
    assert_eq!(window.read(|browser| browser.overlay), Overlay::Confirm);
    assert!(!to.join("b.txt").exists());
    window.reply(Reply::Yes);
    window.wait("the rest", |browser| !browser.queue.is_busy());
    assert_eq!(
        fs::read_to_string(to.join("b.txt")).unwrap(),
        "text of b.txt"
    );
    assert_eq!(fs::read_dir(&to).unwrap().count(), 2);
}

/// Whoever started it can have told the result already, before the queue is looked at.
#[gpui::test]
fn a_job_that_is_part_of_something_larger_keeps_the_message(cx: &mut TestAppContext) {
    let mut window = open(cx, &["a.txt"]);
    let (from, to) = (window.path("from"), window.path("to"));
    let operation = Operation::new(Kind::Copy, vec![from.join("a.txt")], to.clone());
    let browser = window.browser.clone();
    let id = window.update(|window, cx| {
        browser.update(cx, |this, cx| {
            let job = this.add_operation(operation, window, cx);
            this.grouped.insert(job.id);
            this.message = Some("Tidied up 1 item.".into());
            job.id
        })
    });
    window.wait("the end", |browser| browser.reported.contains(&id));
    assert!(to.join("a.txt").exists());
    let message = window.read(|browser| browser.message.clone());
    assert_eq!(message.as_deref(), Some("Tidied up 1 item."));
    assert!(window.read(|browser| browser.grouped.is_empty()));
}
