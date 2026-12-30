// Copyright (c) 2026 Buddhimal Chamod Madagedara. MIT License.

//! Makes rules and tidies up a temporary folder with the whole window.

use std::fs;

use apilage_core::command::Command;
use apilage_core::rules::{Action, Rule};
use apilage_core::settings::Settings;
use gpui::TestAppContext;

use crate::browser::{Browser, Overlay};
use crate::operations::Reply;
use crate::pages::Page;
use crate::window_tests::{Fixture, open, open_with, position};

fn steps(browser: &Browser) -> usize {
    match &browser.results {
        Some(Page::Organize(page)) => page.chosen().len(),
        _ => 0,
    }
}

fn yes(window: &mut Fixture) {
    assert_eq!(window.read(|browser| browser.overlay), Overlay::Confirm);
    let browser = window.browser.clone();
    window.update(|window, cx| browser.update(cx, |this, cx| this.reply(Reply::Yes, window, cx)));
    window.run_until_parked();
}

#[gpui::test]
fn a_rule_is_made_shown_first_run_and_undone(cx: &mut TestAppContext) {
    let mut window = open(cx, &["a.zip", "b.zip", "c.zip", "keep.txt"]);
    let from = window.root.join("from");
    window.run(Command::OrganizeFolder);
    window.click("new-rule");
    // Without a condition it would take everything, so the form stays open.
    window.fill(&["", "", "", "", "", "Old"]);
    assert_eq!(window.read(|browser| browser.overlay), Overlay::Form);
    window.fill(&["", "zip", "many", "", "", "Old"]);
    assert_eq!(window.read(|browser| browser.overlay), Overlay::Form);
    window.fill(&["", "zip", "", "", "", "Old"]);
    window.wait("the preview", |browser| steps(browser) == 3);
    assert_eq!(window.read(|browser| browser.overlay), Overlay::Page);

    // Giving up a new rule leads back to the page, and changes nothing.
    window.click("new-rule");
    window.simulate_keystrokes("escape");
    assert_eq!(window.read(|browser| browser.overlay), Overlay::Page);
    assert_eq!(window.read(|browser| browser.settings.rules.len()), 1);

    // One file is taken out.
    window.click("step-on-1");
    assert_eq!(window.read(steps), 2);
    window.click("organize");
    // Still nothing has happened. "No" leads back to the page.
    window.simulate_keystrokes("escape");
    assert_eq!(window.read(|browser| browser.overlay), Overlay::Page);
    assert!(from.join("a.zip").exists() && !from.join("Old").exists());
    window.click("organize");
    yes(&mut window);
    window.wait("the end", |browser| {
        browser.message.as_deref() == Some("Tidied up 2 items.")
    });
    for (path, exists) in [
        ("Old/a.zip", true),
        ("Old/c.zip", true),
        ("a.zip", false),
        ("b.zip", true),
        ("keep.txt", true),
    ] {
        assert_eq!(from.join(path).exists(), exists, "{path}");
    }

    // One undo takes all of it back.
    window.run(Command::Undo);
    window.wait_for_file(&from.join("a.zip"), true);
    window.wait_for_file(&from.join("c.zip"), true);
    window.wait("the files", |browser| position(browser, "c.zip").is_some());
}

#[gpui::test]
fn a_name_that_is_taken_is_asked_about(cx: &mut TestAppContext) {
    let settings = Settings {
        rules: vec![Rule {
            names: "a.*".into(),
            action: Action::Move("Old".into()),
            ..Default::default()
        }],
        ..Default::default()
    };
    let mut window = open_with(cx, &["a.txt", "Old/a.txt"], settings);
    let from = window.root.join("from");
    window.run(Command::OrganizeFolder);
    window.wait("the preview", |browser| steps(browser) == 1);
    // A rule that is off does nothing.
    window.click("rule-on-0");
    window.wait("no preview", |browser| steps(browser) == 0);
    window.click("rule-on-0");
    window.wait("the preview", |browser| steps(browser) == 1);
    window.click("organize");
    yes(&mut window);
    window.wait("the question", |browser| {
        matches!(browser.overlay, Overlay::Question(_))
    });
    let read = |name: &str| fs::read_to_string(from.join(name)).unwrap();
    assert_eq!(
        (read("a.txt"), read("Old/a.txt")),
        ("text of a.txt".into(), "text of Old/a.txt".into())
    );
    let browser = window.browser.clone();
    let reply = Reply::Answer(apilage_ops::Choice::KeepBoth);
    window.update(|window, cx| browser.update(cx, |this, cx| this.reply(reply, window, cx)));
    window.wait_for_file(&from.join("a.txt"), false);
    assert_eq!(read("Old/a.txt"), "text of Old/a.txt");
    assert_eq!(read("Old/a (2).txt"), "text of a.txt");
}

#[gpui::test]
fn two_names_that_are_taken_are_asked_about_together(cx: &mut TestAppContext) {
    let settings = Settings {
        rules: vec![Rule {
            endings: "txt".into(),
            action: Action::Move("Old".into()),
            ..Default::default()
        }],
        ..Default::default()
    };
    let files = ["a.txt", "b.txt", "c.txt", "Old/a.txt", "Old/b.txt"];
    let mut window = open_with(cx, &files, settings);
    let from = window.root.join("from");
    window.run(Command::OrganizeFolder);
    window.wait("the preview", |browser| steps(browser) == 3);
    window.click("organize");
    yes(&mut window);
    window.wait("the list", |browser| browser.overlay == Overlay::Conflicts);
    let asked = window.read(|browser| {
        let jobs = browser.queue.jobs();
        let apilage_ops::Phase::Choosing(plan) = jobs[0].phase() else {
            panic!("it does not wait for answers");
        };
        plan.questions.clone()
    });
    let taken: Vec<_> = asked.iter().map(|question| &question.existing).collect();
    assert_eq!(taken, [&from.join("Old/a.txt"), &from.join("Old/b.txt")]);
    // Nothing has moved yet, not even the file that is in nobody's way.
    assert!(from.join("c.txt").exists());
    let browser = window.browser.clone();
    window.update(|window, cx| {
        browser.update(cx, |this, cx| {
            this.reply(Reply::ForEach(apilage_ops::Choice::KeepBoth), window, cx);
            this.reply(Reply::Begin, window, cx);
        });
    });
    window.wait("the end", |browser| {
        browser.message.as_deref() == Some("Tidied up 3 items.")
    });
    let read = |name: &str| fs::read_to_string(from.join("Old").join(name)).unwrap();
    assert_eq!(
        [read("a.txt"), read("b.txt")],
        ["text of Old/a.txt", "text of Old/b.txt"]
    );
    assert_eq!(
        [read("a (2).txt"), read("b (2).txt")],
        ["text of a.txt", "text of b.txt"]
    );
    assert_eq!(read("c.txt"), "text of c.txt");
}

#[gpui::test]
fn folders_of_windows_are_left_alone(cx: &mut TestAppContext) {
    let mut window = open(cx, &["a.txt"]);
    window.go(std::env::var_os("SystemRoot").unwrap().into());
    window.run(Command::OrganizeFolder);
    assert_eq!(window.read(|browser| browser.overlay), Overlay::None);
    let message = window.read(|browser| browser.message.clone()).unwrap();
    assert!(message.contains("left alone"), "{message}");
}
