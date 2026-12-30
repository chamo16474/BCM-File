// Copyright (c) 2026 Buddhimal Chamod Madagedara. MIT License.

//! The state of one tab: where it is, where it was, and what is listed.

use std::cell::{Cell, RefCell};
use std::collections::{BTreeSet, HashMap, HashSet};
use std::ffi::OsString;
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::sync::Arc;

use apilage_core::settings::{FolderView, Settings, SortKey, ViewMode};
use apilage_fs::arrange::{Arrangement, Key};
use apilage_fs::entry::Entry;
use apilage_fs::listing::Cancel;
use apilage_fs::shares;
use apilage_fs::watch::Watcher;
use apilage_ops::Control;
use gpui::{Pixels, ScrollStrategy, Size};
use gpui_component::VirtualListScrollHandle;

use crate::archives::Place;
use crate::frame::Frame;
use crate::group::{Order, Rows, Shown};
use crate::home::is_home;
use crate::language::tr;
use crate::motion::{Entrance, Way};
use crate::remote::{is_remote, text_of};
use crate::trash::is_bin;
use crate::zoom::Held;

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum LoadState {
    Loading,
    /// No answer yet after the time limit. The rows appear if it answers later.
    Slow,
    Ready,
    Failed(String),
}

/// The height of every row, with the row length and the heights it was worked out for.
type Heights = ((usize, Pixels, Pixels), Rc<Vec<Size<Pixels>>>);

/// What happens to the selection when the keyboard or mouse goes to an item.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Pick {
    /// Selects only this item.
    Only,
    /// Selects everything from the last picked item to this one.
    Range,
    /// Adds or removes this item.
    Toggle,
    /// Leaves the selection as it is.
    Keep,
}

pub struct Tab {
    pub id: u64,
    pub path: PathBuf,
    back: Vec<PathBuf>,
    forward: Vec<PathBuf>,
    pub entries: Arc<Vec<Entry>>,
    /// The entries are all of the folder, as it was when it was read.
    pub complete: bool,
    /// The filtered, sorted and grouped items.
    pub shown: Shown,
    /// The number of items side by side when last drawn.
    pub row_length: Cell<usize>,
    /// Kept until the items change, so that not every frame goes through all rows.
    heights: RefCell<Option<Heights>>,
    /// The item the keyboard is on, as a position in the shown items.
    pub selected: Option<usize>,
    /// All selected items, as positions in the shown items.
    pub marked: BTreeSet<usize>,
    /// Where a range of selected items begins.
    anchor: usize,
    /// Drawn with the mouse to select what is in it.
    pub frame: Option<Frame>,
    pub filter: String,
    pub view: FolderView,
    pub state: LoadState,
    /// The items are those of the last time, because the location does not answer now.
    pub late: bool,
    /// Changes with every load, so results of an older one are ignored.
    pub generation: u64,
    pub cancel: Cancel,
    pub watcher: Option<Watcher>,
    /// Stops reading an archive.
    pub unpacking: Arc<Control>,
    /// Set if this folder is inside an archive.
    pub archive: Option<Place>,
    pub scroll: VirtualListScrollHandle,
    /// Stays where it is while the view changes.
    pub held: Cell<Option<Held>>,
    /// Selected again once listed: a folder we came up from, or the item before a refresh.
    pub reselect: Option<OsString>,
    /// Lists the files of all subfolders instead of the folder itself.
    pub flat: bool,
    /// What is in the folders of the list, as far as it was measured.
    pub folder_sizes: Arc<HashMap<OsString, u64>>,
    /// How the content comes in, until it is there.
    pub entrance: Cell<Option<Entrance>>,
    to_reveal: Cell<bool>,
    /// The width of its title when last drawn.
    pub title_width: Rc<Cell<Pixels>>,
}

impl Tab {
    pub fn new(id: u64, path: PathBuf, settings: &Settings) -> Self {
        Self {
            id,
            view: view_of(settings, &path),
            path,
            back: Vec::new(),
            forward: Vec::new(),
            entries: Arc::default(),
            complete: false,
            shown: Shown::default(),
            row_length: Cell::new(1),
            heights: RefCell::default(),
            selected: None,
            marked: BTreeSet::new(),
            anchor: 0,
            frame: None,
            filter: String::new(),
            state: LoadState::Loading,
            late: false,
            generation: 0,
            cancel: Cancel::default(),
            watcher: None,
            unpacking: Arc::default(),
            archive: None,
            scroll: VirtualListScrollHandle::new(),
            held: Cell::default(),
            reselect: None,
            flat: false,
            folder_sizes: Arc::default(),
            entrance: Cell::default(),
            to_reveal: Cell::default(),
            title_width: Rc::default(),
        }
    }

    pub fn title(&self) -> String {
        name_of(&self.path)
    }

    pub fn go(&mut self, path: PathBuf, settings: &Settings) {
        if path != self.path {
            let old = std::mem::replace(&mut self.path, path);
            self.back.push(old);
            self.forward.clear();
            self.moved(Way::Onward, settings);
        }
    }

    /// Returns false if there is nowhere to go.
    pub fn go_back(&mut self, settings: &Settings) -> bool {
        let Some(path) = self.back.pop() else {
            return false;
        };
        let left = std::mem::replace(&mut self.path, path);
        self.moved(Way::Back, settings);
        self.reselect = name_towards(&self.path, &left);
        self.forward.push(left);
        true
    }

    pub fn go_forward(&mut self, settings: &Settings) -> bool {
        let Some(path) = self.forward.pop() else {
            return false;
        };
        let left = std::mem::replace(&mut self.path, path);
        self.moved(Way::Onward, settings);
        self.reselect = name_towards(&self.path, &left);
        self.back.push(left);
        true
    }

    pub fn go_up(&mut self, settings: &Settings) -> bool {
        let Some(parent) = shares::parent(&self.path) else {
            return false;
        };
        let child = name_towards(&parent, &self.path);
        self.go(parent, settings);
        self.entrance.set(Some(Entrance::new(Way::Up)));
        self.reselect = child;
        true
    }

    pub fn can_go_back(&self) -> bool {
        !self.back.is_empty()
    }

    pub fn can_go_forward(&self) -> bool {
        !self.forward.is_empty()
    }

    fn moved(&mut self, way: Way, settings: &Settings) {
        self.view = view_of(settings, &self.path);
        self.entrance.set(Some(Entrance::new(way)));
        self.clear();
    }

    /// Forgets what was listed.
    pub fn clear(&mut self) {
        self.entries = Arc::default();
        self.complete = false;
        self.late = false;
        self.archive = None;
        self.shown = Shown::default();
        self.heights.take();
        self.selected = None;
        self.marked.clear();
        self.frame = None;
        self.reselect = None;
        self.to_reveal.set(false);
        self.filter.clear();
        self.flat = false;
        self.folder_sizes = Arc::default();
    }

    pub fn entry(&self, position: usize) -> Option<&Entry> {
        self.entries.get(*self.shown.order.get(position)? as usize)
    }

    pub fn pick(&mut self, position: usize, pick: Pick) {
        let Some(last) = self.shown.order.len().checked_sub(1) else {
            return;
        };
        let position = position.min(last);
        self.selected = Some(position);
        match pick {
            Pick::Only => self.marked = [position].into(),
            Pick::Range => {
                let anchor = self.anchor.min(last);
                self.marked = (anchor.min(position)..=anchor.max(position)).collect();
            }
            Pick::Toggle => {
                if !self.marked.remove(&position) {
                    self.marked.insert(position);
                }
            }
            Pick::Keep => {}
        }
        if matches!(pick, Pick::Only | Pick::Toggle) {
            self.anchor = position;
        }
    }

    /// Moves the keyboard to an item, where also the next range begins.
    pub fn set_current(&mut self, position: Option<usize>) {
        self.selected = position;
        self.anchor = position.unwrap_or(0);
    }

    /// Selects nothing, so that the folder itself is meant.
    pub fn pick_none(&mut self) {
        if self.view.mode == ViewMode::Gallery {
            // It always shows one item, and that one stays.
            if let Some(shown) = self.selected {
                self.pick(shown, Pick::Only);
            }
            return;
        }
        self.selected = None;
        self.marked.clear();
        self.anchor = 0;
        // A listing that is still running would select it again.
        self.reselect = None;
    }

    pub fn pick_all(&mut self) {
        self.marked = (0..self.shown.order.len()).collect();
    }

    pub fn invert(&mut self) {
        self.marked = (0..self.shown.order.len())
            .filter(|position| !self.marked.contains(position))
            .collect();
    }

    /// The folder cannot be read, or does not answer.
    pub fn has_failed(&self) -> bool {
        self.late || matches!(self.state, LoadState::Failed(_) | LoadState::Slow)
    }

    pub fn marked_entries(&self) -> impl Iterator<Item = &Entry> {
        self.marked
            .iter()
            .filter_map(|&position| self.entry(position))
    }

    pub fn marked_paths(&self) -> Vec<PathBuf> {
        self.marked_entries()
            .map(|entry| self.path.join(&entry.name))
            .collect()
    }

    /// The selected item has to be visible in the next frame.
    pub fn reveal(&self) {
        self.to_reveal.set(true);
    }

    /// Scrolls to the selected item if that is wanted. Only for drawing: before it, nobody knows
    /// how many items stand side by side.
    pub fn follow_reveal(&self) {
        if self.to_reveal.take()
            && let Some(position) = self.selected
        {
            let row = Rows::new(&self.shown, self.row_length.get()).row_of(position);
            // Above the first items is only their title, which would stay out of sight.
            let first = row == 1 && !self.shown.groups.is_empty();
            let row = if first { 0 } else { row };
            self.scroll.scroll_to_item(row, ScrollStrategy::Nearest);
        }
    }

    /// The heights of the rows with `length` items side by side, for the virtual list.
    pub fn heights(&self, length: usize, title: Pixels, item: Pixels) -> Rc<Vec<Size<Pixels>>> {
        let wanted = (length, title, item);
        let mut kept = self.heights.borrow_mut();
        if let Some((of, heights)) = &*kept
            && *of == wanted
        {
            return heights.clone();
        }
        let heights = Rc::new(Rows::new(&self.shown, length).heights(title, item));
        *kept = Some((wanted, heights.clone()));
        heights
    }

    pub fn selected_name(&self) -> Option<OsString> {
        Some(self.entry(self.selected?)?.name.clone())
    }

    pub fn arrangement(&self, settings: &Settings) -> Order {
        let key = |sort| match sort {
            SortKey::Name => Key::Name,
            SortKey::Modified => Key::Modified,
            SortKey::Type => Key::Type,
            SortKey::Size => Key::Size,
        };
        let then = self.view.then.iter();
        let arrangement = Arrangement {
            key: key(self.view.sort),
            descending: self.view.descending,
            then: then.map(|next| (key(next.key), next.descending)).collect(),
            show_hidden: settings.show_hidden,
            filter: self.filter.clone(),
        };
        Order {
            sizes: match self.view.order_of(SortKey::Size) {
                Some(_) => self.folder_sizes.clone(),
                None => Arc::default(),
            },
            arrangement,
            grouped: self.view.grouped,
        }
    }

    /// Shows a new listing or order, and keeps the same items selected.
    pub fn show(&mut self, entries: Arc<Vec<Entry>>, shown: Shown) {
        let (current, marked) = match self.reselect.clone() {
            Some(name) => (Some(name.clone()), HashSet::from([name])),
            None => {
                let marked = self.marked_entries().map(|entry| entry.name.clone());
                (self.selected_name(), marked.collect())
            }
        };
        let framed: Option<HashSet<OsString>> = self.frame.as_ref().map(|frame| {
            let names = frame.before.iter().filter_map(|&at| self.entry(at));
            names.map(|entry| entry.name.clone()).collect()
        });
        self.entries = entries;
        self.shown = shown;
        self.heights.take();
        if let Some(names) = framed {
            let known = |at: &usize| self.entry(*at).is_some_and(|e| names.contains(&e.name));
            let before = (0..self.shown.order.len()).filter(known).collect();
            if let Some(frame) = &mut self.frame {
                frame.before = before;
            }
        }
        self.selected = None;
        self.marked.clear();
        if current.is_none() && marked.is_empty() {
            return;
        }
        for position in 0..self.shown.order.len() {
            let Some(entry) = self.entry(position) else {
                continue;
            };
            let (is_current, is_marked) = (
                current.as_ref() == Some(&entry.name),
                marked.contains(&entry.name),
            );
            if is_current {
                self.selected = Some(position);
                self.anchor = position;
            }
            if is_marked {
                self.marked.insert(position);
            }
        }
        if self.selected.is_some() {
            // From now on the user decides.
            self.reselect = None;
        }
    }
}

impl Drop for Tab {
    fn drop(&mut self) {
        self.cancel.cancel();
        self.unpacking.cancel();
    }
}

/// What has to be opened in `folder` to come to `below`, however deep that is.
fn name_towards(folder: &Path, below: &Path) -> Option<OsString> {
    let mut path = below.to_owned();
    loop {
        let parent = shares::parent(&path)?;
        if parent == folder {
            let name = path.file_name().or(shares::share_name(&path));
            return name.map(|name| name.to_owned());
        }
        path = parent;
    }
}

fn view_of(settings: &Settings, path: &Path) -> FolderView {
    let key = path.to_string_lossy();
    let view = settings.folder_views.get(key.as_ref());
    view.unwrap_or(&settings.default_view).clone()
}

pub fn name_of(path: &Path) -> String {
    if is_home(path) {
        return tr("Home").to_string();
    }
    if is_bin(path) {
        return tr("Recycle Bin").to_string();
    }
    if path.file_name().is_none() && is_remote(path) {
        let text = text_of(path);
        let place = text.split_once("://").map_or(&text[..], |(_, place)| place);
        return place.trim_end_matches('/').to_owned();
    }
    let name = path.file_name().unwrap_or(path.as_os_str());
    name.to_string_lossy()
        .trim_end_matches('\\')
        .trim_start_matches(r"\\?\")
        .to_owned()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn entry(name: &str) -> Entry {
        Entry {
            name: name.into(),
            attributes: 0,
            reparse_tag: 0,
            size: 0,
            modified: 0,
            created: 0,
        }
    }

    fn order(order: &[u32]) -> Shown {
        Shown {
            order: order.to_vec(),
            groups: Vec::new(),
        }
    }

    #[test]
    fn history_works_like_a_browser() {
        let settings = Settings::default();
        let mut tab = Tab::new(1, r"C:\a\b".into(), &settings);
        assert!(!tab.go_back(&settings));
        assert!(tab.go_up(&settings));
        assert_eq!(tab.path, Path::new(r"C:\a"));
        assert_eq!(tab.reselect, Some("b".into()));
        assert!(tab.go_up(&settings) && !tab.go_up(&settings));
        assert_eq!(tab.title(), "C:");
        assert!(tab.go_back(&settings) && tab.go_back(&settings));
        assert_eq!(tab.path, Path::new(r"C:\a\b"));
        assert!(tab.go_forward(&settings));
        tab.go(r"D:\".into(), &settings);
        assert!(!tab.can_go_forward() && tab.can_go_back());
    }

    #[test]
    fn going_back_selects_the_folder_one_comes_from() {
        let settings = Settings::default();
        let mut tab = Tab::new(1, r"C:\a".into(), &settings);
        tab.go(r"C:\a\b\c".into(), &settings);
        assert_eq!(tab.reselect, None);
        assert!(tab.go_back(&settings));
        assert_eq!(tab.reselect, Some("b".into()));
        // Deeper, there is nothing to select.
        assert!(tab.go_forward(&settings));
        assert_eq!(tab.reselect, None);
        // Up, and there again by going forward.
        assert!(tab.go_up(&settings) && tab.go_back(&settings));
        assert_eq!(tab.reselect, None);
        assert!(tab.go_forward(&settings));
        assert_eq!(tab.reselect, Some("c".into()));
        // Somewhere else, also if the name begins in the same way.
        tab.go(r"C:\a\b2".into(), &settings);
        assert!(tab.go_back(&settings));
        assert_eq!(tab.reselect, None);

        let mut tab = Tab::new(1, r"\\server".into(), &settings);
        tab.go(r"\\server\share\x".into(), &settings);
        assert!(tab.go_back(&settings));
        assert_eq!(tab.reselect, Some("share".into()));
    }

    #[test]
    fn selection_follows_the_item_when_the_list_changes() {
        let mut tab = Tab::new(1, r"C:\".into(), &Settings::default());
        tab.show(Arc::new(vec![entry("a"), entry("b")]), order(&[0, 1]));
        tab.pick(1, Pick::Only);
        tab.show(
            Arc::new(vec![entry("b"), entry("c"), entry("a")]),
            order(&[2, 0, 1]),
        );
        assert_eq!(tab.selected_name(), Some("b".into()));
        assert_eq!(tab.marked_paths(), [Path::new(r"C:\b")]);
        tab.show(Arc::new(vec![entry("c")]), order(&[0]));
        assert_eq!((tab.selected, tab.marked.len()), (None, 0));
    }

    #[test]
    fn several_items_can_be_selected() {
        let mut tab = Tab::new(1, r"C:\".into(), &Settings::default());
        tab.pick(0, Pick::Only);
        assert_eq!(tab.selected, None);
        let entries = ["a", "b", "c", "d"].map(entry).to_vec();
        tab.show(Arc::new(entries), order(&[0, 1, 2, 3]));
        let marked = |tab: &Tab| tab.marked.iter().copied().collect::<Vec<_>>();
        tab.pick(2, Pick::Only);
        tab.pick(0, Pick::Range);
        assert_eq!(marked(&tab), [0, 1, 2]);
        // The range still begins at the first item.
        tab.pick(9, Pick::Range);
        assert_eq!((marked(&tab), tab.selected), (vec![2, 3], Some(3)));
        tab.pick(0, Pick::Toggle);
        tab.pick(3, Pick::Toggle);
        tab.pick(1, Pick::Keep);
        assert_eq!((marked(&tab), tab.selected), (vec![0, 2], Some(1)));
        tab.invert();
        assert_eq!(marked(&tab), [1, 3]);
        tab.pick_all();
        assert_eq!(tab.marked_paths().len(), 4);
    }

    #[test]
    fn nothing_is_selected_except_in_the_gallery() {
        let mut tab = Tab::new(1, r"C:\".into(), &Settings::default());
        let entries = Arc::new(["a", "b", "c", "d"].map(entry).to_vec());
        tab.show(entries.clone(), order(&[0, 1, 2, 3]));
        tab.pick(1, Pick::Only);
        tab.pick(3, Pick::Range);
        tab.reselect = Some("c".into());
        tab.pick_none();
        assert_eq!((tab.selected, tab.marked.len()), (None, 0));
        // The end of a refresh selects nothing again.
        tab.show(entries, order(&[0, 1, 2, 3]));
        assert_eq!((tab.selected, tab.marked.len()), (None, 0));
        // A new range begins at the first item.
        tab.pick(1, Pick::Range);
        assert_eq!(tab.marked, [0, 1].into());

        tab.view.mode = ViewMode::Gallery;
        tab.pick_none();
        assert_eq!((tab.selected, &tab.marked), (Some(1), &[1].into()));
    }

    #[test]
    fn a_folder_keeps_its_own_view() {
        let mut settings = Settings::default();
        let special = FolderView {
            sort: SortKey::Size,
            ..Default::default()
        };
        settings.folder_views.insert(r"C:\x".into(), special);
        let mut tab = Tab::new(1, r"C:\".into(), &settings);
        assert_eq!(tab.view.sort, SortKey::Name);
        tab.go(r"C:\x".into(), &settings);
        assert_eq!(tab.view.sort, SortKey::Size);
    }
}
