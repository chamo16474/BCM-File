// Copyright (c) 2026 Buddhimal Chamod Madagedara. MIT License.

//! Places, the folder tree, tabs, and opening folders and files.

use std::collections::HashSet;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use apilage_fs::arrange::{Arrangement, arrange};
use apilage_fs::entry::Entry;
use apilage_fs::listing::{Cancel, list};
use apilage_fs::places;
use apilage_shell_host::Request;
use gpui::{Context, MouseButton, MouseDownEvent, ScrollStrategy, Window};

use crate::home::{drive_label, is_page};
use crate::launch;
use crate::motion::{Entrance, Way};
use crate::remote;
use crate::signal::Signal;
use crate::tab::{Pick, Tab};
use crate::vault;

use super::{Browser, SLOW, Start, TreeRow, WAIT, lock};

impl Browser {
    pub fn find_places(&mut self, cx: &mut Context<Self>) {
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
    pub(super) fn watch_devices(&self, cx: &mut Context<Self>) {
        const PAUSE: Duration = Duration::from_secs(4);
        if cfg!(test) {
            return;
        }
        cx.spawn(async move |this, cx| {
            loop {
                let look = async { apilage_remote::phones() };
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
            let folder = apilage_remote::Server::phone(phone).path("");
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
        self.motion.turn(&path, cx);
        if self.expanded.remove(&path) {
            return;
        }
        self.expanded.insert(path.clone());
        let how = Arrangement {
            show_hidden: self.settings.show_hidden,
            ..Default::default()
        };
        let result = Arc::new(Mutex::new(None));
        let ready = Signal::default();
        let job = {
            let (path, result, remote) = (path.clone(), result.clone(), self.remote.clone());
            let end = ready.at_end();
            move || {
                let _end = end;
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
                ready.wait(WAIT, cx).await;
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

    pub fn navigate(&mut self, path: PathBuf, window: &mut Window, cx: &mut Context<Self>) {
        let settings = self.settings.clone();
        self.tab_mut().go(path, &settings);
        self.arrived(window, cx);
    }

    /// Runs after a tab changed its folder.
    pub(super) fn arrived(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let (id, path) = (self.tab().id, self.tab().path.clone());
        self.tab().scroll.scroll_to_item(0, ScrollStrategy::Top);
        self.editing_path = false;
        self.close_filter(window, cx);
        self.message = None;
        if !is_page(&path) {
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
        self.motion.open_tab(id, cx);
        self.show_beside(cx);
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
            self.motion.close_pane();
        } else {
            let shown = self.panes[pane].active;
            let closed = self.panes[pane].tabs.remove(tab);
            self.motion
                .close_tab(pane, tab, closed.title_width.get(), cx);
            let pane = &mut self.panes[pane];
            if pane.active > tab || pane.active == pane.tabs.len() {
                pane.active -= 1;
            }
            if shown == tab {
                self.show_beside(cx);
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
        let is_new = self.panes[pane].active != tab;
        self.active_pane = pane;
        self.panes[pane].active = tab;
        if is_new {
            self.show_beside(cx);
        }
        self.show_tab(window, cx);
    }

    pub fn open_start(&mut self, start: Start, window: &mut Window, cx: &mut Context<Self>) {
        for folder in start.folders {
            self.show_folder(folder, window, cx);
        }
        if let Some(path) = start.select {
            let folder = path.parent().unwrap_or(&path).to_owned();
            self.show_folder(folder, window, cx);
            let name = path.file_name().map(|name| name.to_owned());
            let id = self.tab().id;
            self.tab_mut().reselect = name;
            self.load(id, cx);
        }
        // A question stays open, and has the keyboard.
        if self.dialog().is_some() {
            self.dialog_focus[0].focus(window, cx);
        } else if let Some(text) = start.search {
            self.search_for(text, window, cx);
        }
        cx.notify();
    }

    /// Goes to the tab that has this folder, or opens a new one.
    fn show_folder(&mut self, folder: PathBuf, window: &mut Window, cx: &mut Context<Self>) {
        let shows = |tab: &Tab| tab.path == folder;
        let mut panes = self.panes.iter().enumerate();
        // The pane that is used now counts first.
        let ours = self.panes[self.active_pane].tabs.iter().position(shows);
        let found = ours.map(|at| (self.active_pane, at)).or_else(|| {
            panes.find_map(|(pane, shown)| Some((pane, shown.tabs.iter().position(shows)?)))
        });
        match found {
            Some((pane, tab)) => self.select_tab(pane, tab, window, cx),
            None => {
                self.open_tab(folder, cx);
                self.show_tab(window, cx);
            }
        }
    }

    /// Takes a tab out, and its pane if that is empty then. It must not be the only one.
    pub fn take_tab(&mut self, pane: usize, at: usize) -> Tab {
        let source = &mut self.panes[pane];
        let tab = source.tabs.remove(at);
        if source.active > at || source.active == source.tabs.len() {
            source.active = source.active.saturating_sub(1);
        }
        if source.tabs.is_empty() {
            self.panes.remove(pane);
            self.motion.close_pane();
            self.active_pane -= usize::from(pane < self.active_pane);
            self.active_pane = self.active_pane.min(self.panes.len() - 1);
        }
        tab
    }

    /// Gives back what was taken. The pane can be gone.
    pub fn put_back(&mut self, tab: Tab, pane: usize, at: usize) {
        self.active_pane = pane.min(self.panes.len() - 1);
        let pane = &mut self.panes[self.active_pane];
        pane.active = at.min(pane.tabs.len());
        pane.tabs.insert(pane.active, tab);
    }

    /// Puts a tab before the one at `index`, or at the end, also in another pane.
    pub fn move_tab(
        &mut self,
        id: u64,
        pane: usize,
        index: usize,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some((from, at)) = self.place_of_tab(id) else {
            return;
        };
        let source = &mut self.panes[from];
        let tab = source.tabs.remove(at);
        if source.active > at || source.active == source.tabs.len() {
            source.active = source.active.saturating_sub(1);
        }
        let mut pane = pane;
        let target = &mut self.panes[pane];
        let index = index.min(target.tabs.len());
        target.tabs.insert(index, tab);
        target.active = index;
        if self.panes[from].tabs.is_empty() {
            self.panes.remove(from);
            self.motion.close_pane();
            pane -= usize::from(from < pane);
        }
        self.active_pane = pane;
        self.show_tab(window, cx);
    }

    pub fn place_of_tab(&self, id: u64) -> Option<(usize, usize)> {
        let mut panes = self.panes.iter().enumerate();
        panes.find_map(|(pane, shown)| {
            let at = shown.tabs.iter().position(|tab| tab.id == id)?;
            Some((pane, at))
        })
    }

    /// Another tab of the active pane is shown now.
    fn show_beside(&mut self, cx: &Context<Self>) {
        let tab = self.tab();
        tab.entrance.set(Some(Entrance::new(Way::Beside)));
        let id = tab.id;
        self.motion.switch_tab(id, cx);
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

    /// A press on empty space in the list. As in File Explorer, nothing is selected then,
    /// unless a key is held to select more.
    pub fn press_empty(
        &mut self,
        pane: usize,
        event: &MouseDownEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.activate_pane(pane, window, cx);
        self.focus_list(window, cx);
        if !event.modifiers.control && !event.modifiers.shift {
            self.tab_mut().pick_none();
            cx.notify();
        }
        if event.button == MouseButton::Left {
            self.begin_frame(pane, event.position, event.modifiers, cx);
        }
    }

    pub fn select_and_show(&mut self, position: usize, pick: Pick, cx: &mut Context<Self>) {
        self.select(position, pick, cx);
        self.tab().reveal();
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
        } else if apilage_archive::Format::of(&path).is_some() {
            self.navigate(path, window, cx);
        } else {
            self.start("Cannot open the file", cx, move || launch::open(&path));
        }
    }

    /// Opens files, and folders in tabs. One folder opens in this tab.
    pub(super) fn open_targets(
        &mut self,
        in_tabs: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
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
    pub(super) fn ask_windows(
        &mut self,
        request: fn(Vec<PathBuf>) -> Request,
        cx: &mut Context<Self>,
    ) {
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
}
