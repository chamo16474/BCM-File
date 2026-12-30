// Copyright (c) 2026 Buddhimal Chamod Madagedara. MIT License.

//! Lists the open folders in the background and keeps them up to date.

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use apilage_fs::entry::Entry;
use apilage_fs::listing::{Cancel, ListError, list};
use apilage_fs::places;
use apilage_fs::shares;
use apilage_fs::walk::files_below;
use apilage_fs::watch::{Watcher, only_unfinished};
use apilage_fs::worker::WorkerError;
use gpui::{AsyncApp, Context, WeakEntity};

use crate::archives::{self, Place};
use crate::group::{Order, Shown};
use crate::home::is_home;
use crate::remote;
use crate::signal::Signal;
use crate::tab::LoadState;
use crate::trash::is_bin;

use super::{Browser, Overlay, SLOW, WAIT, lock};

const POLL_CHANGES: Duration = Duration::from_millis(500);
/// While something changes all the time, such as during a copy into this folder, a server lists
/// it at most this often. The first change after a while is shown at once.
const NETWORK_PAUSE: Duration = Duration::from_secs(2);
/// A folder rests this many times longer than listing it has taken. Otherwise a busy server
/// would do nothing else.
const REST: u32 = 4;
/// How soon a location is asked again that was busy.
const TRY_AGAIN: Duration = Duration::from_secs(1);
/// Files in the flat view.
const MOST_FLAT: usize = 200_000;
/// Servers may not report changes, so network folders are also listed again regularly.
const NETWORK_REFRESH: Duration = Duration::from_secs(30);

/// What the listing thread has found so far.
#[derive(Default)]
struct Progress {
    /// Rings for the first entries and at the end.
    news: Signal,
    entries: Vec<Entry>,
    watcher: Option<Watcher>,
    archive: Option<Place>,
    /// Something the user should know about the list.
    note: Option<String>,
    /// The archive cannot be read without a password, or not with this one.
    locked: Option<apilage_archive::Error>,
    done: Option<Result<(), String>>,
}

impl Browser {
    /// Lists a tab's folder on the thread of its drive or share. The UI never waits: it is
    /// woken for the first rows and at the end. A folder that was shown lately appears at once.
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
        if is_bin(&tab.path) {
            tab.state = LoadState::Ready;
            self.read_bin(cx);
            cx.notify();
            return;
        }
        tab.state = LoadState::Loading;
        self.show_known(id);
        let Some(tab) = self.tab_by_id(id) else {
            return;
        };
        // Also by the sizes of folders that are known again now.
        let how = tab.arrangement(&settings);
        let network = {
            let (path, flat) = (tab.path.clone(), tab.flat);
            // Reading all subfolders again and again would be too much for a server.
            // Listing a remote folder again would keep the connection busy for nothing.
            places::is_network(&path, &self.drives)
                && !flat
                && !remote::is_remote(&path)
                && !shares::is_server(&path)
        };
        let Some(tab) = self.tab_by_id(id) else {
            return;
        };

        // A refresh keeps the old rows until the new ones are complete.
        let is_refresh = !tab.entries.is_empty();
        let progress = Arc::new(Mutex::new(Progress::default()));
        let changed = Arc::new(AtomicBool::new(false));
        let job = {
            let (path, cancel) = (tab.path.clone(), tab.cancel.clone());
            let (progress, changed) = (progress.clone(), changed.clone());
            let (archives, unpacking) = (archives, tab.unpacking.clone());
            let flat = tab.flat;
            let news = lock(&progress).news.clone();
            move || {
                let _end = news.at_end();
                if cancel.is_cancelled() {
                    return;
                }
                if shares::is_server(&path) {
                    let result = shares::shares(&path);
                    let mut progress = lock(&progress);
                    progress.done = Some(match result {
                        Ok(entries) => {
                            progress.entries = entries;
                            Ok(())
                        }
                        Err(error) => Err(error.to_string()),
                    });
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
                        Err(apilage_archive::Error::Cancelled) => return,
                        Err(error) => {
                            let text = error.to_string();
                            progress.locked = error.is_about_password().then_some(error);
                            Err(text)
                        }
                    });
                    return;
                }
                // Watch first, so that a change during the listing is not missed.
                let flag = changed.clone();
                let watcher = match flat {
                    true => Watcher::recursive(&path, move |names| {
                        if !names.is_some_and(|names| only_unfinished(&names)) {
                            flag.store(true, Ordering::Release);
                        }
                    }),
                    false => Watcher::new(&path, move || flag.store(true, Ordering::Release)),
                };
                match watcher {
                    Ok(watcher) => lock(&progress).watcher = Some(watcher),
                    Err(error) => tracing::debug!("not watching: {error}"),
                }
                let add = |batch: Vec<Entry>| {
                    let mut progress = lock(&progress);
                    let first = progress.entries.is_empty();
                    progress.entries.extend(batch);
                    if first {
                        news.ring();
                    }
                };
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
        let started = Instant::now();
        if let Err(error) = workers.submit(&tab.path, job) {
            // The rows of the last time are more useful than an empty page.
            tab.late |= is_refresh;
            tab.state = match error {
                _ if is_refresh => LoadState::Ready,
                // It works on something else, and may well answer in a moment.
                WorkerError::NotResponding => LoadState::Slow,
                error => LoadState::Failed(error.to_string()),
            };
            cx.notify();
            // Nothing else would ask again.
            cx.spawn(async move |this, cx| {
                cx.background_executor().timer(TRY_AGAIN).await;
                let _ = this.update(cx, |this, cx| {
                    let tab = this.tab_by_id(id);
                    if tab.is_some_and(|tab| tab.generation == generation) {
                        this.load(id, cx);
                    }
                });
            })
            .detach();
            return;
        }
        cx.spawn(async move |this, cx| {
            let shown = Self::follow(&this, cx, id, generation, &progress, how, is_refresh).await;
            if shown.is_some() {
                let least = if network { NETWORK_PAUSE } else { POLL_CHANGES };
                let pause = least.max(started.elapsed() * REST).min(NETWORK_REFRESH);
                Self::await_change(&this, cx, id, generation, &changed, network, pause).await;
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
        is_refresh: bool,
    ) -> Option<()> {
        let mut shows_rows = is_refresh;
        let news = lock(progress).news.clone();
        let started = Instant::now();
        loop {
            news.wait(WAIT, cx).await;
            let (batch, watcher, done, archive, locked, note) = {
                let mut progress = lock(progress);
                let done = progress.done.take();
                let batch = if done.is_some() {
                    std::mem::take(&mut progress.entries)
                } else if shows_rows {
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
                if done.is_some() {
                    tab.late = false;
                }
                match done {
                    Some(Ok(())) => {
                        // The user may have scrolled away from the selection since then.
                        let is_new = !is_refresh || tab.reselect.is_some();
                        tab.show(entries, shown);
                        tab.reselect = None;
                        tab.complete = true;
                        tab.state = LoadState::Ready;
                        if is_new {
                            tab.reveal();
                        }
                        let folder = tab.path.clone();
                        this.look_at_git(folder, cx);
                        this.measure_folders(id, cx);
                        // The sort order or filter may have changed during the listing.
                        if changed {
                            this.rearrange(id, cx);
                        } else {
                            this.keep_known(id);
                        }
                    }
                    Some(Err(error)) => {
                        tab.show(Arc::default(), Shown::default());
                        tab.complete = false;
                        tab.state = LoadState::Failed(error);
                        let folder = tab.path.clone();
                        this.visited.forget(&folder);
                    }
                    None if !entries.is_empty() && tab.entries.is_empty() => {
                        tab.show(entries, shown);
                        tab.reveal();
                        shows_rows = true;
                    }
                    None if started.elapsed() > SLOW && !tab.entries.is_empty() => {
                        if std::mem::replace(&mut tab.late, true) {
                            return Some(());
                        }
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

    /// Shows what was in the folder the last time, until it is read again.
    fn show_known(&mut self, id: u64) {
        let mut tabs = self.panes.iter_mut().flat_map(|pane| &mut pane.tabs);
        if let Some(tab) = tabs.find(|tab| tab.id == id)
            && self.visited.show(tab, &self.settings)
        {
            tab.reveal();
        }
    }

    fn keep_known(&mut self, id: u64) {
        let mut tabs = self.panes.iter().flat_map(|pane| &pane.tabs);
        if let Some(tab) = tabs.find(|tab| tab.id == id) {
            self.visited.keep(tab, &self.settings);
        }
    }

    /// Asks for the password of an archive that a tab wants to show.
    fn unlock(&self, place: Place, error: apilage_archive::Error, id: u64, cx: &mut Context<Self>) {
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
        pause: Duration,
    ) {
        let started = Instant::now();
        loop {
            cx.background_executor().timer(POLL_CHANGES).await;
            let since = started.elapsed();
            let due = (changed.load(Ordering::Acquire) && since >= pause)
                || (network && since > NETWORK_REFRESH);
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
                    this.keep_known(id);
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
}

#[cfg(test)]
mod tests {
    use gpui::TestAppContext;

    use super::*;
    use crate::motion_tests::is_in_view;
    use crate::window_tests::open;

    #[gpui::test]
    fn the_folder_we_come_from_stays_in_view_while_the_list_grows(cx: &mut TestAppContext) {
        let mut window = open(cx, &["a.txt"]);
        let folders = |numbers: std::ops::Range<usize>| -> Vec<Entry> {
            let name = |at| format!("d{at:03}").into();
            numbers.map(|at| Entry::folder(name(at))).collect()
        };
        let progress = Arc::new(Mutex::new(Progress::default()));
        lock(&progress).entries = folders(100..200);
        let (browser, found) = (window.browser.clone(), progress.clone());
        window.update(|_, cx| {
            browser.update(cx, |this, cx| {
                this.next_id += 1;
                let (generation, settings) = (this.next_id, this.settings.clone());
                let tab = this.tab_mut();
                tab.clear();
                tab.generation = generation;
                tab.state = LoadState::Loading;
                tab.reselect = Some("d150".into());
                let (id, how) = (tab.id, tab.arrangement(&settings));
                cx.spawn(async move |this, cx| {
                    Browser::follow(&this, cx, id, generation, &found, how, false).await;
                })
                .detach();
            });
        });
        window.wait("the first part", |browser| {
            browser.tab().selected_name() == Some("d150".into())
        });
        assert!(is_in_view(&mut window, "d150"));
        // The rest comes before it, which moves it down.
        lock(&progress).entries.extend(folders(0..100));
        lock(&progress).done = Some(Ok(()));
        window.wait("the rest", |browser| {
            browser.tab().state == LoadState::Ready
        });
        assert!(is_in_view(&mut window, "d150"));
    }
}
