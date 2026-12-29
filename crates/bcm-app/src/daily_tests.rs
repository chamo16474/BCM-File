// Copyright (c) 2026 Buddhimal Chamod Madagedara. All rights reserved.

//! What people do all day with the mouse and the keyboard: selecting, naming, finding and
//! arranging. Uses the whole window, on real files in temporary folders.

use bcm_core::command::Command;
use gpui::{Modifiers, MouseButton, Pixels, Point, TestAppContext, point, px};

use crate::browser::Overlay;
use crate::window_tests::{Fixture, open, position};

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

/// The text of the field in the list, if there is one.
fn field(window: &mut Fixture) -> Option<String> {
    let browser = window.browser.clone();
    window.update(|_, cx| {
        let browser = browser.read(cx);
        let text = browser.name_input.read(cx).value().to_string();
        browser.naming.is_some().then_some(text)
    })
}

#[gpui::test]
fn names_are_changed_in_the_list(cx: &mut TestAppContext) {
    let mut window = open(cx, &["a.txt", "b.txt", "c.txt", "d.txt"]);
    let from = window.root.join("from");
    for view in [Command::ViewDetails, Command::ViewGrid, Command::ViewTiles] {
        window.run(view);
        window.select("b.txt");
        window.simulate_keystrokes("f2");
        assert_eq!(window.read(|browser| browser.overlay), Overlay::None);
        // The field is where the name was.
        let place = window.place("name-field");
        assert!(window.bounds("b.txt").contains(&place.center()), "{view:?}");
        window.simulate_input("new");
        assert_eq!(field(&mut window).as_deref(), Some("new.txt"));
        // Letters, arrows and deleting are for the text, not for the list.
        window.simulate_keystrokes("home delete end backspace");
        assert_eq!(field(&mut window).as_deref(), Some("ew.tx"));
        assert_eq!(window.selection(), (Some(1), vec![1]));
        window.simulate_keystrokes("escape");
        assert_eq!(field(&mut window), None);
        assert!(from.join("b.txt").exists() && window.debug_bounds("name-field").is_none());
    }

    window.run(Command::ViewDetails);
    window.simulate_keystrokes("f2");
    window.simulate_input("z");
    window.simulate_keystrokes("enter");
    window.wait_for_file(&from.join("z.txt"), true);
    window.wait("the renamed item", |browser| {
        browser.tab().selected_name() == Some("z.txt".into())
    });
    // The keyboard is back in the list.
    window.simulate_keystrokes("home");
    assert_eq!(window.selection(), (Some(0), vec![0]));
    window.run(Command::Undo);
    window.wait_for_file(&from.join("b.txt"), true);

    // A name that is taken is told, and nothing is replaced.
    window.wait("the old name", |browser| {
        position(browser, "b.txt") == Some(1)
    });
    window.select("b.txt");
    window.simulate_keystrokes("f2");
    window.simulate_input("c");
    window.simulate_keystrokes("enter");
    window.wait("the refusal", |browser| browser.name_problem.is_some());
    window.place("name-problem");
    assert_eq!(field(&mut window).as_deref(), Some("c.txt"));
    assert_eq!(
        std::fs::read_to_string(from.join("c.txt")).unwrap(),
        "text of c.txt"
    );
    // Neither can this be a name.
    window.simulate_input("?");
    assert!(window.read(|browser| browser.name_problem.is_none()));
    window.simulate_keystrokes("enter");
    assert!(window.read(|browser| browser.name_problem.is_some()));
    window.simulate_keystrokes("escape");
    assert!(from.join("b.txt").exists());
    // The dialog for new items says it too.
    window.run(Command::NewFolder);
    window.simulate_input("a|b");
    window.simulate_keystrokes("enter");
    assert!(window.read(|browser| browser.name_problem.is_some()));
}

#[gpui::test]
fn a_name_is_kept_by_going_elsewhere(cx: &mut TestAppContext) {
    let mut window = open(cx, &["a.txt", "b.txt", "c.txt"]);
    let from = window.root.join("from");
    window.run(Command::ViewDetails);
    window.select("a.txt");
    window.simulate_keystrokes("f2");
    window.simulate_input("aa");
    // Another program is used for a moment.
    window.deactivate_window();
    window.run_until_parked();
    assert_eq!(field(&mut window).as_deref(), Some("aa.txt"));
    // The click that brings the window back is also the one that goes elsewhere.
    let other = window.bounds("c.txt").center();
    window.press(other, LEFT, NONE);
    window.wait_for_file(&from.join("aa.txt"), true);
    assert_eq!(field(&mut window), None);
    window.wait("the new name in the list", |browser| {
        position(browser, "aa.txt").is_some()
    });
    // What was clicked stays selected.
    let selected = window.read(|browser| browser.tab().selected_name());
    assert_eq!(selected, Some("c.txt".into()));

    // Tab goes on with the next one.
    window.select("aa.txt");
    window.simulate_keystrokes("f2");
    window.simulate_input("1");
    window.simulate_keystrokes("tab");
    assert_eq!(field(&mut window).as_deref(), Some("b.txt"));
    window.wait_for_file(&from.join("1.txt"), true);
    window.simulate_input("2");
    window.simulate_keystrokes("tab");
    window.wait_for_file(&from.join("2.txt"), true);
    window.simulate_input("3");
    // After the last one is nothing.
    window.simulate_keystrokes("tab");
    window.wait_for_file(&from.join("3.txt"), true);
    assert_eq!(field(&mut window), None);
}

#[gpui::test]
fn a_second_slow_click_changes_the_name(cx: &mut TestAppContext) {
    let mut window = open(cx, &["a.txt", "b.txt"]);
    window.update(|window, _| window.activate_window());
    window.run(Command::ViewDetails);
    let row = window.bounds("a.txt");
    let name = point(row.left() + px(50.), row.center().y);
    let wait = |window: &mut Fixture| {
        window
            .executor()
            .advance_clock(std::time::Duration::from_secs(6));
        window.run_until_parked();
    };
    window.press(name, LEFT, NONE);
    wait(&mut window);
    // The first click only selects.
    assert_eq!(field(&mut window), None);
    window.press(name, LEFT, NONE);
    // Something else happens before the time of a double click is over.
    window.simulate_keystrokes("down");
    wait(&mut window);
    assert_eq!(field(&mut window), None);
    window.press(name, LEFT, NONE);
    window.press(name, LEFT, NONE);
    wait(&mut window);
    assert_eq!(field(&mut window).as_deref(), Some("a.txt"));
}

#[gpui::test]
fn typing_finds_names(cx: &mut TestAppContext) {
    let names = [
        "alpha.txt",
        "read me.txt",
        "recipe.txt",
        "report.txt",
        "zebra.txt",
    ];
    let mut window = open(cx, &names);
    window.run(Command::ViewDetails);
    window.select("alpha.txt");
    let mut type_in = |keys: &str, expected: &str| {
        window.simulate_keystrokes(keys);
        let name = window.read(|browser| browser.tab().selected_name());
        assert_eq!(name, Some(expected.into()), "{keys}");
    };
    type_in("r", "read me.txt");
    type_in("e", "read me.txt");
    type_in("p", "report.txt");
    // Nothing begins with it, so the selection stays.
    type_in("x", "report.txt");
    window
        .executor()
        .advance_clock(std::time::Duration::from_secs(2));
    window.run_until_parked();
    assert!(window.read(|browser| browser.typed.text.is_empty()));
    let mut type_in = |keys: &str, expected: &str| {
        window.simulate_keystrokes(keys);
        let name = window.read(|browser| browser.tab().selected_name());
        assert_eq!(name, Some(expected.into()), "{keys}");
    };
    // A letter alone goes to the next one, also over the end.
    type_in("r", "read me.txt");
    type_in("r", "recipe.txt");
    type_in("r", "report.txt");
    window
        .executor()
        .advance_clock(std::time::Duration::from_secs(2));
    window.run_until_parked();
    window.simulate_keystrokes("r e a d space m");
    let name = window.read(|browser| browser.tab().selected_name());
    assert_eq!(name, Some("read me.txt".into()));
    assert_eq!(window.read(|browser| browser.overlay), Overlay::None);
}

#[gpui::test]
fn the_place_of_the_window_is_remembered(cx: &mut TestAppContext) {
    let mut window = open(cx, &["a.txt"]);
    window.simulate_resize(gpui::size(px(900.), px(640.)));
    let file = window.root.join("settings.toml");
    window.wait("the settings on the disk", |_| {
        let text = std::fs::read_to_string(&file).unwrap_or_default();
        text.contains("width = 900") && text.contains("height = 640")
    });
    // Other changes keep it.
    window.run(Command::ToggleHidden);
    let place = window.read(|browser| browser.settings.session.window.clone());
    assert_eq!(place.unwrap().width, 900);
}

#[gpui::test]
fn columns_are_resized_and_moved_with_the_mouse(cx: &mut TestAppContext) {
    use bcm_core::settings::Column;
    let mut window = open(cx, &["a.txt", "a longer name.txt"]);
    window.simulate_resize(gpui::size(px(1500.), px(700.)));
    window.run(Command::ViewDetails);
    let width = |window: &mut Fixture, name: &str| {
        let place = window.place(&format!("header-{name}"));
        f32::from(place.size.width)
    };
    let usual = [("Date modified", 140.), ("Type", 110.), ("Size", 90.)];
    for (name, usual) in usual {
        assert_eq!(width(&mut window, name), usual);
    }
    // Between the name and the first column: the name takes the rest.
    let border = window.place("border-Date modified").center();
    let to = border - point(px(30.), px(0.));
    window.draw(&[border, to], NONE);
    assert!(window.read(|browser| browser.dragged.is_empty()));
    window.release(to);
    assert_eq!(width(&mut window, "Date modified"), 170.);
    assert_eq!(width(&mut window, "Type"), 110.);
    // Between two columns: the others stay where they are.
    let size = window.place("header-Size");
    let border = window.place("border-Type").center();
    let to = border + point(px(25.), px(0.));
    window.draw(&[border, to], NONE);
    window.release(to);
    assert_eq!(width(&mut window, "Date modified"), 195.);
    assert_eq!(width(&mut window, "Type"), 85.);
    assert_eq!(window.place("header-Size"), size);
    // Nothing was sorted by that.
    let view = window.read(|browser| browser.tab().view.clone());
    assert_eq!(view.sort, bcm_core::settings::SortKey::Name);
    let file = window.root.join("settings.toml");
    let written = std::fs::read_to_string(file).unwrap_or_default();
    assert!(written.contains("modified = 195"), "{written}");

    // A double click fits the column to its text.
    let border = window.place("border-Date modified").center();
    for count in [1, 2] {
        window.simulate_event(gpui::MouseDownEvent {
            position: border,
            button: LEFT,
            click_count: count,
            ..Default::default()
        });
        window.simulate_event(gpui::MouseUpEvent {
            position: border,
            button: LEFT,
            click_count: count,
            ..Default::default()
        });
    }
    let fitted = width(&mut window, "Date modified");
    assert!((60. ..195.).contains(&fitted), "{fitted}");

    // A title is dragged to the place of another one, only in this folder.
    let [from, to] =
        ["Size", "Date modified"].map(|name| window.place(&format!("header-{name}")).center());
    window.draw(&[from, from - point(px(9.), px(0.)), to], NONE);
    window.release(to);
    let columns = window.read(|browser| browser.tab().view.columns.clone());
    use Column::{Modified, Size, Status, Type};
    assert_eq!(columns, [Status, Size, Modified, Type]);
    assert!(window.place("header-Size").left() < window.place("header-Type").left());

    window.run(Command::ResetColumns);
    for (name, usual) in usual {
        assert_eq!(width(&mut window, name), usual);
    }
    let columns = window.read(|browser| browser.tab().view.columns.clone());
    assert_eq!(columns, [Status, Modified, Type, Size]);
}

/// The folders of all tabs, by pane, and which one is shown.
fn tabs(window: &mut Fixture) -> Vec<(Vec<String>, usize)> {
    window.read(|browser| {
        let of = |pane: &crate::browser::Pane| {
            let titles = pane.tabs.iter().map(|tab| tab.title()).collect();
            (titles, pane.active)
        };
        browser.panes.iter().map(of).collect()
    })
}

#[gpui::test]
fn tabs_are_moved_with_mouse_and_keyboard(cx: &mut TestAppContext) {
    let mut window = open(cx, &["one/", "two/", "three/"]);
    for name in ["one", "two", "three"] {
        let folder = window.root.join("from").join(name);
        let browser = window.browser.clone();
        window.update(|_, cx| browser.update(cx, |this, cx| this.open_tab(folder, cx)));
    }
    let is = |titles: &[&str], shown: usize| {
        let titles: Vec<String> = titles.iter().map(|title| (*title).to_owned()).collect();
        (titles, shown)
    };
    window.run_until_parked();
    let start = tabs(&mut window);
    assert_eq!(start[0], is(&["from", "one", "two", "three"], 3));
    let mut drag = |from: &str, to: &str| {
        let [from, to] = [from, to].map(|place| window.place(place).center());
        window.draw(&[from, from + point(px(9.), px(0.)), to], NONE);
        window.release(to);
        tabs(&mut window)
    };
    assert_eq!(
        drag("tab-0-3", "tab-0-1")[0],
        is(&["from", "three", "one", "two"], 1)
    );
    assert_eq!(
        drag("tab-0-0", "tab-0-2")[0],
        is(&["three", "one", "from", "two"], 2)
    );
    // To the other pane, before the tab there.
    let moved = drag("tab-0-1", "tab-1-0");
    assert_eq!(moved[0], is(&["three", "from", "two"], 1));
    assert_eq!(moved[1], is(&["one", "to"], 0));
    assert_eq!(window.read(|browser| browser.active_pane), 1);

    window.simulate_keystrokes("ctrl-shift-pagedown");
    assert_eq!(tabs(&mut window)[1], is(&["to", "one"], 1));
    // The last tab leaves an empty pane, which is closed.
    let browser = window.browser.clone();
    window.update(|window, cx| {
        browser.update(cx, |this, cx| {
            for _ in 0..2 {
                let id = this.panes[1].tabs[0].id;
                this.move_tab(id, 0, usize::MAX, window, cx);
            }
        });
    });
    let all = tabs(&mut window);
    assert_eq!(all, [is(&["three", "from", "two", "to", "one"], 4)]);
    // Tabs can still be selected with a click.
    let first = window.place("tab-0-0").center();
    window.press(first, LEFT, NONE);
    assert_eq!(tabs(&mut window)[0].1, 0);
}

#[gpui::test]
fn another_start_opens_tabs_in_this_window(cx: &mut TestAppContext) {
    use crate::browser::Start;
    let mut window = open(cx, &["one/x.txt", "one/y.txt", "two/"]);
    let from = window.root.join("from");
    let calls = crate::instance::Calls::default();
    let browser = window.browser.clone();
    let heard = calls.clone();
    window.update(|window, cx| {
        browser.update(cx, |this, cx| this.follow_calls(heard, window, cx));
    });
    calls.call(Start {
        folders: vec![from.join("two")],
        select: Some(from.join("one").join("y.txt")),
        search: None,
    });
    window.wait("the selected file", |browser| {
        browser.tab().selected_name() == Some("y.txt".into())
    });
    let is = |titles: &[&str], shown: usize| {
        let titles: Vec<String> = titles.iter().map(|title| (*title).to_owned()).collect();
        (titles, shown)
    };
    assert_eq!(tabs(&mut window)[0], is(&["from", "two", "one"], 2));
    // A folder that is open already only comes to the front.
    calls.call(Start {
        folders: vec![from.join("two")],
        ..Default::default()
    });
    window.wait("the tab", |browser| browser.panes[0].active == 1);
    assert_eq!(tabs(&mut window)[0].0.len(), 3);
}
