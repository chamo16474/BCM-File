// Copyright (c) 2026 Buddhimal Chamod Madagedara. All rights reserved.

//! Lists the open folders in the background and keeps them up to date.

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use bcm_fs::entry::Entry;
use bcm_fs::listing::{Cancel, ListError, list};
use bcm_fs::places;
use bcm_fs::shares;
use bcm_fs::walk::files_below;
use bcm_fs::watch::Watcher;
use gpui::{AsyncApp, Context, WeakEntity};

use crate::archives::{self, Place};
use crate::group::{Order, Shown};
use crate::home::is_home;
use crate::remote;
use crate::tab::LoadState;

use super::{Browser, Overlay, POLL_LOADING, SLOW, lock};

const POLL_CHANGES: Duration = Duration::from_millis(500);
/// Files in the flat view.
const MOST_FLAT: usize = 200_000;
/// Servers may not report changes, so network folders are also listed again regularly.
const NETWORK_REFRESH: Duration = Duration::from_secs(30);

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

impl Browser {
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
            places::is_network(&path, &self.drives)
                && !flat
                && !remote::is_remote(&path)
                && !shares::is_server(&path)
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
}
