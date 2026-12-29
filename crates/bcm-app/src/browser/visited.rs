// Copyright (c) 2026 Buddhimal Chamod Madagedara. All rights reserved.

//! What was in the folders that were shown lately. Going back shows it at once, while the
//! folder is read again. Only in memory, and only of this window.

use std::collections::{HashMap, VecDeque};
use std::ffi::OsString;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use bcm_core::settings::Settings;
use bcm_fs::entry::Entry;

use crate::group::{Order, Shown};
use crate::home::is_page;
use crate::tab::{LoadState, Tab};

const MOST_FOLDERS: usize = 30;
/// In all folders together.
const MOST_ENTRIES: usize = 200_000;

struct Folder {
    path: PathBuf,
    entries: Arc<Vec<Entry>>,
    shown: Shown,
    how: Order,
    sizes: Arc<HashMap<OsString, u64>>,
}

/// The newest one is the last.
#[derive(Default)]
pub struct Visited(VecDeque<Folder>);

/// Archives can need a password, and the flat view can be very long.
fn is_usual(tab: &Tab) -> bool {
    !tab.flat && tab.archive.is_none() && !is_page(&tab.path)
}

impl Visited {
    /// Keeps the complete list of a tab.
    pub fn keep(&mut self, tab: &Tab, settings: &Settings) {
        if tab.state != LoadState::Ready || !tab.filter.is_empty() || !is_usual(tab) {
            return;
        }
        self.forget(&tab.path);
        if tab.entries.is_empty() {
            return;
        }
        self.0.push_back(Folder {
            path: tab.path.clone(),
            entries: tab.entries.clone(),
            shown: tab.shown.clone(),
            how: tab.arrangement(settings),
            sizes: tab.folder_sizes.clone(),
        });
        let count = |folders: &VecDeque<Folder>| -> usize {
            folders.iter().map(|folder| folder.entries.len()).sum()
        };
        while self.0.len() > MOST_FOLDERS || count(&self.0) > MOST_ENTRIES {
            self.0.pop_front();
        }
    }

    pub fn forget(&mut self, path: &Path) {
        self.0.retain(|folder| folder.path != path);
    }

    /// Shows what is known in a tab that shows nothing yet. Returns false if that is nothing,
    /// or if it would be in another order.
    pub fn show(&self, tab: &mut Tab, settings: &Settings) -> bool {
        if !tab.entries.is_empty() || !is_usual(tab) {
            return false;
        }
        let Some(known) = self.0.iter().find(|folder| folder.path == tab.path) else {
            return false;
        };
        // The user may have hidden the sizes since then.
        if settings.folder_sizes {
            tab.folder_sizes = known.sizes.clone();
        }
        if tab.arrangement(settings) != known.how {
            tab.folder_sizes = Arc::default();
            return false;
        }
        tab.show(known.entries.clone(), known.shown.clone());
        tab.complete = true;
        true
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn tab(path: &str, count: usize) -> Tab {
        let mut tab = Tab::new(1, path.into(), &Settings::default());
        let entry = |at: usize| Entry::folder(format!("{at:06}").into());
        let entries: Vec<Entry> = (0..count).map(entry).collect();
        let shown = tab.arrangement(&Settings::default()).apply(&entries);
        tab.show(Arc::new(entries), shown);
        tab.state = LoadState::Ready;
        tab
    }

    #[test]
    fn a_folder_is_shown_again_as_it_was() {
        let settings = Settings::default();
        let mut visited = Visited::default();
        visited.keep(&tab(r"C:\a", 3), &settings);
        let mut again = Tab::new(2, r"C:\a".into(), &settings);
        again.reselect = Some("000001".into());
        assert!(visited.show(&mut again, &settings));
        assert_eq!(again.shown.order.len(), 3);
        assert_eq!(again.selected, Some(1));
        // Only until the selection is somewhere else.
        assert_eq!(again.reselect, None);

        let mut other = Tab::new(3, r"C:\b".into(), &settings);
        assert!(!visited.show(&mut other, &settings));
        // Hidden files are to be shown now, and nobody knows them.
        let hidden = Settings {
            show_hidden: !settings.show_hidden,
            ..Settings::default()
        };
        let mut again = Tab::new(4, r"C:\a".into(), &hidden);
        assert!(!visited.show(&mut again, &hidden));
        visited.forget(Path::new(r"C:\a"));
        let mut again = Tab::new(5, r"C:\a".into(), &settings);
        assert!(!visited.show(&mut again, &settings));
    }

    #[test]
    fn unfinished_and_special_lists_are_not_kept() {
        let settings = Settings::default();
        let mut visited = Visited::default();
        let mut loading = tab(r"C:\a", 3);
        loading.state = LoadState::Loading;
        let mut filtered = tab(r"C:\a", 3);
        filtered.filter = "1".into();
        let mut flat = tab(r"C:\a", 3);
        flat.flat = true;
        for special in [loading, filtered, flat] {
            visited.keep(&special, &settings);
        }
        assert!(visited.0.is_empty());
    }

    #[test]
    fn old_folders_make_way() {
        let settings = Settings::default();
        let mut visited = Visited::default();
        for at in 0..MOST_FOLDERS + 5 {
            visited.keep(&tab(&format!(r"C:\{at}"), 1), &settings);
        }
        assert_eq!(visited.0.len(), MOST_FOLDERS);
        assert_eq!(visited.0[0].path, Path::new(r"C:\5"));
        // Too long to be kept beside anything else, or at all.
        visited.keep(&tab(r"C:\long", MOST_ENTRIES), &settings);
        assert_eq!(visited.0.len(), 1);
        visited.keep(&tab(r"C:\longer", MOST_ENTRIES + 1), &settings);
        assert!(visited.0.is_empty());
    }
}
