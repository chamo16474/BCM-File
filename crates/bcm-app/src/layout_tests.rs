// Copyright (c) 2026 Buddhimal Chamod Madagedara. All rights reserved.

//! Where the items, the titles and the empty space of a list are, in the whole window.

use std::rc::Rc;
use std::sync::Arc;
use std::time::Instant;

use bcm_core::command::Command;
use bcm_core::settings::{FolderView, PaneLayout, Settings, SortKey, ViewMode};
use bcm_fs::entry::Entry;
use gpui::{Bounds, Pixels, TestAppContext, px, size};

use crate::browser::Browser;
use crate::direction;
use crate::sizes;
use crate::tab::Pick;
use crate::window_tests::{Fixture, open_with};

const ICONS: [ViewMode; 3] = [ViewMode::Grid, ViewMode::Large, ViewMode::ExtraLarge];

fn view(mode: ViewMode, grouped: bool) -> Settings {
    Settings {
        default_view: FolderView {
            mode,
            sort: SortKey::Type,
            grouped,
            ..Default::default()
        },
        ..Default::default()
    }
}

/// `count` files such as "03.txt", in the order of their names.
fn numbered(count: usize) -> Vec<String> {
    (0..count).map(|at| format!("{at:02}.txt")).collect()
}

fn texts(names: &[String]) -> Vec<&str> {
    names.iter().map(String::as_str).collect()
}

/// Changes something in the window, and draws it.
fn change(window: &mut Fixture, change: impl FnOnce(&mut Browser)) {
    let browser = window.browser.clone();
    window.update(|window, cx| {
        browser.update(cx, |browser, cx| {
            change(browser);
            cx.notify();
        });
        window.refresh();
    });
    window.run_until_parked();
}

fn show(window: &mut Fixture, mode: ViewMode) {
    change(window, |browser| browser.tab_mut().view.mode = mode);
}

/// The place of the list, as it was really drawn.
fn list(window: &mut Fixture) -> Bounds<Pixels> {
    window.read(|browser| browser.tab().scroll.bounds())
}

fn title(window: &mut Fixture, title: &str) -> Bounds<Pixels> {
    let selector: &'static str = format!("title-{title}").leak();
    window
        .debug_bounds(selector)
        .unwrap_or_else(|| panic!("no title {title}"))
}

#[gpui::test]
fn titles_are_low_in_every_view(cx: &mut TestAppContext) {
    let files = ["box/", "a.md", "b.txt", "c.txt"];
    let mut window = open_with(cx, &files, view(ViewMode::Details, true));
    let views = [
        ViewMode::Details,
        ViewMode::List,
        ViewMode::Small,
        ViewMode::Tiles,
        ViewMode::Content,
        ViewMode::Columns,
        ViewMode::Grid,
        ViewMode::Large,
        ViewMode::ExtraLarge,
    ];
    for text in [12, 15, 28] {
        change(&mut window, |browser| browser.settings.file_text = text);
        for mode in views {
            show(&mut window, mode);
            // All of it is on the screen, so that every place can be seen.
            window.simulate_resize(size(px(1200.), px(1900.)));
            let height = window.read(|browser| sizes::title_height(&browser.settings));
            assert!(height >= px(32.) && height <= px(54.), "{height:?}");
            let top = list(&mut window).top();
            let folders = title(&mut window, "Folders");
            assert_eq!((folders.top(), folders.size.height), (top, height));
            let mut above = folders;
            for (kind, first) in [("MD file", "a.md"), ("TXT file", "b.txt")] {
                let title = title(&mut window, kind);
                assert_eq!(title.size.height, height, "{mode:?}");
                let item = window.bounds(first);
                // Only the free space around the items is between them.
                let gap = item.top() - title.bottom();
                assert!(gap >= px(0.) && gap <= px(8.), "{mode:?} {gap:?}");
                assert!(title.top() > above.bottom(), "{mode:?}");
                above = title;
            }
            let last = window.bounds("c.txt");
            assert!(last.bottom() <= list(&mut window).bottom(), "{mode:?}");
        }
    }
}

/// Checks the first two rows of the list, and returns the number of columns.
fn check_columns(window: &mut Fixture, names: &[String]) -> usize {
    let list = list(window);
    let width = window.update(|window, _| window.viewport_size().width);
    let length = window.read(|browser| browser.tab().row_length.get());
    assert!(list.size.width > px(0.) && list.right() <= width);
    let row: Vec<_> = names[..length.min(names.len())]
        .iter()
        .map(|name| window.bounds(name))
        .collect();
    let (first, last) = (row[0], row[row.len() - 1]);
    let forward = !direction::is_right_to_left();
    if row.len() == length {
        // What is free at the left is free at the right too.
        let (left, right) = match forward {
            true => (first.left() - list.left(), list.right() - last.right()),
            false => (last.left() - list.left(), list.right() - first.right()),
        };
        assert!((left - right).abs() < px(1.5), "{left:?} {right:?}");
        assert!(left >= px(0.), "{left:?}");
    }
    for pair in row.windows(2) {
        assert_eq!(pair[0].top(), pair[1].top());
        let gap = match forward {
            true => pair[1].left() - pair[0].right(),
            false => pair[0].left() - pair[1].right(),
        };
        assert!(gap >= px(0.), "{gap:?}");
    }
    // The last row is not full, and stands below the first columns.
    for (name, above) in names[length.min(names.len())..].iter().zip(&row) {
        let below = window.bounds(name);
        assert!((below.left() - above.left()).abs() < px(0.5));
        assert!(below.top() >= above.bottom());
    }
    length
}

#[gpui::test]
fn the_columns_use_the_whole_width(cx: &mut TestAppContext) {
    let names = numbered(5);
    let mut window = open_with(cx, &texts(&names), view(ViewMode::Grid, false));
    for right_to_left in [false, true] {
        window.update(|_, cx| direction::set(right_to_left, cx));
        for width in [480., 700., 901., 1200., 1333., 2560.] {
            window.simulate_resize(size(px(width), px(1900.)));
            for mode in [ViewMode::Tiles, ViewMode::List, ViewMode::Small]
                .into_iter()
                .chain(ICONS)
            {
                show(&mut window, mode);
                let length = check_columns(&mut window, &names);
                // One more would not have fitted.
                let (wanted, free) = window.read(|browser| {
                    let item = sizes::item_width(&browser.settings, mode).unwrap();
                    (item, f32::from(browser.tab().scroll.bounds().size.width))
                });
                let free = free - 2. * sizes::EDGE;
                assert!(free < (length + 1) as f32 * wanted, "{mode:?} {width}");
                assert!(
                    length == 1 || free >= length as f32 * wanted,
                    "{mode:?} {width}"
                );
            }
        }
    }
    window.update(|_, cx| direction::set(false, cx));
}

#[gpui::test]
fn the_width_of_a_pane_is_known_before_it_is_drawn(cx: &mut TestAppContext) {
    let mut window = open_with(cx, &["a.txt"], view(ViewMode::Grid, false));
    let check = |window: &mut Fixture, what: &str| {
        let browser = window.browser.clone();
        let (wanted, drawn) = window.update(|window, cx| {
            let browser = browser.read(cx);
            let active = browser.active_pane;
            let drawn = browser.tab().scroll.bounds().size.width;
            (browser.pane_width(active, window), f32::from(drawn))
        });
        assert!((wanted - drawn).abs() <= 1., "{what}: {wanted} {drawn}");
    };
    check(&mut window, "two panes");
    change(&mut window, |browser| browser.settings.show_preview = true);
    check(&mut window, "with the preview");
    change(&mut window, |browser| browser.settings.show_sidebar = false);
    check(&mut window, "without the sidebar");
    change(&mut window, |browser| {
        browser.settings.show_preview = false;
        browser.settings.pane_layout = PaneLayout::Stacked;
    });
    check(&mut window, "one above the other");
    window.run(Command::ToggleDualPane);
    check(&mut window, "one pane");
}

#[gpui::test]
fn pictures_stand_on_their_names(cx: &mut TestAppContext) {
    let mut window = open_with(cx, &["low.png", "high.png"], view(ViewMode::Grid, false));
    let folder = window.root.join("from");
    image::RgbImage::new(400, 200)
        .save(folder.join("low.png"))
        .unwrap();
    image::RgbImage::new(200, 400)
        .save(folder.join("high.png"))
        .unwrap();
    window.run(Command::Refresh);
    let mut seen = |name: &str| {
        for _ in 0..5000 {
            window.wait("a frame", |_| true);
            if let Some(bounds) = window.debug_bounds(format!("thumbnail-{name}").leak()) {
                return (bounds, window.bounds(name));
            }
            std::thread::sleep(std::time::Duration::from_millis(2));
        }
        panic!("no picture of {name}");
    };
    let (low, low_item) = seen("low.png");
    let (high, high_item) = seen("high.png");
    assert!(low.size.height * 1.5 < high.size.height);
    assert_eq!(low_item.top(), high_item.top());
    assert!(
        (low.bottom() - high.bottom()).abs() < px(1.),
        "{low:?} {high:?}"
    );
}

#[gpui::test]
fn the_keyboard_scrolls_over_many_titles(cx: &mut TestAppContext) {
    // Every file is a group.
    let names: Vec<_> = (0..60).map(|at| format!("a.x{at:02}")).collect();
    let mut window = open_with(cx, &texts(&names), view(ViewMode::Grid, true));
    window.simulate_resize(size(px(1200.), px(700.)));
    for mode in [ViewMode::Grid, ViewMode::Details, ViewMode::Tiles] {
        show(&mut window, mode);
        window.select("a.x00");
        window.simulate_keystrokes("end");
        let (item, area) = (window.bounds("a.x59"), list(&mut window));
        assert!(item.top() >= area.top() && item.bottom() <= area.bottom());
        // Nothing is free below the last row.
        assert!(area.bottom() - item.bottom() < px(16.), "{mode:?}");
        assert!(window.debug_bounds("item-a.x00").is_none());
        for at in (40..59).rev() {
            window.simulate_keystrokes("up");
            let item = window.bounds(&format!("a.x{at:02}"));
            assert!(item.top() >= area.top() && item.bottom() <= area.bottom());
        }
        // The first title comes back with the first item.
        window.simulate_keystrokes("home");
        assert_eq!(title(&mut window, "X00 file").top(), area.top());
        window.bounds("a.x00");
    }
}

#[gpui::test]
fn a_hundred_thousand_items_in_groups_cost_nothing_per_frame(cx: &mut TestAppContext) {
    const COUNT: usize = 100_000;
    let mut window = open_with(cx, &["a.txt"], view(ViewMode::Grid, true));
    let entries: Vec<Entry> = (0..COUNT)
        .map(|at| Entry {
            name: format!("{at:06}.x{:03}", at / 500).into(),
            attributes: 0,
            reparse_tag: 0,
            size: 1,
            modified: 0,
            created: 0,
        })
        .collect();
    let started = Instant::now();
    change(&mut window, |browser| {
        let how = browser.tab().arrangement(&browser.settings);
        let shown = how.apply(&entries);
        assert_eq!(shown.groups.len(), 200);
        browser.tab_mut().show(Arc::new(entries), shown);
    });
    let first = started.elapsed();
    let heights = |browser: &Browser| {
        let (title, item) = (
            sizes::title_height(&browser.settings),
            sizes::item_height(&browser.settings, ViewMode::Grid),
        );
        let length = browser.tab().row_length.get();
        browser.tab().heights(length, title, item)
    };
    let before = window.read(heights);
    let mut worst = std::time::Duration::ZERO;
    for step in 1..=40 {
        let started = Instant::now();
        change(&mut window, |browser| {
            browser.tab_mut().pick(step * COUNT / 40, Pick::Only);
            browser.tab().reveal(step * COUNT / 40 - 1);
        });
        worst = worst.max(started.elapsed());
    }
    // The heights are worked out once, and not again for every frame.
    assert!(Rc::ptr_eq(&before, &window.read(heights)));
    let (item, area) = (window.bounds("099999.x199"), list(&mut window));
    assert!(item.top() >= area.top() && item.bottom() <= area.bottom());
    println!("sorted, grouped and drawn in {first:?}, then at most {worst:?} per frame");
    // Far more than it needs, also without optimization on a busy computer.
    assert!(worst < std::time::Duration::from_secs(2), "{worst:?}");
}
