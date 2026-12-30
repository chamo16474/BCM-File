// Copyright (c) 2026 Buddhimal Chamod Madagedara. MIT License.

//! Takes tabs out of the window, with the mouse and the keyboard.

use std::time::{Duration, Instant};

use apilage_core::command::Command;
use apilage_ops::{Kind, Operation};
use gpui::{App, Entity, Modifiers, MouseButton, TestAppContext, WindowHandle, point, px};
use gpui_component::Root;

use crate::apart::{browsers, follow_calls};
use crate::browser::{Browser, Start};
use crate::instance::Calls;
use crate::window_tests::{Fixture, PATIENCE, open};

const LEFT: MouseButton = MouseButton::Left;

impl Fixture<'_> {
    /// The window that was opened last.
    pub fn new_window(&mut self) -> (WindowHandle<Root>, Entity<Browser>) {
        self.wait_for_windows(2);
        let old = self.browser.clone();
        let all = self.update(|_, cx| browsers(cx));
        all.into_iter()
            .find(|(_, browser)| *browser != old)
            .unwrap()
    }

    pub fn wait_for_windows(&mut self, count: usize) {
        until(self, "the windows", |cx| cx.windows().len() == count);
    }

    fn folders(&mut self) -> Vec<Vec<String>> {
        self.read(|browser| {
            let of =
                |pane: &crate::browser::Pane| pane.tabs.iter().map(|tab| tab.title()).collect();
            browser.panes.iter().map(of).collect()
        })
    }
}

/// Real threads read the disk, so real time has to pass too. Not every window lives until the end.
fn until(cx: &TestAppContext, what: &str, done: impl Fn(&App) -> bool) {
    let started = Instant::now();
    loop {
        cx.executor().advance_clock(Duration::from_millis(20));
        cx.run_until_parked();
        if cx.update(|cx| done(cx)) {
            return;
        }
        assert!(started.elapsed() < *PATIENCE, "{what} did not happen");
        std::thread::sleep(Duration::from_millis(2));
    }
}

#[gpui::test]
fn a_command_moves_the_tab_with_everything_to_a_new_window(cx: &mut TestAppContext) {
    let mut window = open(
        cx,
        &["a.txt", "b.txt", "box/x.txt", "box/y.txt", "box/z.pdf"],
    );
    let from = window.root.join("from");
    window.run(Command::NewTab);
    window.go(from.clone());
    window.go(from.join("box"));
    window.run(Command::ViewLarge);
    window.select("y.txt");
    let view = window.read(|browser| browser.tab().view.clone());
    window.simulate_keystrokes("ctrl-shift-w");
    let (_, new) = window.new_window();
    window.wait("the old window without the tab", |browser| {
        browser.panes[0].tabs.len() == 1
    });
    assert_eq!(window.folders(), [vec!["from"], vec!["to"]]);

    let shown = new.clone();
    until(&window, "the listing", move |cx| {
        let tab = shown.read(cx).tab();
        tab.state == crate::tab::LoadState::Ready && tab.selected_name() == Some("y.txt".into())
    });
    window.update(|_, cx| {
        let browser = new.read(cx);
        assert_eq!((browser.panes.len(), browser.panes[0].tabs.len()), (1, 1));
        let tab = browser.tab();
        assert_eq!(tab.path, from.join("box"));
        assert_eq!(tab.view, view);
        assert!(tab.can_go_back());
    });
}

#[gpui::test]
fn a_tab_is_pulled_out_with_the_mouse(cx: &mut TestAppContext) {
    let mut window = open(cx, &["box/x.txt"]);
    let from = window.root.join("from");
    window.run(Command::NewTab);
    window.go(from.join("box"));
    let tab = window.place("tab-0-0").center();
    let outside = point(px(300.), px(-80.));
    let mut pull = |end: &str| {
        window.simulate_mouse_down(tab, LEFT, Modifiers::none());
        for place in [
            tab + point(px(9.), px(0.)),
            tab + point(px(40.), px(0.)),
            outside,
        ] {
            window.simulate_mouse_move(place, LEFT, Modifiers::none());
            window.run_until_parked();
        }
        if !end.is_empty() {
            window.simulate_keystrokes(end);
        }
        window.simulate_mouse_up(outside, LEFT, Modifiers::none());
        window.run_until_parked();
    };
    // Escape ends it, and nothing has moved.
    pull("escape");
    pull("");
    let (_, new) = window.new_window();
    window.wait("the old window without the tab", |browser| {
        browser.panes[0].tabs.len() == 1
    });
    // Only one window was opened, so the first try did nothing.
    window.wait_for_windows(2);
    assert_eq!(window.folders(), [vec!["box"], vec!["to"]]);
    window.update(|_, cx| assert_eq!(new.read(cx).tab().path, from));
}

#[gpui::test]
fn a_tab_is_never_lost(cx: &mut TestAppContext) {
    let mut window = open(cx, &["a.txt"]);
    // The last tab of a pane takes the pane with it.
    window.run(Command::SwitchPane);
    window.run(Command::MoveTabToWindow);
    let (new, _) = window.new_window();
    window.wait("one pane", |browser| browser.panes.len() == 1);
    assert_eq!(window.folders(), [["from"]]);
    // The only tab stays.
    window.run(Command::MoveTabToWindow);
    let message = window.read(|browser| browser.message.clone());
    assert_eq!(
        message.as_deref(),
        Some("This is the only tab of the window.")
    );
    window.wait_for_windows(2);

    // The new window is gone before it can take the tab.
    window.run(Command::NewTab);
    window.update(|_, cx| {
        new.update(cx, |_, window, _| window.remove_window())
            .unwrap()
    });
    window.wait_for_windows(1);
    let before = window.folders();
    let browser = window.browser.clone();
    window.update(|window, cx| {
        browser.update(cx, |this, cx| {
            let id = this.tab().id;
            assert!(this.give_tab(id, new, window, cx).is_err());
        });
    });
    assert_eq!(window.folders(), before);
}

#[gpui::test]
fn a_new_window_shows_the_same_folder_and_shares_the_operations(cx: &mut TestAppContext) {
    let mut window = open(cx, &["box/x.txt"]);
    let folder = window.root.join("from/box");
    window.go(folder.clone());
    window.simulate_keystrokes("ctrl-n");
    let (_, new) = window.new_window();
    let shown = new.clone();
    until(&window, "the folder in the new window", move |cx| {
        let tab = shown.read(cx).tab();
        tab.path == folder && tab.state == crate::tab::LoadState::Ready
    });
    assert_eq!(window.folders(), [vec!["box"], vec!["to"]]);
    // A copy in the new window that waits for an answer. The old one knows that it is there, but
    // does not show it as its own.
    let (from, to) = (window.root.join("from/box/x.txt"), window.root.join("to"));
    std::fs::write(to.join("x.txt"), "taken").unwrap();
    let old = window.browser.clone();
    window.update(|_, cx| {
        let copy = Operation::new(Kind::Copy, vec![from], to);
        let job = new.read(cx).queue.add(copy);
        let queue = &old.read(cx).queue;
        assert!(queue.is_any_busy() && !queue.is_busy());
        job.control.cancel();
    });
}

#[gpui::test]
fn starting_the_program_again_opens_another_window(cx: &mut TestAppContext) {
    let mut window = open(cx, &["box/x.txt"]);
    let calls = Calls::default();
    let heard = calls.clone();
    window.update(|_, cx| follow_calls(heard, cx));
    calls.call(Start::default());
    let (_, new) = window.new_window();
    window.update(|_, cx| assert!(crate::home::is_home(&new.read(cx).tab().path)));
    assert_eq!(window.folders(), [["from"], ["to"]]);
}

#[gpui::test]
fn another_start_is_heard_after_the_first_window_is_closed(cx: &mut TestAppContext) {
    let mut window = open(cx, &["box/x.txt"]);
    let from = window.root.join("from");
    let calls = Calls::default();
    let heard = calls.clone();
    window.update(|_, cx| follow_calls(heard, cx));
    window.run(Command::NewTab);
    window.run(Command::MoveTabToWindow);
    let (_, new) = window.new_window();
    window.update(|window, _| window.remove_window());
    let folder = from.join("box");
    calls.call(Start {
        folders: vec![folder.clone()],
        ..Default::default()
    });
    until(&window, "the folder", move |cx| {
        new.read(cx).tab().path == folder
    });
}
