// Copyright (c) 2026 Buddhimal Chamod Madagedara. MIT License.

//! The Recycle Bin, shown in a tab: what is in it, where it was and when it was deleted. Items
//! can be put back or deleted for good. Windows does all of it in the shell host.

use std::collections::{BTreeSet, HashSet};
use std::ops::Range;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use apilage_core::command::Command;
use apilage_fs::arrange::{Arrangement, Key, arrange};
use apilage_fs::entry::Entry;
use apilage_ops::Control;
use apilage_shell_host::{BinItem, Refusal, Request, Response};
use gpui::{
    AnyElement, App, ClickEvent, Context, Div, KeyDownEvent, MouseButton, MouseDownEvent, Role,
    ScrollStrategy, Stateful, UniformListScrollHandle, Window, div, prelude::*, px,
    transparent_black, uniform_list,
};
use gpui_component::ActiveTheme;
use gpui_component::scroll::ScrollableElement;

use crate::browser::{Browser, lock};
use crate::context::About;
use crate::direction::{self, Directed as _};
use crate::format;
use crate::history::{Action, Shell, problem_text};
use crate::language::tr;
use crate::operations::items_text;
use crate::pages::{cell, row, tool};
use crate::symbols::{name_of_file, symbol};
use crate::tab::{Pick, name_of};
use crate::tasks::Counts;
use crate::ui::icon;

/// A server name cannot contain a colon, so this is never the path of a real folder.
const BIN: &str = r"\\recycle:\Recycle Bin";
const PAGE: usize = 15;
const DATE: f32 = 140.;
const SIZE: f32 = 90.;
/// In a narrower pane, the original place would leave no room for the name.
const ROOM_FOR_PLACE: f32 = 620.;

pub fn bin() -> PathBuf {
    BIN.into()
}

pub fn is_bin(path: &Path) -> bool {
    path == Path::new(BIN)
}

/// What answers the requests about the Recycle Bin. In tests it is a folder.
pub trait Source: Send + Sync {
    fn call(
        &self,
        request: &Request,
        on_answer: &mut dyn FnMut(Response),
        stop: &dyn Fn() -> bool,
    ) -> Result<(), String>;
}

/// Windows, in the shell host.
pub struct Windows(pub Shell);

impl Source for Windows {
    fn call(
        &self,
        request: &Request,
        on_answer: &mut dyn FnMut(Response),
        stop: &dyn Fn() -> bool,
    ) -> Result<(), String> {
        let result = lock(&self.0).call_until(request, on_answer, stop);
        result.map_err(|error| error.to_string())
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Sort {
    Name,
    Place,
    /// What was deleted last is usually what is looked for.
    #[default]
    Deleted,
    Size,
}

/// What was found in the bin.
#[derive(Clone, Default)]
pub struct Contents {
    pub items: Vec<BinItem>,
    /// Drives that cannot be read, each with the reason.
    pub problems: Vec<String>,
}

enum State {
    /// Nothing was read yet, or it is being read.
    Reading,
    Ready,
    Failed(String),
}

pub struct Trash {
    pub source: Arc<dyn Source>,
    state: State,
    contents: Arc<Contents>,
    /// The shown order, as positions in the items.
    pub order: Vec<u32>,
    sort: Sort,
    descending: bool,
    /// Selected items, as positions in the items, so that sorting changes nothing.
    marked: BTreeSet<u32>,
    /// Where the keyboard is, as a position in the order.
    current: Option<usize>,
    anchor: usize,
    scroll: UniformListScrollHandle,
    /// Changes with every reading, so that results of an older one are ignored.
    generation: u64,
}

impl Trash {
    pub fn new(source: Arc<dyn Source>) -> Self {
        Self {
            source,
            state: State::Reading,
            contents: Arc::default(),
            order: Vec::new(),
            sort: Sort::default(),
            descending: true,
            marked: BTreeSet::new(),
            current: None,
            anchor: 0,
            scroll: UniformListScrollHandle::new(),
            generation: 0,
        }
    }

    pub fn item(&self, position: usize) -> Option<&BinItem> {
        self.contents.items.get(*self.order.get(position)? as usize)
    }

    pub fn has_chosen(&self) -> bool {
        !self.marked.is_empty()
    }

    pub fn chosen(&self) -> Vec<BinItem> {
        let items = &self.contents.items;
        let marked = self.marked.iter();
        marked.map(|&at| items[at as usize].clone()).collect()
    }

    fn is_marked(&self, position: usize) -> bool {
        self.order
            .get(position)
            .is_some_and(|item| self.marked.contains(item))
    }

    /// Shows what was read, with the same items selected.
    fn show(&mut self, contents: Arc<Contents>, order: Vec<u32>) {
        let chosen: HashSet<PathBuf> = self.chosen().into_iter().map(|item| item.bin).collect();
        let current = self.current.and_then(|at| self.item(at));
        let current = current.map(|item| item.bin.clone());
        self.contents = contents;
        self.order = order;
        let items = (0u32..).zip(&self.contents.items);
        self.marked = items
            .filter(|(_, item)| chosen.contains(&item.bin))
            .map(|(at, _)| at)
            .collect();
        self.current = current.and_then(|bin| {
            (0..self.order.len()).find(|&at| self.item(at).is_some_and(|item| item.bin == bin))
        });
        self.anchor = self.current.unwrap_or(0);
    }

    pub fn pick(&mut self, position: usize, pick: Pick) {
        let Some(last) = self.order.len().checked_sub(1) else {
            return;
        };
        let position = position.min(last);
        self.current = Some(position);
        match pick {
            Pick::Only => self.marked = [self.order[position]].into(),
            Pick::Range => {
                let anchor = self.anchor.min(last);
                let range = anchor.min(position)..=anchor.max(position);
                self.marked = self.order[range].iter().copied().collect();
            }
            Pick::Toggle => {
                let item = self.order[position];
                if !self.marked.remove(&item) {
                    self.marked.insert(item);
                }
            }
            Pick::Keep => {}
        }
        if matches!(pick, Pick::Only | Pick::Toggle) {
            self.anchor = position;
        }
    }
}

/// The order of the items. The sorting of folders does it, so numbers and so on are the same.
fn sorted(items: &[BinItem], sort: Sort, descending: bool) -> Vec<u32> {
    const DIRECTORY: u32 = 0x10;
    let entry = |item: &BinItem| Entry {
        name: match sort {
            Sort::Place => item.original.clone().into_os_string(),
            _ => item.original.file_name().unwrap_or_default().to_owned(),
        },
        // Only by name do folders come first, as in File Explorer.
        attributes: match item.folder && sort == Sort::Name {
            true => DIRECTORY,
            false => 0,
        },
        reparse_tag: 0,
        size: item.size,
        modified: item.deleted.try_into().unwrap_or(i64::MAX),
        created: 0,
    };
    let entries: Vec<Entry> = items.iter().map(entry).collect();
    let how = Arrangement {
        key: match sort {
            Sort::Name | Sort::Place => Key::Name,
            Sort::Deleted => Key::Modified,
            Sort::Size => Key::Size,
        },
        descending,
        then: Vec::new(),
        // Nothing may be left out here.
        show_hidden: true,
        filter: String::new(),
    };
    arrange(&entries, &how)
}

fn read(source: &dyn Source, stop: &dyn Fn() -> bool) -> Result<Contents, String> {
    let mut contents = Contents::default();
    let mut on_answer = |answer| match answer {
        Response::InBin(item) => contents.items.push(item),
        Response::Unreadable { place, message } => contents.problems.push(match place {
            place if place.as_os_str().is_empty() => message,
            place => format!("{}: {message}", place.display()),
        }),
        _ => {}
    };
    source.call(&Request::Bin, &mut on_answer, stop)?;
    Ok(contents)
}

/// Same names in the eyes of Windows.
fn key(path: &Path) -> String {
    path.to_string_lossy().to_lowercase()
}

/// Splits the chosen items into those whose place is free, and those where something is now.
/// Two items from the same place cannot both go back to it either.
fn split(items: Vec<BinItem>, exists: impl Fn(&Path) -> bool) -> (Vec<BinItem>, Vec<BinItem>) {
    let mut used = HashSet::new();
    items.into_iter().partition(|item| {
        let place = &item.original;
        !exists(place) && used.insert(key(place))
    })
}

/// Another name in the same folder for each, such as "a (2).txt".
fn beside(items: &[BinItem], exists: impl Fn(&Path) -> bool) -> Vec<(PathBuf, PathBuf)> {
    let mut used = HashSet::new();
    let mut pairs = Vec::new();
    for item in items {
        let place = &item.original;
        let name = place.file_name().unwrap_or_default();
        let (stem, ending) = match item.folder {
            true => (name, None),
            false => (place.file_stem().unwrap_or(name), place.extension()),
        };
        let free = (2..10_000).find_map(|number| {
            let mut name = stem.to_owned();
            name.push(format!(" ({number})"));
            if let Some(ending) = ending {
                name.push(".");
                name.push(ending);
            }
            let path = place.with_file_name(name);
            (!exists(&path) && !used.contains(&key(&path))).then_some(path)
        });
        if let Some(free) = free {
            used.insert(key(&free));
            pairs.push((item.bin.clone(), free));
        }
    }
    pairs
}

/// What came of putting items back.
#[derive(Default)]
struct Restored {
    back: Vec<PathBuf>,
    refused: Vec<Refusal>,
    /// Something is at their place now.
    taken: Vec<BinItem>,
    error: Option<String>,
    stopped: bool,
}

fn taken(path: &Path) -> bool {
    path.symlink_metadata().is_ok()
}

fn put_back(
    source: &dyn Source,
    pairs: Vec<(PathBuf, PathBuf)>,
    control: &Control,
    done: &mut Restored,
) {
    if pairs.is_empty() {
        return;
    }
    // The folder can be gone too. If it cannot be made, Windows says so for each item.
    for folder in pairs.iter().filter_map(|(_, to)| to.parent()) {
        let _ = std::fs::create_dir_all(folder);
    }
    let mut on_answer = |answer| {
        match answer {
            Response::Restored(path) => done.back.push(path),
            Response::Refused(refusal) => done.refused.push(refusal),
            _ => return,
        }
        control.advance(1);
    };
    // The host stops between two batches, so it is always known what is back.
    let stop = || control.is_cancelled();
    let result = source.call(&Request::Restore(pairs), &mut on_answer, &stop);
    done.error = result.err();
    done.stopped = control.is_cancelled();
}

impl Browser {
    fn shows_bin(&self) -> bool {
        let mut shown = self.panes.iter().map(|pane| &pane.tabs[pane.active]);
        shown.any(|tab| is_bin(&tab.path))
    }

    /// Reads the Recycle Bin again, if it is shown.
    pub fn refresh_bin(&mut self, cx: &mut Context<Self>) {
        if self.shows_bin() {
            self.read_bin(cx);
        }
    }

    pub fn read_bin(&mut self, cx: &mut Context<Self>) {
        self.trash.generation += 1;
        let generation = self.trash.generation;
        if self.trash.contents.items.is_empty() {
            self.trash.state = State::Reading;
        }
        let source = self.trash.source.clone();
        let (sort, descending) = (self.trash.sort, self.trash.descending);
        cx.spawn(async move |this, cx| {
            let work = async move {
                let contents = read(&*source, &|| false)?;
                let order = sorted(&contents.items, sort, descending);
                Ok::<_, String>((Arc::new(contents), order))
            };
            let result = cx.background_executor().spawn(work).await;
            let _ = this.update(cx, |this, cx| {
                if this.trash.generation != generation {
                    return;
                }
                match result {
                    Ok((contents, order)) => {
                        this.trash.show(contents, order);
                        this.trash.state = State::Ready;
                    }
                    Err(error) => {
                        this.trash.show(Arc::default(), Vec::new());
                        this.trash.state = State::Failed(error);
                    }
                }
                cx.notify();
            });
        })
        .detach();
    }

    pub fn sort_bin(&mut self, sort: Sort, cx: &mut Context<Self>) {
        let trash = &mut self.trash;
        // Dates and sizes begin with the newest and the largest.
        trash.descending = match trash.sort == sort {
            true => !trash.descending,
            false => matches!(sort, Sort::Deleted | Sort::Size),
        };
        trash.sort = sort;
        let (contents, descending) = (trash.contents.clone(), trash.descending);
        cx.spawn(async move |this, cx| {
            let of = contents.clone();
            let work = async move { sorted(&of.items, sort, descending) };
            let order = cx.background_executor().spawn(work).await;
            let _ = this.update(cx, |this, cx| {
                let trash = &mut this.trash;
                let wanted = (trash.sort, trash.descending) == (sort, descending);
                if wanted && Arc::ptr_eq(&trash.contents, &contents) {
                    trash.show(contents, order);
                    cx.notify();
                }
            });
        })
        .detach();
        cx.notify();
    }

    /// Commands that mean something else on this page. False for all others.
    pub fn run_in_bin(
        &mut self,
        command: Command,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        match command {
            Command::SelectAll => self.trash.marked = self.trash.order.iter().copied().collect(),
            Command::InvertSelection => {
                let trash = &mut self.trash;
                let order = trash.order.iter().copied();
                trash.marked = order.filter(|item| !trash.marked.contains(item)).collect();
            }
            Command::RestoreFromBin => self.restore_chosen(window, cx),
            // Everything here is deleted already, so there is only one way further.
            Command::Delete | Command::DeletePermanently => self.ask_to_remove(window, cx),
            _ => return false,
        }
        true
    }

    fn chosen_in_bin(&mut self) -> Option<Vec<BinItem>> {
        let chosen = self.trash.chosen();
        if chosen.is_empty() {
            self.message = Some("Select something first.".into());
            return None;
        }
        Some(chosen)
    }

    fn restore_chosen(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(chosen) = self.chosen_in_bin() else {
            return;
        };
        let source = self.trash.source.clone();
        self.run_counted(
            format!("Restoring {}", items_text(chosen.len())),
            Some(chosen.len() as u64),
            Counts::Items,
            window,
            cx,
            move |control| {
                let mut done = Restored::default();
                let (free, taken) = split(chosen, taken);
                let pairs = free.into_iter().map(|item| (item.bin, item.original));
                put_back(&*source, pairs.collect(), control, &mut done);
                done.taken = taken;
                done
            },
            Self::restored,
        );
    }

    fn restored(&mut self, done: Restored, window: &mut Window, cx: &mut Context<Self>) {
        let count = done.back.len();
        let problem = problem_text("Not restored", &done.refused, done.error.as_ref());
        let text = match (done.stopped, count) {
            (true, 0) => Some("Stopped. Nothing was changed.".to_owned()),
            (true, _) => Some(format!("Stopped. Restored {}.", items_text(count))),
            (false, 0) => None,
            (false, _) => Some(format!("Restored {}.", items_text(count))),
        };
        self.message = problem.or(text).map(Into::into);
        let action = Action {
            restored: done.back,
            ..Default::default()
        };
        let folders = action.folders();
        self.remember(action, cx);
        self.refresh(&folders, cx);
        self.read_bin(cx);
        let taken = done.taken;
        let Some(first) = taken.first().filter(|_| !done.stopped) else {
            return;
        };
        let title = match taken.len() {
            1 => format!("\"{}\" already exists", name_of(&first.original)),
            count => format!("{count} names already exist"),
        };
        let mut lines: Vec<String> = taken
            .iter()
            .take(5)
            .map(|item| item.original.display().to_string())
            .collect();
        if taken.len() > lines.len() {
            lines.push(format!("and {} more", taken.len() - lines.len()));
        }
        lines.push("What is there stays as it is. The restored items get a new name.".into());
        self.confirm(title, lines, "Keep both", window, cx, |this, window, cx| {
            let source = this.trash.source.clone();
            this.run_counted(
                format!("Restoring {}", items_text(taken.len())),
                Some(taken.len() as u64),
                Counts::Items,
                window,
                cx,
                move |control| {
                    let mut done = Restored::default();
                    put_back(&*source, beside(&taken, self::taken), control, &mut done);
                    done
                },
                Self::restored,
            );
        });
    }

    fn ask_to_remove(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(chosen) = self.chosen_in_bin() else {
            return;
        };
        let title = format!("Permanently delete {}?", items_text(chosen.len()));
        let names = chosen.iter().take(5);
        let mut lines: Vec<String> = names.map(|item| name_of(&item.original)).collect();
        if chosen.len() > lines.len() {
            lines.push(format!("and {} more", chosen.len() - lines.len()));
        }
        lines.push("This cannot be undone.".to_owned());
        let yes = "Delete permanently";
        self.confirm(title, lines, yes, window, cx, move |this, window, cx| {
            let source = this.trash.source.clone();
            let paths: Vec<PathBuf> = chosen.into_iter().map(|item| item.bin).collect();
            this.run_counted(
                format!("Deleting {}", items_text(paths.len())),
                Some(paths.len() as u64),
                Counts::Items,
                window,
                cx,
                move |control| {
                    let (mut removed, mut refused) = (0, Vec::new());
                    let mut on_answer = |answer| {
                        match answer {
                            Response::Removed(_) => removed += 1,
                            Response::Refused(refusal) => refused.push(refusal),
                            _ => return,
                        }
                        control.advance(1);
                    };
                    let request = Request::RemoveFromBin(paths);
                    let stop = || control.is_cancelled();
                    let result = source.call(&request, &mut on_answer, &stop);
                    (removed, refused, result.err(), control.is_cancelled())
                },
                |this, (removed, refused, error, stopped), _, cx| {
                    let problem = problem_text("Not deleted", &refused, error.as_ref());
                    let count = items_text(removed);
                    let done = match stopped {
                        true => format!("Stopped. Permanently deleted {count}."),
                        false => format!("Permanently deleted {count}."),
                    };
                    this.message = Some(problem.unwrap_or(done).into());
                    this.read_bin(cx);
                },
            );
        });
    }

    /// Counts first, because the question has to say how much will be gone.
    pub fn ask_to_empty_bin(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let source = self.trash.source.clone();
        self.run_task(
            "Reading the Recycle Bin",
            None,
            window,
            cx,
            move |control| read(&*source, &|| control.is_cancelled()),
            |this, contents, window, cx| {
                let contents = match contents {
                    Ok(contents) => contents,
                    Err(error) => {
                        let text = format!("The Recycle Bin cannot be read: {error}.");
                        this.message = Some(text.into());
                        return;
                    }
                };
                let count = contents.items.len();
                if count == 0 && contents.problems.is_empty() {
                    this.message = Some("The Recycle Bin is empty.".into());
                    return;
                }
                let bytes = contents.items.iter().map(|item| item.size).sum();
                let mut lines = vec![
                    format!("They use {}.", format::bytes(bytes)),
                    "This cannot be undone.".to_owned(),
                ];
                lines.extend(contents.problems);
                let title = format!("Permanently delete {}?", items_text(count));
                let yes = "Empty the Recycle Bin";
                this.confirm(title, lines, yes, window, cx, Self::empty_bin);
            },
        );
    }

    fn empty_bin(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let source = self.trash.source.clone();
        self.run_task(
            "Emptying the Recycle Bin",
            None,
            window,
            cx,
            move |control| {
                let stop = || control.is_cancelled();
                source.call(&Request::EmptyBin, &mut |_| {}, &stop)
            },
            |this, result, _, cx| {
                this.message = Some(match result {
                    Ok(()) => "The Recycle Bin is empty.".into(),
                    Err(error) => format!("Not everything is deleted: {error}.").into(),
                });
                this.refresh_bin(cx);
            },
        );
    }

    // ---- Keyboard and drawing ----

    pub fn on_bin_key(
        &mut self,
        event: &KeyDownEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let modifiers = event.keystroke.modifiers;
        if modifiers.alt || modifiers.platform {
            return;
        }
        let pick = match (modifiers.control, modifiers.shift) {
            (_, true) => Pick::Range,
            (true, false) => Pick::Keep,
            (false, false) => Pick::Only,
        };
        let (current, count) = (self.trash.current, self.trash.order.len());
        let at = current.unwrap_or(0);
        // The first arrow key selects the first item instead of skipping it.
        let forward = |step: usize| if current.is_some() { at + step } else { 0 };
        let (target, pick) = match direction::key(&event.keystroke.key) {
            "down" => (forward(1), pick),
            "up" => (at.saturating_sub(1), pick),
            "pagedown" => (forward(PAGE), pick),
            "pageup" => (at.saturating_sub(PAGE), pick),
            "home" => (0, pick),
            "end" => (count.saturating_sub(1), pick),
            "space" => (at, Pick::Toggle),
            "backspace" if !modifiers.modified() => {
                self.run(Command::Up, window, cx);
                return;
            }
            _ => return,
        };
        self.trash.pick(target, pick);
        if let Some(at) = self.trash.current {
            self.trash
                .scroll
                .scroll_to_item(at, ScrollStrategy::Nearest);
        }
        cx.stop_propagation();
        cx.notify();
    }

    #[cfg(test)]
    pub fn bin_problem(&self) -> Option<&str> {
        match &self.trash.state {
            State::Failed(error) => Some(error),
            _ => None,
        }
    }

    /// "3 items | 2 selected", for the line below the list.
    pub fn bin_status(&self) -> String {
        let count = tr(items_text(self.trash.order.len())).to_string();
        match self.trash.marked.len() {
            0 => count,
            marked => format!("{count}  |  {}", tr(format!("{marked} selected"))),
        }
    }

    pub fn render_bin(&self, pane: usize, window: &Window, cx: &mut Context<Self>) -> AnyElement {
        let trash = &self.trash;
        let muted = cx.theme().muted_foreground;
        let message = match &trash.state {
            State::Reading => Some("Reading the Recycle Bin...".to_owned()),
            State::Failed(error) => Some(format!("The Recycle Bin cannot be read: {error}.")),
            State::Ready if trash.order.is_empty() => Some("The Recycle Bin is empty.".to_owned()),
            State::Ready => None,
        };
        let action = |id: &'static str,
                      text: &'static str,
                      command: Command,
                      on: bool,
                      cx: &mut Context<Self>| {
            tool(id, text, cx)
                .debug_selector(move || id.to_owned())
                .when(!on, |button| button.opacity(0.4))
                .on_click(cx.listener(move |this, _, window, cx| {
                    this.activate_pane(pane, window, cx);
                    this.run(command, window, cx);
                }))
        };
        let (any, chosen) = (!trash.order.is_empty(), !trash.marked.is_empty());
        let bar = self
            .bar()
            .pt_3()
            .child(action(
                "bin-restore",
                "Restore",
                Command::RestoreFromBin,
                chosen,
                cx,
            ))
            .child(action(
                "bin-delete",
                "Delete permanently",
                Command::DeletePermanently,
                chosen,
                cx,
            ))
            .child(action(
                "bin-empty",
                "Empty the Recycle Bin",
                Command::EmptyBin,
                any,
                cx,
            ));
        // They are not in the list, and somebody could think that nothing is there.
        let problems = trash.contents.problems.iter().map(|problem| {
            div()
                .px_4()
                .pb_1()
                .text_sm()
                .text_color(cx.theme().danger)
                .child(problem.clone())
        });
        let with_place = self.pane_width(pane, window) >= ROOM_FOR_PLACE;
        let rows = uniform_list(
            ("bin-rows", pane),
            trash.order.len(),
            cx.processor(move |this, range: Range<usize>, _, cx| {
                range
                    .filter_map(|at| this.render_deleted(pane, at, with_place, cx))
                    .collect::<Vec<_>>()
            }),
        );
        let list = div()
            .flex_1()
            .min_h_0()
            .relative()
            .px_2()
            .child(rows.track_scroll(&trash.scroll).size_full())
            .vertical_scrollbar(&trash.scroll);
        div()
            .debug_selector(|| "bin".to_owned())
            .flex()
            .flex_1()
            .flex_col()
            .min_h_0()
            .child(bar)
            .children(problems)
            .map(|page| match message {
                Some(message) => page.child(
                    div()
                        .flex()
                        .flex_1()
                        .items_center()
                        .justify_center()
                        .text_color(muted)
                        .child(tr(message)),
                ),
                None => page
                    .child(self.render_bin_header(with_place, cx))
                    .child(list),
            })
            .into_any_element()
    }

    fn render_bin_header(&self, with_place: bool, cx: &mut Context<Self>) -> Div {
        let trash = &self.trash;
        let title = |id: &'static str, text: &'static str, sort: Sort, cx: &mut Context<Self>| {
            let on = trash.sort == sort;
            let arrow = match trash.descending {
                true => "\u{e70d}",
                false => "\u{e70e}",
            };
            let spoken = match (on, trash.descending) {
                (true, true) => format!("{}, {}", tr(text), tr("descending")),
                (true, false) => format!("{}, {}", tr(text), tr("ascending")),
                _ => tr(text).to_string(),
            };
            div()
                .id(id)
                .debug_selector(move || id.to_owned())
                .role(Role::ColumnHeader)
                .aria_label(spoken)
                .row()
                .items_center()
                .gap_1()
                .text_sm()
                .cursor_pointer()
                .child(tr(text))
                .children(on.then(|| icon(arrow).text_size(px(9.))))
                .on_click(cx.listener(move |this, _, _, cx| this.sort_bin(sort, cx)))
        };
        div()
            .row()
            .flex_none()
            .h(px(32.))
            .px_4()
            .gap_2()
            .items_center()
            .border_b_1()
            .border_color(cx.theme().border)
            .text_color(cx.theme().muted_foreground)
            .child(title("bin-by-name", "Name", Sort::Name, cx).flex_1())
            .when(with_place, |header| {
                header.child(title("bin-by-place", "Original place", Sort::Place, cx).flex_1())
            })
            .child(
                title("bin-by-date", "Date deleted", Sort::Deleted, cx)
                    .flex_none()
                    .w(px(DATE)),
            )
            .child(
                title("bin-by-size", "Size", Sort::Size, cx)
                    .flex_none()
                    .justify_end()
                    .w(px(SIZE)),
            )
    }

    fn render_deleted(
        &self,
        pane: usize,
        position: usize,
        with_place: bool,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        let item = self.trash.item(position)?;
        let theme = cx.theme();
        let selected = self.trash.is_marked(position);
        let current = self.trash.current == Some(position);
        let outlined = current && (!selected || self.trash.marked.len() > 1);
        let (active, ring) = (theme.list_active, theme.ring);
        let name = name_of(&item.original);
        let place = item.original.parent().unwrap_or(&item.original);
        let place = place.display().to_string();
        let picture = match item.folder {
            true => "folder".to_owned(),
            false => name_of_file(&item.original),
        };
        let date = format::date(item.deleted.try_into().unwrap_or(0));
        let spoken = format!("{name}, {place}, {date}");
        let press = |button: MouseButton, line: Stateful<Div>, cx: &mut Context<Self>| {
            line.on_mouse_down(
                button,
                cx.listener(move |this, event: &MouseDownEvent, window, cx| {
                    cx.stop_propagation();
                    this.activate_pane(pane, window, cx);
                    this.focus_list(window, cx);
                    let pick = if event.modifiers.shift {
                        Pick::Range
                    } else if event.modifiers.control {
                        Pick::Toggle
                    } else if this.trash.is_marked(position) {
                        // The others stay for the menu, or until the button is released.
                        Pick::Keep
                    } else {
                        Pick::Only
                    };
                    this.trash.pick(position, pick);
                    if button == MouseButton::Right {
                        this.open_menu(About::Items, None, event.position, window, cx);
                    }
                    cx.notify();
                }),
            )
        };
        let line = row(("deleted", position), cx)
            .debug_selector(move || format!("deleted-{position}"))
            .role(Role::ListBoxOption)
            .aria_label(spoken)
            .aria_selected(selected)
            .aria_position_in_set(position + 1)
            .aria_size_of_set(self.trash.order.len())
            .when(current, |line| line.aria_active_descendant())
            .border_1()
            .border_color(if outlined { ring } else { transparent_black() })
            .when(selected, |line| line.bg(active));
        let line = press(MouseButton::Left, line, cx);
        let line = press(MouseButton::Right, line, cx)
            .on_click(cx.listener(move |this, event: &ClickEvent, _, cx| {
                let modifiers = event.modifiers();
                if !modifiers.shift && !modifiers.control {
                    this.trash.pick(position, Pick::Only);
                }
                if event.click_count() == 2 {
                    this.message = Some("Restore it to open it.".into());
                }
                cx.notify();
            }))
            .child(symbol(&picture, 18.))
            .child(div().flex_1().min_w_0().truncate().child(name))
            .when(with_place, |line| line.child(text_of_place(place, cx)))
            .child(cell(date, px(DATE), cx))
            .child(cell(format::bytes(item.size), px(SIZE), cx).text_end());
        Some(line.into_any_element())
    }
}

fn text_of_place(place: String, cx: &App) -> Div {
    div()
        .flex_1()
        .min_w_0()
        .truncate()
        .text_color(cx.theme().muted_foreground)
        .child(place)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn item(bin: &str, original: &str, deleted: u64, size: u64) -> BinItem {
        BinItem {
            bin: bin.into(),
            original: original.into(),
            deleted,
            size,
            folder: false,
        }
    }

    /// Is told to stop after its first answer, as if the user pressed the button then.
    struct Stopped(Arc<Control>);

    impl Source for Stopped {
        fn call(
            &self,
            request: &Request,
            on_answer: &mut dyn FnMut(Response),
            stop: &dyn Fn() -> bool,
        ) -> Result<(), String> {
            let Request::Restore(pairs) = request else {
                panic!("only restoring is tried here");
            };
            for (_, to) in pairs.iter().take_while(|_| !stop()) {
                on_answer(Response::Restored(to.clone()));
                self.0.cancel();
            }
            Ok(())
        }
    }

    #[test]
    fn what_was_restored_before_stopping_is_known() {
        let folder = tempfile::tempdir().unwrap();
        let place = |name: &str| folder.path().join("back").join(name);
        let pairs = vec![("1".into(), place("a")), ("2".into(), place("b"))];
        let control = Arc::new(Control::default());
        let mut done = Restored::default();
        put_back(&Stopped(control.clone()), pairs, &control, &mut done);
        assert_eq!(done.back, [place("a")]);
        assert!(done.stopped && done.error.is_none());
        assert_eq!(control.bytes(), 1);
    }

    #[test]
    fn the_bin_is_no_real_folder() {
        assert!(is_bin(&bin()) && !crate::home::is_home(&bin()));
        assert!(std::fs::create_dir(bin()).is_err());
        assert_eq!(apilage_fs::shares::parent(&bin()), None);
    }

    #[test]
    fn nothing_that_exists_is_in_the_way_of_a_restored_item() {
        let items = vec![
            item("1", r"C:\a\free.txt", 1, 0),
            item("2", r"C:\a\taken.txt", 2, 0),
            item("3", r"C:\a\FREE.txt", 3, 0),
        ];
        let exists = |path: &Path| {
            [r"C:\a\taken.txt", r"C:\a\taken (2).txt"].contains(&path.to_str().unwrap())
        };
        let (free, taken) = split(items, exists);
        let names = |items: &[BinItem]| -> Vec<String> {
            items.iter().map(|i| i.bin.display().to_string()).collect()
        };
        assert_eq!(
            (names(&free), names(&taken)),
            (vec!["1".into()], vec!["2".into(), "3".into()])
        );
        let pairs = beside(&taken, exists);
        let to: Vec<_> = pairs.iter().map(|(_, to)| to.to_str().unwrap()).collect();
        assert_eq!(to, [r"C:\a\taken (3).txt", r"C:\a\FREE (2).txt"]);
        // Two with the same name get different ones.
        let twice = [taken[0].clone(), taken[0].clone()];
        let pairs = beside(&twice, exists);
        assert_ne!(pairs[0].1, pairs[1].1);
        // The dot in the name of a folder starts no ending.
        let folder = BinItem {
            folder: true,
            ..item("4", r"C:\a\v1.5", 0, 0)
        };
        assert_eq!(beside(&[folder], exists)[0].1, Path::new(r"C:\a\v1.5 (2)"));
    }

    #[test]
    fn items_are_sorted_by_every_column() {
        let items = [
            item("0", r"C:\b\file 10.txt", 5, 100),
            item("1", r"C:\a\file 2.txt", 9, 300),
            item("2", r"D:\x\a.txt", 7, 200),
        ];
        assert_eq!(sorted(&items, Sort::Name, false), [2, 1, 0]);
        assert_eq!(sorted(&items, Sort::Place, false), [1, 0, 2]);
        assert_eq!(sorted(&items, Sort::Deleted, true), [1, 2, 0]);
        assert_eq!(sorted(&items, Sort::Size, true), [1, 2, 0]);
        // Hidden and unfinished names are shown here too.
        let odd = [item("0", r"C:\.apilage-c1.part", 0, 0)];
        assert_eq!(sorted(&odd, Sort::Name, false), [0]);
    }
}
