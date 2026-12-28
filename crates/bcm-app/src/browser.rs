// Copyright (c) 2026 Buddhimal Chamod Madagedara. All rights reserved.

//! The main window's state and what every command does. Drawing is in `ui`.

use std::cell::{Cell, RefCell};
use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::{Duration, Instant};

use bcm_core::command::Command;
use bcm_core::marks::Marks;
use bcm_core::settings::{
    Backdrop, Column, PaneSession, Session, Settings, SettingsFile, SortKey, ThemeChoice, ViewMode,
};
use bcm_fs::arrange::{Arrangement, arrange};
use bcm_fs::entry::Entry;
use bcm_fs::listing::{Cancel, ListError, list};
use bcm_fs::places::{self, CloudAccount, Drive, Known};
use bcm_fs::walk::files_below;
use bcm_fs::watch::Watcher;
use bcm_fs::worker::Workers;
use bcm_ops::cloud::Keep;
use bcm_ops::journal::Recovered;
use bcm_ops::{Kind, Operation, Queue};
use bcm_shell_host::{NetworkAction, Request};
use gpui::{
    AnyWindowHandle, App, AppContext as _, AsyncApp, Bounds, Context, Entity, FocusHandle, Hsla,
    Pixels, RenderImage, ScrollHandle, ScrollStrategy, SharedString, Subscription,
    UniformListScrollHandle, WeakEntity, Window, px, rgba,
};
use gpui_component::input::{InputEvent, InputState};
use gpui_component::{ActiveTheme as _, Theme, ThemeMode};

use crate::appearance::{self, Conditions, Palette};
use crate::archives::{self, Archives, Place};
use crate::context::{self, ContextMenu};
use crate::form::Form;
use crate::group::{Order, Shown};
use crate::history::{self, History, Shell};
use crate::home::{drive_label, home, is_home};
use crate::language::tr;
use crate::launch;
use crate::operations::{Confirmation, Copied, Naming, Rate};
use crate::pages::Page;
use crate::preview::{Preview, Thumbnails};
use crate::remote::{self, Remote};
use crate::repository::Repository;
use crate::search::{self, Finder};
use crate::settings_page::SettingsPage;
use crate::tab::{LoadState, Pick, Tab};
use crate::tasks::Task;
use crate::vault;
use crate::views::Level;
use crate::wallpaper::Wallpaper;

/// How often to look for changed Windows settings and drives.
const POLL_WINDOWS: Duration = Duration::from_secs(2);

/// After this time a silent location is shown as not responding.
const SLOW: Duration = Duration::from_secs(5);
pub const POLL_LOADING: Duration = Duration::from_millis(8);
const POLL_CHANGES: Duration = Duration::from_millis(500);
/// Servers may not report changes, so network folders are also listed again regularly.
pub const MOST_PANES: usize = 4;
/// Files in the flat view.
const MOST_FLAT: usize = 200_000;
const NETWORK_REFRESH: Duration = Duration::from_secs(30);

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

/// What the command line asks for.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Start {
    /// Each is opened in its own tab.
    pub folders: Vec<PathBuf>,
    /// Shown in its folder.
    pub select: Option<PathBuf>,
    pub search: Option<String>,
}

pub struct Browser {
    pub settings: Settings,
    file: Arc<Mutex<SettingsFile>>,
    /// The newest settings. A save always writes these, so saves cannot go backwards.
    latest: Arc<Mutex<Settings>>,
    pub workers: Arc<Workers>,
    pub panes: Vec<Pane>,
    pub active_pane: usize,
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
    pub message: Option<SharedString>,
    pub path_input: Entity<InputState>,
    pub filter_input: Entity<InputState>,
    pub sidebar_input: Entity<InputState>,
    /// The line of the sidebar that the arrow keys start from.
    pub place: usize,
    pub tree_focus: FocusHandle,
    pub tree_scroll: ScrollHandle,
    pub about_focus: FocusHandle,
    pub palette_input: Entity<InputState>,
    pub palette_scroll: ScrollHandle,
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
    pub new_items: Vec<bcm_shell_host::MenuItem>,
    /// Where the button "New" was drawn, for its list.
    pub new_place: Rc<Cell<Option<Bounds<Pixels>>>>,
    /// What the running command applies to, instead of the selection.
    pub acting_on: Option<Vec<PathBuf>>,
    /// `acting_on` is not in the shown folder: a place in the sidebar, or a found file.
    pub acting_elsewhere: bool,
    /// `acting_on` is one file, not a folder or the selection.
    pub acting_on_file: bool,
    /// What is being dragged inside the window.
    pub dragged: Vec<PathBuf>,
    pub history: History,
    /// The items to be deleted cannot go to the Recycle Bin.
    pub no_bin: bool,
    /// True while a task looks at the queue.
    pub following: bool,
    /// The window closes once all operations have stopped.
    pub quitting: bool,
    /// Finished jobs that were already dealt with.
    pub reported: HashSet<u64>,
    pub rates: HashMap<u64, Rate>,
    /// Jobs that move cut files, with the number of the clipboard content.
    pub cuts: HashMap<u64, u32>,
    pub naming: Option<Naming>,
    pub name_problem: Option<String>,
    pub name_input: Entity<InputState>,
    /// Waits for a confirmation.
    pub pending: Option<Operation>,
    /// The next answer counts for all later questions of the same operation.
    pub for_all: bool,
    pub dialog_focus: [FocusHandle; 5],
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
    pub marks: Marks,
    /// By the folder that is shown.
    pub git: HashMap<PathBuf, Repository>,
    pub latest_marks: Arc<Mutex<Marks>>,
    /// What this window has read from the file, or written to it, last.
    pub saved_marks: Arc<Mutex<Marks>>,
    /// The file is damaged, so it is not replaced.
    pub marks_protected: bool,
    pub results: Option<Page>,
    /// Pages that open when the recovery key is closed.
    pub waiting_pages: Vec<Page>,
    pub results_scroll: UniformListScrollHandle,
    pub archives: Archives,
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

/// What the listing thread has found so far.
#[derive(Default)]
struct Progress {
    entries: Vec<Entry>,
    watcher: Option<Watcher>,
    archive: Option<Place>,
    /// Something the user should know about the list.
    note: Option<String>,
    /// The archive cannot be read without a password, or not with this one.
    locked: Option<bcm_archive::Error>,
    done: Option<Result<(), String>>,
}

pub fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    // Every value here stays valid if a thread panics while holding the lock.
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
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

    pub fn new(
        settings: Settings,
        file: SettingsFile,
        start: Start,
        problem: Option<String>,
        journals: PathBuf,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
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
            cx.observe_window_bounds(window, |this, _, cx| {
                // The part of the wallpaper behind the window is another one now.
                if this.on_wallpaper() {
                    cx.notify();
                }
            }),
            cx.observe_window_appearance(window, |this, window, cx| {
                this.apply_theme(window, cx);
            }),
        ];
        let page = SettingsPage::new(&settings, window, cx);
        let mut this = Self {
            latest: Arc::new(Mutex::new(settings.clone())),
            settings,
            file: Arc::new(Mutex::new(file)),
            workers: Arc::new(Workers::new(SLOW)),
            panes: Vec::new(),
            active_pane: 0,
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
            message: problem.map(Into::into),
            path_input,
            filter_input,
            sidebar_input,
            place: 0,
            tree_focus: cx.focus_handle().tab_stop(true),
            tree_scroll: ScrollHandle::new(),
            about_focus: cx.focus_handle().tab_stop(true),
            palette_input,
            palette_scroll: ScrollHandle::new(),
            queue: Queue::new(journals.clone()),
            shell: Arc::new(Mutex::new(history::shell_client())),
            menu_shell: Arc::new(Mutex::new(context::menu_client())),
            network_shell: Arc::new(Mutex::new(context::network_client())),
            context: None,
            menu_focus: cx.focus_handle(),
            menu_extra: context::USUAL,
            new_items: Vec::new(),
            new_place: Rc::default(),
            acting_on: None,
            acting_elsewhere: false,
            acting_on_file: false,
            dragged: Vec::new(),
            history: History::default(),
            no_bin: false,
            following: false,
            quitting: false,
            reported: HashSet::new(),
            rates: HashMap::new(),
            cuts: HashMap::new(),
            naming: None,
            name_problem: None,
            name_input,
            pending: None,
            for_all: false,
            dialog_focus: std::array::from_fn(|_| cx.focus_handle().tab_stop(true)),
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
            marks: Marks::default(),
            git: HashMap::new(),
            latest_marks: Arc::default(),
            saved_marks: Arc::default(),
            marks_protected: false,
            results: None,
            waiting_pages: Vec::new(),
            results_scroll: UniformListScrollHandle::new(),
            archives: Archives::default(),
            remote: Remote::default(),
            copied: None,
            window: window.window_handle(),
            data_folder: journals.parent().map(Path::to_owned).unwrap_or_default(),
            known: Vec::new(),
            _subscriptions: subscriptions,
        };
        let search = start.search.clone();
        this.restore_session(start, cx);
        this.apply_theme(window, cx);
        this.find_places(cx);
        this.watch_devices(cx);
        this.load_marks(cx);
        this.follow_windows(window, cx);
        this.focus_list(window, cx);
        this.clean_up_after_crash(journals, cx);
        this.start_index(cx);
        this.warm_menu(cx);
        this.look_for_crashes(window, cx);
        if this.settings.check_updates {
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
        self.panes
            .iter_mut()
            .flat_map(|pane| &mut pane.tabs)
            .find(|tab| tab.id == id)
    }

    pub fn focus_list(&self, window: &mut Window, cx: &mut Context<Self>) {
        self.panes[self.active_pane].focus.focus(window, cx);
    }

    /// Removes unfinished copies and puts replaced files back, if the last run was ended.
    fn clean_up_after_crash(&self, journals: PathBuf, cx: &mut Context<Self>) {
        cx.spawn(async move |this, cx| {
            let work = async move {
                if let Some(data) = journals.parent() {
                    archives::clean_opened(data);
                }
                bcm_ops::journal::recover(&journals)
            };
            let result = cx.background_executor().spawn(work).await;
            let _ = this.update(cx, |this, cx| {
                match result {
                    Ok(done) if done == Default::default() => return,
                    Ok(done) => {
                        tracing::warn!("cleaned up after an interrupted operation: {done:?}");
                        this.message = Some(describe(&done).into());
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

    // ---- Loading ----

    /// Lists a tab's folder on the thread of its drive or share. The UI never waits: it
    /// looks at the progress between frames, and shows the first rows before the end.
    pub fn load(&mut self, id: u64, cx: &mut Context<Self>) {
        self.next_id += 1;
        let generation = self.next_id;
        let settings = self.settings.clone();
        let workers = self.workers.clone();
        let archives = self.archives.clone();
        let remote = self.remote.clone();
        let Some(tab) = self.tab_by_id(id) else {
            return;
        };
        tab.cancel.cancel();
        tab.cancel = Cancel::default();
        tab.unpacking.cancel();
        tab.unpacking = Arc::default();
        tab.watcher = None;
        tab.generation = generation;
        if is_home(&tab.path) {
            tab.state = LoadState::Ready;
            cx.notify();
            return;
        }
        tab.state = LoadState::Loading;
        let how = tab.arrangement(&settings);
        let network = {
            let (path, flat) = (tab.path.clone(), tab.flat);
            // Reading all subfolders again and again would be too much for a server.
            // Listing a remote folder again would keep the connection busy for nothing.
            places::is_network(&path, &self.drives) && !flat && !remote::is_remote(&path)
        };
        let Some(tab) = self.tab_by_id(id) else {
            return;
        };

        let progress = Arc::new(Mutex::new(Progress::default()));
        let changed = Arc::new(AtomicBool::new(false));
        let job = {
            let (path, cancel) = (tab.path.clone(), tab.cancel.clone());
            let (progress, changed) = (progress.clone(), changed.clone());
            let (archives, unpacking) = (archives, tab.unpacking.clone());
            let flat = tab.flat;
            move || {
                if cancel.is_cancelled() {
                    return;
                }
                if remote::is_remote(&path) {
                    let result = remote.read(&path);
                    let mut progress = lock(&progress);
                    progress.done = Some(result.map(|(entries, note)| {
                        progress.entries = entries;
                        progress.note = note;
                    }));
                    return;
                }
                if let Some(place) = archives::locate(&path) {
                    let result = archives.read(&place, &unpacking);
                    let mut progress = lock(&progress);
                    progress.archive = Some(place);
                    progress.done = Some(match result {
                        Ok(entries) => {
                            progress.entries = entries;
                            Ok(())
                        }
                        Err(bcm_archive::Error::Cancelled) => return,
                        Err(error) => {
                            let text = error.to_string();
                            progress.locked = matches!(
                                error,
                                bcm_archive::Error::PasswordNeeded
                                    | bcm_archive::Error::WrongPassword
                            )
                            .then_some(error);
                            Err(text)
                        }
                    });
                    return;
                }
                // Watch first, so that a change during the listing is not missed.
                let flag = changed.clone();
                let watcher = match flat {
                    true => Watcher::recursive(&path, move |_| flag.store(true, Ordering::Release)),
                    false => Watcher::new(&path, move || flag.store(true, Ordering::Release)),
                };
                match watcher {
                    Ok(watcher) => lock(&progress).watcher = Some(watcher),
                    Err(error) => tracing::debug!("not watching: {error}"),
                }
                let add = |batch: Vec<Entry>| lock(&progress).entries.extend(batch);
                let result = match flat {
                    true => files_below(&path, MOST_FLAT, &cancel, add).map(|complete| {
                        if !complete {
                            let note = format!("Only the first {MOST_FLAT} files are shown.");
                            lock(&progress).note = Some(note);
                        }
                    }),
                    false => list(&path, &cancel, add),
                };
                if !matches!(result, Err(ListError::Cancelled)) {
                    lock(&progress).done = Some(result.map_err(|error| error.to_string()));
                }
            }
        };
        if let Err(error) = workers.submit(&tab.path, job) {
            tab.state = LoadState::Failed(error.to_string());
            cx.notify();
            return;
        }
        cx.spawn(async move |this, cx| {
            let shown = Self::follow(&this, cx, id, generation, &progress, how).await;
            if shown.is_some() {
                Self::await_change(&this, cx, id, generation, &changed, network).await;
            }
        })
        .detach();
        cx.notify();
    }

    /// `None` when the tab was closed or moved on.
    async fn follow(
        this: &WeakEntity<Self>,
        cx: &mut AsyncApp,
        id: u64,
        generation: u64,
        progress: &Mutex<Progress>,
        how: Order,
    ) -> Option<()> {
        let started = Instant::now();
        let mut first_shown = false;
        loop {
            // Check a silent server less often.
            let pause = if started.elapsed() > SLOW {
                POLL_CHANGES
            } else {
                POLL_LOADING
            };
            cx.background_executor().timer(pause).await;
            let (batch, watcher, done, archive, locked, note) = {
                let mut progress = lock(progress);
                let done = progress.done.take();
                let batch = if done.is_some() {
                    std::mem::take(&mut progress.entries)
                } else if first_shown {
                    Vec::new()
                } else {
                    progress.entries.clone()
                };
                (
                    batch,
                    progress.watcher.take(),
                    done,
                    progress.archive.take(),
                    progress.locked.take(),
                    progress.note.take(),
                )
            };
            let finished = done.is_some();
            let entries = Arc::new(batch);
            let shown = if entries.is_empty() {
                Shown::default()
            } else {
                let (entries, how) = (entries.clone(), how.clone());
                cx.background_executor()
                    .spawn(async move { how.apply(&entries) })
                    .await
            };
            let how = &how;
            this.update(cx, |this, cx| {
                let settings = this.settings.clone();
                let tab = this.tab_by_id(id)?;
                let changed = tab.arrangement(&settings) != *how;
                if tab.generation != generation {
                    return None;
                }
                if let Some(note) = note {
                    this.message = Some(note.into());
                }
                let tab = this.tab_by_id(id)?;
                if watcher.is_some() {
                    tab.watcher = watcher;
                }
                if done.is_some() {
                    tab.archive = archive;
                }
                if let (Some(error), Some(place)) = (locked, tab.archive.clone()) {
                    this.unlock(place, error, id, cx);
                }
                let tab = this.tab_by_id(id)?;
                match done {
                    Some(Ok(())) => {
                        tab.show(entries, shown);
                        tab.reselect = None;
                        tab.state = LoadState::Ready;
                        if let Some(selected) = tab.selected {
                            tab.reveal(selected);
                        }
                        let folder = tab.path.clone();
                        this.look_at_git(folder, cx);
                        this.measure_folders(id, cx);
                        // The sort order or filter may have changed during the listing.
                        if changed {
                            this.rearrange(id, cx);
                        }
                    }
                    Some(Err(error)) => {
                        tab.show(Arc::default(), Shown::default());
                        tab.state = LoadState::Failed(error);
                    }
                    // A refresh keeps the old rows until the new ones are complete.
                    None if !entries.is_empty() && tab.entries.is_empty() => {
                        tab.show(entries, shown);
                        first_shown = true;
                    }
                    None if started.elapsed() > SLOW && tab.state == LoadState::Loading => {
                        tab.state = LoadState::Slow;
                    }
                    None => return Some(()),
                }
                cx.notify();
                Some(())
            })
            .ok()??;
            if finished {
                return Some(());
            }
        }
    }

    /// Asks for the password of an archive that a tab wants to show.
    fn unlock(&self, place: Place, error: bcm_archive::Error, id: u64, cx: &mut Context<Self>) {
        let (window, browser) = (self.window, cx.weak_entity());
        cx.defer(move |cx| {
            let _ = window.update(cx, |_, window, cx| {
                browser.update(cx, |this, cx| {
                    // Never over another dialog. Refreshing the tab asks again.
                    if this.overlay == Overlay::None && this.tab().id == id {
                        this.ask_password(&place.file, &error, window, cx, move |this, _, cx| {
                            this.load(id, cx);
                        });
                    }
                })
            });
        });
    }

    async fn await_change(
        this: &WeakEntity<Self>,
        cx: &mut AsyncApp,
        id: u64,
        generation: u64,
        changed: &AtomicBool,
        network: bool,
    ) {
        let started = Instant::now();
        loop {
            cx.background_executor().timer(POLL_CHANGES).await;
            let due =
                changed.load(Ordering::Acquire) || (network && started.elapsed() > NETWORK_REFRESH);
            let current = this.update(cx, |this, cx| {
                let current = this
                    .tab_by_id(id)
                    .is_some_and(|t| t.generation == generation);
                if current && due {
                    this.load(id, cx);
                }
                current
            });
            if due || !current.unwrap_or(false) {
                return;
            }
        }
    }

    /// Filters and sorts again without reading the disk.
    pub fn rearrange(&mut self, id: u64, cx: &mut Context<Self>) {
        let settings = self.settings.clone();
        let Some(tab) = self.tab_by_id(id) else {
            return;
        };
        let (entries, how) = (tab.entries.clone(), tab.arrangement(&settings));
        cx.spawn(async move |this, cx| {
            let wanted = how.clone();
            let work = entries.clone();
            let shown = cx
                .background_executor()
                .spawn(async move { how.apply(&work) })
                .await;
            let _ = this.update(cx, |this, cx| {
                let settings = this.settings.clone();
                if let Some(tab) = this.tab_by_id(id)
                    && Arc::ptr_eq(&tab.entries, &entries)
                    && tab.arrangement(&settings) == wanted
                {
                    tab.show(entries, shown);
                    cx.notify();
                }
            });
        })
        .detach();
    }

    pub fn rearrange_all(&mut self, cx: &mut Context<Self>) {
        let ids: Vec<u64> = self
            .panes
            .iter()
            .flat_map(|p| &p.tabs)
            .map(|t| t.id)
            .collect();
        for id in ids {
            self.rearrange(id, cx);
        }
    }

    // ---- Places ----

    fn find_places(&mut self, cx: &mut Context<Self>) {
        cx.spawn(async move |this, cx| {
            let found = cx
                .background_executor()
                .spawn(async {
                    (
                        places::drives(),
                        [places::onedrive_accounts(), places::dropbox_accounts()].concat(),
                        places::known_folders(),
                        places::linux_systems(),
                    )
                })
                .await;
            let _ = this.update(cx, |this, cx| {
                (this.drives, this.accounts, this.known, this.linux) = found;
                cx.notify();
            });
        })
        .detach();
    }

    /// Shows phones soon after they are connected.
    fn watch_devices(&self, cx: &mut Context<Self>) {
        const PAUSE: Duration = Duration::from_secs(4);
        if cfg!(test) {
            return;
        }
        cx.spawn(async move |this, cx| {
            loop {
                let look = async { bcm_remote::phones() };
                let phones = cx.background_executor().spawn(look).await;
                let alive = this.update(cx, |this, cx| {
                    if this.phones != phones {
                        this.phones = phones;
                        cx.notify();
                    }
                });
                if alive.is_err() {
                    return;
                }
                cx.background_executor().timer(PAUSE).await;
            }
        })
        .detach();
    }

    /// Whether the path is in a folder that OneDrive or Dropbox keeps in sync.
    pub fn in_onedrive(&self, path: &Path) -> bool {
        self.accounts.iter().any(|a| path.starts_with(&a.folder))
    }

    pub fn tree_rows(&self) -> Vec<TreeRow> {
        let mut rows = Vec::new();
        for account in &self.accounts {
            self.add_tree_row(account.folder.clone(), account.name.clone(), 0, &mut rows);
        }
        for drive in &self.drives {
            self.add_tree_row(drive.root.clone(), drive_label(drive), 0, &mut rows);
        }
        for phone in &self.phones {
            let folder = bcm_remote::Server::phone(phone).path("");
            self.add_tree_row(folder, phone.clone(), 0, &mut rows);
        }
        for system in &self.linux {
            let label = format!("{} (Linux)", system.name);
            self.add_tree_row(system.folder.clone(), label, 0, &mut rows);
        }
        rows
    }

    fn add_tree_row(&self, path: PathBuf, label: String, depth: usize, rows: &mut Vec<TreeRow>) {
        let expanded = self.expanded.contains(&path);
        let children = self.children.get(&path).filter(|_| expanded);
        rows.push(TreeRow {
            path: path.clone(),
            label,
            depth,
            expanded,
        });
        for child in children.into_iter().flatten() {
            self.add_tree_row(path.join(child), child.clone(), depth + 1, rows);
        }
    }

    pub fn toggle_tree(&mut self, path: PathBuf, cx: &mut Context<Self>) {
        cx.notify();
        if self.expanded.remove(&path) {
            return;
        }
        self.expanded.insert(path.clone());
        let how = Arrangement {
            show_hidden: self.settings.show_hidden,
            ..Default::default()
        };
        let result = Arc::new(Mutex::new(None));
        let job = {
            let (path, result, remote) = (path.clone(), result.clone(), self.remote.clone());
            move || {
                let mut folders = Vec::new();
                let add = |batch: Vec<Entry>| {
                    folders.extend(batch.into_iter().filter(Entry::is_dir));
                };
                let outcome = match remote::is_remote(&path) {
                    true => remote.read(&path).map(|(entries, _)| entries).map(add),
                    false => {
                        list(&path, &Cancel::default(), add).map_err(|error| error.to_string())
                    }
                };
                let names = arrange(&folders, &how)
                    .into_iter()
                    // A name that is not valid Unicode cannot be shown as a tree label
                    // without changing it. It is still reachable in the file list.
                    .filter_map(|i| folders[i as usize].name.to_str().map(str::to_owned))
                    .collect();
                *lock(&result) = Some(outcome.map(|()| names));
            }
        };
        if let Err(error) = self.workers.submit(&path, job) {
            self.expanded.remove(&path);
            self.message = Some(error.to_string().into());
            return;
        }
        cx.spawn(async move |this, cx| {
            let started = Instant::now();
            let names: Result<Vec<String>, String> = loop {
                cx.background_executor().timer(POLL_LOADING).await;
                if let Some(names) = lock(&result).take() {
                    break names;
                }
                if started.elapsed() > SLOW {
                    break Err("this location is not responding".to_owned());
                }
            };
            let _ = this.update(cx, |this, cx| {
                match names {
                    Ok(names) => drop(this.children.insert(path, names)),
                    Err(error) => {
                        this.expanded.remove(&path);
                        this.message = Some(format!("{}: {error}", path.display()).into());
                    }
                }
                cx.notify();
            });
        })
        .detach();
    }

    // ---- Navigation ----

    pub fn navigate(&mut self, path: PathBuf, window: &mut Window, cx: &mut Context<Self>) {
        let settings = self.settings.clone();
        self.tab_mut().go(path, &settings);
        self.arrived(window, cx);
    }

    /// Runs after a tab changed its folder.
    fn arrived(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let (id, path) = (self.tab().id, self.tab().path.clone());
        self.tab().scroll.scroll_to_item(0, ScrollStrategy::Top);
        self.editing_path = false;
        self.close_filter(window, cx);
        self.message = None;
        if !is_home(&path) {
            self.settings.visit(&path);
        }
        self.load(id, cx);
        self.save(cx);
    }

    pub fn open_tab(&mut self, path: PathBuf, cx: &mut Context<Self>) {
        self.next_id += 1;
        let tab = Tab::new(self.next_id, path, &self.settings);
        let id = tab.id;
        let pane = &mut self.panes[self.active_pane];
        pane.active += 1;
        pane.tabs.insert(pane.active, tab);
        self.load(id, cx);
        self.save(cx);
    }

    pub fn close_tab(
        &mut self,
        pane: usize,
        tab: usize,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.panes[pane].tabs.len() == 1 {
            if self.panes.len() == 1 {
                if self.quit(window, cx) {
                    window.remove_window();
                }
                return;
            }
            self.panes.remove(pane);
            self.active_pane = 0;
        } else {
            let pane = &mut self.panes[pane];
            pane.tabs.remove(tab);
            if pane.active > tab || pane.active == pane.tabs.len() {
                pane.active -= 1;
            }
        }
        self.show_tab(window, cx);
    }

    pub fn select_tab(
        &mut self,
        pane: usize,
        tab: usize,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.active_pane = pane;
        self.panes[pane].active = tab;
        self.show_tab(window, cx);
    }

    /// Runs after another tab or pane became active.
    pub fn show_tab(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.editing_path = false;
        self.filtering = !self.tab().filter.is_empty();
        let filter = self.tab().filter.clone();
        self.filter_input
            .update(cx, |input, cx| input.set_value(filter, window, cx));
        // Tabs restored from the last session are read when they are first shown.
        if self.tab().generation == 0 {
            let id = self.tab().id;
            self.load(id, cx);
        }
        self.focus_list(window, cx);
        self.save(cx);
        cx.notify();
    }

    pub fn activate_pane(&mut self, pane: usize, window: &mut Window, cx: &mut Context<Self>) {
        if self.active_pane != pane {
            self.active_pane = pane;
            self.show_tab(window, cx);
        }
    }

    pub fn select(&mut self, position: usize, pick: Pick, cx: &mut Context<Self>) {
        self.tab_mut().pick(position, pick);
        cx.notify();
    }

    pub fn select_and_show(&mut self, position: usize, pick: Pick, cx: &mut Context<Self>) {
        self.select(position, pick, cx);
        let tab = self.tab();
        if let Some(selected) = tab.selected {
            tab.reveal(selected);
        }
    }

    pub fn open_item(&mut self, position: usize, window: &mut Window, cx: &mut Context<Self>) {
        let tab = self.tab();
        let Some(entry) = tab.entry(position) else {
            return;
        };
        let path = tab.path.join(&entry.name);
        if entry.is_dir() {
            self.navigate(path, window, cx);
        } else {
            self.open_file(path, window, cx);
        }
    }

    fn open_file(&mut self, path: PathBuf, window: &mut Window, cx: &mut Context<Self>) {
        if remote::is_remote(&path) {
            self.open_remote(path, window, cx);
        } else if self.tab().archive.is_some() && !self.acting_elsewhere {
            self.open_from_archive(path, window, cx);
        } else if vault::is_locked(&path) {
            self.ask_unlock(path, None, window, cx);
        } else if bcm_archive::Format::of(&path).is_some() {
            self.navigate(path, window, cx);
        } else {
            self.start("Cannot open the file", cx, move || launch::open(&path));
        }
    }

    /// Opens files, and folders in tabs. One folder opens in this tab.
    fn open_targets(&mut self, in_tabs: bool, window: &mut Window, cx: &mut Context<Self>) {
        const MOST: usize = 20;
        let targets = self.targets();
        if targets.len() > MOST {
            self.message = Some(format!("Open at most {MOST} items at once.").into());
            return;
        }
        // The menu can also be for a place in the sidebar, which is always a folder.
        let files: HashSet<PathBuf> = self
            .tab()
            .marked_entries()
            .filter(|entry| !entry.is_dir())
            .map(|entry| self.tab().path.join(&entry.name))
            .collect();
        let single = targets.len() == 1 && !in_tabs;
        for path in targets {
            if self.acting_on_file || files.contains(&path) {
                self.open_file(path, window, cx);
            } else if single {
                self.navigate(path, window, cx);
            } else {
                self.open_tab(path, cx);
                self.show_tab(window, cx);
            }
        }
    }

    /// Asks Windows to show something about the targets, or this folder if there are none.
    fn ask_windows(&mut self, request: fn(Vec<PathBuf>) -> Request, cx: &mut Context<Self>) {
        let mut targets = self.targets();
        if targets.is_empty() {
            targets.push(self.tab().path.clone());
        }
        self.ask_menu_host(request(targets), cx);
    }

    pub fn start(
        &mut self,
        problem: &'static str,
        cx: &mut Context<Self>,
        work: impl FnOnce() -> std::io::Result<()> + Send + 'static,
    ) {
        cx.spawn(async move |this, cx| {
            let result = cx.background_executor().spawn(async move { work() }).await;
            if let Err(error) = result {
                let _ = this.update(cx, |this, cx| {
                    this.message = Some(format!("{problem}: {error}").into());
                    cx.notify();
                });
            }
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
            let path = PathBuf::from(text.trim().trim_matches('"'));
            if bcm_fs::path::verbatim(&path).is_none() {
                self.message =
                    Some(r"Type a full path, such as C:\Folder or \\server\share".into());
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

    pub fn palette_matches(&self, cx: &gpui::App) -> Vec<Command> {
        matches(&self.palette_input.read(cx).value())
    }

    pub fn move_palette(&mut self, step: isize, cx: &mut Context<Self>) {
        let count = self.palette_matches(cx).len();
        if count > 0 {
            let next = self.palette_selected as isize + step;
            self.palette_selected = next.rem_euclid(count as isize) as usize;
            self.palette_scroll.scroll_to_item(self.palette_selected);
            cx.notify();
        }
    }

    /// Closes whatever is open on top: overlay, path editor, then filter.
    pub fn dismiss(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if matches!(self.overlay, Overlay::Question(_)) {
            // Only an answer lets the operation continue.
            return;
        }
        if self.overlay != Overlay::None {
            self.naming = None;
            self.pending = None;
            self.confirmation = None;
            self.form = None;
            self.close_menu();
            self.stop_search();
            // Something that was opened above a recovery key does not close the key.
            if self.overlay == Overlay::Page || !self.shows_key() {
                self.forget_inside(window, cx);
                self.results = None;
            }
            self.close_overlay(window, cx);
            if self.results.is_none() && !self.waiting_pages.is_empty() {
                let page = self.waiting_pages.remove(0);
                self.open_page(page, window, cx);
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

    pub fn apply_theme(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        match self.settings.theme {
            ThemeChoice::System => Theme::sync_system_appearance(Some(window), cx),
            ThemeChoice::Light => Theme::change(ThemeMode::Light, Some(window), cx),
            ThemeChoice::Dark => Theme::change(ThemeMode::Dark, Some(window), cx),
        }
        let dark = Theme::global(cx).mode.is_dark();
        let wanted = match self.conditions.allow_glass() && self.settings.translucency > 0 {
            true => self.settings.backdrop,
            false => Backdrop::Solid,
        };
        let clear = (wanted != Backdrop::Solid).then_some(self.settings.translucency);
        let shade = self.settings.dark_shade;
        self.palette = Palette::new(dark, shade, clear, self.settings.clear_list);
        if !self.conditions.high_contrast {
            self.palette.apply(dark, shade, cx);
        }
        // All texts and gaps outside the list of files grow with it.
        let text = gpui::px(self.settings.interface_text as f32);
        Theme::update(cx, |theme| theme.font_size = text);
        if let Err(error) = appearance::set_dark_frame(window, dark) {
            tracing::warn!("title bar theme: {error}");
        }
        if let Some(accent) = self
            .conditions
            .accent
            .filter(|_| !self.conditions.high_contrast)
        {
            let accent = accent.color(dark);
            Theme::update(cx, |theme| {
                theme.primary = accent;
                theme.ring = accent;
                theme.slider_bar = accent;
                theme.slider_thumb = accent;
                // Over a picture, the selection needs more color to be seen.
                theme.list_active = accent.opacity(if clear.is_some() { 0.4 } else { 0.25 });
            });
        }
        let base = Palette::new(dark, shade, None, false).window;
        if self.backdrop != Some((wanted, base)) {
            self.backdrop = Some((wanted, base));
            appearance::set_backdrop(window, wanted, base);
        }
        self.follow_wallpaper(cx);
        cx.notify();
    }

    /// What the window is made of now, which is not always what the settings say.
    pub fn shown_backdrop(&self) -> Option<Backdrop> {
        self.backdrop.map(|(backdrop, _)| backdrop)
    }

    /// The color behind everything.
    pub fn window_color(&self, cx: &App) -> Hsla {
        match self.conditions.high_contrast {
            true => cx.theme().secondary,
            false => rgba(self.palette.window).into(),
        }
    }

    /// The color of the file list, the path and the open tab.
    pub fn sheet(&self, cx: &App) -> Hsla {
        match self.conditions.high_contrast {
            true => cx.theme().background,
            false => rgba(self.palette.sheet).into(),
        }
    }

    /// The color of a tile, or of a row in the settings.
    pub fn card(&self, cx: &App) -> Hsla {
        match self.conditions.high_contrast {
            true => cx.theme().background,
            false => rgba(self.palette.card).into(),
        }
    }

    /// Notices new drives, and changes to the accent color, transparency, contrast and battery
    /// saver.
    fn follow_windows(&self, window: &Window, cx: &mut Context<Self>) {
        cx.spawn_in(window, async move |this, cx| {
            loop {
                cx.background_executor().timer(POLL_WINDOWS).await;
                let read = cx
                    .background_executor()
                    .spawn(async { (Conditions::read(), places::drives()) });
                let (conditions, drives) = read.await;
                let alive = this.update_in(cx, |this, window, cx| {
                    if this.conditions != conditions {
                        this.conditions = conditions;
                        this.apply_theme(window, cx);
                    }
                    this.follow_wallpaper(cx);
                    if this.drives != drives {
                        this.drives = drives;
                        cx.notify();
                    }
                });
                if alive.is_err() {
                    return;
                }
            }
        })
        .detach();
    }

    pub fn set_sidebar_width(&mut self, width: Pixels, cx: &mut Context<Self>) {
        self.settings.sidebar_width = f32::from(width.clamp(px(140.), px(520.))) as u32;
        cx.notify();
    }

    pub fn save(&mut self, cx: &mut Context<Self>) {
        self.settings.session = Session {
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
    fn change_view(
        &mut self,
        cx: &mut Context<Self>,
        change: impl FnOnce(&mut bcm_core::settings::FolderView),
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
        self.change_view(cx, |view| {
            view.descending = view.sort == key && !view.descending;
            view.sort = key;
        });
    }

    fn toggle_column(&mut self, column: Column, cx: &mut Context<Self>) {
        self.change_view(cx, |view| view.toggle_column(column));
    }

    // ---- Commands ----

    pub fn run(&mut self, command: Command, window: &mut Window, cx: &mut Context<Self>) {
        if !works_in_archives(command) && !self.acting_elsewhere && self.refuse_in_archive() {
            cx.notify();
            return;
        }
        if self.refuse_remote(command) || self.refuse_at_home(command) {
            cx.notify();
            return;
        }
        let settings = self.settings.clone();
        match command {
            Command::CommandPalette => {
                self.overlay = Overlay::Palette;
                self.palette_selected = 0;
                self.palette_input.update(cx, |input, cx| {
                    input.set_value("", window, cx);
                    input.focus(window, cx);
                });
            }
            Command::Search => self.open_search(None, window, cx),
            Command::SearchHere => {
                let folder = Some(self.tab().path.clone()).filter(|folder| !is_home(folder));
                self.open_search(folder, window, cx);
            }
            Command::OpenSettings => self.open_settings(window, cx),
            Command::UseAsDefault => self.ask_default(window, cx),
            Command::ExportProfile => self.export_profile(cx),
            Command::ImportProfile => match self.targets().pop() {
                Some(path) => self.import_profile(path, window, cx),
                None => self.message = Some("Select a profile file first.".into()),
            },
            Command::ResetSettings => self.reset_settings(window, cx),
            Command::About => {
                self.overlay = Overlay::About;
                self.about_focus.focus(window, cx);
            }
            Command::NewTab => {
                let path = self.tab().path.clone();
                self.open_tab(path, cx);
                self.show_tab(window, cx);
            }
            Command::CloseTab => {
                let tab = self.panes[self.active_pane].active;
                self.close_tab(self.active_pane, tab, window, cx);
            }
            Command::NextTab | Command::PreviousTab => {
                let pane = &self.panes[self.active_pane];
                let step = if command == Command::NextTab {
                    1
                } else {
                    pane.tabs.len() - 1
                };
                let next = (pane.active + step) % pane.tabs.len();
                self.select_tab(self.active_pane, next, window, cx);
            }
            Command::ToggleDualPane => {
                if self.panes.len() == 1 {
                    let path = self.tab().path.clone();
                    self.add_pane(vec![path], 0, cx);
                    self.active_pane = 1;
                } else {
                    let keep = self.panes.swap_remove(self.active_pane);
                    self.panes = vec![keep];
                    self.active_pane = 0;
                }
                self.show_tab(window, cx);
            }
            Command::AddPane => self.new_pane(window, cx),
            Command::ClosePane => self.close_pane(window, cx),
            Command::PaneLayout => self.next_layout(cx),
            Command::SaveWorkspace => self.ask_workspace(window, cx),
            Command::ShowWorkspaces => self.open_page(Page::Workspaces, window, cx),
            Command::SwitchPane => {
                let next = (self.active_pane + 1) % self.panes.len();
                self.activate_pane(next, window, cx);
            }
            Command::Back if self.tab_mut().go_back(&settings) => self.arrived(window, cx),
            Command::Forward if self.tab_mut().go_forward(&settings) => self.arrived(window, cx),
            Command::Up if self.tab_mut().go_up(&settings) => self.arrived(window, cx),
            // Above the drives and servers is Home, as in Windows.
            Command::GoHome | Command::Up if !is_home(&self.tab().path) => {
                self.navigate(home(), window, cx);
                self.focus_list(window, cx);
            }
            Command::GoHome | Command::Back | Command::Forward | Command::Up => {}
            Command::Refresh => {
                let id = self.tab().id;
                self.forget_program_icons();
                self.load(id, cx);
                self.find_places(cx);
            }
            Command::GoToFolder => self.open_jump(window, cx),
            Command::EditPath => {
                self.editing_path = true;
                let text = match is_home(&self.tab().path) {
                    true => String::new(),
                    false => remote::text_of(&self.tab().path),
                };
                self.path_input.update(cx, |input, cx| {
                    input.set_value(text, window, cx);
                    input.focus(window, cx);
                    input.select_all(window, cx);
                });
            }
            Command::Filter => {
                self.filtering = true;
                self.filter_input
                    .update(cx, |input, cx| input.focus(window, cx));
            }
            Command::ViewDetails => self.change_view(cx, |view| view.mode = ViewMode::Details),
            Command::ViewList => self.change_view(cx, |view| view.mode = ViewMode::List),
            Command::ViewGrid => self.change_view(cx, |view| view.mode = ViewMode::Grid),
            Command::ViewGallery => self.change_view(cx, |view| view.mode = ViewMode::Gallery),
            Command::ViewColumns => self.change_view(cx, |view| view.mode = ViewMode::Columns),
            Command::ToggleFlat => self.toggle_flat(cx),
            Command::ToggleFolderSizes => self.toggle_folder_sizes(cx),
            Command::SortByName => self.sort_by(SortKey::Name, cx),
            Command::SortByModified => self.sort_by(SortKey::Modified, cx),
            Command::SortByType => self.sort_by(SortKey::Type, cx),
            Command::SortBySize => self.sort_by(SortKey::Size, cx),
            Command::ColumnStatus => self.toggle_column(Column::Status, cx),
            Command::ColumnModified => self.toggle_column(Column::Modified, cx),
            Command::ColumnType => self.toggle_column(Column::Type, cx),
            Command::ColumnSize => self.toggle_column(Column::Size, cx),
            Command::ColumnCreated => self.toggle_column(Column::Created, cx),
            Command::ToggleGroups => self.change_view(cx, |view| view.grouped = !view.grouped),
            Command::ToggleHidden => {
                self.settings.show_hidden = !self.settings.show_hidden;
                self.rearrange_all(cx);
                self.save(cx);
            }
            Command::ToggleExtensions => {
                self.settings.show_extensions = !self.settings.show_extensions;
                self.save(cx);
            }
            Command::TogglePreview => {
                self.settings.show_preview = !self.settings.show_preview;
                self.save(cx);
            }
            Command::QuickPreview => self.toggle_quick_preview(window, cx),
            Command::ToggleThumbnails => {
                self.settings.show_thumbnails = !self.settings.show_thumbnails;
                self.save(cx);
            }
            Command::ToggleSidebar => {
                self.settings.show_sidebar = !self.settings.show_sidebar;
                self.save(cx);
            }
            Command::ToggleDensity => {
                self.settings.set_compact(!self.settings.is_compact());
                self.show_sizes(window, cx);
                self.save(cx);
            }
            Command::ThemeLight => self.set_theme(ThemeChoice::Light, window, cx),
            Command::ThemeDark => self.set_theme(ThemeChoice::Dark, window, cx),
            Command::ThemeSystem => self.set_theme(ThemeChoice::System, window, cx),
            Command::Cut => self.put_on_clipboard(true, cx),
            Command::Copy => self.put_on_clipboard(false, cx),
            Command::Paste => self.paste(window, cx),
            Command::CopyToOtherPane => self.transfer_to_other_pane(Kind::Copy, window, cx),
            Command::MoveToOtherPane => self.transfer_to_other_pane(Kind::Move, window, cx),
            Command::Rename if !self.acting_elsewhere && self.tab().marked.len() > 1 => {
                self.ask_batch_rename(window, cx);
            }
            Command::Rename => {
                let tab = self.tab();
                let entry = tab.selected.and_then(|selected| tab.entry(selected));
                let current = entry.map(|entry| tab.path.join(&entry.name));
                let target = self.acting_on.as_ref().and_then(|paths| paths.first());
                match target.cloned().or(current) {
                    Some(path) => self.ask_name(Naming::Item(path), window, cx),
                    None => self.message = Some("Select something first.".into()),
                }
            }
            Command::NewItem => self.open_new_menu(window, cx),
            Command::NewFolder => {
                let folder = self.tab().path.clone();
                self.ask_name(Naming::Folder(folder), window, cx);
            }
            Command::NewFile => {
                let folder = self.tab().path.clone();
                self.ask_name(Naming::File(folder), window, cx);
            }
            Command::ExtractHere => self.extract_to(None, window, cx),
            Command::ExtractToOtherPane => match self.other_pane() {
                Some(other) => {
                    let to = other.tabs[other.active].path.clone();
                    self.extract_to(Some(to), window, cx);
                }
                None => self.message = Some("Open the second pane first.".into()),
            },
            Command::Compress => self.ask_to_compress(window, cx),
            Command::CompressZip => self.compress_now("zip", window, cx),
            Command::CompressSevenZip => self.compress_now("7z", window, cx),
            Command::TestArchive => self.test_archives(window, cx),
            Command::ShowChanges => self.show_changes(window, cx),
            Command::ShowHiddenData => self.show_hidden_data(window, cx),
            Command::EditDetails => self.ask_details(window, cx),
            Command::EditMarks => self.ask_marks(window, cx),
            Command::ShowMarked => self.show_marked(window, cx),
            Command::Lock => self.ask_lock(window, cx),
            Command::Unlock => self.unlock_selected(window, cx),
            Command::LookInside => self.look_inside(None, window, cx),
            Command::ChangeLockPassword => self.ask_new_password(window, cx),
            Command::Shred => self.ask_shred(window, cx),
            Command::ForgetPasswords => self.forget_passwords(),
            Command::CheckForUpdates => self.check_for_updates(true, window, cx),
            Command::ReportProblem => self.report_problem(cx),
            Command::Checksums => self.ask_checksums(window, cx),
            Command::SplitFile => self.ask_split(window, cx),
            Command::JoinParts => self.join_parts(window, cx),
            Command::FindDuplicates => self.ask_duplicates(window, cx),
            Command::MeasureSpace => self.measure_space(window, cx),
            Command::CompareFolders => self.ask_compare_folders(window, cx),
            Command::CompareFiles => self.compare_files(window, cx),
            Command::RenameWithPlugin => self.ask_plugins(window, cx),
            Command::ReportWithPlugin => self.ask_reports(window, cx),
            Command::ConvertImages => self.ask_images(window, cx),
            Command::Undo => self.undo(false, window, cx),
            Command::Redo => self.undo(true, window, cx),
            Command::Delete | Command::DeletePermanently if self.tab().archive.is_some() => {
                self.remove_from_archive(window, cx);
            }
            Command::Delete | Command::DeletePermanently if self.on_server() => {
                self.ask_to_delete_remote(window, cx);
            }
            Command::Delete => self.recycle_selection(window, cx),
            Command::DeletePermanently => self.ask_to_delete(window, cx),
            Command::SelectAll => self.tab_mut().pick_all(),
            Command::InvertSelection => self.tab_mut().invert(),
            Command::Open => self.open_targets(false, window, cx),
            Command::OpenInNewTab => self.open_targets(true, window, cx),
            Command::ShowInFolder => {
                if let Some(path) = self.targets().pop() {
                    self.show_item(&path, window, cx);
                }
            }
            Command::OpenWith => match self.targets().pop() {
                Some(path) => self.ask_menu_host(Request::OpenWith(path), cx),
                None => self.message = Some("Select a file first.".into()),
            },
            Command::Share => {
                let files = self.targets();
                match files.is_empty() {
                    true => self.message = Some("Select a file first.".into()),
                    false => self.ask_menu_host(Request::Share(files), cx),
                }
            }
            Command::Properties => self.ask_windows(Request::Properties, cx),
            Command::CopyPath => self.copy_paths(cx),
            Command::ContextMenu => self.open_menu_by_key(window, cx),
            Command::VerifyCopies => {
                self.settings.verify_copies = !self.settings.verify_copies;
                self.message = Some(match self.settings.verify_copies {
                    true => "Copies are read again and compared with the original.".into(),
                    false => "Copies are no longer verified by checksum.".into(),
                });
                self.save(cx);
            }
            Command::KeepOnDevice => self.mark_for_cloud(Keep::Always, cx),
            Command::FreeUpSpace => self.mark_for_cloud(Keep::Online, cx),
            Command::ConnectServer => self.ask_server(window, cx),
            Command::MapDrive => {
                // The new drive appears by itself.
                let request = Request::Network(NetworkAction::Map, PathBuf::new());
                self.ask_host(self.network_shell.clone(), request, cx, |_, _| {});
            }
            Command::ReconnectDrive => self.change_drive(NetworkAction::Reconnect, cx),
            Command::EjectDrive => self.eject_drive(cx),
            Command::DisconnectDrive => self.change_drive(NetworkAction::Disconnect, cx),
            Command::ToggleFavorite => {
                let path = self.tab().path.clone();
                let before = self.settings.favorites.len();
                self.settings.favorites.retain(|favorite| *favorite != path);
                if self.settings.favorites.len() == before {
                    self.settings.favorites.push(path);
                }
                self.save(cx);
            }
            Command::OpenTerminal => {
                let path = match &self.acting_on {
                    Some(paths) => paths[0].clone(),
                    None => self.tab().path.clone(),
                };
                self.start("Cannot open a terminal", cx, move || {
                    launch::terminal(&path)
                });
            }
        }
        cx.notify();
    }

    pub fn set_theme(&mut self, theme: ThemeChoice, window: &mut Window, cx: &mut Context<Self>) {
        self.settings.theme = theme;
        self.apply_theme(window, cx);
        self.save(cx);
    }
}

/// Commands that make sense for a folder inside an archive.
pub fn works_in_archives(command: Command) -> bool {
    !matches!(
        command,
        Command::Cut
            | Command::Rename
            | Command::NewItem
            | Command::NewFolder
            | Command::NewFile
            | Command::MoveToOtherPane
            | Command::Properties
            | Command::OpenWith
            | Command::OpenTerminal
            | Command::SearchHere
            | Command::Compress
            | Command::CompressZip
            | Command::CompressSevenZip
            | Command::Share
            | Command::ExportProfile
            | Command::ImportProfile
            | Command::KeepOnDevice
            | Command::FreeUpSpace
            | Command::EditMarks
            | Command::ShowChanges
            | Command::ShowHiddenData
            | Command::EditDetails
            | Command::Lock
            | Command::Unlock
            | Command::LookInside
            | Command::ChangeLockPassword
            | Command::Shred
            | Command::Checksums
            | Command::SplitFile
            | Command::JoinParts
            | Command::FindDuplicates
            | Command::MeasureSpace
            | Command::CompareFolders
            | Command::CompareFiles
            | Command::ConvertImages
            | Command::RenameWithPlugin
            | Command::ReportWithPlugin
    )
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

/// Commands whose title contains every typed word, in any order.
fn matches(text: &str) -> Vec<Command> {
    let text = text.to_lowercase();
    Command::ALL
        .iter()
        .copied()
        .filter(|command| *command != Command::CommandPalette)
        .filter(|command| {
            let title = command.title();
            // The English title still works, for guides and for habits.
            let title = format!("{title} {}", tr(title)).to_lowercase();
            text.split_whitespace().all(|word| title.contains(word))
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_palette_matches_words_in_any_order() {
        assert_eq!(matches("theme dark"), [Command::ThemeDark]);
        assert_eq!(matches("").len(), Command::ALL.len() - 1);
        assert!(matches("no such command").is_empty());
    }
}
