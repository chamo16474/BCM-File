// Copyright (c) 2026 Buddhimal Chamod Madagedara. MIT License.

//! The search window. Names come from the index at once. Contents, and folders that are not
//! in the index, are searched while the first results are already shown.

use std::ops::Range;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use apilage_core::old_name;
use apilage_core::settings::SavedSearch;
use apilage_fs::entry::{Entry, now_and_midnight};
use apilage_fs::listing::Cancel;
use apilage_fs::places::{self, DriveKind};
use apilage_search::content::{Line, search_files, walk};
use apilage_search::{Found, Query, Service};
use gpui::{
    AnyElement, Context, Entity, MouseButton, MouseDownEvent, Role, ScrollStrategy, SharedString,
    UniformListScrollHandle, Window, div, prelude::*, px, uniform_list,
};
use gpui_component::ActiveTheme;
use gpui_component::input::{Input, InputEvent, InputState};
use gpui_component::scroll::ScrollableElement;

use crate::background::Index;
use crate::browser::{Browser, Overlay, WAIT, lock};
use crate::context::About;
use crate::direction::Directed as _;
use crate::format;
use crate::launch;
use crate::signal::Signal;
use crate::tab::name_of;
use crate::ui::{button, icon};

const SHOWN: usize = 500;
/// The most files whose content is searched when no folder is given.
const CONTENT_FILES: usize = 50_000;
/// Waits for the user to stop typing before the disk is used.
const TYPING: Duration = Duration::from_millis(250);
const LOOK: Duration = Duration::from_millis(100);

const HELP: [(&str, &str); 7] = [
    ("report 2026", "all words, in any order"),
    ("*.pdf   ext:jpg,png", "file types"),
    ("kind:image", "also video, audio, document, code, folder"),
    ("size:>10mb   size:1mb..5mb", "size"),
    ("modified:today   modified:>2026-01-31", "date"),
    ("content:\"some text\"", "text inside files"),
    (
        "-draft   \"exact text\"   path:work   re:^a.*z",
        "more filters",
    ),
];

#[derive(Clone)]
pub struct Match {
    pub found: Found,
    pub line: Option<Line>,
}

pub struct Finder {
    pub input: Entity<InputState>,
    /// Finds folders to go to, instead of files.
    pub jump: bool,
    /// Searches only here.
    pub folder: Option<PathBuf>,
    pub results: Vec<Match>,
    pub total: usize,
    pub chosen: usize,
    pub problem: Option<String>,
    pub running: bool,
    pub service: Option<Arc<Service>>,
    store: PathBuf,
    cancel: Cancel,
    scroll: UniformListScrollHandle,
}

/// What a search has found so far.
#[derive(Default)]
struct Progress {
    results: Vec<Match>,
    total: usize,
    done: bool,
}

pub const HINT: &str = "Search. Try: report kind:document modified:week";
const FOLDER_HINT: &str = "Jump to a folder. Try parts of its path, such as: work reports";

/// The usual folders first, then the others that were found.
fn with_own(own: &[Match], found: Vec<Match>, total: usize) -> (Vec<Match>, usize) {
    if own.is_empty() {
        return (found, total);
    }
    let is_own = |path: &Path| own.iter().any(|other| other.found.path == path);
    let count = found.len();
    let others: Vec<Match> = found
        .into_iter()
        .filter(|m| !is_own(&m.found.path))
        .collect();
    let total = total - (count - others.len()) + own.len();
    (own.iter().cloned().chain(others).collect(), total)
}

impl Finder {
    pub fn new(input: Entity<InputState>, store: PathBuf) -> Self {
        Self {
            input,
            jump: false,
            folder: None,
            results: Vec::new(),
            total: 0,
            chosen: 0,
            problem: None,
            running: false,
            service: None,
            store,
            cancel: Cancel::default(),
            scroll: UniformListScrollHandle::new(),
        }
    }
}

/// Runs on a background thread until everything is found or it is cancelled.
fn search(
    query: &Query,
    folder: Option<&Path>,
    service: Option<&Service>,
    cancel: &Cancel,
    progress: &Mutex<Progress>,
) {
    let add = |results: Vec<Match>| {
        let mut progress = lock(progress);
        progress.total += results.len();
        let room = SHOWN.saturating_sub(progress.results.len());
        progress.results.extend(results.into_iter().take(room));
    };
    let service = service.filter(|service| match folder {
        Some(folder) => service.is_ready() && service.covers(folder),
        None => true,
    });
    if let Some(service) = service {
        let mut query = query.clone();
        if let Some(folder) = folder {
            query.within(folder);
        }
        let limit = match query.content {
            Some(_) => CONTENT_FILES,
            None => SHOWN,
        };
        let (found, total) = {
            let index = service.index();
            let hits = index.search(&query, limit);
            let found = hits.best.iter().filter_map(|hit| index.found(hit.id.0));
            (found.collect::<Vec<_>>(), hits.total)
        };
        match &query.content {
            Some(pattern) => search_files(&found, pattern, cancel, |found, line| {
                add(vec![Match {
                    found: found.clone(),
                    line: Some(line),
                }]);
            }),
            None => {
                add(found
                    .into_iter()
                    .map(|found| Match { found, line: None })
                    .collect());
                lock(progress).total = total;
            }
        }
    } else if let Some(folder) = folder {
        walk(folder, query, cancel, |found| {
            add(found
                .into_iter()
                .map(|(found, line)| Match { found, line })
                .collect());
        });
    }
}

impl Browser {
    /// Prepares the instant search in the background.
    pub fn start_index(&mut self, cx: &mut Context<Self>) {
        let mut roots = self.settings.search_folders.clone();
        let file = self.finder.store.join("names.apfi");
        let old = self.finder.store.join(old_name::INDEX);
        let last = cx.try_global::<Index>().and_then(|index| index.0.clone());
        cx.spawn(async move |this, cx| {
            let work = async move {
                if !file.exists() {
                    // Otherwise the whole disk would be read again.
                    let _ = std::fs::rename(old, &file);
                }
                if roots.is_empty() {
                    let drives = places::drives().into_iter();
                    let local = drives.filter(|drive| drive.kind == DriveKind::Local);
                    roots = local.map(|drive| drive.root).collect();
                }
                // The one from the last window has followed all changes.
                match last {
                    Some(service) if service.roots() == roots => service,
                    _ => Arc::new(Service::start(roots, file)),
                }
            };
            let service = cx.background_executor().spawn(work).await;
            let _ = this.update(cx, |this, cx| {
                if cx.has_global::<Index>() {
                    cx.global_mut::<Index>().0 = Some(service.clone());
                }
                this.finder.service = Some(service);
            });
        })
        .detach();
    }

    pub fn open_search(
        &mut self,
        folder: Option<PathBuf>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.finder.folder = folder;
        self.show_finder(false, window, cx);
    }

    pub fn open_jump(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.finder.folder = None;
        self.show_finder(true, window, cx);
    }

    /// Searches everywhere for something that was not typed here.
    pub fn search_for(&mut self, text: String, window: &mut Window, cx: &mut Context<Self>) {
        self.finder
            .input
            .update(cx, |input, cx| input.set_value(text, window, cx));
        self.open_search(None, window, cx);
    }

    fn show_finder(&mut self, jump: bool, window: &mut Window, cx: &mut Context<Self>) {
        self.overlay = Overlay::Search;
        if self.finder.jump != jump {
            self.finder.jump = jump;
            self.finder.input.update(cx, |input, cx| {
                let hint = if jump { FOLDER_HINT } else { HINT };
                input.set_placeholder(hint, window, cx);
                input.set_value("", window, cx);
            });
        }
        self.finder.input.update(cx, |input, cx| {
            input.focus(window, cx);
            input.select_all(window, cx);
        });
        self.start_search(cx);
    }

    pub fn stop_search(&mut self) {
        self.finder.cancel.cancel();
        self.finder.running = false;
    }

    pub fn on_search_input(
        &mut self,
        _: &Entity<InputState>,
        event: &InputEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        match event {
            InputEvent::Change if self.overlay == Overlay::Search => self.start_search(cx),
            InputEvent::PressEnter { secondary, .. } => {
                self.open_result(self.finder.chosen, *secondary, window, cx);
            }
            _ => {}
        }
    }

    fn start_search(&mut self, cx: &mut Context<Self>) {
        self.stop_search();
        cx.notify();
        let text = self.finder.input.read(cx).value().to_string();
        let (now, midnight) = now_and_midnight();
        self.finder.problem = None;
        let own = match self.finder.jump {
            true => self.usual_folders(&text),
            false => Vec::new(),
        };
        let query = match Query::parse(&text, now, midnight) {
            _ if self.finder.jump => Query::folder(&text),
            Ok(query) => query,
            Err(error) => {
                self.finder.problem = Some(error.to_string());
                return;
            }
        };
        if query.is_empty() {
            self.finder.total = own.len();
            self.finder.results = own;
            self.finder.chosen = 0;
            return;
        }
        let cancel = Cancel::default();
        self.finder.cancel = cancel.clone();
        self.finder.running = true;
        let folder = self.finder.folder.clone();
        let service = self.finder.service.clone();
        // Without a complete index, a search everywhere has to be repeated later.
        let too_early = folder.is_none() && !service.as_ref().is_some_and(|s| s.is_ready());
        let from_index = query.content.is_none()
            && service.as_ref().is_some_and(|service| match &folder {
                Some(folder) => service.is_ready() && service.covers(folder),
                None => true,
            });
        let progress = Arc::new(Mutex::new(Progress::default()));
        let place = progress.clone();
        cx.spawn(async move |this, cx| {
            if !from_index {
                cx.background_executor().timer(TYPING).await;
            }
            if cancel.is_cancelled() {
                return;
            }
            let stop = cancel.clone();
            // Not on the shared threads: a slow share would keep them busy.
            let ready = Signal::default();
            let end = ready.at_end();
            std::thread::spawn(move || {
                let _end = end;
                search(&query, folder.as_deref(), service.as_deref(), &stop, &place);
                lock(&place).done = true;
            });
            let mut first = true;
            loop {
                // The index answers at once, and then for the last time.
                match from_index {
                    true => ready.wait(WAIT, cx).await,
                    false => ready.wait(LOOK, cx).await,
                }
                if cancel.is_cancelled() {
                    return;
                }
                let (results, total, done) = {
                    let progress = lock(&progress);
                    if from_index && !progress.done {
                        // The old results stay for the moment, so nothing flickers.
                        continue;
                    }
                    (progress.results.clone(), progress.total, progress.done)
                };
                let (results, total) = with_own(&own, results, total);
                let shown = this.update(cx, |this, cx| {
                    let finder = &mut this.finder;
                    if first {
                        finder.chosen = 0;
                        finder.scroll.scroll_to_item(0, ScrollStrategy::Top);
                    }
                    finder.results = results;
                    finder.total = total;
                    finder.running = !done;
                    cx.notify();
                });
                first = false;
                if shown.is_err() {
                    return;
                }
                if done && !too_early {
                    return;
                }
                if done {
                    break;
                }
            }
            loop {
                cx.background_executor().timer(LOOK).await;
                if cancel.is_cancelled() {
                    return;
                }
                let again = this.update(cx, |this, cx| {
                    let ready = this.finder.service.as_ref().is_some_and(|s| s.is_ready());
                    if ready {
                        this.start_search(cx);
                    }
                    ready
                });
                if !matches!(again, Ok(false)) {
                    return;
                }
            }
        })
        .detach();
    }

    /// Folders that the user opened lately or marked as favorites.
    fn usual_folders(&self, text: &str) -> Vec<Match> {
        const DIRECTORY: u32 = 0x10;
        let text = text.replace('/', "\\").to_lowercase();
        let known = self.settings.recent.iter().chain(&self.settings.favorites);
        let mut folders: Vec<&PathBuf> = Vec::new();
        for folder in known {
            let path = folder.to_string_lossy().to_lowercase();
            if !folders.contains(&folder) && text.split_whitespace().all(|w| path.contains(w)) {
                folders.push(folder);
            }
        }
        let found = folders.into_iter().map(|path| Match {
            found: Found {
                entry: Entry {
                    name: name_of(path).into(),
                    attributes: DIRECTORY,
                    reparse_tag: 0,
                    size: 0,
                    modified: 0,
                    created: 0,
                },
                path: path.clone(),
            },
            line: None,
        });
        found.collect()
    }

    /// The arrow keys, in the command palette and in the search window.
    pub fn move_choice(&mut self, step: isize, cx: &mut Context<Self>) {
        if self.overlay != Overlay::Search {
            self.move_palette(step, cx);
            return;
        }
        let count = self.finder.results.len();
        if count > 0 {
            let next = (self.finder.chosen as isize + step).rem_euclid(count as isize);
            self.finder.chosen = next as usize;
            self.finder
                .scroll
                .scroll_to_item(self.finder.chosen, ScrollStrategy::Nearest);
            cx.notify();
        }
    }

    /// Opens a result, or shows it in its folder.
    fn open_result(
        &mut self,
        index: usize,
        show: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(result) = self.finder.results.get(index).cloned() else {
            return;
        };
        self.dismiss(window, cx);
        let path = result.found.path;
        if show {
            self.show_item(&path, window, cx);
        } else if result.found.entry.is_dir() {
            self.navigate(path, window, cx);
        } else {
            self.start("Cannot open the file", cx, move || launch::open(&path));
        }
    }

    /// Goes to the folder of an item and selects it.
    pub fn show_item(&mut self, path: &Path, window: &mut Window, cx: &mut Context<Self>) {
        let Some(folder) = path.parent() else {
            return;
        };
        self.navigate(folder.to_owned(), window, cx);
        self.tab_mut().reselect = path.file_name().map(|name| name.to_owned());
    }

    fn save_search(&mut self, cx: &mut Context<Self>) {
        let search = SavedSearch {
            text: self.finder.input.read(cx).value().trim().to_owned(),
            folder: self.finder.folder.clone(),
        };
        let saved = &mut self.settings.saved_searches;
        match saved.iter().position(|other| *other == search) {
            Some(at) => drop(saved.remove(at)),
            None if search.text.is_empty() => {}
            None => saved.push(search),
        }
        self.save(cx);
        cx.notify();
    }

    fn use_saved_search(&mut self, index: usize, window: &mut Window, cx: &mut Context<Self>) {
        let Some(search) = self.settings.saved_searches.get(index).cloned() else {
            return;
        };
        self.finder.folder = search.folder;
        self.finder.input.update(cx, |input, cx| {
            input.set_value(search.text, window, cx);
            input.focus(window, cx);
        });
        self.start_search(cx);
    }

    pub fn render_search(&self, cx: &mut Context<Self>) -> AnyElement {
        let finder = &self.finder;
        let muted = cx.theme().muted_foreground;
        let text = finder.input.read(cx).value().trim().to_owned();
        let place = match &finder.folder {
            Some(folder) => format!("In {}", name_of(folder)),
            None => "Everywhere".to_owned(),
        };
        let here = self.tab().path.clone();
        let saved = self
            .settings
            .saved_searches
            .iter()
            .any(|search| search.text == text && search.folder == finder.folder);
        let count = finder.results.len();
        let jump = finder.jump;
        let status = match (&finder.problem, &finder.service) {
            _ if jump && text.is_empty() => "Folders you used lately".to_owned(),
            (Some(problem), _) => problem.clone(),
            _ if text.is_empty() => String::new(),
            (_, Some(service)) if finder.folder.is_none() && !service.is_ready() => {
                let (found, known) = (service.scanned(), service.index().len());
                match known {
                    0 => format!("Reading the drives for the first time: {found} items so far"),
                    _ => format!("{} found. The index is being updated.", finder.total),
                }
            }
            _ if finder.running => format!("{} found, still searching...", finder.total),
            _ if finder.total > count => format!("{} found, the best {count}", finder.total),
            _ => format!("{} found", finder.total),
        };
        let content = if text.is_empty() && !jump {
            self.render_search_help(cx)
        } else {
            let rows = uniform_list(
                "results",
                count,
                cx.processor(|this, range: Range<usize>, _, cx| {
                    let rows = range.filter_map(|index| this.render_result(index, cx));
                    let rows = rows.collect::<Vec<_>>();
                    this.follow_thumbnails(cx);
                    rows
                }),
            );
            div()
                .flex_none()
                .h(px(430.))
                .relative()
                .px_2()
                .child(rows.track_scroll(&finder.scroll).size_full())
                .vertical_scrollbar(&finder.scroll)
                .into_any_element()
        };
        div()
            .flex()
            .flex_col()
            .min_h_0()
            .child(
                div()
                    .row()
                    .flex_none()
                    .items_center()
                    .gap_2()
                    .p_2()
                    .child(icon(if jump { "\u{e8f0}" } else { "\u{e721}" }).text_color(muted))
                    .child(div().flex_1().child(Input::new(&finder.input)))
                    .when(!jump, |row| {
                        row.child(
                            button("search-place", "Search here or everywhere", cx)
                                .px_2()
                                .h(px(30.))
                                .text_sm()
                                .border_color(cx.theme().border)
                                .on_click(cx.listener(move |this, _, _, cx| {
                                    this.finder.folder = match this.finder.folder {
                                        Some(_) => None,
                                        None => Some(here.clone()),
                                    };
                                    this.start_search(cx);
                                }))
                                .child(place),
                        )
                    })
                    .when(!jump, |row| {
                        row.child(
                            button("save-search", "Save this search, or remove it", cx)
                                .debug_selector(|| "save-search".to_owned())
                                .size(px(30.))
                                .on_click(cx.listener(|this, _, _, cx| this.save_search(cx)))
                                .child(icon(if saved { "\u{e735}" } else { "\u{e734}" })),
                        )
                    }),
            )
            .child(content)
            .child(
                div()
                    .row()
                    .flex_none()
                    .justify_between()
                    .px_3()
                    .py_1()
                    .text_xs()
                    .text_color(muted)
                    .child(status)
                    .child("Enter: open    Ctrl+Enter: show in its folder"),
            )
            .into_any_element()
    }

    fn render_search_help(&self, cx: &mut Context<Self>) -> AnyElement {
        let (hover, muted) = (cx.theme().list_hover, cx.theme().muted_foreground);
        let searches = self.settings.saved_searches.iter().enumerate();
        let saved: Vec<_> = searches
            .map(|(index, search)| {
                let place = match &search.folder {
                    Some(folder) => format!("in {}", name_of(folder)),
                    None => "everywhere".to_owned(),
                };
                div()
                    .id(("saved", index))
                    .role(Role::ListBoxOption)
                    .aria_label(search.text.clone())
                    .row()
                    .items_center()
                    .gap_2()
                    .h(px(32.))
                    .px_2()
                    .rounded(px(6.))
                    .cursor_pointer()
                    .hover(move |style| style.bg(hover))
                    .on_click(cx.listener(move |this, _, window, cx| {
                        this.use_saved_search(index, window, cx);
                    }))
                    .child(icon("\u{e735}").text_color(cx.theme().primary))
                    .child(search.text.clone())
                    .child(div().text_sm().text_color(muted).child(place))
            })
            .collect();
        let help = HELP.iter().map(|(example, meaning)| {
            div()
                .row()
                .gap_3()
                .px_2()
                .text_sm()
                .child(div().w(px(330.)).flex_none().child(*example))
                .child(div().text_color(muted).child(*meaning))
        });
        div()
            .id("search-help")
            .px_2()
            .pb_2()
            .flex()
            .flex_col()
            .gap_1()
            .overflow_y_scroll()
            .children(saved)
            .children(help)
            .into_any_element()
    }

    fn render_result(&self, index: usize, cx: &mut Context<Self>) -> Option<AnyElement> {
        let Match { found, line } = self.finder.results.get(index)?;
        let theme = cx.theme();
        let (hover, active, muted) = (theme.list_hover, theme.list_active, theme.muted_foreground);
        let chosen = index == self.finder.chosen;
        let name: SharedString = found.entry.name.to_string_lossy().into_owned().into();
        let folder = found.path.parent().unwrap_or(&found.path);
        let below = match line {
            Some(line) => format!("{}: {}", line.number, line.text),
            None => folder.to_string_lossy().into_owned(),
        };
        let path = found.path.clone();
        let about = if found.entry.is_dir() {
            About::Place
        } else {
            About::FoundFile
        };
        Some(
            div()
                .id(("result", index))
                .debug_selector(|| format!("result-{index}"))
                .role(Role::ListBoxOption)
                .aria_label(name.clone())
                .aria_description(folder.to_string_lossy().into_owned())
                .aria_selected(chosen)
                .when(chosen, |row| row.aria_active_descendant().bg(active))
                .when(!chosen, |row| row.hover(move |style| style.bg(hover)))
                .row()
                .items_center()
                .gap_3()
                .h(px(46.))
                .w_full()
                .px_2()
                .rounded(px(6.))
                .cursor_pointer()
                .on_click(
                    cx.listener(move |this, event: &gpui::ClickEvent, window, cx| {
                        this.open_result(index, event.modifiers().control, window, cx);
                    }),
                )
                .on_mouse_down(
                    MouseButton::Right,
                    cx.listener(move |this, event: &MouseDownEvent, window, cx| {
                        cx.stop_propagation();
                        this.dismiss(window, cx);
                        this.open_menu(about, Some(&path), event.position, window, cx);
                    }),
                )
                .child(self.item_symbol(folder, &found.entry, 28.))
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .child(div().truncate().child(name))
                        .child(div().truncate().text_xs().text_color(muted).child(below)),
                )
                .child(
                    div()
                        .flex_none()
                        .text_xs()
                        .text_color(muted)
                        .child(format::date(found.entry.modified)),
                )
                .child(
                    div()
                        .flex_none()
                        .w(px(70.))
                        .text_end()
                        .text_xs()
                        .text_color(muted)
                        .child(format::size(&found.entry)),
                )
                .into_any_element(),
        )
    }
}
