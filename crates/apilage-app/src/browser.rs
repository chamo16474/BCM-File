// Copyright (c) 2026 Buddhimal Chamod Madagedara. MIT License.

//! The main window's state, its inputs and its settings. What it does is in the modules below,
//! and drawing is in `ui`.

mod commands;
mod loading;
mod look;
mod navigation;
mod visited;

use std::cell::RefCell;
use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::Duration;

use apilage_core::command::Command;
use apilage_core::marks::Marks;
use apilage_core::settings::{
    Backdrop, Column, PaneSession, Session, Settings, SettingsFile, SortKey,
};
use apilage_fs::places::{CloudAccount, Drive, Known};
use apilage_fs::shares;
use apilage_fs::worker::Workers;
use apilage_ops::journal::Recovered;
use apilage_ops::{Operation, Queue};
use gpui::{
    AnyWindowHandle, AppContext as _, Bounds, Context, Entity, FocusHandle, Pixels, RenderImage,
    ScrollHandle, ScrollStrategy, SharedString, Subscription, UniformListScrollHandle, Window, px,
};
use gpui_component::input::{InputEvent, InputState};

use crate::apart::Opening;
use crate::appearance::{Conditions, Palette};
use crate::archives::{self, Archives};
use crate::background::Hidden;
use crate::columns::MovedBorder;
use crate::conflicts::Choosing;
use crate::context::{self, ContextMenu};
use crate::drag::Source;
use crate::form::Form;
use crate::history::{self, History, Shell};
use crate::home::home;
use crate::language::tr;
use crate::motion::Motion;
use crate::naming::{NameField, Naming};
use crate::operations::{Confirmation, Copied, Rate, join_line};
use crate::pages::Page;
use crate::preview::{Preview, Thumbnails};
use crate::remote::Remote;
use crate::repository::Repository;
use crate::search::{self, Finder};
use crate::settings_page::SettingsPage;
use crate::spring::Spring;
use crate::tab::{Pick, Tab};
use crate::taskbar::Taskbar;
use crate::tasks::Task;
use crate::trash::{self, Trash};
use crate::typed::Typed;
use crate::views::Level;
use crate::wallpaper::Wallpaper;
use crate::zoom::Wheel;

use visited::Visited;

pub use commands::works_in_archives;

/// After this time a silent location is shown as not responding.
const SLOW: Duration = Duration::from_secs(5);
/// A thread rings when it has something. This is for the case that it never does.
pub const WAIT: Duration = Duration::from_millis(500);
pub const POLL_LOADING: Duration = Duration::from_millis(8);
pub const MOST_PANES: usize = 4;

pub struct Pane {
    pub tabs: Vec<Tab>,
    pub active: usize,
    pub focus: FocusHandle,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Overlay {
    None,
    Palette,
    About,
    Name,
    /// Asks before deleting permanently.
    Delete,
    /// A question of the job with this ID.
    Question(u64),
    /// All names that are taken, before the job of `choosing` begins.
    Conflicts,
    /// Asks before stopping running operations.
    Quit,
    /// The right-click menu.
    Menu,
    Search,
    /// The large preview of the selected item.
    Preview,
    Settings,
    /// Asks what `confirmation` says.
    Confirm,
    /// The questions of a tool.
    Form,
    /// What a tool has found.
    Page,
}

/// One visible line of the folder tree.
pub struct TreeRow {
    pub path: PathBuf,
    pub label: String,
    pub depth: usize,
    pub expanded: bool,
}

/// The line of the sidebar that the arrow keys start from. It is found again when lines above it
/// come or go.
#[derive(Clone, Default)]
pub struct PlaceMark {
    /// Where it was. Counts if the line is gone.
    pub position: usize,
    pub section: &'static str,
    pub depth: usize,
    pub path: PathBuf,
}

/// What the command line asks for.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Start {
    /// Each is opened in its own tab.
    pub folders: Vec<PathBuf>,
    /// Shown in its folder.
    pub select: Option<PathBuf>,
    pub search: Option<String>,
    /// Opens nothing. The running program ends as soon as it has no window.
    pub ends: bool,
}

pub struct Browser {
    pub settings: Settings,
    file: Arc<Mutex<SettingsFile>>,
    pub settings_path: PathBuf,
    pub journals: PathBuf,
    /// The newest settings. A save always writes these, so saves cannot go backwards.
    latest: Arc<Mutex<Settings>>,
    pub workers: Arc<Workers>,
    pub panes: Vec<Pane>,
    pub active_pane: usize,
    visited: Visited,
    pub motion: Motion,
    next_id: u64,
    pub drives: Vec<Drive>,
    pub accounts: Vec<CloudAccount>,
    /// Linux systems on this computer.
    pub linux: Vec<CloudAccount>,
    /// Phones, cameras and players that are connected with a cable.
    pub phones: Vec<String>,
    expanded: HashSet<PathBuf>,
    children: HashMap<PathBuf, Vec<String>>,
    /// The colors in use, and the backdrop. `Solid` if nothing shines through.
    palette: Palette,
    backdrop: Option<(Backdrop, u32)>,
    pub wallpaper: Wallpaper,
    pub conditions: Conditions,
    pub overlay: Overlay,
    pub palette_selected: usize,
    pub editing_path: bool,
    pub filtering: bool,
    pub resizing_sidebar: bool,
    /// Turned with Ctrl, for larger and smaller items.
    pub wheel: Wheel,
    pub moved_border: Option<MovedBorder>,
    pub message: Option<SharedString>,
    pub path_input: Entity<InputState>,
    pub filter_input: Entity<InputState>,
    pub sidebar_input: Entity<InputState>,
    pub place: PlaceMark,
    pub tree_focus: FocusHandle,
    pub tree_scroll: ScrollHandle,
    pub about_focus: FocusHandle,
    /// The 3D folder, while the About window shows it.
    pub stage: Option<apilage_scene::Stage>,
    pub palette_input: Entity<InputState>,
    pub palette_scroll: UniformListScrollHandle,
    pub queue: Queue,
    pub shell: Shell,
    /// Its own process, because third-party extensions run there.
    pub menu_shell: Shell,
    pub network_shell: Shell,
    pub context: Option<ContextMenu>,
    pub menu_focus: FocusHandle,
    /// How much Windows added to the last menu, to leave room for it.
    pub menu_extra: f32,
    /// What "New" of Windows had the last time.
    pub new_items: Vec<apilage_shell_host::MenuItem>,
    /// Where the button "New" was drawn, for its list.
    pub menu_places: Rc<RefCell<HashMap<Command, Bounds<Pixels>>>>,
    /// What the running command applies to, instead of the selection.
    pub acting_on: Option<Vec<PathBuf>>,
    /// `acting_on` is not in the shown folder: a place in the sidebar, or a found file.
    pub acting_elsewhere: bool,
    /// `acting_on` is one file, not a folder or the selection.
    pub acting_on_file: bool,
    /// What is being dragged inside the window.
    pub dragged: Vec<PathBuf>,
    pub dragged_from: Option<Source>,
    pub spring: Spring,
    /// A tab that is dragged and has left the window.
    pub tab_outside: Option<u64>,
    pub history: History,
    /// The items to be deleted cannot go to the Recycle Bin.
    pub no_bin: bool,
    /// True while a task looks at the queue.
    pub following: bool,
    /// The window closes once all operations have stopped.
    pub quitting: bool,
    /// Set while the window is only there for what still runs in it.
    pub hidden: Option<Hidden>,
    /// The question about closing the window can offer to go on in the background.
    pub may_stay: bool,
    /// The program ends with this window, whatever the setting is.
    pub completely: bool,
    /// Finished jobs that were already dealt with.
    pub reported: HashSet<u64>,
    pub rates: HashMap<u64, Rate>,
    /// Jobs that move cut files, with the number of the clipboard content.
    pub cuts: HashMap<u64, u32>,
    /// The beginning of a name, typed into the list.
    pub typed: Typed,
    pub naming: Option<Naming>,
    /// Counts only while `naming` is set.
    pub name_field: NameField,
    /// The number of the last click that can become a renaming.
    pub slow_click: u64,
    /// The name of the only selected item was pressed.
    pub pressed_name: Option<usize>,
    pub name_problem: Option<String>,
    /// The problem is about this name.
    pub tried_name: SharedString,
    pub name_input: Entity<InputState>,
    /// Waits for a confirmation.
    pub pending: Option<Operation>,
    /// The next answer counts for all later questions of the same operation.
    pub for_all: bool,
    pub dialog_focus: [FocusHandle; 6],
    /// The answers that the user is about to give.
    pub choosing: Option<Choosing>,
    /// The other folders of the column view.
    pub levels: HashMap<PathBuf, Level>,
    pub finder: Finder,
    pub preview: Preview,
    pub thumbnails: RefCell<Thumbnails>,
    /// Released with the next frame, which frees their memory on the graphics card.
    pub unused_images: Vec<Arc<RenderImage>>,
    pub resizing_preview: bool,
    pub page: SettingsPage,
    pub confirmation: Option<Confirmation>,
    pub form: Option<Form>,
    pub tasks: Vec<Task>,
    pub taskbar: Taskbar,
    pub marks: Marks,
    /// By the folder that is shown.
    pub git: HashMap<PathBuf, Repository>,
    pub latest_marks: Arc<Mutex<Marks>>,
    /// What this window has read from the file, or written to it, last.
    pub saved_marks: Arc<Mutex<Marks>>,
    /// The file is damaged, so it is not replaced.
    pub marks_protected: bool,
    /// Folders and Win+E open with this program, as far as is known.
    pub is_default: bool,
    pub results: Option<Page>,
    /// Pages that open when the recovery key is closed.
    pub waiting_pages: Vec<Page>,
    pub results_scroll: UniformListScrollHandle,
    pub archives: Archives,
    pub trash: Trash,
    /// Jobs that are only a part of an action. Who has started them remembers all of it.
    pub grouped: HashSet<u64>,
    pub remote: Remote,
    /// Copied items that cannot be on the clipboard.
    pub copied: Option<Copied>,
    window: AnyWindowHandle,
    /// For our own files that belong to this computer.
    pub data_folder: PathBuf,
    /// Desktop, Documents and so on.
    pub known: Vec<(Known, PathBuf)>,
    _subscriptions: Vec<Subscription>,
}

/// For when the rest of the browser is in use too.
pub fn tab_in(panes: &mut [Pane], id: u64) -> Option<&mut Tab> {
    let mut tabs = panes.iter_mut().flat_map(|pane| &mut pane.tabs);
    tabs.find(|tab| tab.id == id)
}

pub fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    // Every value here stays valid if a thread panics while holding the lock.
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}

/// Ends all movements with every key, before the key does anything.
fn settle_with_keys(window: &Window, cx: &mut Context<Browser>) -> Subscription {
    let (this, own) = (cx.weak_entity(), window.window_handle());
    cx.intercept_keystrokes(move |_, window, cx| {
        if window.window_handle() == own {
            let _ = this.update(cx, |this, _| this.settle());
        }
    })
}

const PATH_HINT: &str = "Type a folder path";
const FILTER_HINT: &str = "Filter this folder";
const PLACES_HINT: &str = "Filter places";
const PALETTE_HINT: &str = "Type a command";

impl Browser {
    /// The fields that always exist, and what they say while they are empty.
    pub fn hints(&self) -> [(&Entity<InputState>, &'static str); 5] {
        [
            (&self.path_input, PATH_HINT),
            (&self.filter_input, FILTER_HINT),
            (&self.sidebar_input, PLACES_HINT),
            (&self.palette_input, PALETTE_HINT),
            (&self.name_input, "Name"),
        ]
    }

    pub fn new(opening: Opening, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let Opening {
            settings,
            file,
            start,
            problem,
            journals,
            beside,
        } = opening;
        crate::language::set(settings.language);
        crate::direction::set(settings.right_to_left, cx);
        let mut input = |placeholder: &'static str| {
            cx.new(|cx| InputState::new(window, cx).placeholder(tr(placeholder)))
        };
        let path_input = input(PATH_HINT);
        let filter_input = input(FILTER_HINT);
        let sidebar_input = input(PLACES_HINT);
        let palette_input = input(PALETTE_HINT);
        let name_input = input("Name");
        let search_input = input(search::HINT);
        let subscriptions = vec![
            cx.subscribe_in(&path_input, window, Self::on_path_input),
            cx.subscribe_in(&filter_input, window, Self::on_filter_input),
            cx.subscribe_in(&palette_input, window, Self::on_palette_input),
            cx.subscribe_in(&name_input, window, Self::on_name_input),
            cx.subscribe_in(&search_input, window, Self::on_search_input),
            cx.subscribe_in(&sidebar_input, window, |_, _, _: &InputEvent, _, cx| {
                cx.notify();
            }),
            cx.observe_window_bounds(window, |this, window, cx| {
                this.follow_window_place(window, cx);
                // The part of the wallpaper behind the window is another one now.
                if this.on_wallpaper() {
                    cx.notify();
                }
            }),
            cx.observe_window_appearance(window, |this, window, cx| {
                this.apply_theme(window, cx);
            }),
            settle_with_keys(window, cx),
        ];
        let page = SettingsPage::new(&settings, window, cx);
        let mut this = Self {
            latest: Arc::new(Mutex::new(settings.clone())),
            settings,
            settings_path: file.path().to_owned(),
            file: Arc::new(Mutex::new(file)),
            workers: Arc::new(Workers::new(SLOW)),
            panes: Vec::new(),
            active_pane: 0,
            visited: Visited::default(),
            motion: Motion::default(),
            next_id: 0,
            drives: Vec::new(),
            accounts: Vec::new(),
            linux: Vec::new(),
            phones: Vec::new(),
            expanded: HashSet::new(),
            children: HashMap::new(),
            palette: Palette::new(false, 0, None, true),
            backdrop: None,
            wallpaper: Wallpaper::default(),
            conditions: Conditions::read(),
            overlay: Overlay::None,
            palette_selected: 0,
            editing_path: false,
            filtering: false,
            resizing_sidebar: false,
            wheel: Wheel::default(),
            moved_border: None,
            message: problem.map(Into::into),
            path_input,
            filter_input,
            sidebar_input,
            place: PlaceMark::default(),
            tree_focus: cx.focus_handle().tab_stop(true),
            tree_scroll: ScrollHandle::new(),
            about_focus: cx.focus_handle().tab_stop(true),
            stage: None,
            palette_input,
            palette_scroll: UniformListScrollHandle::new(),
            queue: join_line(&journals, cx),
            shell: Arc::new(Mutex::new(history::shell_client())),
            menu_shell: Arc::new(Mutex::new(context::menu_client())),
            network_shell: Arc::new(Mutex::new(context::network_client())),
            context: None,
            menu_focus: cx.focus_handle(),
            menu_extra: context::USUAL,
            new_items: Vec::new(),
            menu_places: Rc::default(),
            acting_on: None,
            acting_elsewhere: false,
            acting_on_file: false,
            dragged: Vec::new(),
            dragged_from: None,
            spring: Spring::default(),
            history: History::default(),
            no_bin: false,
            following: false,
            quitting: false,
            hidden: None,
            may_stay: false,
            completely: false,
            reported: HashSet::new(),
            rates: HashMap::new(),
            cuts: HashMap::new(),
            typed: Typed::default(),
            naming: None,
            name_field: NameField::default(),
            slow_click: 0,
            pressed_name: None,
            name_problem: None,
            tried_name: SharedString::default(),
            name_input,
            pending: None,
            for_all: false,
            dialog_focus: std::array::from_fn(|_| cx.focus_handle().tab_stop(true)),
            choosing: None,
            levels: HashMap::new(),
            finder: Finder::new(search_input, journals.with_file_name("Search")),
            preview: Preview::new(),
            thumbnails: RefCell::new(Thumbnails::new()),
            unused_images: Vec::new(),
            resizing_preview: false,
            page,
            confirmation: None,
            form: None,
            tasks: Vec::new(),
            taskbar: Taskbar::default(),
            marks: Marks::default(),
            git: HashMap::new(),
            latest_marks: Arc::default(),
            saved_marks: Arc::default(),
            marks_protected: false,
            is_default: false,
            results: None,
            waiting_pages: Vec::new(),
            results_scroll: UniformListScrollHandle::new(),
            archives: Archives::default(),
            grouped: HashSet::new(),
            // Its own process, so that a full bin does not hold up deleting.
            trash: Trash::new(Arc::new(trash::Windows(Arc::new(Mutex::new(
                history::shell_client(),
            ))))),
            remote: Remote::default(),
            copied: None,
            window: window.window_handle(),
            data_folder: journals.parent().map(Path::to_owned).unwrap_or_default(),
            known: Vec::new(),
            tab_outside: None,
            journals: journals.clone(),
            _subscriptions: subscriptions,
        };
        let search = start.search.clone();
        match beside {
            // It waits for a tab.
            true if start.folders.is_empty() => this.add_pane(vec![home()], 0, cx),
            true => this.open_session(&Session::default(), start.folders, cx),
            false => this.restore_session(start, cx),
        }
        this.apply_theme(window, cx);
        this.find_places(cx);
        if !this.settings.quick_setup_done {
            this.look_at_default(cx);
        }
        this.watch_devices(cx);
        this.load_marks(cx);
        this.follow_windows(window, cx);
        this.focus_list(window, cx);
        if !beside {
            this.clean_up_after_crash(journals, window, cx);
        }
        this.start_index(cx);
        this.warm_menu(cx);
        if !beside {
            this.look_for_crashes(window, cx);
        }
        if !beside && this.settings.check_updates {
            this.check_for_updates(false, window, cx);
        }
        if let Some(text) = search {
            this.search_for(text, window, cx);
        }
        let browser = cx.weak_entity();
        window.on_window_should_close(cx, move |window, cx| {
            let closes = browser.update(cx, |this, cx| this.quit(window, cx));
            closes.unwrap_or(true)
        });
        this
    }

    fn restore_session(&mut self, start: Start, cx: &mut Context<Self>) {
        let session = self.settings.session.clone();
        let mut folders = start.folders;
        if let Some(path) = &start.select {
            folders.push(path.parent().unwrap_or(path).to_owned());
        }
        if session.panes.iter().all(|pane| pane.tabs.is_empty()) && folders.is_empty() {
            folders.push(home());
        }
        self.open_session(&session, folders, cx);
        if let Some(path) = &start.select {
            self.tab_mut().reselect = path.file_name().map(|name| name.to_owned());
        }
    }

    /// Replaces all panes. The folders are opened in new tabs. There must be a folder in one
    /// of them.
    pub fn open_session(
        &mut self,
        session: &Session,
        mut folders: Vec<PathBuf>,
        cx: &mut Context<Self>,
    ) {
        self.panes.clear();
        for pane in session
            .panes
            .iter()
            .filter(|pane| !pane.tabs.is_empty())
            .take(MOST_PANES)
        {
            self.add_pane(pane.tabs.clone(), pane.active_tab, cx);
        }
        self.active_pane = session.active_pane;
        if self.panes.is_empty() {
            self.add_pane(vec![folders.remove(0)], 0, cx);
        }
        self.active_pane = self.active_pane.min(self.panes.len() - 1);
        for folder in folders {
            self.open_tab(folder, cx);
        }
        for pane in 0..self.panes.len() {
            let id = self.panes[pane].tabs[self.panes[pane].active].id;
            self.load(id, cx);
        }
    }

    pub fn add_pane(&mut self, folders: Vec<PathBuf>, active: usize, cx: &mut Context<Self>) {
        let tabs: Vec<Tab> = folders
            .into_iter()
            .map(|folder| {
                self.next_id += 1;
                Tab::new(self.next_id, folder, &self.settings)
            })
            .collect();
        self.panes.push(Pane {
            active: active.min(tabs.len() - 1),
            tabs,
            focus: cx.focus_handle().tab_stop(true),
        });
    }

    pub fn new_id(&mut self) -> u64 {
        self.next_id += 1;
        self.next_id
    }

    /// What a command applies to.
    pub fn targets(&self) -> Vec<PathBuf> {
        match &self.acting_on {
            Some(paths) => paths.clone(),
            None => self.tab().marked_paths(),
        }
    }

    pub fn tab(&self) -> &Tab {
        let pane = &self.panes[self.active_pane];
        &pane.tabs[pane.active]
    }

    pub fn tab_mut(&mut self) -> &mut Tab {
        let pane = &mut self.panes[self.active_pane];
        &mut pane.tabs[pane.active]
    }

    pub fn tab_by_id(&mut self, id: u64) -> Option<&mut Tab> {
        tab_in(&mut self.panes, id)
    }

    pub fn focus_list(&self, window: &mut Window, cx: &mut Context<Self>) {
        self.panes[self.active_pane].focus.focus(window, cx);
    }

    /// Removes unfinished copies and puts replaced files back, if the last run was ended.
    fn clean_up_after_crash(&self, journals: PathBuf, window: &Window, cx: &mut Context<Self>) {
        cx.spawn_in(window, async move |this, cx| {
            let work = async move {
                if let Some(data) = journals.parent() {
                    archives::clean_opened(data);
                }
                apilage_ops::journal::recover(&journals)
            };
            let result = cx.background_executor().spawn(work).await;
            let _ = this.update_in(cx, |this, window, cx| {
                match result {
                    Ok(done) if done == Default::default() => return,
                    Ok(done) => {
                        tracing::warn!("cleaned up after an interrupted operation: {done:?}");
                        this.message = Some(describe(&done).into());
                        this.offer_to_go_on(done.unfinished, window, cx);
                    }
                    Err(error) => {
                        this.message = Some(format!("Clean-up failed: {error}").into());
                    }
                }
                cx.notify();
            });
        })
        .detach();
    }

    // ---- Inputs ----

    fn on_path_input(
        &mut self,
        input: &Entity<InputState>,
        event: &InputEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if let InputEvent::PressEnter { .. } = event {
            let text = input.read(cx).value();
            if text.contains("://") {
                if let Err(problem) = self.connect_to(&text.clone(), window, cx) {
                    self.message = Some(problem.into());
                    cx.notify();
                }
                return;
            }
            let text = text.trim().trim_matches('"');
            let server = shares::server(text);
            let path = server.clone().unwrap_or_else(|| PathBuf::from(text));
            if server.is_none() && apilage_fs::path::verbatim(&path).is_none() {
                self.message =
                    Some(r"Type a full path, such as C:\Folder, \\server or \\server\share".into());
                cx.notify();
                return;
            }
            self.navigate(path, window, cx);
            self.focus_list(window, cx);
        }
    }

    fn on_filter_input(
        &mut self,
        input: &Entity<InputState>,
        event: &InputEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        match event {
            InputEvent::Change => {
                let text = input.read(cx).value().to_string();
                let tab = self.tab_mut();
                if tab.filter != text {
                    tab.filter = text;
                    let id = tab.id;
                    self.rearrange(id, cx);
                }
            }
            InputEvent::PressEnter { .. } => {
                self.select(0, Pick::Only, cx);
                self.focus_list(window, cx);
            }
            _ => {}
        }
    }

    fn close_filter(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.filtering = false;
        self.filter_input
            .update(cx, |input, cx| input.set_value("", window, cx));
        let tab = self.tab_mut();
        if !tab.filter.is_empty() {
            tab.filter.clear();
            let id = tab.id;
            self.rearrange(id, cx);
        }
    }

    fn on_palette_input(
        &mut self,
        _: &Entity<InputState>,
        event: &InputEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        match event {
            InputEvent::Change => {
                self.palette_selected = 0;
                self.palette_scroll.scroll_to_item(0, ScrollStrategy::Top);
                cx.notify();
            }
            InputEvent::PressEnter { .. } => {
                let command = self.palette_matches(cx).get(self.palette_selected).copied();
                self.dismiss(window, cx);
                if let Some(command) = command {
                    self.run(command, window, cx);
                }
            }
            _ => {}
        }
    }

    pub fn move_palette(&mut self, step: isize, cx: &mut Context<Self>) {
        let count = self.palette_matches(cx).len();
        if count > 0 {
            let next = self.palette_selected as isize + step;
            self.palette_selected = next.rem_euclid(count as isize) as usize;
            self.palette_scroll
                .scroll_to_item(self.palette_selected, ScrollStrategy::Nearest);
            cx.notify();
        }
    }

    /// Closes whatever is open on top: overlay, path editor, then filter.
    pub fn dismiss(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        // Whatever is dragged stays where it was.
        if cx.stop_active_drag(window) {
            self.dragged.clear();
            self.spring.release();
            cx.notify();
            return;
        }
        if matches!(self.overlay, Overlay::Question(_) | Overlay::Conflicts) {
            // Only an answer lets the operation continue.
            return;
        }
        if self.overlay == Overlay::None && (self.stop_naming(window, cx) || self.cancel_frame(cx))
        {
            return;
        }
        if self.overlay == Overlay::Page && self.shows_key() {
            self.ask_about_key(window, cx, Self::close_page);
            return;
        }
        if self.overlay != Overlay::None {
            self.naming = None;
            self.pending = None;
            self.confirmation = None;
            self.form = None;
            self.close_menu();
            self.stop_search();
            if self.overlay != Overlay::Page && self.back_to_rules(window, cx) {
                return;
            }
            // Something that was opened above a recovery key does not close the key.
            if self.overlay == Overlay::Page || !self.shows_key() {
                self.close_page(window, cx);
            } else {
                self.close_overlay(window, cx);
            }
            return;
        } else if self.editing_path {
            self.editing_path = false;
        } else {
            self.close_filter(window, cx);
            self.message = None;
        }
        self.focus_list(window, cx);
        cx.notify();
    }

    // ---- Settings ----

    pub fn set_sidebar_width(&mut self, width: Pixels, cx: &mut Context<Self>) {
        self.settings.sidebar_width = f32::from(width.clamp(px(140.), px(520.))) as u32;
        cx.notify();
    }

    pub fn save(&mut self, cx: &mut Context<Self>) {
        self.settings.session = Session {
            window: self.settings.session.window.take(),
            active_pane: self.active_pane,
            panes: self
                .panes
                .iter()
                .map(|pane| PaneSession {
                    active_tab: pane.active,
                    tabs: pane.tabs.iter().map(|tab| tab.path.clone()).collect(),
                })
                .collect(),
        };
        *lock(&self.latest) = self.settings.clone();
        let (file, latest) = (self.file.clone(), self.latest.clone());
        cx.spawn(async move |this, cx| {
            let result = cx
                .background_executor()
                .spawn(async move {
                    let mut file = lock(&file);
                    let settings = lock(&latest).clone();
                    file.save(&settings)
                })
                .await;
            if let Err(error) = result {
                let _ = this.update(cx, |this, cx| {
                    this.message = Some(format!("Settings not saved. {error}").into());
                    cx.notify();
                });
            }
        })
        .detach();
    }

    /// Changes how this folder is shown and remembers it for this folder only.
    pub fn change_view(
        &mut self,
        cx: &mut Context<Self>,
        change: impl FnOnce(&mut apilage_core::settings::FolderView),
    ) {
        let tab = self.tab_mut();
        change(&mut tab.view);
        let (id, key, view) = (
            tab.id,
            tab.path.to_string_lossy().into_owned(),
            tab.view.clone(),
        );
        if view == self.settings.default_view {
            self.settings.folder_views.remove(&key);
        } else {
            self.settings.folder_views.insert(key, view);
        }
        self.rearrange(id, cx);
        self.save(cx);
        cx.notify();
    }

    pub fn sort_by(&mut self, key: SortKey, cx: &mut Context<Self>) {
        self.change_view(cx, |view| view.sort_by(key));
    }

    pub fn sort_also_by(&mut self, key: SortKey, cx: &mut Context<Self>) {
        self.change_view(cx, |view| view.sort_also_by(key));
    }

    fn toggle_column(&mut self, column: Column, cx: &mut Context<Self>) {
        self.change_view(cx, |view| view.toggle_column(column));
    }
}

fn describe(done: &Recovered) -> String {
    let mut text = "An operation was interrupted last time.".to_owned();
    if done.removed > 0 {
        text += &format!(" Unfinished copies removed: {}.", done.removed);
    }
    for (what, paths) in [
        ("Put back", &done.restored),
        ("Old versions kept", &done.kept),
        ("Not cleaned up yet", &done.failed),
    ] {
        if let Some(first) = paths.first() {
            let more = match paths.len() {
                1 => String::new(),
                count => format!(" and {} more", count - 1),
            };
            text += &format!(" {what}: {}{more}.", first.display());
        }
    }
    text
}
