// Copyright (c) 2026 Buddhimal Chamod Madagedara. All rights reserved.

//! Movements and quick reactions, in the window. All other tests run without movements.

use std::cell::Cell;
use std::fs;
use std::rc::Rc;
use std::sync::Arc;
use std::time::Duration;

use bcm_core::command::Command;
use bcm_fs::worker::Workers;
use gpui::{Bounds, Modifiers, Pixels, TestAppContext, px};

use crate::appearance::{Conditions, MOTION_IN_TESTS};
use crate::browser::{Browser, Overlay};
use crate::tab::LoadState;
use crate::window_tests::{Fixture, open, position};

/// As if "Animation effects" were changed in Windows.
fn set_motion(window: &mut Fixture, on: bool) {
    MOTION_IN_TESTS.set(on);
    let browser = window.browser.clone();
    window.update(|window, cx| {
        browser.update(cx, |this, cx| {
            this.conditions = Conditions::read();
            this.apply_theme(window, cx);
        });
    });
    window.run_until_parked();
    settle(window);
}

/// How many movements ask for the next frame.
fn next_frame(window: &mut Fixture) -> usize {
    window.executor().advance_clock(Duration::from_millis(16));
    let count = window.update(|window, cx| window.simulate_next_frame(cx));
    window.run_until_parked();
    count
}

/// The frame that was already ordered. A text field asks for another one, to tell Windows where
/// the text is typed. Every movement takes more.
const NOTHING: usize = 2;

/// Draws until nothing moves, and returns how many frames that took.
fn settle(window: &mut Fixture) -> usize {
    let frames = (0..60).take_while(|_| next_frame(window) > 0).count();
    assert!(frames < 12, "still moving after {frames} frames");
    frames
}

fn go(window: &mut Fixture, name: &str) {
    let folder = window.root.join(name);
    let browser = window.browser.clone();
    window.update(|window, cx| {
        browser.update(cx, |this, cx| this.navigate(folder, window, cx));
    });
}

fn left(window: &mut Fixture, name: &str) -> Pixels {
    window.bounds(name).left()
}

#[gpui::test]
fn a_folder_comes_from_where_it_is_and_is_there_soon(cx: &mut TestAppContext) {
    let mut window = open(cx, &["box/a.txt", "b.txt"]);
    let place = left(&mut window, "b.txt");
    set_motion(&mut window, true);
    go(&mut window, "from/box");
    // It can be seen and clicked in its first frame.
    let first = left(&mut window, "a.txt");
    assert!(first > place && first < place + px(8.), "{first:?}");
    assert!(settle(&mut window) > NOTHING);
    assert_eq!(left(&mut window, "a.txt"), place);

    // The other way round, and known from before.
    window.run(Command::Back);
    let first = left(&mut window, "b.txt");
    assert!(first < place && first > place - px(8.), "{first:?}");
    settle(&mut window);
    assert_eq!(left(&mut window, "b.txt"), place);

    // Neither reading it again nor a new file moves anything.
    let before = window.read(|browser| browser.tab().generation);
    window.run(Command::Refresh);
    window.wait("the refresh", |browser| {
        browser.tab().generation > before && browser.tab().state == LoadState::Ready
    });
    assert_eq!(next_frame(&mut window), 0);
    fs::write(window.root.join("from/c.txt"), "new").unwrap();
    assert_eq!(left(&mut window, "c.txt"), place);
    assert_eq!(next_frame(&mut window), 0);
}

#[gpui::test]
fn a_key_ends_every_movement(cx: &mut TestAppContext) {
    let mut window = open(cx, &["box/a.txt", "b.txt"]);
    let place = left(&mut window, "b.txt");
    set_motion(&mut window, true);
    go(&mut window, "from/box");
    assert!(left(&mut window, "a.txt") > place);
    window.simulate_keystrokes("down");
    window.run_until_parked();
    assert_eq!(left(&mut window, "a.txt"), place);
    let selected = window.read(|browser| browser.tab().selected);
    assert_eq!(selected, position_of(&mut window, "a.txt"));
    assert!(settle(&mut window) <= NOTHING);

    window.run(Command::CommandPalette);
    window.simulate_keystrokes("down");
    window.run_until_parked();
    assert_eq!(window.read(|browser| browser.overlay), Overlay::Palette);
    assert!(settle(&mut window) <= NOTHING);
}

fn up_button(window: &mut Fixture) -> Bounds<Pixels> {
    let keys = crate::format::keys(Command::Up.default_keys()[0]);
    let name = format!("button-{} ({keys})", Command::Up.title());
    window.debug_bounds(name.leak()).unwrap()
}

fn position_of(window: &mut Fixture, name: &str) -> Option<usize> {
    window.read(|browser| position(browser, name))
}

#[gpui::test]
fn nothing_moves_if_windows_says_so(cx: &mut TestAppContext) {
    let mut window = open(cx, &["box/a.txt", "b.txt"]);
    let place = left(&mut window, "b.txt");
    set_motion(&mut window, true);
    set_motion(&mut window, false);
    go(&mut window, "from/box");
    assert_eq!(left(&mut window, "a.txt"), place);
    window.run(Command::NewTab);
    window.run(Command::CloseTab);
    window.run(Command::CommandPalette);
    window.simulate_keystrokes("escape");
    window.run(Command::ContextMenu);
    window.simulate_keystrokes("escape");
    let button = up_button(&mut window);
    window.simulate_mouse_move(button.center(), None, Modifiers::none());
    assert!(settle(&mut window) <= NOTHING);
}

#[gpui::test]
fn everything_that_moves_comes_to_rest(cx: &mut TestAppContext) {
    let mut window = open(cx, &["box/a.txt", "b.txt"]);
    set_motion(&mut window, true);
    for command in [
        Command::CommandPalette,
        Command::ContextMenu,
        Command::OpenSettings,
        Command::About,
        Command::Search,
    ] {
        window.run(command);
        assert!(window.read(|browser| browser.overlay) != Overlay::None);
        assert!(settle(&mut window) > NOTHING, "{command:?}");
        window.simulate_keystrokes("escape");
        assert_eq!(window.read(|browser| browser.overlay), Overlay::None);
        settle(&mut window);
    }

    // The tab behind a closed one glides into its place. With one pane, there is one row of tabs.
    window.run(Command::ToggleDualPane);
    window.run(Command::NewTab);
    window.run(Command::NewTab);
    settle(&mut window);
    let plus = |window: &mut Fixture| window.debug_bounds("button-New tab").unwrap().left();
    let before = plus(&mut window);
    window.run(Command::CloseTab);
    let first = plus(&mut window);
    settle(&mut window);
    let last = plus(&mut window);
    assert!(
        last < first && first < before,
        "{last:?} {first:?} {before:?}"
    );

    // The mouse comes to a button and leaves it. The arrow goes a little to where it leads.
    let arrow = |window: &mut Fixture| window.debug_bounds("icon-go.up").unwrap().top();
    let button = up_button(&mut window);
    let away = window.bounds("b.txt").center();
    let rest = arrow(&mut window);
    for (place, top) in [(button.center(), rest - px(2.)), (away, rest)] {
        window.simulate_mouse_move(place, None, Modifiers::none());
        window.run_until_parked();
        assert!(settle(&mut window) > NOTHING);
        assert_eq!(arrow(&mut window), top);
    }
}

#[gpui::test]
fn an_idle_window_draws_nothing(cx: &mut TestAppContext) {
    let mut window = open(cx, &["box/a.txt", "b.txt"]);
    set_motion(&mut window, true);
    go(&mut window, "from/box");
    left(&mut window, "a.txt");
    window.wait("the end", |browser| browser.tab().state == LoadState::Ready);
    settle(&mut window);
    // Drives, phones and Git are looked for once at the start.
    window.executor().advance_clock(Duration::from_secs(3));
    window.run_until_parked();
    let asked = Rc::new(Cell::new(0));
    let (count, browser) = (asked.clone(), window.browser.clone());
    window.update(|_, cx| {
        cx.observe(&browser, move |_, _| count.set(count.get() + 1))
            .detach();
    });
    for _ in 0..100 {
        assert_eq!(next_frame(&mut window), 0);
        window.executor().advance_clock(Duration::from_millis(100));
        window.run_until_parked();
    }
    assert_eq!(asked.get(), 0);
}

#[gpui::test]
fn a_thumbnail_fades_in_only_once(cx: &mut TestAppContext) {
    let mut window = open(cx, &["b.txt"]);
    let folder = window.root.join("from");
    window.run(Command::ViewGrid);
    set_motion(&mut window, true);
    let picture = image::RgbImage::from_pixel(64, 64, image::Rgb([0u8, 200, 0]));
    picture.save(folder.join("a.png")).unwrap();
    window.wait("the picture", |browser| {
        let entry = position(browser, "a.png").and_then(|at| browser.tab().entry(at).cloned());
        entry.is_some_and(|entry| browser.thumbnail(&folder, &entry, 96.).is_some())
    });
    window.run_until_parked();
    assert!(window.debug_bounds("thumbnail-a.png").is_some());
    // The icon is still there, and goes.
    assert!(window.debug_bounds("symbol-a.png").is_some());
    settle(&mut window);
    assert!(window.debug_bounds("symbol-a.png").is_none());
    window.run(Command::ViewDetails);
    window.run(Command::ViewGrid);
    assert!(window.debug_bounds("thumbnail-a.png").is_some());
    assert_eq!(next_frame(&mut window), 0);
}

#[gpui::test]
fn going_back_shows_the_folder_at_once_and_then_as_it_is(cx: &mut TestAppContext) {
    let mut window = open(cx, &["box/a.txt", "b.txt", "c.txt"]);
    let from = window.root.join("from");
    go(&mut window, "from/box");
    window.wait("the folder", |browser| position(browser, "a.txt").is_some());
    fs::remove_file(from.join("c.txt")).unwrap();
    fs::write(from.join("d.txt"), "new").unwrap();
    let browser = window.browser.clone();
    let known = window.update(|window, cx| {
        browser.update(cx, |this, cx| {
            this.run(Command::Up, window, cx);
            // Nothing was read yet.
            let tab = this.tab();
            let names = ["box", "b.txt", "c.txt"].map(|name| position(this, name).is_some());
            (names, tab.state.clone(), tab.selected_name())
        })
    });
    // The folder that we come from is selected.
    let expected = ([true; 3], LoadState::Loading, Some("box".into()));
    assert_eq!(known, expected);
    // What the user selects meanwhile stays.
    window.select("b.txt");
    window.wait("the new list", |browser| {
        position(browser, "c.txt").is_none() && position(browser, "d.txt").is_some()
    });
    let selected = window.read(|browser| browser.tab().selected_name());
    assert_eq!(selected, Some("b.txt".into()));

    // A folder that is gone is not shown for long.
    go(&mut window, "from/box");
    window.wait("the folder", |browser| position(browser, "a.txt").is_some());
    go(&mut window, "from");
    fs::remove_dir_all(from.join("box")).unwrap();
    window.run(Command::Back);
    window.wait("the error", |browser| {
        matches!(browser.tab().state, LoadState::Failed(_)) && browser.tab().entries.is_empty()
    });
}

/// Whether the item is selected, and completely inside the list.
pub fn is_in_view(window: &mut Fixture, name: &str) -> bool {
    window.run_until_parked();
    let selected = window.read(|browser| browser.tab().selected_name());
    assert_eq!(selected, Some(name.into()));
    let list = window.read(|browser| browser.tab().scroll.bounds());
    let selector: &'static str = format!("item-{name}").leak();
    let item = window.debug_bounds(selector);
    item.is_some_and(|item| item.top() >= list.top() && item.bottom() <= list.bottom())
}

fn is_ready(browser: &Browser) -> bool {
    browser.tab().state == LoadState::Ready
}

#[gpui::test]
fn going_up_shows_where_we_come_from_in_every_view(cx: &mut TestAppContext) {
    let names: Vec<String> = (0..200).map(|at| format!("d{at:03}/")).collect();
    let names: Vec<&str> = names.iter().map(String::as_str).collect();
    let mut window = open(cx, &names);
    // A folder keeps its own view, so another number of items stands side by side.
    for (parent, child) in [
        (Command::ViewGrid, Command::ViewDetails),
        (Command::ViewDetails, Command::ViewGrid),
    ] {
        window.run(parent);
        go(&mut window, "from/d120");
        window.run(child);
        window.wait("the empty folder", is_ready);
        window.run(Command::Up);
        assert!(is_in_view(&mut window, "d120"), "{parent:?}, at once");
        window.wait("the folder", is_ready);
        assert!(is_in_view(&mut window, "d120"), "{parent:?}");
    }
}

#[gpui::test]
fn folders_sorted_by_size_do_not_jump_when_we_come_back(cx: &mut TestAppContext) {
    let mut window = open(cx, &["a-small/b.txt", "b-large/a.txt", "c-empty/"]);
    let large = window.root.join("from/b-large/a.txt");
    fs::write(large, vec![0; 5000]).unwrap();
    window.run(Command::ToggleFolderSizes);
    window.wait("the sizes", |browser| browser.tab().folder_sizes.len() == 3);
    window.run(Command::SortBySize);
    window.run(Command::SortBySize);
    let is_sorted = |browser: &Browser| {
        let names = (0..3).filter_map(|at| Some(browser.tab().entry(at)?.name.clone()));
        names.eq(["b-large", "a-small", "c-empty"])
    };
    window.wait("the order", is_sorted);
    go(&mut window, "from/c-empty");
    window.wait("the empty folder", is_ready);
    // Every change counts, also one that is gone before the next look.
    let jumps = Rc::new(Cell::new(0));
    let (count, browser) = (jumps.clone(), window.browser.clone());
    let watching = window.update(|_, cx| {
        cx.observe(&browser, move |browser, cx| {
            let browser = browser.read(cx);
            if browser.tab().path.ends_with("from") && !is_sorted(browser) {
                count.set(count.get() + 1);
            }
        })
    });
    window.run(Command::Back);
    window.wait("the folder again", is_ready);
    window.wait("the sizes again", |browser| {
        browser.tab().folder_sizes.len() == 3
    });
    assert!(window.read(is_sorted));
    assert_eq!(jumps.get(), 0);
    drop(watching);
}

/// Such as a server that receives a large file, and has no time for the list of its folder.
#[gpui::test]
fn a_drive_that_was_only_busy_keeps_its_rows_and_is_asked_again(cx: &mut TestAppContext) {
    let mut window = open(cx, &["a.txt"]);
    let from = window.root.join("from");
    let (release, wait) = std::sync::mpsc::channel::<()>();
    let (begin, begun) = std::sync::mpsc::channel();
    let workers = Arc::new(Workers::new(Duration::from_millis(50)));
    let stuck = move || {
        begin.send(()).unwrap();
        let _ = wait.recv();
    };
    workers.submit(&from, stuck).unwrap();
    begun.recv().unwrap();
    std::thread::sleep(Duration::from_millis(150));
    let browser = window.browser.clone();
    window.update(|_, cx| browser.update(cx, |this, _| this.workers = workers));
    fs::write(from.join("b.txt"), "new").unwrap();
    window.run(Command::Refresh);
    window.wait("the line about it", |browser| browser.tab().late);
    window.run_until_parked();
    assert!(window.debug_bounds("late").is_some());
    assert_eq!(window.names(), ["a.txt"]);
    // The first look at a folder there says that it is slow, and not that it failed.
    window.run(Command::NewTab);
    window.go(window.root.join("to"));
    window.wait("the message", |browser| {
        browser.tab().state == LoadState::Slow
    });
    window.run(Command::CloseTab);
    release.send(()).unwrap();
    // Without another command.
    window.wait("the new file", |browser| {
        is_ready(browser) && position(browser, "b.txt").is_some()
    });
    assert!(!window.read(|browser| browser.tab().late));
}
