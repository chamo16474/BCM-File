// Copyright (c) 2026 Buddhimal Chamod Madagedara. All rights reserved.

//! What people do all day with the mouse and the keyboard: selecting, naming, finding and
//! arranging. Uses the whole window, on real files in temporary folders.

use bcm_core::command::Command;
use gpui::{Modifiers, MouseButton, Pixels, Point, TestAppContext, point, px};

use crate::window_tests::{Fixture, open};

const LEFT: MouseButton = MouseButton::Left;
const NONE: Modifiers = Modifiers {
    control: false,
    alt: false,
    shift: false,
    platform: false,
    function: false,
};

impl Fixture<'_> {
    /// Presses the button at the first place and goes to the others with it.
    fn draw(&mut self, places: &[Point<Pixels>], keys: Modifiers) {
        self.simulate_mouse_down(places[0], LEFT, keys);
        self.run_until_parked();
        for place in &places[1..] {
            self.simulate_mouse_move(*place, LEFT, keys);
            self.run_until_parked();
        }
    }

    fn release(&mut self, place: Point<Pixels>) {
        self.simulate_mouse_up(place, LEFT, NONE);
        self.run_until_parked();
    }
}

#[gpui::test]
fn a_frame_selects_what_it_touches(cx: &mut TestAppContext) {
    let mut window = open(cx, &["a.txt", "b.txt", "c.txt", "d.txt"]);
    window.run(Command::ViewDetails);
    let rows = ["a.txt", "b.txt", "c.txt", "d.txt"].map(|name| window.bounds(name));
    let x = rows[0].center().x;
    let below = point(x, rows[3].bottom() + px(60.));
    let in_b = point(x - px(80.), rows[1].center().y);

    window.draw(&[below, in_b], NONE);
    assert!(window.read(|browser| browser.tab().frame.is_some()));
    // The keyboard is where the frame began.
    assert_eq!(window.selection(), (Some(3), vec![1, 2, 3]));
    // It becomes smaller again with the mouse.
    let in_d = point(x, rows[3].center().y);
    window.simulate_mouse_move(in_d, LEFT, NONE);
    window.run_until_parked();
    assert_eq!(window.selection().1, [3]);
    window.release(in_d);
    assert!(window.read(|browser| browser.tab().frame.is_none()));
    // Without the button, the mouse selects nothing.
    window.simulate_mouse_move(in_b, None, NONE);
    window.run_until_parked();
    assert_eq!(window.selection().1, [3]);

    // Ctrl turns what is inside, and Shift adds it.
    window.draw(&[below, in_b], Modifiers::control());
    window.release(in_b);
    assert_eq!(window.selection().1, [1, 2]);
    window.draw(&[below, in_d], Modifiers::shift());
    window.release(in_d);
    assert_eq!(window.selection().1, [1, 2, 3]);

    // Escape gives up.
    window.draw(&[below, point(x, rows[0].center().y)], NONE);
    assert_eq!(window.selection().1, [0, 1, 2, 3]);
    window.simulate_keystrokes("escape");
    assert_eq!(window.selection().1, Vec::<usize>::new());
    window.release(below);

    // A click that trembles is a click.
    window.select("b.txt");
    window.draw(&[below, below + point(px(2.), px(-1.))], NONE);
    window.release(below);
    assert_eq!(window.selection(), (None, vec![]));
}

#[gpui::test]
fn a_frame_begins_beside_the_name_and_the_name_drags(cx: &mut TestAppContext) {
    let mut window = open(cx, &["a.txt", "b.txt", "c.txt"]);
    window.run(Command::ToggleDualPane);
    window.run(Command::ViewDetails);
    let rows = ["a.txt", "b.txt", "c.txt"].map(|name| window.bounds(name));
    let column = rows[0].right() - px(40.);
    let [first, last] = [0, 2].map(|at| point(column, rows[at].center().y));
    window.draw(&[first, last], NONE);
    assert_eq!(window.selection(), (Some(0), vec![0, 1, 2]));
    assert!(window.read(|browser| browser.dragged.is_empty()));
    window.release(last);
    assert_eq!(window.selection().1, [0, 1, 2]);

    // On a selected item, the files are dragged from everywhere.
    window.draw(&[first, last], NONE);
    assert!(window.read(|browser| browser.tab().frame.is_none()));
    assert_eq!(window.read(|browser| browser.dragged.len()), 3);
    window.release(first);

    // On the name, always.
    window.select("b.txt");
    let name = |at: usize| point(rows[at].left() + px(50.), rows[at].center().y);
    window.draw(&[name(0), name(0) + point(px(9.), px(9.)), name(2)], NONE);
    assert!(window.read(|browser| browser.tab().frame.is_none()));
    assert_eq!(window.read(|browser| browser.dragged.len()), 1);
    window.release(name(0));
}

#[gpui::test]
fn the_list_scrolls_under_a_frame(cx: &mut TestAppContext) {
    let names: Vec<String> = (0..300).map(|at| format!("{at:03}.txt")).collect();
    let names: Vec<&str> = names.iter().map(String::as_str).collect();
    let mut window = open(cx, &names);
    window.run(Command::ViewDetails);
    let first = window.bounds("001.txt");
    let start = point(first.right() - px(40.), first.center().y);
    let list = window.read(|browser| browser.tab().scroll.bounds());
    // Far below the window: the button is still held.
    window.draw(&[start, point(start.x, list.bottom() + px(400.))], NONE);
    window.wait("the end of the list", |browser| {
        browser.tab().marked.len() == 299
    });
    let current = window.selection().0;
    assert_eq!(current, Some(1));
    // And back to the top.
    window.simulate_mouse_move(point(start.x, list.top() - px(400.)), LEFT, NONE);
    window.wait("the begin of the list", |browser| {
        browser.tab().marked.iter().copied().eq([0, 1])
    });
    window.release(start);
}

#[gpui::test]
fn a_frame_survives_a_refresh(cx: &mut TestAppContext) {
    let mut window = open(cx, &["b.txt", "c.txt"]);
    window.run(Command::ViewDetails);
    window.select("c.txt");
    let last = window.bounds("c.txt");
    let below = point(last.center().x, last.bottom() + px(120.));
    let near = below - point(px(0.), px(20.));
    window.draw(&[below, near], Modifiers::shift());
    std::fs::write(window.root.join("from/a.txt"), "new").unwrap();
    window.run(Command::Refresh);
    window.wait("the new file", |browser| {
        browser.tab().shown.order.len() == 3
    });
    // "c.txt" is the third one now, and still selected.
    window.simulate_mouse_move(near + point(px(9.), px(0.)), LEFT, Modifiers::shift());
    window.run_until_parked();
    assert_eq!(window.selection().1, [2]);
    window.release(near);
}
