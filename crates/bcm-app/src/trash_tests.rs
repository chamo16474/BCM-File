// Copyright (c) 2026 Buddhimal Chamod Madagedara. All rights reserved.

//! Uses the page of the Recycle Bin in the whole window. The bin is a folder of the test that
//! behaves like the one of Windows. The real one is never touched here.

use std::fs;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};

use bcm_core::command::Command;
use bcm_shell_host::{BinItem, Refusal, Request, Response};
use gpui::{Modifiers, MouseButton, TestAppContext};

use crate::browser::Overlay;
use crate::operations::Reply;
use crate::trash::{Source, bin, is_bin};
use crate::window_tests::{Fixture, open, position};

struct Fake {
    root: PathBuf,
    items: Mutex<Vec<BinItem>>,
}

impl Fake {
    /// Something that was deleted from this place, `day` days after a certain date.
    fn add(&self, original: &str, text: &str, day: u64) {
        let mut items = self.items.lock().unwrap();
        let bin = self.root.join(format!("bin/$R{}", items.len()));
        fs::create_dir_all(self.root.join("bin")).unwrap();
        fs::write(&bin, text).unwrap();
        items.push(BinItem {
            bin,
            original: self.root.join(original),
            deleted: 134_000_000_000_000_000 + day * 864_000_000_000,
            size: text.len() as u64,
            folder: false,
        });
    }

    fn inside(&self, path: &Path) {
        assert!(path.starts_with(&self.root), "{path:?} is not of this test");
    }

    fn count(&self) -> usize {
        self.items.lock().unwrap().len()
    }
}

impl Source for Fake {
    fn call(
        &self,
        request: &Request,
        on_answer: &mut dyn FnMut(Response),
        stop: &dyn Fn() -> bool,
    ) -> Result<(), String> {
        let mut items = self.items.lock().unwrap();
        match request {
            Request::Bin => {
                items
                    .iter()
                    .cloned()
                    .map(Response::InBin)
                    .for_each(&mut *on_answer);
                on_answer(Response::Unreadable {
                    place: r"Q:\".into(),
                    message: "damaged".into(),
                });
            }
            Request::Restore(pairs) => {
                for (from, to) in pairs.iter().take_while(|_| !stop()) {
                    self.inside(from);
                    self.inside(to);
                    // As the real one does.
                    if to.exists() || !to.parent().unwrap().is_dir() {
                        on_answer(Response::Refused(Refusal {
                            path: to.clone(),
                            no_bin: false,
                            message: "in the way".into(),
                        }));
                        continue;
                    }
                    fs::rename(from, to).unwrap();
                    items.retain(|item| item.bin != *from);
                    on_answer(Response::Restored(to.clone()));
                }
            }
            Request::RemoveFromBin(paths) => {
                for path in paths.iter().take_while(|_| !stop()) {
                    self.inside(path);
                    fs::remove_file(path).unwrap();
                    items.retain(|item| item.bin != *path);
                    on_answer(Response::Removed(path.clone()));
                }
            }
            Request::EmptyBin => {
                for item in items.drain(..) {
                    self.inside(&item.bin);
                    fs::remove_file(&item.bin).unwrap();
                }
            }
            other => panic!("not for the bin: {other:?}"),
        }
        Ok(())
    }
}

/// A window that shows a bin with three items.
fn with_bin<'a>(cx: &'a mut TestAppContext) -> (Fixture<'a>, Arc<Fake>) {
    let mut window = open(cx, &["taken.txt"]);
    let fake = Arc::new(Fake {
        root: window.root.clone(),
        items: Mutex::default(),
    });
    fake.add("from/b.txt", "bb", 1);
    fake.add("from/gone/a.txt", "aaaa", 3);
    fake.add("from/taken.txt", "c", 2);
    let source = fake.clone();
    let browser = window.browser.clone();
    window.update(|_, cx| browser.update(cx, |browser, _| browser.trash.source = source));
    window.run(Command::ShowBin);
    window.wait("the deleted items", |browser| {
        browser.trash.order.len() == 3
    });
    (window, fake)
}

impl Fixture<'_> {
    fn deleted(&mut self) -> Vec<String> {
        self.read(|browser| {
            let trash = &browser.trash;
            let names = (0..trash.order.len()).map(|at| &trash.item(at).unwrap().original);
            names
                .map(|path| path.file_name().unwrap().to_string_lossy().into_owned())
                .collect()
        })
    }

    fn chosen(&mut self) -> usize {
        self.read(|browser| browser.trash.chosen().len())
    }

    fn click_deleted(&mut self, at: usize, keys: Modifiers) {
        let place = self.place(&format!("deleted-{at}")).center();
        self.press(place, MouseButton::Left, keys);
    }

    fn answer(&mut self, reply: Reply) {
        let browser = self.browser.clone();
        self.update(|window, cx| browser.update(cx, |this, cx| this.reply(reply, window, cx)));
        self.run_until_parked();
    }

    fn question(&mut self) -> Overlay {
        self.read(|browser| browser.overlay)
    }
}

#[gpui::test]
fn the_bin_shows_what_was_deleted_and_sorts_it(cx: &mut TestAppContext) {
    let (mut window, _) = with_bin(cx);
    assert!(window.read(|browser| is_bin(&browser.tab().path)));
    // What was deleted last is first. Clicks on the headers change that.
    assert_eq!(window.deleted(), ["a.txt", "taken.txt", "b.txt"]);
    window.click_deleted(0, Modifiers::none());
    for (header, first, last) in [
        ("bin-by-name", "a.txt", "taken.txt"),
        ("bin-by-name", "taken.txt", "a.txt"),
        ("bin-by-size", "a.txt", "taken.txt"),
        ("bin-by-date", "a.txt", "b.txt"),
        ("bin-by-date", "b.txt", "a.txt"),
    ] {
        window.click(header);
        window.wait(header, |browser| {
            let name = |at| browser.trash.item(at).unwrap().original.clone();
            name(0).ends_with(first) && name(2).ends_with(last)
        });
        // The same item stays selected.
        let chosen = window.read(|browser| browser.trash.chosen()[0].original.clone());
        assert!(chosen.ends_with("a.txt"));
    }
    // A drive that cannot be read is named.
    let status = window.read(|browser| browser.bin_status());
    assert!(status.contains('3') && status.contains('1'), "{status}");
    // It is no folder, and not one of the recent folders.
    assert!(window.read(|browser| browser.settings.recent.iter().all(|path| !is_bin(path))));
    for command in [Command::NewFolder, Command::Paste, Command::Rename] {
        window.run(command);
        assert_eq!(window.question(), Overlay::None);
        let message = window.read(|browser| browser.message.clone());
        assert_eq!(message.unwrap(), "Open a folder first.");
    }
}

#[gpui::test]
fn deleted_items_are_chosen_by_mouse_and_keyboard(cx: &mut TestAppContext) {
    let (mut window, _) = with_bin(cx);
    window.click_deleted(0, Modifiers::none());
    assert_eq!(window.chosen(), 1);
    window.click_deleted(2, Modifiers::shift());
    assert_eq!(window.chosen(), 3);
    window.click_deleted(1, Modifiers::control());
    assert_eq!(window.chosen(), 2);
    window.click_deleted(1, Modifiers::none());
    assert_eq!(window.chosen(), 1);
    window.simulate_keystrokes("home shift-down");
    assert_eq!(window.chosen(), 2);
    window.simulate_keystrokes("ctrl-a");
    assert_eq!(window.chosen(), 3);
    window.simulate_keystrokes("end");
    let chosen = window.read(|browser| browser.trash.chosen());
    assert!(chosen.len() == 1 && chosen[0].original.ends_with("b.txt"));
    // The menu is about the deleted items, not about files.
    let place = window.place("deleted-0").center();
    window.press(place, MouseButton::Right, Modifiers::none());
    assert_eq!(window.chosen(), 1);
    assert!(window.read(|browser| browser.overlay == Overlay::Menu));
    window.simulate_keystrokes("escape");
    assert!(window.read(|browser| browser.overlay == Overlay::None));
    assert_eq!(window.chosen(), 1);
}

#[gpui::test]
fn restored_items_never_replace_anything(cx: &mut TestAppContext) {
    let (mut window, fake) = with_bin(cx);
    let from = window.root.join("from");
    window.simulate_keystrokes("ctrl-a");
    window.click("bin-restore");
    // Two are back, one of them in a folder that was gone. For the third there is a question.
    window.wait("the question", |browser| {
        browser.overlay == Overlay::Confirm
    });
    assert_eq!(fs::read_to_string(from.join("b.txt")).unwrap(), "bb");
    assert_eq!(fs::read_to_string(from.join("gone/a.txt")).unwrap(), "aaaa");
    assert_eq!(fake.count(), 1);
    // "No" changes nothing.
    window.simulate_keystrokes("escape");
    assert_eq!(window.question(), Overlay::None);
    assert_eq!(fake.count(), 1);

    window.wait("the shorter list", |browser| browser.trash.order.len() == 1);
    window.click_deleted(0, Modifiers::none());
    window.run(Command::RestoreFromBin);
    window.wait("the question", |browser| {
        browser.overlay == Overlay::Confirm
    });
    window.answer(Reply::Yes);
    window.wait("the empty bin", |browser| browser.trash.order.is_empty());
    let read = |name: &str| fs::read_to_string(from.join(name)).unwrap();
    assert_eq!(read("taken.txt"), "text of taken.txt");
    assert_eq!(read("taken (2).txt"), "c");
    let message = window.wait_for_tasks();
    assert_eq!(message, "Restored 1 item.");
    window.run(Command::Back);
    window.wait("the files", |browser| {
        position(browser, "taken (2).txt").is_some()
    });
}

#[gpui::test]
fn deleting_for_good_asks_with_the_number(cx: &mut TestAppContext) {
    let (mut window, fake) = with_bin(cx);
    window.click_deleted(0, Modifiers::none());
    window.click_deleted(1, Modifiers::control());
    window.simulate_keystrokes("delete");
    assert_eq!(window.question(), Overlay::Confirm);
    let title = window.read(|browser| browser.dialog().unwrap().title);
    assert_eq!(title, "Permanently delete 2 items?");
    window.simulate_keystrokes("escape");
    window.run_until_parked();
    assert_eq!(fake.count(), 3);
    window.simulate_keystrokes("shift-delete");
    window.answer(Reply::Yes);
    window.wait("the shorter list", |browser| browser.trash.order.len() == 1);
    assert_eq!(window.deleted(), ["b.txt"]);
    assert_eq!(fake.count(), 1);

    // Something came in since the list was read. The question knows it.
    fake.add("from/new.txt", "new", 9);
    window.click("bin-empty");
    window.wait("the question", |browser| {
        browser.overlay == Overlay::Confirm
    });
    let title = window.read(|browser| browser.dialog().unwrap().title);
    assert_eq!(title, "Permanently delete 2 items?");
    assert_eq!(fake.count(), 2);
    window.answer(Reply::Yes);
    window.wait("the empty bin", |browser| browser.trash.order.is_empty());
    assert_eq!(fake.count(), 0);
    assert_eq!(window.wait_for_tasks(), "The Recycle Bin is empty.");
    // Everything that was not deleted is still there.
    assert!(window.root.join("from/taken.txt").exists());
}

#[gpui::test]
fn a_bin_that_cannot_be_read_says_so(cx: &mut TestAppContext) {
    // Without a shell host, as in every test.
    let mut window = open(cx, &["a.txt"]);
    window.go(bin());
    window.wait("the problem", |browser| browser.bin_problem().is_some());
    window.run(Command::EmptyBin);
    let message = window.wait_for_tasks();
    assert!(
        message.starts_with("The Recycle Bin cannot be read"),
        "{message}"
    );
    assert_eq!(window.question(), Overlay::None);
}
