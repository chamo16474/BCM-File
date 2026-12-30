// Copyright (c) 2026 Buddhimal Chamod Madagedara. MIT License.

//! Uses the whole window with simulated keys and mouse, on real files in temporary folders.
//! The Recycle Bin and the clipboard of Windows are never touched: the shell host is not
//! found from a test program, unless a test sets it for reading menus.

use std::fs;
use std::ops::{Deref, DerefMut};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use apilage_core::command::Command;
use apilage_core::settings::{PaneSession, Session, Settings, SettingsFile, ThemeChoice};
use apilage_fs::places::{Drive, DriveKind};
use apilage_shell_host::ShellClient;
use gpui::{
    AppContext as _, Bounds, Entity, ExternalPaths, FileDropEvent, KeyUpEvent, Keystroke,
    Modifiers, MouseButton, Pixels, TestAppContext, VisualTestContext, point, px,
};
use gpui_component::Root;
use tempfile::TempDir;

use crate::apart::Opening;
use crate::browser::{Browser, Overlay, Start};
use crate::context::Does;
use crate::operations::Reply;
use crate::pages::Page;
use crate::picture::Content;
use crate::tab::LoadState;
use crate::ui::Run;

/// Only ends a test that hangs. A laptop on battery is several times slower, and speed is measured
/// elsewhere.
/// While something is developed, `APILAGE_PATIENCE` can make it shorter.
pub static PATIENCE: std::sync::LazyLock<Duration> = std::sync::LazyLock::new(|| {
    let seconds = std::env::var("APILAGE_PATIENCE").ok();
    Duration::from_secs(seconds.and_then(|text| text.parse().ok()).unwrap_or(120))
});

pub struct Fixture<'a> {
    _guard: TempDir,
    pub root: PathBuf,
    pub browser: Entity<Browser>,
    cx: &'a mut VisualTestContext,
}

impl Deref for Fixture<'_> {
    type Target = VisualTestContext;
    fn deref(&self) -> &Self::Target {
        self.cx
    }
}

impl DerefMut for Fixture<'_> {
    fn deref_mut(&mut self) -> &mut Self::Target {
        self.cx
    }
}

/// Two panes: "from" with the given files, and the empty folder "to".
pub fn open<'a>(cx: &'a mut TestAppContext, files: &[&str]) -> Fixture<'a> {
    open_with(cx, files, Settings::default())
}

pub fn open_with<'a>(
    cx: &'a mut TestAppContext,
    files: &[&str],
    mut settings: Settings,
) -> Fixture<'a> {
    let guard = tempfile::tempdir().unwrap();
    // Without the short names that GitHub has in the temporary folder.
    let root = fs::canonicalize(guard.path()).unwrap();
    let root = PathBuf::from(root.to_str().unwrap().trim_start_matches(r"\\?\"));
    fs::create_dir_all(root.join("to")).unwrap();
    fs::create_dir_all(root.join("from")).unwrap();
    // The temporary folder can be inside a real repository, which tests must never reach.
    fs::create_dir_all(root.join(".git")).unwrap();
    for name in files {
        let path = root.join("from").join(name);
        if name.ends_with('/') {
            fs::create_dir_all(path).unwrap();
        } else {
            fs::create_dir_all(path.parent().unwrap()).unwrap();
            fs::write(&path, format!("text of {name}")).unwrap();
        }
    }
    let pane = |name| PaneSession {
        active_tab: 0,
        tabs: vec![root.join(name)],
    };
    settings.session = Session {
        window: None,
        active_pane: 0,
        panes: vec![pane("from"), pane("to")],
    };
    // It has its own test.
    settings.quick_setup_done = true;
    // By default, all drives are searched.
    settings.search_folders = vec![root.clone()];
    let file = SettingsFile::new(root.join("settings.toml"));
    let opening = Opening {
        settings: settings.clone(),
        file,
        start: Start::default(),
        problem: None,
        journals: root.join("Journal"),
        beside: false,
    };
    cx.executor().allow_parking();
    cx.update(|cx| {
        crate::init_components(cx);
        crate::ui::bind_keys(&settings, cx);
    });
    let mut browser = None;
    let slot = &mut browser;
    let (_, cx) = cx.add_window_view(move |window, cx| {
        let view = cx.new(|cx| Browser::new(opening, window, cx));
        *slot = Some(view.clone());
        Root::new(view, window, cx)
    });
    let mut fixture = Fixture {
        _guard: guard,
        root,
        browser: browser.unwrap(),
        cx,
    };
    let count = files
        .iter()
        .map(|name| name.split('/').next().unwrap())
        .collect::<std::collections::HashSet<_>>()
        .len();
    fixture.wait("the first listing", |browser| {
        browser.tab().shown.order.len() == count
    });
    fixture
}

impl Fixture<'_> {
    pub fn read<T>(&mut self, read: impl FnOnce(&Browser) -> T) -> T {
        let browser = self.browser.clone();
        self.cx.update(|_, cx| read(browser.read(cx)))
    }

    /// Real threads read the disk, so real time has to pass too.
    pub fn wait(&mut self, what: &str, done: impl Fn(&Browser) -> bool) {
        let started = Instant::now();
        loop {
            self.cx.executor().advance_clock(Duration::from_millis(20));
            self.cx.run_until_parked();
            if self.read(&done) {
                return;
            }
            let message = self.read(|browser| browser.message.clone());
            assert!(
                started.elapsed() < *PATIENCE,
                "{what} did not happen. Message: {message:?}"
            );
            std::thread::sleep(Duration::from_millis(2));
        }
    }

    pub fn wait_for_file(&mut self, path: &Path, exists: bool) {
        let path = path.to_owned();
        self.wait(&format!("{path:?} {exists}"), move |browser| {
            path.exists() == exists && !browser.queue.is_busy()
        });
    }

    pub fn run(&mut self, command: Command) {
        self.cx.dispatch_action(Run(command));
        self.cx.run_until_parked();
    }

    /// Selects an item of the active pane by its name.
    pub fn select(&mut self, name: &str) {
        self.wait(name, |browser| position(browser, name).is_some());
        let bounds = self.bounds(name);
        self.cx.simulate_click(bounds.center(), Modifiers::none());
        self.cx.run_until_parked();
    }

    pub fn bounds(&mut self, name: &str) -> Bounds<Pixels> {
        let selector: &'static str = format!("item-{name}").leak();
        // The item can be known a moment before it is drawn. This only waits: a forced drawing
        // would hide that the program forgot to draw.
        let started = Instant::now();
        loop {
            if let Some(bounds) = self.cx.debug_bounds(selector) {
                return bounds;
            }
            let late = started.elapsed() > *PATIENCE;
            assert!(!late, "{name} is not on the screen");
            self.cx.executor().advance_clock(Duration::from_millis(20));
            self.cx.run_until_parked();
            std::thread::sleep(Duration::from_millis(2));
        }
    }

    fn drag(&mut self, name: &str, to: gpui::Point<Pixels>, modifiers: Modifiers) {
        let from = self.bounds(name).center();
        let cx = &mut *self.cx;
        cx.simulate_mouse_down(from, MouseButton::Left, Modifiers::none());
        cx.simulate_mouse_move(from + point(px(9.), px(9.)), MouseButton::Left, modifiers);
        cx.simulate_mouse_move(to, MouseButton::Left, modifiers);
        cx.run_until_parked();
        cx.simulate_mouse_up(to, MouseButton::Left, modifiers);
        cx.run_until_parked();
    }
}

pub fn position(browser: &Browser, name: &str) -> Option<usize> {
    let tab = browser.tab();
    (0..tab.shown.order.len()).find(|&at| tab.entry(at).is_some_and(|entry| entry.name == *name))
}

#[gpui::test]
fn copy_to_the_other_pane_and_undo(cx: &mut TestAppContext) {
    let mut window = open(cx, &["a.txt", "b.txt"]);
    let copy = window.root.join("to/a.txt");
    window.select("a.txt");
    window.run(Command::CopyToOtherPane);
    window.wait_for_file(&copy, true);
    assert_eq!(fs::read_to_string(&copy).unwrap(), "text of a.txt");
    window.wait("the summary", |browser| {
        browser.message.as_deref() == Some("Copied 1 item.")
    });
    // Without the shell host nothing can be moved to the bin, so the copy must stay.
    window.run(Command::Undo);
    window.wait("the end of the undo", |browser| {
        browser
            .message
            .as_ref()
            .is_some_and(|text| text.contains("Not removed"))
    });
    assert!(copy.exists());
}

#[gpui::test]
fn dragging_moves_to_a_folder_and_with_a_key_copies(cx: &mut TestAppContext) {
    let mut window = open(cx, &["box/", "a.txt", "b.txt"]);
    let from = window.root.join("from");
    let target = window.bounds("box").center();
    window.drag("a.txt", target, Modifiers::none());
    window.wait_for_file(&from.join("box/a.txt"), true);
    assert!(!from.join("a.txt").exists());

    window.drag("b.txt", target, Modifiers::control());
    window.wait_for_file(&from.join("box/b.txt"), true);
    assert!(from.join("b.txt").exists());

    // A folder cannot be dropped into itself.
    let beside = target + point(px(30.), px(0.));
    window.drag("box", beside, Modifiers::none());
    assert!(!window.read(|browser| browser.queue.is_busy()));
    assert!(from.join("box/a.txt").exists());

    // The first undo is about the copy, which stays without a Recycle Bin.
    window.run(Command::Undo);
    window.wait("the end of the undo", |browser| {
        let message = browser.message.as_ref();
        message.is_some_and(|text| text.contains("Not removed"))
    });
    window.run(Command::Undo);
    window.wait_for_file(&from.join("a.txt"), true);
}

#[gpui::test]
fn files_can_be_dropped_from_other_programs(cx: &mut TestAppContext) {
    let mut window = open(cx, &["box/"]);
    let outside = window.root.join("outside.txt");
    fs::write(&outside, "outside").unwrap();
    let position = window.bounds("box").center();
    let paths = ExternalPaths([outside.clone()].into_iter().collect());
    window.simulate_event(FileDropEvent::Entered { position, paths });
    window.simulate_event(FileDropEvent::Pending { position });
    window.simulate_event(FileDropEvent::Submit { position });
    let inside = window.root.join("from/box/outside.txt");
    window.wait_for_file(&inside, true);
    assert_eq!(fs::read_to_string(inside).unwrap(), "outside");
}

#[gpui::test]
fn the_menu_opens_at_once_and_adds_the_items_of_windows(cx: &mut TestAppContext) {
    let mut window = open(cx, &["a.txt", "b.txt"]);
    let exe = std::env::current_exe().unwrap();
    // Cargo puts test programs into folders below the one with the finished programs.
    let mut paths = exe
        .ancestors()
        .map(|folder| folder.join("apilage-shell-host.exe"));
    let host = paths.find(|path| path.exists()).unwrap();
    let client = ShellClient::new(host, Duration::from_secs(60));
    let browser = window.browser.clone();
    window.update(|_, cx| {
        browser.update(cx, |browser, _| {
            browser.menu_shell = Arc::new(Mutex::new(client));
        });
    });
    let place = window.bounds("b.txt").center();
    window.simulate_mouse_down(place, MouseButton::Right, Modifiers::none());
    window.run_until_parked();
    assert_eq!(window.read(|browser| browser.overlay), Overlay::Menu);
    assert_eq!(
        window.read(Browser::targets),
        [window.root.join("from/b.txt")]
    );
    window.wait("the menu of Windows", |browser| {
        let menu = browser.context.as_ref().unwrap();
        match &menu.host.windows {
            None => false,
            Some(Ok(items)) => !items.is_empty(),
            Some(Err(message)) => panic!("{message}"),
        }
    });
    let nodes = window.read(|browser| browser.context.as_ref().unwrap().nodes.clone());
    assert_eq!(nodes[0].does, Does::Command(Command::Cut));
    let mut from_windows = nodes
        .iter()
        .filter(|node| matches!(node.does, Does::Windows(..)));
    assert!(from_windows.next().is_some());
    // A click on a submenu opens it beside the menu.
    assert!(window.debug_bounds("menu-Compress to ZIP").is_none());
    let compress = window.debug_bounds("menu-Compress").unwrap();
    window.simulate_click(compress.center(), Modifiers::none());
    window.run_until_parked();
    let zip = window.debug_bounds("menu-Compress to ZIP").unwrap();
    assert!(zip.left() >= compress.right() - gpui::px(8.));
    window.simulate_keystrokes("escape");
    assert_eq!(window.read(|browser| browser.overlay), Overlay::None);

    // With the keyboard.
    window.simulate_keystrokes("shift-f10");
    assert_eq!(window.read(|browser| browser.overlay), Overlay::Menu);
    let rename = window.read(|browser| {
        let nodes = &browser.context.as_ref().unwrap().nodes;
        let rename = Does::Command(Command::Rename);
        nodes.iter().position(|node| node.does == rename).unwrap()
    });
    for _ in 0..=rename {
        window.simulate_keystrokes("down");
    }
    window.simulate_keystrokes("enter");
    window.wait("the name field in the list", |browser| {
        browser.naming.is_some()
    });
    // The ending is not selected, so it stays.
    window.simulate_input("c");
    window.simulate_keystrokes("enter");
    let renamed = window.root.join("from/c.txt");
    window.wait_for_file(&renamed, true);
    assert_eq!(fs::read_to_string(renamed).unwrap(), "text of b.txt");
}

#[gpui::test]
fn permanent_deletion_asks_first(cx: &mut TestAppContext) {
    let mut window = open(cx, &["a.txt", "b.txt"]);
    let file = window.root.join("from/a.txt");
    window.select("a.txt");
    window.simulate_keystrokes("shift-delete");
    assert_eq!(window.read(|browser| browser.overlay), Overlay::Delete);
    // Enter answers the button that has the focus, which is "Cancel".
    window.simulate_keystrokes("enter");
    // Buttons react when the key is released.
    window.simulate_event(KeyUpEvent {
        keystroke: Keystroke::parse("enter").unwrap(),
    });
    window.run_until_parked();
    assert_eq!(window.read(|browser| browser.overlay), Overlay::None);
    assert!(file.exists());
    window.simulate_keystrokes("shift-delete");
    let browser = window.browser.clone();
    window.update(|window, cx| {
        browser.update(cx, |browser, cx| browser.reply(Reply::Delete, window, cx));
    });
    window.wait_for_file(&file, false);
    assert!(window.root.join("from/b.txt").exists());
}

#[gpui::test]
fn programs_stand_for_files_and_in_the_corner_of_thumbnails(cx: &mut TestAppContext) {
    let mut window = open(cx, &["note.txt", "odd.unknown"]);
    let wide = image::RgbImage::from_pixel(400, 100, image::Rgb([0u8, 200, 0]));
    wide.save(window.root.join("from/a.png")).unwrap();
    window.wait("the picture", |browser| {
        position(browser, "a.png").is_some()
    });
    // Without an answer from Windows, the drawn pages are there.
    window.bounds("a.png");
    assert!(window.debug_bounds("symbol-note.txt").is_some());
    let badge = crate::sizes::badge(96.);
    window.read(|browser| {
        browser.set_program_icon("txt", 40);
        browser.set_program_icon("png", (badge * 2.) as u32);
    });
    window.update(|window, _| window.refresh());
    window.run_until_parked();
    let icon = window.debug_bounds("program-note.txt").unwrap();
    assert_eq!(icon.size.width, px(20.));
    assert!(window.debug_bounds("symbol-odd.unknown").is_some());

    window.run(Command::ViewGrid);
    window.wait("the thumbnail", |browser| {
        let entry = browser.tab().entry(position(browser, "a.png").unwrap());
        let folder = &browser.tab().path;
        browser.thumbnail(folder, entry.unwrap(), 96.).is_some()
    });
    window.update(|window, _| window.refresh());
    window.run_until_parked();
    let picture = window.debug_bounds("thumbnail-a.png").unwrap();
    assert_eq!(
        (picture.size.width, picture.size.height),
        (px(96.), px(24.))
    );
    // At the right end below, over the picture itself and not over its empty frame.
    let corner = window.debug_bounds("badge-a.png").unwrap();
    assert!(corner.right() > picture.right() && corner.left() > picture.center().x);
    assert!(corner.bottom() > picture.bottom() && corner.top() < picture.bottom());

    let browser = window.browser.clone();
    window.update(|window, cx| {
        browser.update(cx, |this, _| this.settings.program_badge = false);
        window.refresh();
    });
    window.run_until_parked();
    assert!(window.debug_bounds("badge-a.png").is_none());
}

#[gpui::test]
fn every_size_can_be_changed_and_reset(cx: &mut TestAppContext) {
    let mut window = open(cx, &["a.txt", "b.txt"]);
    let row = window.bounds("a.txt").size.height;
    let side = window.debug_bounds("sidebar").unwrap();
    window.simulate_keystrokes("ctrl-,");
    let topic = window.debug_bounds("topic-Text and spacing").unwrap();
    window.simulate_click(topic.center(), Modifiers::none());
    window.run_until_parked();
    // At its right end is the largest text.
    let slider = window.debug_bounds("measure-FileText").unwrap();
    let end = point(slider.right() - px(1.), slider.center().y);
    window.simulate_click(end, Modifiers::none());
    window.run_until_parked();
    assert!(window.read(|browser| browser.settings.file_text) >= 27);
    let taller = window.bounds("a.txt").size.height;
    assert!(taller > row + px(10.), "{row:?} {taller:?}");
    assert_eq!(window.debug_bounds("sidebar").unwrap(), side);

    window.simulate_keystrokes("escape");
    window.run(Command::ToggleDensity);
    assert!(window.bounds("a.txt").size.height < taller);

    // The grid has room for larger pictures, and its cells never overlap.
    let browser = window.browser.clone();
    window.run(Command::ViewGrid);
    for size in [48, 256] {
        window.update(|window, cx| {
            browser.update(cx, |this, _| this.settings.grid_picture = size);
            window.refresh();
        });
        window.run_until_parked();
        let (a, b) = (window.bounds("a.txt"), window.bounds("b.txt"));
        assert!(a.size.width >= px(size as f32) && a.size.height >= px(size as f32));
        assert!(a.right() <= b.left() || a.bottom() <= b.top());
    }
}

#[gpui::test]
fn previews_and_thumbnails_appear(cx: &mut TestAppContext) {
    let mut window = open(cx, &["b.md", "c.rs"]);
    let folder = window.root.join("from");
    let green = image::Rgb([0u8, 200, 0]);
    let picture = image::RgbImage::from_pixel(640, 480, green);
    picture.save(folder.join("a.png")).unwrap();
    fs::write(folder.join("c.rs"), "fn main() {\n\tone();\n}\n").unwrap();
    window.run(Command::ViewGrid);
    window.wait("the picture in the list", |browser| {
        position(browser, "a.png").is_some()
    });
    let entry = window.read(|browser| {
        let at = position(browser, "a.png").unwrap();
        browser.tab().entry(at).unwrap().clone()
    });
    window.wait("the thumbnail", |browser| {
        browser.thumbnail(&folder, &entry, 96.).is_some()
    });
    window.run_until_parked();
    assert!(window.debug_bounds("thumbnail-a.png").is_some());

    // The pane follows the selection.
    window.run(Command::TogglePreview);
    window.select("a.png");
    window.wait("the picture", |browser| {
        let size = Some((640, 480));
        matches!(browser.preview.content(), Content::Picture { size: shown, .. } if *shown == size)
    });
    window.run_until_parked();
    // Everything that is known stands below the picture.
    let picture = window.debug_bounds("preview-picture").unwrap();
    let place = window.debug_bounds("detail-Location").unwrap();
    assert!(place.top() >= picture.bottom());
    let detail = |browser: &Browser, name: &str| {
        let entry = browser
            .tab()
            .entry(browser.tab().selected.unwrap())
            .unwrap();
        let mut details = browser.details(entry).into_iter();
        details
            .find(|(label, _)| label == name)
            .map(|(_, value)| value.to_string())
    };
    let size = window.read(|browser| detail(browser, "Dimensions"));
    assert_eq!(size.as_deref(), Some("640 x 480"));
    let text = window.read(|browser| detail(browser, "Location"));
    assert_eq!(text, Some(folder.display().to_string()));
    // A folder is counted and added up.
    fs::create_dir_all(folder.join("box/inner")).unwrap();
    fs::write(folder.join("box/one.txt"), "12345").unwrap();
    fs::write(folder.join("box/inner/two.txt"), "123").unwrap();
    window.wait("the folder", |browser| position(browser, "box").is_some());
    window.select("box");
    window.wait("its size", |browser| detail(browser, "Size").is_some());
    let inside = window.read(|browser| (detail(browser, "Contains"), detail(browser, "Size")));
    let expected = ("1 files, 1 folders", "8 B");
    assert_eq!(inside, (Some(expected.0.into()), Some(expected.1.into())));
    window.select("c.rs");
    window.wait("the text", |browser| match browser.preview.content() {
        Content::Text(lines) => lines[1] == "    one();" && lines.len() == 3,
        _ => false,
    });
    window.run(Command::TogglePreview);
    window.run_until_parked();
    assert!(window.debug_bounds("preview").is_none());

    // Space opens the large preview, and the arrow keys go on to the next file.
    window.select("c.rs");
    window.simulate_keystrokes("space");
    assert_eq!(window.read(|browser| browser.overlay), Overlay::Preview);
    window.simulate_keystrokes("left");
    window.wait("the Markdown file", |browser| {
        matches!(browser.preview.content(), Content::Markdown(text) if text == "text of b.md")
    });
    window.simulate_keystrokes("space");
    assert_eq!(window.read(|browser| browser.overlay), Overlay::None);
}

#[gpui::test]
fn search_finds_names_and_contents_and_remembers(cx: &mut TestAppContext) {
    let mut window = open(cx, &["deep/annual report.txt", "deep/other.txt", "top.txt"]);
    window.simulate_keystrokes("ctrl-p");
    assert_eq!(window.read(|browser| browser.overlay), Overlay::Search);
    window.simulate_input("anrep");
    let names = |browser: &Browser| -> Vec<String> {
        let results = browser.finder.results.iter();
        results
            .map(|result| result.found.entry.name.to_string_lossy().into_owned())
            .collect()
    };
    window.wait("the fuzzy match", |browser| {
        // Until the first scan is complete, nothing may be found yet.
        !browser.finder.running && names(browser) == ["annual report.txt"]
    });
    window.run_until_parked();
    let row = window.debug_bounds("result-0").unwrap();
    assert!(
        row.size.height > px(20.) && row.size.width > px(200.),
        "{row:?}"
    );
    // Goes to the folder and selects the file.
    window.simulate_keystrokes("ctrl-enter");
    assert_eq!(window.read(|browser| browser.overlay), Overlay::None);
    window.wait("the selected file", |browser| {
        browser.tab().selected_name() == Some("annual report.txt".into())
    });

    window.simulate_keystrokes("ctrl-p ctrl-a");
    window.simulate_input("content:\"text of top\"");
    window.wait("the text inside a file", |browser| {
        !browser.finder.running && names(browser) == ["top.txt"]
    });
    let line = window.read(|browser| browser.finder.results[0].line.clone());
    assert_eq!(line.unwrap().text, "text of top.txt");
    let bounds = window.debug_bounds("save-search").unwrap();
    window.simulate_click(bounds.center(), Modifiers::none());
    let saved = window.read(|browser| browser.settings.saved_searches.clone());
    assert_eq!(saved.len(), 1);
    assert_eq!(saved[0].text, "content:\"text of top\"");
}

#[gpui::test]
fn the_toolbar_follows_the_settings_and_the_selection(cx: &mut TestAppContext) {
    let mut window = open(cx, &["a.txt"]);
    assert!(window.debug_bounds("smart-item.open-with").is_none());
    window.select("a.txt");
    assert!(window.debug_bounds("smart-item.open-with").is_some());

    window.simulate_keystrokes("ctrl-,");
    assert_eq!(window.read(|browser| browser.overlay), Overlay::Settings);
    window.run_until_parked();
    assert!(window.debug_bounds("tool-0").is_none(), "on another page");
    let page = window.debug_bounds("topic-Toolbar").unwrap();
    window.simulate_click(page.center(), Modifiers::none());
    window.run_until_parked();
    assert!(window.debug_bounds("tool-0").is_some());
    // The search finds single settings on all pages.
    let browser = window.browser.clone();
    window.update(|window, cx| {
        let search = browser.read(cx).page.search.clone();
        search.update(cx, |search, cx| search.focus(window, cx));
    });
    window.simulate_input("drag arrange");
    window.run_until_parked();
    // The first entry goes to the third place.
    let before = window.read(|browser| browser.settings.toolbar.clone());
    let from = window.debug_bounds("tool-0").unwrap().center();
    let to = window.debug_bounds("tool-3").unwrap().center();
    window.simulate_mouse_down(from, MouseButton::Left, Modifiers::none());
    window.simulate_mouse_move(
        from + point(px(9.), px(3.)),
        MouseButton::Left,
        Modifiers::none(),
    );
    window.simulate_mouse_move(to, MouseButton::Left, Modifiers::none());
    window.run_until_parked();
    window.simulate_mouse_up(to, MouseButton::Left, Modifiers::none());
    window.run_until_parked();
    let after = window.read(|browser| browser.settings.toolbar.clone());
    assert_eq!(after[2], before[0]);
    assert_eq!(after.len(), before.len());
    // A click chooses a button, and the arrow keys move it.
    let chosen = window.debug_bounds("tool-2").unwrap().center();
    window.simulate_click(chosen, Modifiers::none());
    window.simulate_keystrokes("left left");
    let moved = window.read(|browser| browser.settings.toolbar.clone());
    assert_eq!(moved, before);
    // The switches below take a button away, and add it at the end.
    let browser = window.browser.clone();
    window.update(|window, cx| {
        let search = browser.read(cx).page.search.clone();
        search.update(cx, |search, cx| search.set_value("cut", window, cx));
    });
    window.run_until_parked();
    assert!(window.debug_bounds("switch-edit.copy").is_none());
    for shown in [false, true] {
        let switch = window.debug_bounds("switch-edit.cut").unwrap().center();
        window.simulate_click(switch, Modifiers::none());
        window.run_until_parked();
        let toolbar = window.read(|browser| browser.settings.toolbar.clone());
        assert_eq!(toolbar.iter().any(|id| id == "edit.cut"), shown);
        assert_eq!(toolbar.last().unwrap() == "edit.cut", shown);
    }
    window.simulate_keystrokes("escape");
    assert_eq!(window.read(|browser| browser.overlay), Overlay::None);

    let browser = window.browser.clone();
    window.update(|_, cx| browser.update(cx, |browser, _| browser.settings.single_row = true));
    window.run(Command::ToggleDensity);
    assert!(window.debug_bounds("toolbar").is_none());
}

#[gpui::test]
fn buttons_come_with_their_purpose_and_are_faint_without_one(cx: &mut TestAppContext) {
    let mut window = open(cx, &["a.zip", "b.txt", "c.txt", "sun.png", "box/"]);
    let enabled = |window: &mut Fixture, command| window.read(|b| b.is_enabled(command));
    let comes = |window: &mut Fixture, command| window.read(|b| b.fitting().contains(&command));

    // Nothing is selected, and nothing was done yet.
    for command in [
        Command::Cut,
        Command::Undo,
        Command::ExtractHere,
        Command::ConvertImages,
        Command::EjectDrive,
        Command::KeepOnDevice,
        Command::ShowChanges,
        Command::RestoreFromBin,
    ] {
        assert!(!enabled(&mut window, command), "{command:?}");
        assert!(!comes(&mut window, command), "{command:?}");
    }
    for command in [Command::Paste, Command::NewItem, Command::MeasureSpace] {
        assert!(enabled(&mut window, command), "{command:?}");
    }

    for (name, fits, not) in [
        ("a.zip", Command::ExtractHere, Command::ConvertImages),
        ("sun.png", Command::ConvertImages, Command::ExtractHere),
        ("box", Command::OpenInNewTab, Command::OpenWith),
        ("b.txt", Command::OpenWith, Command::OpenInNewTab),
    ] {
        window.select(name);
        assert!(comes(&mut window, fits), "{name}: {fits:?}");
        assert!(!enabled(&mut window, not), "{name}: {not:?}");
        // On the screen, too. The rest of the toolbar stays where it is.
        let selector: &'static str = format!("smart-{}", fits.id()).leak();
        assert!(window.debug_bounds(selector).is_some(), "{name}");
    }
    window.select_too("c.txt");
    assert!(comes(&mut window, Command::CompareFiles));
    assert!(!enabled(&mut window, Command::OpenWith));

    // A button that the user has put there stays, and does not come a second time.
    let browser = window.browser.clone();
    window.update(|_, cx| {
        browser.update(cx, |browser, cx| {
            let eject = Command::EjectDrive.id().to_owned();
            browser.settings.toolbar.push(eject);
            cx.notify();
        });
    });
    window.run_until_parked();
    assert!(window.debug_bounds("icon-drive.eject").is_some());

    // The folder of the test plays a USB drive.
    let root = window.root.clone();
    let drive = |external| Drive {
        target: None,
        root: root.clone(),
        kind: DriveKind::Local,
        label: "Stick".into(),
        space: None,
        external,
    };
    for external in [false, true] {
        let drive = drive(external);
        window.update(|_, cx| {
            browser.update(cx, |browser, _| {
                browser.drives = vec![drive];
                let eject = Command::EjectDrive.id();
                browser.settings.toolbar.retain(|id| id != eject);
            });
        });
        // Windows does not say of every disk that it can be ejected, so the button works for all.
        assert!(enabled(&mut window, Command::EjectDrive));
        assert_eq!(comes(&mut window, Command::EjectDrive), external);
    }
}

#[gpui::test]
fn the_new_button_lists_what_can_be_made(cx: &mut TestAppContext) {
    let mut window = open(cx, &["a.txt"]);
    let button = window
        .read(|browser| browser.menu_places.borrow().get(&Command::NewItem).copied())
        .expect("the button is drawn");
    window.simulate_click(button.center(), Modifiers::none());
    window.run_until_parked();
    assert_eq!(window.read(|browser| browser.overlay), Overlay::Menu);
    let folder = window.debug_bounds("menu-Folder").unwrap();
    assert!(folder.top() > button.bottom() && folder.left() < button.right());
    // Nothing else of the right-click menu is in it.
    assert!(window.debug_bounds("menu-Properties").is_none());
    window.simulate_click(folder.center(), Modifiers::none());
    window.run_until_parked();
    assert_eq!(window.read(|browser| browser.overlay), Overlay::Name);
    window.simulate_input("Letters");
    window.simulate_keystrokes("enter");
    let made = window.root.join("from/Letters");
    window.wait_for_file(&made, true);
    // At home there is no folder in which something could be made.
    window.run(Command::GoHome);
    window.run(Command::NewItem);
    assert_eq!(window.read(|browser| browser.overlay), Overlay::None);
}

#[gpui::test]
fn one_button_has_all_views_and_one_the_order(cx: &mut TestAppContext) {
    use apilage_core::settings::{SortKey, ViewMode};
    let mut window = open(cx, &["a.txt", "b.txt", "c.txt"]);
    let click = |window: &mut Fixture, menu: Command, line: &str| {
        let button = window
            .read(|browser| browser.menu_places.borrow().get(&menu).copied())
            .expect("the button is drawn");
        window.simulate_click(button.center(), Modifiers::none());
        window.run_until_parked();
        assert_eq!(window.read(|browser| browser.overlay), Overlay::Menu);
        window.click(&format!("menu-{line}"));
        assert_eq!(window.read(|browser| browser.overlay), Overlay::None);
    };
    let views = [
        ("Extra large icons", ViewMode::ExtraLarge),
        ("Large icons", ViewMode::Large),
        ("Medium icons", ViewMode::Grid),
        ("Small icons", ViewMode::Small),
        ("List", ViewMode::List),
        ("Details", ViewMode::Details),
        ("Tiles", ViewMode::Tiles),
        ("Content", ViewMode::Content),
        ("Gallery", ViewMode::Gallery),
        ("Columns", ViewMode::Columns),
    ];
    let mut heights = Vec::new();
    for (line, mode) in views {
        click(&mut window, Command::ViewMenu, line);
        assert_eq!(window.read(|browser| browser.tab().view.mode), mode);
        let (a, b) = (window.bounds("a.txt"), window.bounds("b.txt"));
        assert!(a.right() <= b.left() || a.bottom() <= b.top(), "{line}");
        heights.push(a.size.height);
        // The dot is beside this view, and only there.
        window.run(Command::ViewMenu);
        for (other, _) in views {
            let dot = window.debug_bounds(format!("on-{other}").leak());
            assert_eq!(dot.is_some(), other == line, "{line}: {other}");
        }
        window.simulate_keystrokes("escape");
        window.run_until_parked();
    }
    assert!(heights[0] > heights[1] && heights[1] > heights[2] && heights[2] > heights[3]);

    let first =
        |window: &mut Fixture| window.read(|browser| browser.tab().entry(0).unwrap().name.clone());
    click(&mut window, Command::SortMenu, "Descending");
    assert_eq!(first(&mut window), "c.txt");
    click(&mut window, Command::SortMenu, "Ascending");
    assert_eq!(first(&mut window), "a.txt");
    click(&mut window, Command::SortMenu, "Size");
    assert_eq!(
        window.read(|browser| browser.tab().view.sort),
        SortKey::Size
    );
    // Home has its own look.
    window.run(Command::GoHome);
    window.run(Command::ViewMenu);
    assert_eq!(window.read(|browser| browser.overlay), Overlay::None);
}

#[gpui::test]
fn home_opens_folders_and_nothing_else(cx: &mut TestAppContext) {
    use crate::home::{home, is_home};
    let mut window = open(cx, &["a.txt"]);
    let known = vec![(apilage_fs::places::Known::Desktop, window.root.join("from"))];
    let browser = window.browser.clone();
    window.wait("the places", |browser| !browser.known.is_empty());
    window.update(|_, cx| browser.update(cx, |browser, _| browser.known = known));

    window.run(Command::GoHome);
    assert!(window.read(|browser| is_home(&browser.tab().path)));
    assert!(window.debug_bounds("home").is_some());
    assert!(window.read(|browser| browser.settings.recent.iter().all(|path| !is_home(path))));
    // It is not a folder, so nothing can be made there or sent there.
    for command in [Command::NewFolder, Command::Paste, Command::OpenTerminal] {
        window.run(command);
        assert_eq!(window.read(|browser| browser.overlay), Overlay::None);
        let message = window.read(|browser| browser.message.clone());
        assert_eq!(message.unwrap(), "Open a folder first.");
    }
    let file = window.root.join("from/a.txt");
    window.update(|window, cx| {
        browser.update(cx, |this, cx| {
            let sent = this.send(
                apilage_ops::Kind::Move,
                vec![file.clone()],
                home(),
                window,
                cx,
            );
            assert!(sent.is_none());
        });
    });
    assert!(file.exists());

    // By keyboard: the first tile is the first folder.
    window.simulate_keystrokes("down enter");
    window.simulate_event(KeyUpEvent {
        keystroke: Keystroke::parse("enter").unwrap(),
    });
    window.wait("the files", |browser| position(browser, "a.txt").is_some());
    window.run(Command::Back);
    assert!(window.read(|browser| is_home(&browser.tab().path)));
    // Above a drive is Home.
    window.run(Command::Forward);
    for _ in 0..20 {
        window.run(Command::Up);
    }
    assert!(window.read(|browser| is_home(&browser.tab().path)));
}

#[gpui::test]
fn this_pc_is_above_recent_and_the_mark_stays_on_its_line(cx: &mut TestAppContext) {
    let mut window = open(cx, &["inner/", "other/"]);
    window.wait("the places", |browser| !browser.known.is_empty());
    let (from, to) = (window.root.join("from"), window.root.join("to"));
    let recent = vec![from.join("inner"), from.join("other"), to.clone()];
    let browser = window.browser.clone();
    window.update(|window, cx| {
        browser.update(cx, |browser, cx| {
            browser.known = vec![(apilage_fs::places::Known::Desktop, from.clone())];
            // The first branch of This PC, so that a test never opens a real one.
            browser.accounts = vec![apilage_fs::places::CloudAccount {
                name: "Cloud".into(),
                folder: from.clone(),
            }];
            browser.settings.favorites = vec![to];
            browser.settings.recent = recent;
            browser.tree_focus.focus(window, cx);
            cx.notify();
        });
    });
    window.run_until_parked();
    let mut last = px(0.);
    for name in [
        "-Home",
        "Your folders-from",
        "Favorites-to",
        "This PC-Cloud",
        "Recent-inner",
        "Recent-other",
        "Recent-to",
    ] {
        let line = window.debug_bounds(format!("place-{name}").leak());
        let line = line.unwrap_or_else(|| panic!("{name} is not shown"));
        assert!(line.top() >= last, "{name}");
        last = line.bottom();
    }

    // A recent folder is marked. Then a branch above it opens.
    window.simulate_keystrokes("end up");
    let cloud = window.debug_bounds("place-This PC-Cloud").unwrap();
    let arrow = point(cloud.left() + px(13.), cloud.center().y);
    window.simulate_click(arrow, Modifiers::none());
    window.wait("the open branch", |browser| {
        browser.tree_rows().iter().any(|row| row.label == "inner")
    });
    let tree = window.debug_bounds("place-This PC-other").unwrap();
    let below = window.debug_bounds("place-Recent-inner").unwrap();
    assert!(tree.bottom() <= below.top(), "{tree:?} {below:?}");
    window.simulate_keystrokes("enter");
    let other = window.root.join("from/other");
    assert_eq!(window.read(|browser| browser.tab().path.clone()), other);
    // It is the newest one now, and the mark went up with it. It also stays when drives go.
    window.update(|window, cx| {
        browser.update(cx, |browser, cx| {
            assert!(!browser.drives.is_empty());
            browser.drives.clear();
            browser.tree_focus.focus(window, cx);
            cx.notify();
        });
    });
    window.simulate_keystrokes("down enter");
    let inner = window.root.join("from/inner");
    assert_eq!(window.read(|browser| browser.tab().path.clone()), inner);
}

#[gpui::test]
fn an_empty_folder_offers_what_to_do(cx: &mut TestAppContext) {
    let mut window = open(cx, &["a.txt"]);
    window.run(Command::SwitchPane);
    window.wait("the empty folder", |browser| {
        browser.tab().state == LoadState::Ready
    });
    // The toolbar shows only the symbol, so this is the wide button.
    let to = window.root.join("to");
    window.update(|window, _| window.refresh());
    let shown: Vec<_> = window
        .debug_bounds("empty-new.folder")
        .into_iter()
        .collect();
    window.simulate_click(shown[0].center(), Modifiers::none());
    window.run_until_parked();
    assert_eq!(window.read(|browser| browser.overlay), Overlay::Name);
    assert_eq!(window.read(|browser| browser.tab().path.clone()), to);
}

#[gpui::test]
fn the_keyboard_stays_inside_the_settings(cx: &mut TestAppContext) {
    let mut window = open(cx, &["a.txt"]);
    window.simulate_keystrokes("ctrl-,");
    let browser = window.browser.clone();
    for key in ["tab", "shift-tab"] {
        for step in 0..40 {
            window.simulate_keystrokes(key);
            let inside = window.update(|window, cx| {
                let focus = browser.read(cx).page.focus.clone();
                focus.contains_focused(window, cx)
            });
            assert!(inside, "{key} {step}");
        }
    }
    window.simulate_keystrokes("escape");
    assert_eq!(window.read(|browser| browser.overlay), Overlay::None);
}

#[gpui::test]
fn profiles_are_exported_and_imported_after_a_question(cx: &mut TestAppContext) {
    let mut window = open(cx, &["a.txt"]);
    window.run(Command::ThemeDark);
    window.run(Command::ToggleDensity);
    window.run(Command::ExportProfile);
    let file = window.root.join("from/APILAGEFile profile.toml");
    window.wait_for_file(&file, true);
    window.run(Command::ThemeLight);
    window.run(Command::ResetSettings);
    window.simulate_keystrokes("tab enter");
    window.simulate_event(KeyUpEvent {
        keystroke: Keystroke::parse("enter").unwrap(),
    });
    window.run_until_parked();
    let theme = window.read(|browser| browser.settings.theme);
    assert_eq!(theme, ThemeChoice::System);

    window.select("APILAGEFile profile.toml");
    window.run(Command::ImportProfile);
    window.wait("the question", |browser| {
        browser.overlay == Overlay::Confirm
    });
    let theme = window.read(|browser| browser.settings.theme);
    assert_eq!(
        theme,
        ThemeChoice::System,
        "nothing changes before the answer"
    );
    let browser = window.browser.clone();
    window.update(|window, cx| {
        browser.update(cx, |browser, cx| browser.reply(Reply::Yes, window, cx));
    });
    window.read(|browser| {
        assert_eq!(browser.settings.theme, ThemeChoice::Dark);
        assert!(browser.settings.is_compact());
        // The folders of the user stay.
        assert_eq!(browser.settings.search_folders.len(), 1);
    });
}

impl Fixture<'_> {
    /// Types into the first field of an open form and sends it.
    pub fn fill(&mut self, texts: &[&str]) {
        assert_eq!(self.read(|browser| browser.overlay), Overlay::Form);
        let browser = self.browser.clone();
        for (index, text) in texts.iter().enumerate() {
            let text = (*text).to_owned();
            self.update(|window, cx| {
                let input = browser.read(cx).form.as_ref().unwrap().inputs().nth(index);
                let input = input.unwrap().clone();
                input.update(cx, |input, cx| input.set_value(text, window, cx));
            });
        }
        self.update(|window, cx| browser.update(cx, |this, cx| this.send_form(window, cx)));
    }

    pub fn go(&mut self, path: PathBuf) {
        let browser = self.browser.clone();
        self.update(|window, cx| {
            browser.update(cx, |browser, cx| browser.navigate(path, window, cx));
        });
    }

    pub fn wait_for_tasks(&mut self) -> String {
        self.wait("the end of the task", |browser| browser.tasks.is_empty());
        self.read(|browser| browser.message.clone().unwrap_or_default().to_string())
    }

    pub fn names(&mut self) -> Vec<String> {
        self.read(|browser| {
            let tab = browser.tab();
            (0..tab.shown.order.len())
                .map(|at| tab.entry(at).unwrap().name.to_string_lossy().into_owned())
                .collect()
        })
    }
}

#[gpui::test]
fn archives_are_made_browsed_changed_and_extracted(cx: &mut TestAppContext) {
    let mut window = open(cx, &["box/deep/a.txt", "box/ශ්‍රී.txt", "extra.txt"]);
    window.select("box");
    window.run(Command::Compress);
    // Different passwords are refused, and the form stays open.
    window.fill(&["pack", "one", "two"]);
    assert_eq!(window.read(|browser| browser.overlay), Overlay::Form);
    window.fill(&["pack", "", ""]);
    let message = window.wait_for_tasks();
    assert_eq!(message, "pack.zip: 2 files, checked.");
    window.wait("the new archive", |browser| {
        position(browser, "pack.zip").is_some()
    });

    // Opens like a folder, and so do the folders in it.
    let archive = window.root.join("from/pack.zip");
    window.go(archive.clone());
    window.wait("the archive", |browser| position(browser, "box").is_some());
    window.go(archive.join("box"));
    window.wait("the folder in it", |browser| {
        position(browser, "deep").is_some()
    });
    assert_eq!(window.names(), ["deep", "ශ්‍රී.txt"]);
    window.run(Command::NewFolder);
    assert_eq!(window.read(|browser| browser.overlay), Overlay::None);

    // Copying out of it extracts.
    window.select("deep");
    window.run(Command::CopyToOtherPane);
    let out = window.root.join("to/deep/a.txt");
    window.wait_for_file(&out, true);
    window.wait_for_tasks();
    assert_eq!(fs::read_to_string(out).unwrap(), "text of box/deep/a.txt");

    // So does copy and paste, also after leaving the archive.
    // This name is in no other pane, so the click finds the right one.
    window.go(archive.join("box/deep"));
    window.select("a.txt");
    window.run(Command::Copy);
    let message = window.read(|browser| browser.message.clone()).unwrap();
    assert_eq!(message, "Ready to paste in APILAGEFile: 1 item");
    window.go(window.root.join("to"));
    window.wait("the other folder", |browser| {
        browser.tab().archive.is_none() && position(browser, "deep").is_some()
    });
    window.run(Command::Paste);
    let message = window.wait_for_tasks();
    assert_eq!(message, "Extracted 1 file to \"a.txt\".");
    let copy = fs::read_to_string(window.root.join("to/a.txt")).unwrap();
    assert_eq!(copy, "text of box/deep/a.txt");
    window.go(archive.join("box"));
    window.wait("the folder in it again", |browser| {
        browser.tab().archive.is_some() && position(browser, "ශ්‍රී.txt").is_some()
    });

    // Deleting asks, and changes only the archive.
    window.select("ශ්‍රී.txt");
    window.run(Command::Delete);
    assert_eq!(window.read(|browser| browser.overlay), Overlay::Confirm);
    let browser = window.browser.clone();
    window.update(|window, cx| {
        browser.update(cx, |browser, cx| browser.reply(Reply::Yes, window, cx));
    });
    window.wait_for_tasks();
    window.wait("the shorter list", |browser| {
        position(browser, "ශ්‍රී.txt").is_none()
    });
    assert_eq!(window.names(), ["deep"]);
    assert!(window.root.join("from/box/ශ්‍රී.txt").exists());

    // The way back leads out of the archive.
    window.go(window.root.join("from"));
    window.wait("the folder", |browser| {
        position(browser, "extra.txt").is_some()
    });
    window.select("pack.zip");
    window.run(Command::ExtractHere);
    let message = window.wait_for_tasks();
    // The name "box" is taken, so nothing is mixed or replaced.
    assert_eq!(message, "Extracted 1 file to \"box (2)\".");
    assert!(window.root.join("from/box (2)/deep/a.txt").exists());
}

#[gpui::test]
fn protected_archives_ask_for_the_password(cx: &mut TestAppContext) {
    let mut window = open(cx, &["a.txt"]);
    window.select("a.txt");
    window.run(Command::Compress);
    let browser = window.browser.clone();
    window.update(|_, cx| browser.update(cx, |this, cx| this.change_field(1, 1, cx)));
    window.fill(&["safe", "secret", "secret"]);
    assert_eq!(window.wait_for_tasks(), "safe.7z: 1 file, checked.");
    window.go(window.root.join("from/safe.7z"));
    window.wait("the question", |browser| browser.overlay == Overlay::Form);
    window.fill(&["wrong"]);
    window.wait("another question", |browser| {
        browser.overlay == Overlay::Form
    });
    window.fill(&["secret"]);
    window.wait("the contents", |browser| {
        position(browser, "a.txt").is_some()
    });
}

/// The archive is read by the shell host, as in the real program.
#[gpui::test]
fn a_protected_rar_file_opens_after_a_wrong_password(cx: &mut TestAppContext) {
    let exe = std::env::current_exe().unwrap();
    let mut places = exe
        .ancestors()
        .map(|folder| folder.join("apilage-shell-host.exe"));
    apilage_archive::host::set_program(places.find(|path| path.is_file()).unwrap());
    let mut window = open(cx, &["a.txt"]);
    let data = include_bytes!("../../apilage-shell-host/tests/data/rar5_names_password.rar");
    let archive = window.root.join("from/safe.rar");
    fs::write(&archive, data).unwrap();
    window.go(archive);
    window.wait("the question", |browser| browser.overlay == Overlay::Form);
    window.fill(&["wrong"]);
    window.wait("another question", |browser| {
        browser.overlay == Overlay::Form
    });
    window.fill(&["password"]);
    window.wait("the contents", |browser| {
        position(browser, "hello.txt").is_some()
    });
    window.select("hello.txt");
    window.run(Command::CopyToOtherPane);
    let out = window.root.join("to/hello.txt");
    window.wait_for_file(&out, true);
    window.wait_for_tasks();
    let text = fs::read_to_string(out).unwrap();
    assert_eq!(text, "Hello, RAR 5.0 fixture world.\n");
}

#[gpui::test]
fn many_items_are_renamed_at_once_and_undone(cx: &mut TestAppContext) {
    let mut window = open(cx, &["IMG_1.txt", "IMG_2.txt", "other.md"]);
    window.select("IMG_1.txt");
    let second = window.bounds("IMG_2.txt").center();
    window.simulate_click(second, Modifiers::control());
    window.simulate_keystrokes("f2");
    // Both would get the same name.
    window.fill(&["Trip"]);
    assert_eq!(window.read(|browser| browser.overlay), Overlay::Form);
    window.fill(&["{name} {n:07}", "img_", "Trip "]);
    let renamed = window.root.join("from/Trip 2 08.txt");
    window.wait_for_file(&renamed, true);
    window.wait("the new names", |browser| {
        position(browser, "Trip 1 07.txt").is_some() && position(browser, "other.md").is_some()
    });
    window.run(Command::Undo);
    window.wait_for_file(&window.root.join("from/IMG_2.txt"), true);
    window.wait_for_file(&renamed, false);
}

impl Fixture<'_> {
    /// Clicks something that is drawn, by its selector.
    pub fn click(&mut self, selector: &str) {
        self.run_until_parked();
        let known: &'static str = selector.to_owned().leak();
        let bounds = self.debug_bounds(known);
        let bounds = bounds.unwrap_or_else(|| panic!("{selector} is not on the screen"));
        self.simulate_click(bounds.center(), Modifiers::none());
        self.run_until_parked();
    }

    pub fn select_too(&mut self, name: &str) {
        let place = self.bounds(name).center();
        self.simulate_click(place, Modifiers::control());
        self.run_until_parked();
    }

    fn wait_for_page(&mut self) {
        self.wait("the page", |browser| browser.overlay == Overlay::Page);
        self.run_until_parked();
    }
}

#[gpui::test]
fn checksums_are_shown_and_compared(cx: &mut TestAppContext) {
    let mut window = open(cx, &["one.txt"]);
    fs::write(window.root.join("from/one.txt"), "abc").unwrap();
    window.select("one.txt");
    window.run(Command::Checksums);
    let sum = "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad";
    window.fill(&[&sum.to_uppercase()]);
    window.wait_for_page();
    let lines = window.read(|browser| match &browser.results {
        Some(Page::Lines(page)) => page.lines.iter().map(|line| line.0.clone()).collect(),
        _ => Vec::new(),
    });
    assert_eq!(
        lines,
        [
            format!("{sum}  one.txt"),
            "This is the expected checksum.".to_owned()
        ]
    );
    window.click("button-Close");
    assert!(window.read(|browser| browser.results.is_none()));
}

#[gpui::test]
fn files_are_split_and_joined(cx: &mut TestAppContext) {
    let mut window = open(cx, &["big.bin"]);
    let content: Vec<u8> = (0..2_500_000_u32).map(|n| (n % 251) as u8).collect();
    let file = window.root.join("from/big.bin");
    fs::write(&file, &content).unwrap();
    window.select("big.bin");
    window.run(Command::SplitFile);
    window.fill(&["much"]);
    assert_eq!(window.read(|browser| browser.overlay), Overlay::Form);
    window.fill(&["1"]);
    assert_eq!(window.wait_for_tasks(), "Written and checked: 3 parts.");
    fs::remove_file(&file).unwrap();
    window.select("big.bin.001");
    window.run(Command::JoinParts);
    assert_eq!(window.wait_for_tasks(), "Joined as big.bin.");
    assert!(fs::read(&file).unwrap() == content);
}

#[gpui::test]
fn duplicates_are_found_and_one_always_stays(cx: &mut TestAppContext) {
    let mut window = open(cx, &["p/x.txt", "q/y.txt", "q/other.txt"]);
    for name in ["p/x.txt", "q/y.txt"] {
        fs::write(window.root.join("from").join(name), "the same").unwrap();
    }
    window.run(Command::FindDuplicates);
    let browser = window.browser.clone();
    window.update(|_, cx| browser.update(cx, |this, cx| this.change_field(0, 0, cx)));
    window.fill(&[]);
    window.wait_for_page();
    window.click("duplicate-1");
    // The other one cannot be chosen too.
    window.click("duplicate-2");
    window.click("button-Move 1 item (8 B) to the Recycle Bin");
    // Tests have no Recycle Bin, so nothing may disappear.
    window.wait("an answer", |browser| {
        let message = browser.message.as_deref().unwrap_or_default();
        !message.is_empty() && !message.starts_with("Deleting")
    });
    for name in ["p/x.txt", "q/y.txt"] {
        assert!(window.root.join("from").join(name).exists());
    }
}

#[gpui::test]
fn folders_are_compared_and_made_equal(cx: &mut TestAppContext) {
    let mut window = open(cx, &["new.txt", "deep/both.txt"]);
    let root = window.root.clone();
    fs::create_dir(root.join("to/deep")).unwrap();
    fs::copy(
        root.join("from/deep/both.txt"),
        root.join("to/deep/both.txt"),
    )
    .unwrap();
    fs::write(root.join("to/theirs.txt"), "theirs").unwrap();
    window.run(Command::CompareFolders);
    window.fill(&[]);
    window.wait_for_page();
    window.click("button-Start with 2 items");
    assert_eq!(window.read(|browser| browser.overlay), Overlay::Confirm);
    let browser = window.browser.clone();
    window.update(|window, cx| {
        browser.update(cx, |browser, cx| browser.reply(Reply::Yes, window, cx));
    });
    window.wait_for_file(&root.join("from/theirs.txt"), true);
    window.wait_for_page();
    assert_eq!(
        fs::read_to_string(root.join("to/new.txt")).unwrap(),
        "text of new.txt"
    );
    // The folders were compared again, and are equal now.
    window.read(|browser| match &browser.results {
        Some(Page::Compare(page)) => assert!(page.actions().is_empty()),
        _ => panic!("no comparison"),
    });
}

#[gpui::test]
fn two_files_are_compared(cx: &mut TestAppContext) {
    let mut window = open(cx, &["a.txt", "b.txt", "c.bin", "d.bin"]);
    let from = window.root.join("from");
    fs::write(from.join("a.txt"), "one\ntwo\nthree\n").unwrap();
    fs::write(from.join("b.txt"), "one\n2\nthree\n").unwrap();
    fs::write(from.join("c.bin"), [0, 1, 2, 3]).unwrap();
    fs::write(from.join("d.bin"), [0, 1, 9, 3]).unwrap();
    window.select("a.txt");
    window.select_too("b.txt");
    window.run(Command::CompareFiles);
    window.wait_for_page();
    window.read(|browser| match &browser.results {
        Some(Page::Diff(page)) => {
            let same: Vec<bool> = page.pairs.iter().map(|pair| pair.same).collect();
            assert_eq!(same, [true, false, true]);
        }
        _ => panic!("no comparison"),
    });
    window.click("button-Next difference");
    window.click("button-Close");
    window.select("c.bin");
    window.select_too("d.bin");
    window.run(Command::CompareFiles);
    assert_eq!(window.wait_for_tasks(), "The files differ from byte 3 on.");
}

#[gpui::test]
fn used_space_leads_to_folders_and_files(cx: &mut TestAppContext) {
    let mut window = open(cx, &["films/old/long.mp4", "small.txt"]);
    let film = window.root.join("from/films/old/long.mp4");
    fs::write(&film, vec![1; 4096]).unwrap();
    window.run(Command::MeasureSpace);
    // The page is there at once, and shows how far it is.
    assert_eq!(window.read(|browser| browser.overlay), Overlay::Page);
    window.wait_for_tasks();
    window.run_until_parked();
    window.click("button-films, 4.0 KB");
    window.click("button-old, 4.0 KB");
    window.click("button-long.mp4, 4.0 KB");
    window.wait("the folder of the file", |browser| {
        browser.tab().path.ends_with("films/old") && position(browser, "long.mp4").is_some()
    });
}

#[gpui::test]
fn rings_a_map_and_kinds_show_the_same_space(cx: &mut TestAppContext) {
    let mut window = open(cx, &["films/long.mp4", "notes.txt"]);
    let from = window.root.join("from");
    fs::write(from.join("films/long.mp4"), vec![1; 6144]).unwrap();
    fs::write(from.join("notes.txt"), vec![1; 2048]).unwrap();
    window.run(Command::MeasureSpace);
    window.wait_for_tasks();
    window.run_until_parked();
    // Twice, because the rings are pointed at only where they were drawn.
    window.update(|window, _| window.refresh());
    window.run_until_parked();
    // The folder is the first three quarters of the inner ring, so it is on the right.
    let rings = window.debug_bounds("rings").unwrap();
    let radius = rings.size.width.min(rings.size.height) / 2.;
    let mut place = rings.center();
    place.x += radius * 0.47;
    window.simulate_click(place, Modifiers::none());
    window.run_until_parked();
    assert!(window.debug_bounds("button-long.mp4, 6.0 KB").is_some());
    assert!(window.debug_bounds("button-notes.txt, 2.0 KB").is_none());
    window.click("button-Up");
    window.click("button-Documents");
    assert!(window.debug_bounds("button-notes.txt, 2.0 KB").is_some());
    assert!(window.debug_bounds("button-films, 6.0 KB").is_none());
    window.click("button-In this folder");
    window.click("button-Map");
    window.click("button-films, 6.0 KB");
    assert!(window.debug_bounds("button-long.mp4, 6.0 KB").is_some());
    // Closing the page ends everything that it does.
    window.click("button-Close");
    assert_eq!(window.read(|browser| browser.overlay), Overlay::None);
}

#[gpui::test]
fn quick_setup_changes_the_settings_and_comes_back_when_asked(cx: &mut TestAppContext) {
    let mut window = open(cx, &["one.txt"]);
    assert!(
        !Settings::default().quick_setup_done,
        "it is there on the first day"
    );
    window.run(Command::QuickSetup);
    window.run_until_parked();
    assert!(window.debug_bounds("quick-setup").is_some());
    window.click("button-Dark");
    assert_eq!(
        window.read(|browser| browser.settings.theme),
        ThemeChoice::Dark
    );
    window.click("button-Done");
    assert!(window.debug_bounds("quick-setup").is_none());
    assert!(window.read(|browser| browser.settings.quick_setup_done));
    // It works in a folder as well, and leads to the page where it is.
    window.run(Command::Back);
    window.run(Command::QuickSetup);
    window.run_until_parked();
    assert!(window.debug_bounds("quick-setup").is_some());
    window.click("button-Close quick setup");
    assert!(window.debug_bounds("quick-setup").is_none());
}

#[gpui::test]
fn about_shows_the_version_and_leads_on(cx: &mut TestAppContext) {
    let mut window = open(cx, &["one.txt"]);
    window.run(Command::About);
    window.click("button-Copy the version");
    let text = window.read_from_clipboard().and_then(|item| item.text());
    let version = format!("APILAGEFile {}", env!("CARGO_PKG_VERSION"));
    assert!(text.unwrap().starts_with(&version));
    window.click("button-Quick setup");
    assert_eq!(window.read(|browser| browser.overlay), Overlay::None);
    window.run_until_parked();
    assert!(window.debug_bounds("quick-setup").is_some());
}

#[gpui::test]
fn closing_the_page_stops_the_measuring(cx: &mut TestAppContext) {
    let mut window = open(cx, &["films/long.mp4"]);
    window.run(Command::MeasureSpace);
    let work = window.read(|browser| browser.tasks[0].control.clone());
    window.click("button-Close");
    assert!(work.is_cancelled());
    window.wait_for_tasks();
    assert!(window.read(|browser| browser.results.is_none()));
}

#[gpui::test]
fn pictures_are_changed_into_new_files(cx: &mut TestAppContext) {
    let mut window = open(cx, &["sun.png"]);
    let from = window.root.join("from");
    image::RgbImage::new(40, 20)
        .save(from.join("sun.png"))
        .unwrap();
    window.select("sun.png");
    window.run(Command::ConvertImages);
    window.fill(&["", "90"]);
    // Nothing was chosen.
    assert_eq!(window.read(|browser| browser.overlay), Overlay::Form);
    let browser = window.browser.clone();
    window.update(|_, cx| browser.update(cx, |this, cx| this.change_field(0, 1, cx)));
    window.fill(&["10", "90"]);
    assert_eq!(window.wait_for_tasks(), "Wrote 1 item.");
    let made = image::open(from.join("sun.jpg")).unwrap();
    assert_eq!((made.width(), made.height()), (10, 5));
    assert!(from.join("sun.png").exists());
}

#[gpui::test]
fn a_folder_is_locked_and_unlocked_with_the_recovery_key(cx: &mut TestAppContext) {
    let mut window = open(cx, &["diary/monday.txt", "other.txt"]);
    window.select("diary");
    window.run(Command::Lock);
    window.fill(&["too short", "too short"]);
    assert_eq!(window.read(|browser| browser.overlay), Overlay::Form);
    window.fill(&["rain on the roof", "rain on the roof"]);
    window.wait_for_page();
    let folder = window.root.join("from/diary");
    // Nothing is deleted before the user has seen the key and agreed.
    assert!(folder.join("monday.txt").exists());
    let key = window.read(|browser| match &browser.results {
        Some(Page::Recovery(page)) => page.key_for_test(),
        _ => panic!("no recovery key"),
    });
    assert!(window.debug_bounds("recovery-key").is_some());
    window.click("button-I saved the key. Delete 1 file");
    window.wait_for_file(&folder, false);
    assert_eq!(window.wait_for_tasks(), "Deleted 1 file.");

    window.select("diary.apilagelock");
    window.run(Command::Open);
    window.fill(&["wrong password"]);
    window.wait("another question", |browser| {
        browser.overlay == Overlay::Form
    });
    window.fill(&[&key.to_lowercase()]);
    window.wait_for_file(&folder.join("monday.txt"), true);
    assert_eq!(window.wait_for_tasks(), "Unlocked as diary.");
    assert_eq!(
        fs::read_to_string(folder.join("monday.txt")).unwrap(),
        "text of diary/monday.txt"
    );
}

#[gpui::test]
fn nothing_takes_the_place_of_a_recovery_key(cx: &mut TestAppContext) {
    let mut window = open(cx, &["diary/monday.txt", "other.txt"]);
    window.select("diary");
    window.run(Command::Lock);
    window.fill(&["rain on the roof", "rain on the roof"]);
    window.wait_for_page();
    // As if a search for duplicates had ended now.
    let browser = window.browser.clone();
    window.update(|window, cx| {
        browser.update(cx, |this, cx| this.open_page(Page::Workspaces, window, cx));
    });
    window.run_until_parked();
    assert!(window.debug_bounds("recovery-key").is_some());
    // Something else opens above it, which only a task can do, and is closed again.
    window.update(|window, cx| {
        browser.update(cx, |this, cx| this.run(Command::About, window, cx));
    });
    window.run_until_parked();
    assert_eq!(window.read(|browser| browser.overlay), Overlay::About);
    window.simulate_keystrokes("escape");
    window.run_until_parked();
    assert!(window.debug_bounds("recovery-key").is_some());
    window.click("button-Keep the originals");
    window.click("button-I saved the key");
    let open = |browser: &Browser| matches!(browser.results, Some(Page::Workspaces));
    assert!(window.read(open));
    assert_eq!(window.read(|browser| browser.overlay), Overlay::Page);
    window.simulate_keystrokes("escape");
    assert!(window.read(|browser| browser.results.is_none()));
    assert_eq!(window.read(|browser| browser.overlay), Overlay::None);
}

#[gpui::test]
fn a_recovery_key_is_closed_only_after_a_question(cx: &mut TestAppContext) {
    let mut window = open(cx, &["diary/monday.txt"]);
    window.select("diary");
    window.run(Command::Lock);
    window.fill(&["rain on the roof", "rain on the roof"]);
    window.wait_for_page();
    let browser = window.browser.clone();
    let overlay = |window: &mut Fixture| window.read(|browser| browser.overlay);
    // Escape, both buttons and the window itself ask. Everything but "yes" shows the key again.
    for way in ["escape", "Close", "Keep the originals", "window"] {
        for no in ["escape", "Cancel"] {
            match way {
                "escape" => window.simulate_keystrokes("escape"),
                "window" => {
                    let closes = window
                        .update(|window, cx| browser.update(cx, |this, cx| this.quit(window, cx)));
                    assert!(!closes);
                }
                button => window.click(&format!("button-{button}")),
            }
            window.run_until_parked();
            assert_eq!(overlay(&mut window), Overlay::Confirm, "{way}");
            match no {
                "escape" => window.simulate_keystrokes("escape"),
                button => window.click(&format!("button-{button}")),
            }
            window.run_until_parked();
            assert_eq!(overlay(&mut window), Overlay::Page, "{way}");
            assert!(window.debug_bounds("recovery-key").is_some());
        }
    }
    window.simulate_keystrokes("escape");
    window.click("button-I saved the key");
    assert!(window.read(|browser| browser.results.is_none()));
    assert_eq!(overlay(&mut window), Overlay::None);
    // Nothing was deleted.
    assert!(window.root.join("from/diary/monday.txt").exists());
}

#[gpui::test]
fn an_undo_that_fails_says_so_and_can_be_repeated(cx: &mut TestAppContext) {
    use std::os::windows::fs::OpenOptionsExt;
    let mut window = open(cx, &["a.txt"]);
    let (from, to) = (window.root.join("from/a.txt"), window.root.join("to/a.txt"));
    window.select("a.txt");
    window.run(Command::MoveToOtherPane);
    window.wait_for_file(&to, true);
    window.wait("the summary", |browser| {
        browser.message.as_deref() == Some("Moved 1 item.")
    });
    let busy = fs::File::options().read(true).share_mode(1).open(&to);
    window.run(Command::Undo);
    window.wait("the problem", |browser| {
        let message = browser.message.as_deref().unwrap_or_default();
        message.starts_with("Not undone") && message.ends_with("Undo again to try the rest.")
    });
    assert!(to.exists() && !from.exists());
    drop(busy);
    window.run(Command::Undo);
    window.wait_for_file(&from, true);
    window.wait("the end", |browser| {
        browser.message.as_deref() == Some("Undone.")
    });
}

#[gpui::test]
fn a_locked_file_is_looked_into_without_writing_anything(cx: &mut TestAppContext) {
    let mut window = open(cx, &["diary/monday.txt", "diary/sun.png", "other.txt"]);
    let from = window.root.join("from");
    image::RgbImage::new(40, 20)
        .save(from.join("diary/sun.png"))
        .unwrap();
    window.select("diary");
    window.run(Command::Lock);
    window.fill(&["rain on the roof", "rain on the roof"]);
    window.wait_for_page();
    window.click("button-Keep the originals");
    window.click("button-I saved the key");
    let count = || fs::read_dir(&from).unwrap().count();
    let before = count();

    window.select("diary.apilagelock");
    window.run(Command::LookInside);
    window.fill(&["wrong password"]);
    window.wait("another question", |browser| {
        browser.overlay == Overlay::Form
    });
    window.fill(&["rain on the roof"]);
    window.wait_for_page();
    let place = |window: &mut Fixture, name: &str| {
        window.read(|browser| match &browser.results {
            Some(Page::Inside(page)) => {
                let mut items = page.opened.items.iter();
                items.position(|item| item.path.ends_with(name)).unwrap()
            }
            _ => panic!("not inside"),
        })
    };
    let shown = |browser: &Browser, picture: bool| match &browser.results {
        Some(Page::Inside(page)) => match &page.content {
            Content::Text(lines) => !picture && lines[0] == "text of diary/monday.txt",
            Content::Picture { size, .. } => picture && *size == Some((40, 20)),
            _ => false,
        },
        _ => false,
    };
    let text = place(&mut window, "monday.txt");
    window.click(&format!("inside-{text}"));
    window.wait("the text", |browser| shown(browser, false));
    assert!(window.debug_bounds("inside-text").is_some());
    let sun = place(&mut window, "sun.png");
    window.click(&format!("inside-{sun}"));
    window.wait("the picture", |browser| shown(browser, true));
    assert!(window.debug_bounds("inside-picture").is_some());
    assert_eq!(count(), before);

    window.click("button-Take out a copy");
    window.wait_for_file(&from.join("sun.png"), true);
    assert_eq!(
        window.wait_for_tasks(),
        "Took out sun.png. This copy is not locked."
    );
    assert_eq!(count(), before + 1);
    // Closing forgets the key and the contents.
    window.simulate_keystrokes("escape");
    assert!(window.read(|browser| browser.results.is_none()));
}

#[gpui::test]
fn shredding_asks_first(cx: &mut TestAppContext) {
    let mut window = open(cx, &["old/a.txt", "old/b.txt", "stay.txt"]);
    window.select("old");
    window.run(Command::Shred);
    window.wait("the question", |browser| {
        browser.overlay == Overlay::Confirm
    });
    let old = window.root.join("from/old");
    assert!(old.join("a.txt").exists());
    let browser = window.browser.clone();
    window.update(|window, cx| {
        browser.update(cx, |browser, cx| browser.reply(Reply::Yes, window, cx));
    });
    window.wait_for_file(&old, false);
    assert_eq!(window.wait_for_tasks(), "Deleted 2 files.");
    assert!(window.root.join("from/stay.txt").exists());
}

#[gpui::test]
fn marks_are_set_shown_and_follow_renamed_items(cx: &mut TestAppContext) {
    let mut window = open(cx, &["plan.txt", "photo.txt", "none.txt"]);
    window.select("plan.txt");
    window.select_too("photo.txt");
    window.run(Command::EditMarks);
    let browser = window.browser.clone();
    window.update(|_, cx| browser.update(cx, |this, cx| this.change_field(1, 5, cx)));
    window.fill(&["Work, urgent", "for Monday"]);
    window.select("plan.txt");
    window.run(Command::EditMarks);
    window.update(|_, cx| browser.update(cx, |this, cx| this.change_field(2, 4, cx)));
    window.fill(&["Work"]);
    let from = window.root.join("from");
    let mark = |window: &mut Fixture, name: &str| {
        let path = from.join(name);
        window.read(|browser| browser.marks.get(&path).cloned().unwrap_or_default())
    };
    let plan = mark(&mut window, "plan.txt");
    assert_eq!((plan.tags.len(), plan.stars), (1, 4));
    assert_eq!(plan.comment, "for Monday");
    assert_eq!(mark(&mut window, "photo.txt").tags, ["Work", "urgent"]);

    window.select("plan.txt");
    window.run(Command::Rename);
    window.wait("the name field in the list", |browser| {
        browser.naming.is_some()
    });
    window.simulate_input("done");
    window.simulate_keystrokes("enter");
    window.wait_for_file(&from.join("done.txt"), true);
    window.wait("the moved mark", |browser| browser.naming.is_none());
    assert_eq!(mark(&mut window, "done.txt").stars, 4);
    assert!(mark(&mut window, "plan.txt").is_empty());

    window.run(Command::ShowMarked);
    window.wait_for_page();
    window.click("button-urgent (1)");
    window.click("marked-0");
    window.wait("the selected photo", |browser| {
        let tab = browser.tab();
        tab.marked_entries().any(|entry| entry.name == "photo.txt")
    });
    // The file on the disk has the same.
    let store = window.root.join("marks.toml");
    let saved = apilage_core::marks::Marks::load(&store).unwrap();
    let saved = saved.get(&from.join("done.txt")).cloned().unwrap();
    assert_eq!(saved.stars, 4);

    // Moved by another program: found again by its number.
    let moved = from.join("elsewhere");
    fs::create_dir(&moved).unwrap();
    fs::rename(from.join("done.txt"), moved.join("new.txt")).unwrap();
    window.run(Command::ShowMarked);
    let moved = moved.join("new.txt");
    window.wait("the new place", |browser| {
        browser.marks.get(&moved).is_some()
    });
}

#[gpui::test]
fn a_search_before_the_index_is_ready_is_repeated(cx: &mut TestAppContext) {
    let mut window = open(cx, &["early bird.txt"]);
    let browser = window.browser.clone();
    window.wait("the service", |browser| browser.finder.service.is_some());
    window.update(|_, cx| browser.update(cx, |this, _| this.finder.service = None));
    window.simulate_keystrokes("ctrl-p");
    window.simulate_input("early");
    window.wait("the empty answer", |browser| !browser.finder.running);
    assert!(window.read(|browser| browser.finder.results.is_empty()));
    window.update(|_, cx| browser.update(cx, |this, cx| this.start_index(cx)));
    window.wait("the late answer", |browser| {
        browser.finder.results.len() == 1
    });
}

fn say_yes(window: &mut Fixture) {
    let browser = window.browser.clone();
    window.update(|window, cx| {
        browser.update(cx, |browser, cx| browser.reply(Reply::Yes, window, cx));
    });
}

#[gpui::test]
fn git_runs_only_after_a_question_and_commits(cx: &mut TestAppContext) {
    if !apilage_ops::git::is_installed() {
        eprintln!("Git is not installed, so nothing was tested");
        return;
    }
    let mut window = open(cx, &["code/a.txt", "code/b.txt"]);
    let root = window.root.join("from/code");
    assert!(window.read(|browser| browser.git.is_empty()));
    for line in [
        "init --quiet --initial-branch=work",
        "config user.name Test",
        "config user.email test@example.invalid",
        "config commit.gpgsign false",
    ] {
        let mut git = std::process::Command::new("git");
        let done = git.args(line.split(' ')).current_dir(&root).status();
        assert!(done.unwrap().success());
    }
    window.wait("the drives", |browser| !browser.drives.is_empty());
    window.go(root.clone());
    window.wait("the branch", |browser| browser.git.contains_key(&root));
    assert_eq!(
        window.read(|browser| browser.git_letter(&root, "a.txt")),
        None
    );
    window.run(Command::ShowChanges);
    assert_eq!(window.read(|browser| browser.overlay), Overlay::Confirm);
    say_yes(&mut window);
    window.wait_for_page();
    window.wait("the letters", |browser| {
        browser.git_letter(&root, "A.txt") == Some('?')
    });
    window.click("change-0");
    window.wait_for_tasks();
    window.click("button-Commit 1 item...");
    window.fill(&["Adds a"]);
    window.wait("one letter less", |browser| {
        browser.git_letter(&root, "a.txt").is_none()
            && browser.git_letter(&root, "b.txt") == Some('?')
    });
}

#[gpui::test]
fn hidden_data_is_shown_and_removed(cx: &mut TestAppContext) {
    let mut window = open(cx, &["loaded.txt"]);
    let file = window.root.join("from/loaded.txt");
    let stream = window.root.join("from/loaded.txt:Zone.Identifier");
    fs::write(&stream, "[ZoneTransfer]").unwrap();
    window.select("loaded.txt");
    window.run(Command::ShowHiddenData);
    window.wait_for_page();
    window.click("button-Remove Zone.Identifier");
    say_yes(&mut window);
    window.wait_for_page();
    assert!(!stream.exists() && file.exists());
    assert!(window.debug_bounds("rule-0").is_some());
}

#[gpui::test]
fn photo_details_are_edited(cx: &mut TestAppContext) {
    let mut window = open(cx, &["sun.jpg"]);
    let file = window.root.join("from/sun.jpg");
    image::RgbImage::new(8, 8).save(&file).unwrap();
    window.select("sun.jpg");
    window.run(Command::EditDetails);
    window.wait("the form", |browser| browser.overlay == Overlay::Form);
    window.fill(&["Sunset", "", "", "yesterday"]);
    assert!(window.wait_for_tasks().contains("another form"));
    window.run(Command::EditDetails);
    window.wait("the form", |browser| browser.overlay == Overlay::Form);
    window.fill(&["Sunset", "", "", "2026-12-25 18:30:00"]);
    assert_eq!(window.wait_for_tasks(), "Changed 1 item.");
    let media = crate::media::Media::Photo;
    assert_eq!(crate::media::read(&file, media).unwrap().0[0], "Sunset");
}

#[gpui::test]
fn the_flat_view_lists_files_of_subfolders(cx: &mut TestAppContext) {
    let mut window = open(cx, &["a.txt", "one/b.txt", "one/two/c.txt"]);
    window.run(Command::ToggleFlat);
    window.wait("the files of all folders", |browser| {
        browser.tab().shown.order.len() == 3
    });
    window.select(r"one\two\c.txt");
    let path = window.root.join(r"from\one\two\c.txt");
    assert_eq!(window.read(|browser| browser.tab().marked_paths()), [path]);
    // Commands work on them like on others, and changes below are noticed.
    window.run(Command::CopyToOtherPane);
    let copy = window.root.join("to/c.txt");
    window.wait_for_file(&copy, true);
    fs::write(window.root.join("from/one/new.txt"), "new").unwrap();
    window.wait("the new file", |browser| {
        position(browser, r"one\new.txt").is_some()
    });
    window.run(Command::ToggleFlat);
    window.wait("the folder itself", |browser| {
        position(browser, "one").is_some() && browser.tab().shown.order.len() == 2
    });
}

#[gpui::test]
fn folders_are_measured_and_sorted_by_size(cx: &mut TestAppContext) {
    let mut window = open(cx, &["large/deep/a.txt", "small/b.txt", "empty/"]);
    let large = window.root.join("from/large/deep/a.txt");
    fs::write(large, vec![0; 5000]).unwrap();
    window.run(Command::ToggleFolderSizes);
    window.wait("the sizes", |browser| browser.tab().folder_sizes.len() == 3);
    let size = |name: &str, window: &mut Fixture| {
        window.read(|browser| browser.tab().folder_sizes[std::ffi::OsStr::new(name)])
    };
    assert_eq!(size("large", &mut window), 5000);
    assert_eq!(size("empty", &mut window), 0);
    window.run(Command::SortBySize);
    window.run(Command::SortBySize);
    window.wait("the order", |browser| {
        let names = (0..3).map(|at| browser.tab().entry(at).unwrap().name.clone());
        names.eq(["large", "small", "empty"])
    });
    window.run(Command::ToggleFolderSizes);
    window.wait("no sizes", |browser| browser.tab().folder_sizes.is_empty());
}

#[gpui::test]
fn the_column_view_shows_the_way_and_what_is_next(cx: &mut TestAppContext) {
    let mut window = open(cx, &["one/two/c.txt", "one/x.txt", "z.txt"]);
    window.run(Command::ToggleDualPane);
    window.run(Command::ViewColumns);
    window.select("one");
    window.wait("the parent and the child", |browser| {
        browser.levels.len() > 1
    });
    let on_screen = |window: &mut Fixture, name: &str| {
        let selector: &'static str = format!("level-{name}").leak();
        window.debug_bounds(selector)
    };
    let started = Instant::now();
    while on_screen(&mut window, "x.txt").is_none() || on_screen(&mut window, "from").is_none() {
        assert!(started.elapsed() < *PATIENCE, "no columns");
        window.executor().advance_clock(Duration::from_millis(40));
        window.run_until_parked();
        std::thread::sleep(Duration::from_millis(5));
    }
    // The arrow keys go into folders and out again.
    window.simulate_keystrokes("right");
    let one = window.root.join("from").join("one");
    let there = one.clone();
    window.wait("the folder", move |browser| browser.tab().path == there);
    window.run(Command::ViewColumns);
    window.wait("its list", |browser| position(browser, "two").is_some());
    window.simulate_keystrokes("left");
    window.wait("the way back", |browser| {
        browser.tab().selected_name() == Some("one".into())
    });
    // A click on a file beside the list goes to its folder and selects it.
    let started = Instant::now();
    let file = loop {
        window.executor().advance_clock(Duration::from_millis(40));
        window.run_until_parked();
        if let Some(bounds) = on_screen(&mut window, "x.txt") {
            break bounds;
        }
        assert!(started.elapsed() < *PATIENCE, "no file");
        std::thread::sleep(Duration::from_millis(5));
    };
    window.simulate_click(file.center(), Modifiers::none());
    window.wait("the file", move |browser| {
        browser.tab().path == one && browser.tab().selected_name() == Some("x.txt".into())
    });
}

#[gpui::test]
fn the_gallery_moves_through_pictures(cx: &mut TestAppContext) {
    let mut window = open(cx, &["note.txt"]);
    for name in ["a.png", "b.png", "c.png"] {
        let picture = image::RgbImage::from_pixel(40, 30, image::Rgb([200, 30, 30]));
        picture.save(window.root.join("from").join(name)).unwrap();
    }
    window.wait("all files", |browser| browser.tab().shown.order.len() == 4);
    window.run(Command::ViewGallery);
    window.wait("the first picture", |browser| {
        matches!(browser.preview.content(), Content::Picture { .. })
    });
    let selected = |window: &mut Fixture| window.read(|b| b.tab().selected_name());
    assert_eq!(selected(&mut window), Some("a.png".into()));
    window.simulate_keystrokes("right right");
    assert_eq!(selected(&mut window), Some("c.png".into()));
    window.simulate_keystrokes("left");
    assert_eq!(selected(&mut window), Some("b.png".into()));
    window.select("note.txt");
    window.wait("the text", |browser| {
        matches!(browser.preview.content(), Content::Text(_))
    });
}

impl Fixture<'_> {
    /// Where something is, as soon as it is drawn.
    pub fn place(&mut self, selector: &str) -> Bounds<Pixels> {
        let known: &'static str = selector.to_owned().leak();
        let started = Instant::now();
        loop {
            self.executor().advance_clock(Duration::from_millis(20));
            self.run_until_parked();
            if let Some(bounds) = self.debug_bounds(known) {
                return bounds;
            }
            let late = started.elapsed() > *PATIENCE;
            assert!(!late, "{selector} is not on the screen");
            std::thread::sleep(Duration::from_millis(2));
        }
    }

    pub fn press(&mut self, place: gpui::Point<Pixels>, button: MouseButton, keys: Modifiers) {
        self.simulate_mouse_down(place, button, keys);
        self.simulate_mouse_up(place, button, keys);
        self.run_until_parked();
    }

    /// The current item and all selected ones, by their positions.
    pub fn selection(&mut self) -> (Option<usize>, Vec<usize>) {
        self.read(|browser| {
            let tab = browser.tab();
            (tab.selected, tab.marked.iter().copied().collect())
        })
    }
}

#[gpui::test]
fn a_click_on_empty_space_selects_nothing(cx: &mut TestAppContext) {
    const NOTHING: (Option<usize>, Vec<usize>) = (None, Vec::new());
    let mut window = open(cx, &["a.txt", "b.txt", "c.txt"]);
    let (left, right) = (MouseButton::Left, MouseButton::Right);
    let none = Modifiers::none();
    for view in [
        Command::ViewDetails,
        Command::ViewList,
        Command::ViewSmall,
        Command::ViewGrid,
        Command::ViewLarge,
        Command::ViewExtraLarge,
        Command::ViewTiles,
        Command::ViewContent,
        Command::ViewColumns,
    ] {
        window.run(view);
        window.select("a.txt");
        let (first, last) = (window.bounds("a.txt"), window.bounds("c.txt"));
        let mut places = vec![point(last.center().x, last.bottom() + px(60.))];
        // Beside the last item, if the row has room for more.
        if window.read(|browser| browser.tab().row_length.get()) > 3 {
            assert_eq!(first.top(), last.top());
            places.push(point(last.right() + px(30.), last.center().y));
        }
        for place in places {
            window.select("a.txt");
            window.select_too("b.txt");
            let both = (Some(1), vec![0, 1]);
            assert_eq!(window.selection(), both, "{view:?}");
            // More can still be added with a key.
            window.press(place, left, Modifiers::control());
            window.press(place, left, Modifiers::shift());
            assert_eq!(window.selection(), both, "{view:?}");
            assert!(window.read(|browser| browser.is_enabled(Command::Copy)));
            window.press(place, left, none);
            assert_eq!(window.selection(), NOTHING, "{view:?}");
            assert!(!window.read(|browser| browser.is_enabled(Command::Copy)));
            // The list has the keyboard, and begins at the first item.
            window.simulate_keystrokes("escape");
            assert_eq!(window.selection(), NOTHING, "{view:?}");
            window.simulate_keystrokes("down");
            assert_eq!(window.selection(), (Some(0), vec![0]), "{view:?}");
        }
    }

    // The menu is about the folder then.
    window.run(Command::ViewDetails);
    window.select("a.txt");
    let below = window.bounds("c.txt").bottom() + px(60.);
    let place = point(window.bounds("c.txt").center().x, below);
    window.press(place, right, none);
    assert_eq!(window.read(|browser| browser.overlay), Overlay::Menu);
    assert_eq!(window.selection(), NOTHING);
    window.simulate_keystrokes("escape");

    // The titles of the columns are not empty space, and those of the groups are.
    window.select("b.txt");
    let row = window.bounds("a.txt");
    window.press(point(row.left() + px(60.), row.top() - px(16.)), left, none);
    window.wait("the other order", |browser| {
        position(browser, "c.txt") == Some(0)
    });
    assert_eq!(window.selection(), (Some(1), vec![1]));
    window.run(Command::ToggleGroups);
    window.wait("the groups", |browser| {
        !browser.tab().shown.groups.is_empty()
    });
    window.select("b.txt");
    let title = window.read(|browser| browser.tab().shown.groups[0].title.clone());
    let title = window.place(&format!("title-{title}"));
    window.press(title.center(), left, none);
    assert_eq!(window.selection(), NOTHING);

    // The empty pane becomes the active one, and the other keeps its selection.
    window.select("b.txt");
    let chosen = window.selection();
    let other = window.place("empty-new.folder").top() - px(120.);
    let middle = window.place("empty-new.folder").center().x;
    window.press(point(middle, other), left, none);
    assert_eq!(window.read(|browser| browser.active_pane), 1);
    window.run(Command::SwitchPane);
    assert_eq!(window.selection(), chosen);
}

#[gpui::test]
fn empty_space_beside_columns_and_in_the_gallery(cx: &mut TestAppContext) {
    let mut window = open(cx, &["one/x.txt", "y.txt", "z.txt"]);
    let (left, none) = (MouseButton::Left, Modifiers::none());
    window.run(Command::ToggleDualPane);
    window.run(Command::ViewColumns);
    window.select("one");
    // The folder beside the list is the selected one, and stays open.
    let inside = window.place("level-x.txt");
    let below = |bounds: Bounds<Pixels>| point(bounds.center().x, bounds.bottom() + px(200.));
    window.press(below(inside), left, none);
    assert_eq!(window.selection(), (Some(0), vec![0]));
    // In the folder above, nothing of this one is meant.
    let parent = window.place("level-from");
    window.press(below(parent), left, none);
    assert_eq!(window.selection(), (None, Vec::new()));
    // The columns of the folders above are still there.
    window.place("level-from");

    // The gallery always shows one item. That one stays, and the others do not.
    window.run(Command::ViewGallery);
    window.select("y.txt");
    window.select_too("z.txt");
    let (first, last) = (window.bounds("one"), window.bounds("z.txt"));
    let shown = point(last.center().x, last.top() - px(150.));
    window.press(shown, left, none);
    assert_eq!(window.selection(), (Some(2), vec![1, 2]));
    window.press(first.center() - point(first.size.width, px(0.)), left, none);
    assert_eq!(window.selection(), (Some(2), vec![2]));
}

#[gpui::test]
fn without_a_selection_the_pane_is_about_the_folder(cx: &mut TestAppContext) {
    let mut window = open(cx, &["one/x.txt", "a.txt"]);
    let from = window.root.join("from");
    let detail = |browser: &Browser, name: &str| {
        let details = browser.details(browser.preview.folder()?);
        let mut details = details.into_iter().filter(|(label, _)| label == name);
        details.next().map(|(_, value)| value.to_string())
    };
    window.run(Command::TogglePreview);
    window.select("a.txt");
    window.wait("the text", |browser| {
        matches!(browser.preview.content(), Content::Text(_))
    });
    assert!(window.read(|browser| browser.preview.folder().is_none()));
    let last = window.bounds("a.txt");
    let place = point(last.center().x, last.bottom() + px(60.));
    window.press(place, MouseButton::Left, Modifiers::none());
    window.wait("the sum", |browser| detail(browser, "Size").is_some());
    let read = |window: &mut Fixture, name: &str| window.read(|browser| detail(browser, name));
    assert_eq!(read(&mut window, "Size"), Some("30 B".into()));
    let inside = read(&mut window, "Contains");
    assert_eq!(inside, Some("1 files, 1 folders".into()));
    let above = window.root.display().to_string();
    assert_eq!(read(&mut window, "Location"), Some(above));
    assert!(read(&mut window, "Date modified").is_some());
    let name = window.read(|browser| browser.preview.folder().unwrap().name.clone());
    assert_eq!(name, "from");
    window.place("detail-Contains");

    // It follows what happens in the folder, and the way into another one.
    fs::write(from.join("b.txt"), "new").unwrap();
    window.wait("the new file", |browser| {
        detail(browser, "Contains").as_deref() == Some("2 files, 1 folders")
    });
    window.go(from.join("one"));
    window.wait("the other folder", |browser| {
        detail(browser, "Contains").as_deref() == Some("1 files, 0 folders")
    });
    // Home is no folder.
    window.run(Command::GoHome);
    assert!(window.read(|browser| browser.preview.folder().is_none()));
}

#[gpui::test]
fn four_panes_and_workspaces(cx: &mut TestAppContext) {
    let mut window = open(cx, &["a.txt", "sub/b.txt"]);
    window.run(Command::AddPane);
    window.run(Command::AddPane);
    window.run(Command::AddPane);
    let state = |window: &mut Fixture| window.read(|b| (b.panes.len(), b.active_pane));
    assert_eq!(state(&mut window), (4, 3));
    // From the last pane, the other one is the first.
    window.run(Command::NewTab);
    window.run(Command::SaveWorkspace);
    window.simulate_input("Work");
    window.simulate_keystrokes("enter");
    window.wait("the workspace", |b| b.settings.workspaces.len() == 1);
    window.run(Command::ClosePane);
    assert_eq!(state(&mut window), (3, 2));
    window.run(Command::ToggleDualPane);
    assert_eq!(state(&mut window), (1, 0));
    window.run(Command::ClosePane);
    assert_eq!(state(&mut window), (1, 0));
    window.run(Command::PaneLayout);
    window.run(Command::ShowWorkspaces);
    let line = window.debug_bounds("workspace-0").unwrap();
    window.simulate_click(line.origin + point(px(60.), px(10.)), Modifiers::none());
    window.wait("all panes", |browser| browser.panes.len() == 4);
    let tabs = window.read(|b| b.panes.iter().map(|p| p.tabs.len()).collect::<Vec<_>>());
    assert_eq!(tabs, [1, 1, 1, 2]);
    let layout = window.read(|browser| browser.settings.pane_layout);
    assert_eq!(layout, apilage_core::settings::PaneLayout::Grid);
    assert_eq!(window.read(|browser| browser.overlay), Overlay::None);
}

#[gpui::test]
fn every_pane_has_a_close_button(cx: &mut TestAppContext) {
    let mut window = open(cx, &["a.txt", "sub/b.txt"]);
    window.run(Command::ToggleDualPane);
    assert!(window.debug_bounds("close-pane-0").is_none());
    window.run(Command::AddPane);
    window.run(Command::NewTab);
    window.run(Command::NewTab);
    window.run(Command::AddPane);
    let state = |window: &mut Fixture| {
        window.read(|b| {
            let tabs = b.panes.iter().map(|p| p.tabs.len()).collect::<Vec<_>>();
            (tabs, b.active_pane)
        })
    };
    assert_eq!(state(&mut window), (vec![1, 3, 1], 2));
    // All tabs of another pane go at once, and the active pane stays the active one.
    window.click("close-pane-1");
    assert_eq!(state(&mut window), (vec![1, 1], 1));
    // The active pane, which is the last one.
    window.click("close-pane-1");
    assert_eq!(state(&mut window), (vec![1], 0));
    assert!(window.debug_bounds("close-pane-0").is_none());
}

#[gpui::test]
fn a_server_can_be_typed_and_its_shares_are_protected(cx: &mut TestAppContext) {
    let mut window = open(cx, &["a.txt"]);
    window.run(Command::EditPath);
    window.simulate_input(r"\\localhost");
    window.simulate_keystrokes("enter");
    // What this computer shares, or whether it shares anything, does not matter here.
    window.wait("the server", |browser| {
        let tab = browser.tab();
        tab.path == Path::new(r"\\localhost") && tab.state != LoadState::Loading
    });
    for command in [
        Command::Delete,
        Command::NewFolder,
        Command::Paste,
        Command::Cut,
        Command::Rename,
        Command::SearchHere,
    ] {
        let browser = window.browser.clone();
        window.update(|_, cx| browser.update(cx, |browser, _| browser.message = None));
        window.run(command);
        let message = window.read(|browser| browser.message.clone());
        let message = message.unwrap_or_default();
        assert_eq!(
            message, "Open one of the shared folders first.",
            "{command:?}"
        );
        assert_eq!(window.read(|browser| browser.overlay), Overlay::None);
    }
    window.run(Command::Up);
    window.wait("Home", |browser| crate::home::is_home(&browser.tab().path));
    window.run(Command::Back);
    window.wait("the server again", |browser| {
        browser.tab().path == Path::new(r"\\localhost")
    });
}

#[gpui::test]
fn jumping_finds_folders_by_parts_of_their_path(cx: &mut TestAppContext) {
    let files = [
        "projects/alpha/reports/a.txt",
        "other/reports/b.txt",
        "reports.txt",
    ];
    let mut window = open(cx, &files);
    window.wait("the index", |browser| {
        browser
            .finder
            .service
            .as_ref()
            .is_some_and(|s| s.is_ready())
    });
    window.run(Command::GoToFolder);
    window.simulate_input("alpha reports");
    window.wait("the folder", |browser| browser.finder.results.len() == 1);
    window.simulate_keystrokes("enter");
    let folder = window.root.join(r"from\projects\alpha\reports");
    window.wait("the jump", move |browser| browser.tab().path == folder);
    // Folders that were used lately are offered at once.
    window.run(Command::GoToFolder);
    window.wait("recent folders", |browser| {
        let first = browser.finder.results.first();
        first.is_some_and(|first| first.found.entry.name == "reports")
    });
}

#[gpui::test]
fn office_documents_and_music_have_previews(cx: &mut TestAppContext) {
    let mut window = open(cx, &["z.txt"]);
    let folder = window.root.join("from");
    let word = "<d><p><t>Dear Kamala</t></p></d>";
    crate::office::tests::package(&folder.join("letter.docx"), &[("word/document.xml", word)]);
    let mut frame = vec![0u8; 417];
    frame[..4].copy_from_slice(&[0xff, 0xfb, 0x90, 0x00]);
    fs::write(folder.join("song.mp3"), frame.repeat(100)).unwrap();
    window.run(Command::TogglePreview);
    window.select("letter.docx");
    window.wait("the text", |browser| {
        matches!(browser.preview.content(), Content::Text(lines) if lines[0] == "Dear Kamala")
    });
    window.select("song.mp3");
    window.wait("the facts", |browser| {
        matches!(browser.preview.content(), Content::Facts(None, facts) if !facts.is_empty())
    });
}

#[gpui::test]
fn what_windows_refuses_is_offered_to_the_administrator(cx: &mut TestAppContext) {
    let mut window = open(cx, &["a.txt"]);
    let to = window.root.join("to");
    // "Everyone" may not create anything in it.
    let rights = |arguments: &[&str]| {
        let icacls = std::process::Command::new("icacls")
            .arg(&to)
            .args(arguments)
            .output();
        assert!(icacls.unwrap().status.success());
    };
    rights(&["/deny", "*S-1-1-0:(WD,AD)"]);
    window.select("a.txt");
    window.run(Command::CopyToOtherPane);
    window.wait("the question", |browser| {
        browser.overlay == Overlay::Confirm
    });
    let title = window.read(|browser| browser.dialog().unwrap().title);
    assert_eq!(title, "Continue as administrator?");
    let browser = window.browser.clone();
    let mut close = || {
        window.update(|window, cx| {
            browser.update(cx, |browser, cx| browser.reply(Reply::Close, window, cx));
        });
    };
    // The administrator is never asked in a test.
    close();
    // Some administrators, such as the one of GitHub, may make folders everywhere.
    if fs::create_dir(to.join("probe")).is_ok() {
        rights(&["/remove:d", "*S-1-1-0"]);
        eprintln!("this user is never refused a folder, so only the copy was tested");
        return;
    }
    window.run(Command::SwitchPane);
    window.run(Command::NewFolder);
    window.simulate_input("new");
    window.simulate_keystrokes("enter");
    window.wait("the second question", |browser| {
        browser.overlay == Overlay::Confirm
    });
    window.update(|window, cx| {
        browser.update(cx, |browser, cx| browser.reply(Reply::Close, window, cx));
    });
    rights(&["/remove:d", "*S-1-1-0"]);
    assert_eq!(fs::read_dir(&to).unwrap().count(), 0);
}

#[gpui::test]
fn new_drives_are_noticed(cx: &mut TestAppContext) {
    let mut window = open(cx, &["a.txt"]);
    let real = apilage_fs::places::drives().len();
    let browser = window.browser.clone();
    window.wait("all drives", |browser| browser.drives.len() == real);
    window.update(|_, cx| browser.update(cx, |browser, _| browser.drives.clear()));
    window.wait("the drives again", |browser| browser.drives.len() == real);
}

#[gpui::test]
fn the_window_can_be_read_from_right_to_left(cx: &mut TestAppContext) {
    let settings = Settings {
        right_to_left: true,
        default_view: apilage_core::settings::FolderView {
            mode: apilage_core::settings::ViewMode::Grid,
            ..Default::default()
        },
        ..Default::default()
    };
    let mut window = open_with(cx, &["a.txt", "b.txt"], settings);
    let sidebar = window.debug_bounds("sidebar").unwrap();
    let (a, b) = (
        window.debug_bounds("item-a.txt").unwrap(),
        window.debug_bounds("item-b.txt").unwrap(),
    );
    assert!(a.right() <= sidebar.left(), "{a:?} {sidebar:?}");
    assert!(b.right() <= a.left(), "{b:?} {a:?}");
    // The arrow keys follow what the eyes see.
    window.select("a.txt");
    window.simulate_keystrokes("left");
    assert_eq!(window.read(|browser| browser.tab().selected), Some(1));
    window.simulate_keystrokes("right");
    assert_eq!(window.read(|browser| browser.tab().selected), Some(0));
    // The menu opens to the left of the mouse.
    let at = a.center();
    window.simulate_mouse_down(at, gpui::MouseButton::Right, Modifiers::none());
    window.simulate_mouse_up(at, gpui::MouseButton::Right, Modifiers::none());
    window.wait("the menu", |browser| browser.overlay == Overlay::Menu);
    let browser = window.browser.clone();
    window.update(|_, cx| {
        browser.update(cx, |this, cx| {
            this.settings.right_to_left = false;
            crate::direction::set(false, cx);
        });
    });
    window.simulate_keystrokes("escape");
    let sidebar = window.debug_bounds("sidebar").unwrap();
    assert!(window.debug_bounds("item-a.txt").unwrap().left() >= sidebar.right());
}

#[gpui::test]
fn the_language_changes_at_once_and_english_commands_still_work(cx: &mut TestAppContext) {
    let mut window = open(cx, &["Copy.txt"]);
    window.simulate_keystrokes("ctrl-,");
    let button = window.debug_bounds("button-සිංහල").unwrap();
    window.simulate_click(button.center(), Modifiers::none());
    let chosen = window.read(|browser| browser.settings.language);
    assert_eq!(chosen, apilage_core::settings::Language::Sinhala);
    assert_ne!(crate::language::tr("Settings"), "Settings");
    window.simulate_keystrokes("escape");
    // The names of files are never translated.
    assert!(window.debug_bounds("item-Copy.txt").is_some());
    for text in ["dark theme", "අඳුරු"] {
        window.run(Command::ThemeLight);
        window.simulate_keystrokes("ctrl-shift-p");
        window.simulate_input(text);
        window.simulate_keystrokes("enter");
        let theme = window.read(|browser| browser.settings.theme);
        assert_eq!(theme, ThemeChoice::Dark, "{text}");
    }
}

#[gpui::test]
fn a_script_of_the_user_is_started_after_one_question(cx: &mut TestAppContext) {
    let button = apilage_core::settings::CustomButton {
        name: "Copy it".into(),
        program: "cmd.exe".into(),
        arguments: ["/c", "copy", "{files}", "made.txt"]
            .map(str::to_owned)
            .into(),
        ..Default::default()
    };
    let settings = Settings {
        buttons: vec![button],
        ..Default::default()
    };
    let mut window = open_with(cx, &["a.txt"], settings);
    let made = window.root.join("from/made.txt");
    let browser = window.browser.clone();
    let press = |window: &mut Fixture| {
        window.update(|window, cx| {
            browser.update(cx, |this, cx| this.run_custom(0, window, cx));
        });
    };
    window.select("a.txt");
    press(&mut window);
    assert_eq!(window.read(|browser| browser.overlay), Overlay::Confirm);
    assert!(!made.exists());
    window.update(|window, cx| {
        browser.update(cx, |browser, cx| browser.reply(Reply::Yes, window, cx));
    });
    window.wait_for_file(&made, true);
    window.wait("the copied text", |_| {
        fs::read_to_string(&made).is_ok_and(|text| text == "text of a.txt")
    });
    // The next time, it starts at once.
    fs::remove_file(&made).unwrap();
    window.select("a.txt");
    press(&mut window);
    assert_eq!(window.read(|browser| browser.overlay), Overlay::None);
    window.wait_for_file(&made, true);
}

#[gpui::test]
fn a_plugin_reports_and_the_text_is_saved(cx: &mut TestAppContext) {
    let mut window = open(cx, &["a.txt", "b.txt"]);
    let (from, plugins) = (window.root.join("from"), window.root.join("Plugins"));
    fs::write(from.join("a.txt"), "1\n2\n").unwrap();
    fs::create_dir_all(&plugins).unwrap();
    // A plugin that only renames is left out.
    for name in ["spaces", "count"] {
        let sample = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../docs/plugins");
        let name = format!("{name}.wasm");
        fs::copy(sample.join(&name), plugins.join(&name)).unwrap();
    }
    window.run(Command::Refresh);
    window.select("a.txt");
    window.run(Command::ReportWithPlugin);
    window.wait("the form", |browser| browser.overlay == Overlay::Form);
    let browser = window.browser.clone();
    window.update(|_, cx| browser.update(cx, |this, cx| this.change_field(1, 1, cx)));
    window.fill(&[]);
    let report = from.join("Report of count.txt");
    window.wait_for_file(&report, true);
    let text = fs::read_to_string(report).unwrap();
    assert_eq!(text, "2 lines in the selected files\r\n");
}

#[gpui::test]
fn a_plugin_suggests_names_that_are_shown_first(cx: &mut TestAppContext) {
    let mut window = open(cx, &["my_one.txt", "my_two.txt", "other.txt"]);
    window.select("my_one.txt");
    window.run(Command::RenameWithPlugin);
    let message = window.wait_for_tasks();
    let plugins = window.root.join("Plugins");
    assert_eq!(
        message,
        format!("Put plugins (.wasm) into {}", plugins.display())
    );
    let sample = include_bytes!("../../../docs/plugins/spaces.wasm");
    fs::write(plugins.join("spaces.wasm"), sample).unwrap();
    fs::write(plugins.join("damaged.wasm"), "MZ").unwrap();

    window.run(Command::SelectAll);
    window.run(Command::RenameWithPlugin);
    window.wait("the form", |browser| browser.overlay == Overlay::Form);
    // The first one is damaged, so it cannot be used.
    window.fill(&[]);
    assert_eq!(window.read(|browser| browser.overlay), Overlay::Form);
    let browser = window.browser.clone();
    window.update(|_, cx| browser.update(cx, |this, cx| this.change_field(0, 1, cx)));
    window.fill(&[]);
    let from = window.root.join("from");
    window.wait_for_file(&from.join("my one.txt"), true);
    window.wait_for_file(&from.join("my two.txt"), true);
    assert!(from.join("other.txt").exists());
    window.wait("the history", |browser| browser.message.is_some());
    window.run(Command::Undo);
    window.wait_for_file(&from.join("my_one.txt"), true);
}

#[gpui::test]
fn what_stands_on_a_name_has_no_gap_and_the_rest_is_centered(cx: &mut TestAppContext) {
    let mut window = open(cx, &["box/", "note.txt"]);
    // One pane is wide enough for all of them side by side.
    window.run(Command::ToggleDualPane);
    let folder = window.root.join("from");
    let low = image::RgbImage::from_pixel(512, 16, image::Rgb([0u8, 200, 0]));
    low.save(folder.join("a.png")).unwrap();
    let square = image::RgbImage::from_pixel(512, 512, image::Rgb([0u8, 0, 200]));
    square.save(folder.join("b.png")).unwrap();
    let show = |window: &mut Fixture, command: Command, size: f32| {
        window.run(command);
        window.wait("the thumbnails", |browser| {
            ["a.png", "b.png"].iter().all(|name| {
                let entry = position(browser, name).and_then(|at| browser.tab().entry(at));
                entry.is_some_and(|entry| browser.thumbnail(&folder, entry, size).is_some())
            })
        });
        window.update(|window, _| window.refresh());
        window.run_until_parked();
        let mut place = |name| window.debug_bounds(name).unwrap();
        (place("thumbnail-a.png"), place("thumbnail-b.png"))
    };
    let (low, square) = show(&mut window, Command::ViewExtraLarge, 256.);
    assert_eq!(low.bottom(), square.bottom());
    // What is drawn of a folder and of a page ends there too, and has less air above it.
    for (name, edge) in [("symbol-box", 6.), ("symbol-note.txt", 3.)] {
        let symbol = window.debug_bounds(name).unwrap();
        let drawn = symbol.bottom() - symbol.size.height * (edge / 48.);
        assert!((drawn - square.bottom()).abs() < px(1.), "{name}");
        assert!(symbol.size.height > square.size.height * 0.85, "{name}");
    }
    let (low, square) = show(&mut window, Command::ViewTiles, 48.);
    assert!((low.center().y - square.center().y).abs() <= px(1.));

    // Every button of the first row and of the toolbar has its icon.
    for command in [Command::Back, Command::Up, Command::Search, Command::Copy] {
        let name: &'static str = format!("icon-{}", command.id()).leak();
        assert!(window.debug_bounds(name).is_some(), "{name}");
    }
}
