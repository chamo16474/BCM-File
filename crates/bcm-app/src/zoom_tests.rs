// Copyright (c) 2026 Buddhimal Chamod Madagedara. All rights reserved.

//! Larger and smaller items with the wheel and the keyboard, in the whole window.

use bcm_core::command::Command;
use bcm_core::settings::ViewMode;
use gpui::{Modifiers, Pixels, Point, ScrollDelta, ScrollEvent, TestAppContext, point, px};

use crate::window_tests::{Fixture, open};

fn many(count: usize) -> Vec<String> {
    (0..count).map(|at| format!("file {at:03}.txt")).collect()
}

fn turn(window: &mut Fixture, position: Point<Pixels>, lines: f32, modifiers: Modifiers) {
    window.simulate_event(ScrollEvent {
        position,
        delta: ScrollDelta::Lines(point(0., lines)),
        modifiers,
        ..Default::default()
    });
    window.run_until_parked();
}

fn mode(window: &mut Fixture) -> ViewMode {
    window.read(|browser| browser.tab().view.mode)
}

fn offset(window: &mut Fixture) -> Pixels {
    window.read(|browser| browser.tab().scroll.offset().y)
}

#[gpui::test]
fn ctrl_and_the_wheel_go_through_the_views_around_the_mouse(cx: &mut TestAppContext) {
    // So many that the large items do not reach an end of the list.
    let files = many(600);
    let files: Vec<&str> = files.iter().map(String::as_str).collect();
    let mut window = open(cx, &files);
    window.run(Command::ViewDetails);
    let list = window.read(|browser| browser.tab().scroll.bounds());
    // Without Ctrl, the wheel scrolls as always.
    turn(&mut window, list.center(), -300., Modifiers::none());
    assert_eq!(mode(&mut window), ViewMode::Details);
    let scrolled = offset(&mut window);
    assert!(scrolled < px(-3000.), "{scrolled:?}");

    let place = point(list.left() + px(60.), list.center().y);
    let under = |window: &mut Fixture| {
        let name = files.iter().find(|name| {
            let known: &'static str = format!("item-{name}").leak();
            let bounds = window.debug_bounds(known);
            bounds.is_some_and(|bounds| bounds.top() <= place.y && bounds.bottom() >= place.y)
        });
        (*name.unwrap()).to_owned()
    };
    let name = under(&mut window);
    let up = [
        ViewMode::List,
        ViewMode::Small,
        ViewMode::Grid,
        ViewMode::Large,
        ViewMode::ExtraLarge,
        // The end.
        ViewMode::ExtraLarge,
    ];
    for wanted in up {
        // What is under the mouse now is what counts for this step.
        let held = under(&mut window);
        turn(&mut window, place, 3., Modifiers::control());
        assert_eq!(mode(&mut window), wanted);
        let bounds = window.bounds(&held);
        assert!(
            bounds.top() <= place.y && bounds.bottom() >= place.y,
            "{held} left the mouse in {wanted:?}: {bounds:?}, {place:?}"
        );
    }
    for _ in 0..5 {
        turn(&mut window, place, -3., Modifiers::control());
    }
    assert_eq!(mode(&mut window), ViewMode::Details);
    // The columns side by side make it a little less exact on the way back.
    let number = |name: &str| name[5..8].parse::<i32>().unwrap();
    let back = under(&mut window);
    assert!(
        (number(&back) - number(&name)).abs() < 25,
        "{name} became {back}"
    );
    turn(&mut window, place, -3., Modifiers::control());
    turn(&mut window, place, -3., Modifiers::control());
    turn(&mut window, place, -3., Modifiers::control());
    assert_eq!(mode(&mut window), ViewMode::Content);
    // It belongs to this folder, as if it was chosen in the menu.
    let from = window.root.join("from").to_string_lossy().into_owned();
    let kept = window.read(|browser| browser.settings.folder_views[&from].mode);
    assert_eq!(kept, ViewMode::Content);
}

#[gpui::test]
fn the_keyboard_changes_the_size_and_keeps_the_current_item(cx: &mut TestAppContext) {
    let files = many(150);
    let files: Vec<&str> = files.iter().map(String::as_str).collect();
    let mut window = open(cx, &files);
    window.run(Command::ViewDetails);
    window.select("file 000.txt");
    window.simulate_keystrokes("end");
    window.bounds("file 149.txt");
    for wanted in [ViewMode::List, ViewMode::Small, ViewMode::Grid] {
        window.simulate_keystrokes("ctrl-=");
        window.run_until_parked();
        assert_eq!(mode(&mut window), wanted);
        let list = window.read(|browser| browser.tab().scroll.bounds());
        let item = window.bounds("file 149.txt");
        assert!(
            list.contains(&item.center()),
            "{wanted:?}: {item:?} {list:?}"
        );
    }
    window.simulate_keystrokes("ctrl--");
    assert_eq!(mode(&mut window), ViewMode::Small);
    // Pages have no views.
    window.run(Command::GoHome);
    window.simulate_keystrokes("ctrl-=");
    window.run(Command::Back);
    assert_eq!(mode(&mut window), ViewMode::Small);
}
