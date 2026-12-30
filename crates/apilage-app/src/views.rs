// Copyright (c) 2026 Buddhimal Chamod Madagedara. MIT License.

//! The gallery, the column view, the flat view, and the sizes of folders.

use std::ffi::OsString;
use std::ops::Range;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use apilage_core::settings::{SortKey, ViewMode};
use apilage_fs::arrange::{Arrangement, arrange};
use apilage_fs::entry::Entry;
use apilage_fs::listing::Cancel;
use apilage_fs::shares::is_server;
use apilage_fs::{places, walk};
use apilage_ops::sizes::total;
use gpui::{
    AnyElement, Context, MouseButton, Role, ScrollEvent, ScrollStrategy, UniformListScrollHandle,
    Window, div, prelude::*, px, uniform_list,
};
use gpui_component::ActiveTheme;
use gpui_component::scroll::ScrollableElement;

use crate::browser::{Browser, WAIT, lock};
use crate::direction::{Directed as _, onward};
use crate::format;
use crate::remote::is_remote;
use crate::signal::Signal;
use crate::sizes::{self, row_height};
use crate::tab::{Pick, Tab};
use crate::ui::{empty_space, icon};

/// The width of one folder in the column view.
const LEVEL: f32 = 230.;
/// Parent folders that are kept ready.
const PARENTS: usize = 6;
const LOOK_AT_SIZES: Duration = Duration::from_millis(200);
/// Threads that add up folders. More would slow the rest of the computer down.
const THREADS: usize = 3;

/// A folder that the column view shows beside the list.
pub struct Level {
    entries: Vec<Entry>,
    /// The load of the tab it belongs to, and whether hidden files are shown.
    version: (u64, bool),
    cancel: Cancel,
    scroll: UniformListScrollHandle,
}

impl Drop for Level {
    fn drop(&mut self) {
        self.cancel.cancel();
    }
}

/// The parent folders, nearest first, each with the name of the child on the way.
fn parents(path: &Path) -> impl Iterator<Item = (PathBuf, OsString)> {
    path.ancestors().filter_map(|folder| {
        let parent = folder.parent()?.to_owned();
        Some((parent, folder.file_name()?.to_owned()))
    })
}

fn selected_folder(tab: &Tab) -> Option<PathBuf> {
    let entry = tab.entry(tab.selected?)?;
    entry.is_dir().then(|| tab.path.join(&entry.name))
}

impl Browser {
    // ---- Flat view ----

    pub fn toggle_flat(&mut self, cx: &mut Context<Self>) {
        let tab = self.tab_mut();
        if tab.archive.is_some() {
            self.message = Some("Not available inside an archive.".into());
            return;
        }
        let flat = !tab.flat;
        // As if it were another folder, so the old rows go at once.
        let path = tab.path.clone();
        let id = tab.id;
        tab.clear();
        tab.flat = flat;
        self.message = flat.then(|| format!("All files below {}", path.display()).into());
        self.load(id, cx);
    }

    // ---- Sizes of folders ----

    pub fn toggle_folder_sizes(&mut self, cx: &mut Context<Self>) {
        self.settings.folder_sizes = !self.settings.folder_sizes;
        let tabs = self.panes.iter_mut().map(|p| &mut p.tabs[p.active]);
        let shown: Vec<u64> = tabs
            .map(|tab| {
                tab.folder_sizes = Arc::default();
                tab.id
            })
            .collect();
        for id in shown {
            // Loading also ends measuring.
            self.load(id, cx);
        }
        self.message = Some(match self.settings.folder_sizes {
            true => "Folders on local drives are measured.".into(),
            false => "Folder sizes are hidden.".into(),
        });
        self.save(cx);
    }

    /// Adds up the folders of a tab, one after the other, until the tab loads again.
    pub fn measure_folders(&mut self, id: u64, cx: &mut Context<Self>) {
        if !self.settings.folder_sizes {
            return;
        }
        let drives = self.drives.clone();
        let Some(tab) = self.tab_by_id(id) else {
            return;
        };
        if tab.flat || tab.archive.is_some() || places::is_network(&tab.path, &drives) {
            return;
        }
        let folders = tab.entries.iter().filter(|e| e.is_dir() && !e.is_link());
        let mut folders: Vec<OsString> = folders.map(|folder| folder.name.clone()).collect();
        folders.sort_by_key(|name| tab.folder_sizes.contains_key(name));
        let (path, cancel, generation) = (tab.path.clone(), tab.cancel.clone(), tab.generation);
        let found = Arc::new(Mutex::new((Vec::new(), false)));
        let place = found.clone();
        std::thread::spawn(move || {
            for name in folders {
                let size = total(&path.join(&name), THREADS, || cancel.is_cancelled());
                let Some(size) = size else {
                    break;
                };
                lock(&place).0.push((name, size));
            }
            lock(&place).1 = true;
        });
        cx.spawn(async move |this, cx| {
            loop {
                cx.background_executor().timer(LOOK_AT_SIZES).await;
                let (new, done) = {
                    let mut found = lock(&found);
                    (std::mem::take(&mut found.0), found.1)
                };
                let go_on = this.update(cx, |this, cx| {
                    let tab = this.tab_by_id(id)?;
                    if tab.generation != generation {
                        return None;
                    }
                    if !new.is_empty() {
                        Arc::make_mut(&mut tab.folder_sizes).extend(new);
                        cx.notify();
                    }
                    // Rows would jump if they were sorted all the time.
                    if done && tab.view.order_of(SortKey::Size).is_some() {
                        this.rearrange(id, cx);
                    }
                    (!done).then_some(())
                });
                if !matches!(go_on, Ok(Some(()))) {
                    return;
                }
            }
        })
        .detach();
    }

    // ---- Columns ----

    /// Called for every frame. Reads the folders that the column view shows beside the list.
    pub fn follow_levels(&mut self, cx: &mut Context<Self>) {
        let hidden = self.settings.show_hidden;
        let mut wanted: Vec<(PathBuf, (u64, bool), Option<OsString>)> = Vec::new();
        for pane in &self.panes {
            let tab = &pane.tabs[pane.active];
            let special = tab.archive.is_some() || is_remote(&tab.path) || is_server(&tab.path);
            if tab.view.mode != ViewMode::Columns || special {
                continue;
            }
            let version = (tab.generation, hidden);
            let parents = parents(&tab.path).take(PARENTS);
            wanted.extend(parents.map(|(path, child)| (path, version, Some(child))));
            wanted.extend(selected_folder(tab).map(|path| (path, version, None)));
        }
        if self.levels.is_empty() && wanted.is_empty() {
            return;
        }
        self.levels
            .retain(|path, _| wanted.iter().any(|(other, ..)| other == path));
        for (path, version, child) in wanted {
            let cancel = Cancel::default();
            // Two panes can want the same folder. The first one decides.
            match self.levels.get_mut(&path) {
                Some(level) if level.version.1 == hidden && level.version.0 >= version.0 => {
                    continue;
                }
                Some(level) => {
                    level.cancel.cancel();
                    level.cancel = cancel.clone();
                    level.version = version;
                }
                None => {
                    let level = Level {
                        entries: Vec::new(),
                        version,
                        cancel: cancel.clone(),
                        scroll: UniformListScrollHandle::new(),
                    };
                    self.levels.insert(path.clone(), level);
                }
            }
            self.read_level(path, version, child, cancel, cx);
        }
    }

    fn read_level(
        &self,
        path: PathBuf,
        version: (u64, bool),
        child: Option<OsString>,
        cancel: Cancel,
        cx: &mut Context<Self>,
    ) {
        let result = Arc::new(Mutex::new(None));
        let ready = Signal::default();
        let end = ready.at_end();
        let (folder, place) = (path.clone(), result.clone());
        let how = Arrangement {
            show_hidden: version.1,
            ..Default::default()
        };
        let job = move || {
            let _end = end;
            if cancel.is_cancelled() {
                return;
            }
            let entries = walk::read_until(&folder, &cancel).unwrap_or_default();
            let order = arrange(&entries, &how);
            let sorted = order.iter().map(|&index| entries[index as usize].clone());
            *lock(&place) = Some(sorted.collect::<Vec<_>>());
        };
        if self.workers.submit(&path, job).is_err() {
            return;
        }
        cx.spawn(async move |this, cx| {
            loop {
                ready.wait(WAIT, cx).await;
                let entries = lock(&result).take();
                let go_on = this.update(cx, |this, cx| {
                    let level = this.levels.get_mut(&path)?;
                    if level.version != version {
                        return None;
                    }
                    let Some(entries) = entries else {
                        return Some(());
                    };
                    let first = level.entries.is_empty();
                    let at = child.as_ref().and_then(|child| {
                        let child = child.to_string_lossy().to_lowercase();
                        let same = |e: &Entry| e.name.to_string_lossy().to_lowercase() == child;
                        entries.iter().position(same)
                    });
                    if let Some(at) = at.filter(|_| first) {
                        level.scroll.scroll_to_item(at, ScrollStrategy::Center);
                    }
                    level.entries = entries;
                    cx.notify();
                    None
                });
                if !matches!(go_on, Ok(Some(()))) {
                    return;
                }
            }
        })
        .detach();
    }

    fn render_level(
        &self,
        pane: usize,
        path: &Path,
        child: Option<OsString>,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let Some(level) = self.levels.get(path) else {
            return div().into_any_element();
        };
        let is_parent = child.is_some();
        let child = child.map(|child| child.to_string_lossy().to_lowercase());
        let scroll = level.scroll.clone();
        let folder = path.to_owned();
        let rows = uniform_list(
            gpui::SharedString::from(format!("level-{pane}-{}", path.display())),
            level.entries.len(),
            cx.processor(move |this, range: Range<usize>, _, cx| {
                let Some(level) = this.levels.get(&folder) else {
                    return Vec::new();
                };
                let theme = cx.theme();
                let (hover, active) = (theme.list_hover, theme.list_active);
                let muted = theme.muted_foreground;
                let entries = range.filter_map(|at| Some((at, level.entries.get(at)?)));
                let size = this.settings.list_icon as f32;
                let rows = entries
                    .map(|(at, entry)| {
                        let name = format::name(entry, this.settings.show_extensions);
                        let on_way = child
                            .as_ref()
                            .is_some_and(|c| *c == entry.name.to_string_lossy().to_lowercase());
                        let (item, is_dir) = (folder.join(&entry.name), entry.is_dir());
                        div()
                            .id(at)
                            .debug_selector(|| format!("level-{}", entry.name.to_string_lossy()))
                            .role(Role::ListItem)
                            .aria_label(name.clone())
                            .row()
                            .items_center()
                            .gap_2()
                            .h(row_height(&this.settings))
                            .text_size(sizes::file_text(&this.settings))
                            .w_full()
                            // Like the rows of the list beside it, which have a border.
                            .px(px(5.))
                            .rounded(px(6.))
                            .cursor_pointer()
                            .when(entry.is_hidden(), |row| row.opacity(0.6))
                            .when(on_way, |row| row.bg(active))
                            .when(!on_way, |row| row.hover(move |style| style.bg(hover)))
                            .on_mouse_down(
                                MouseButton::Left,
                                cx.listener(move |this, _, window, cx| {
                                    // The space around it would select nothing.
                                    cx.stop_propagation();
                                    this.activate_pane(pane, window, cx);
                                    this.focus_list(window, cx);
                                }),
                            )
                            .on_click(cx.listener(move |this, _, window, cx| {
                                this.activate_pane(pane, window, cx);
                                if is_dir {
                                    this.navigate(item.clone(), window, cx);
                                } else {
                                    this.show_item(&item, window, cx);
                                }
                            }))
                            .child(this.item_symbol(&folder, entry, size))
                            .child(div().flex_1().min_w_0().truncate().child(name))
                            .children(
                                is_dir.then(|| icon(onward()).text_size(px(9.)).text_color(muted)),
                            )
                    })
                    .collect();
                this.follow_thumbnails(cx);
                rows
            }),
        );
        div()
            .relative()
            .size_full()
            .p_1()
            // The folder beside the list is the selected one, which stays.
            .when(is_parent, |level| empty_space(level, pane, cx))
            .child(rows.track_scroll(&scroll).size_full())
            .vertical_scrollbar(&scroll)
            .into_any_element()
    }

    pub fn render_columns(
        &self,
        pane: usize,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let tab = &self.panes[pane].tabs[self.panes[pane].active];
        let fit = (self.pane_width(pane, window) / LEVEL).max(1.) as usize;
        let border = cx.theme().border;
        let mut before: Vec<_> = parents(&tab.path)
            .take(PARENTS.min(fit.saturating_sub(2)))
            .collect();
        before.reverse();
        let before: Vec<_> = before
            .into_iter()
            .map(|(path, child)| {
                div()
                    .flex_none()
                    .w(px(LEVEL))
                    .h_full()
                    .line_at_end()
                    .border_color(border)
                    .child(self.render_level(pane, &path, Some(child), cx))
            })
            .collect();
        let after = (fit > 1).then(|| {
            let selected = tab.selected.and_then(|at| tab.entry(at));
            let content = match (selected_folder(tab), selected) {
                (Some(folder), _) => self.render_level(pane, &folder, None, cx),
                // There is one preview, for the active pane.
                (None, Some(entry)) if pane == self.active_pane => {
                    self.render_content(entry, false, cx)
                }
                _ => div().into_any_element(),
            };
            div()
                .flex()
                .flex_col()
                .flex_1()
                .min_w_0()
                .h_full()
                .line_at_start()
                .border_color(border)
                .child(content)
        });
        let own = div()
            .flex()
            .flex_col()
            .h_full()
            .py_1()
            .min_w_0()
            .map(|own| match after {
                Some(_) => own.flex_none().w(px(LEVEL)),
                None => own.flex_1(),
            });
        let own = empty_space(own, pane, cx).child(self.render_items(pane, window, cx));
        div()
            .row()
            .flex_1()
            .min_h_0()
            .children(before)
            .child(own)
            .children(after)
            .into_any_element()
    }

    // ---- Gallery ----

    pub fn render_gallery(
        &self,
        pane: usize,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let tab = &self.panes[pane].tabs[self.panes[pane].active];
        let count = tab.shown.order.len();
        let fit = self.row_length(pane, window);
        let selected = tab.selected.unwrap_or(0);
        // The selected item stays in the middle, except at the ends.
        let first = selected
            .saturating_sub(fit / 2)
            .min(count.saturating_sub(fit));
        let strip = self.render_row(pane, first..(first + fit).min(count), &[], window, cx);
        self.follow_thumbnails(cx);
        let entry = tab.entry(selected);
        let large = entry.map(|entry| match pane == self.active_pane {
            true => self.render_content(entry, true, cx),
            false => div()
                .row()
                .flex_1()
                .items_center()
                .justify_center()
                .child(self.item_symbol(&tab.path, entry, 80.))
                .into_any_element(),
        });
        div()
            .flex()
            .flex_1()
            .flex_col()
            .min_h_0()
            .children(large)
            .child(
                div()
                    .id(("strip", pane))
                    .flex_none()
                    .py_1()
                    .border_t_1()
                    .border_color(cx.theme().border)
                    .on_scroll(cx.listener(move |this, event: &ScrollEvent, window, cx| {
                        this.activate_pane(pane, window, cx);
                        let moved = event.delta.pixel_delta(px(20.));
                        let down = moved.x + moved.y < px(0.);
                        let at = this.tab().selected.unwrap_or(0);
                        let next = if down { at + 1 } else { at.saturating_sub(1) };
                        this.select(next, Pick::Only, cx);
                    }))
                    .child(empty_space(strip.justify_center(), pane, cx)),
            )
            .into_any_element()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parents_know_the_way() {
        let of = |path: &str| {
            let parents = parents(Path::new(path)).collect::<Vec<_>>();
            let text = |(a, b): &(PathBuf, OsString)| format!("{} > {}", a.display(), b.display());
            parents.iter().map(text).collect::<Vec<_>>()
        };
        assert_eq!(of(r"C:\a\b"), [r"C:\a > b", r"C:\ > a"]);
        assert_eq!(of(r"\\server\share\x"), [r"\\server\share\ > x"]);
        assert!(of(r"C:\").is_empty());
    }
}
