// Copyright (c) 2026 Buddhimal Chamod Madagedara. All rights reserved.

//! User settings in a TOML file. A file that cannot be read is never overwritten.

use std::collections::BTreeMap;
use std::io::{ErrorKind, Write};
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

use crate::command::Command;

/// Of the interface. File names always stay as they are.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum Language {
    #[default]
    English,
    Sinhala,
    Tamil,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum ThemeChoice {
    #[default]
    System,
    Light,
    Dark,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum Density {
    Compact,
    #[default]
    Comfortable,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum ViewMode {
    #[default]
    Details,
    List,
    Grid,
    /// One large picture above a strip of small ones.
    Gallery,
    /// The parent folders and the selected folder beside the list.
    Columns,
}

/// How more than one pane is arranged.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum PaneLayout {
    /// Two side by side, more in a grid.
    #[default]
    Grid,
    SideBySide,
    Stacked,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum SortKey {
    #[default]
    Name,
    Modified,
    Type,
    Size,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum Column {
    Modified,
    Type,
    Size,
    Created,
    Status,
}

/// How one folder is shown.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default, rename_all = "kebab-case")]
pub struct FolderView {
    pub mode: ViewMode,
    pub sort: SortKey,
    pub descending: bool,
    /// Groups follow the sort order.
    pub grouped: bool,
    pub columns: Vec<Column>,
}

impl Default for FolderView {
    fn default() -> Self {
        Self {
            mode: ViewMode::default(),
            sort: SortKey::default(),
            descending: false,
            grouped: false,
            columns: vec![Column::Status, Column::Modified, Column::Type, Column::Size],
        }
    }
}

impl FolderView {
    /// Shows a column at its usual place, or hides it.
    pub fn toggle_column(&mut self, column: Column) {
        const PLACES: [Column; 5] = [
            Column::Status,
            Column::Modified,
            Column::Created,
            Column::Type,
            Column::Size,
        ];
        if self.columns.contains(&column) {
            self.columns.retain(|c| *c != column);
        } else {
            let place = |c: &Column| PLACES.iter().position(|p| p == c);
            let before = |c: &Column| place(c) > place(&column);
            let index = self.columns.iter().position(before);
            self.columns
                .insert(index.unwrap_or(self.columns.len()), column);
        }
    }
}

/// What the window is made of.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum Backdrop {
    /// Blurs whatever is behind the window.
    #[default]
    Acrylic,
    /// The blurred desktop picture, drawn by the program itself.
    Wallpaper,
    /// A hint of the wallpaper, as in the settings of Windows.
    Mica,
    Solid,
}

/// Where the toolbar is.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum Place {
    #[default]
    Top,
    Bottom,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum ToolSize {
    Small,
    #[default]
    Medium,
    Large,
}

/// A toolbar entry that is only a line.
pub const SEPARATOR: &str = "separator";

/// A toolbar button that starts a program.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default, rename_all = "kebab-case")]
pub struct CustomButton {
    pub name: String,
    pub program: String,
    /// `{files}` becomes the selected files, and `{folder}` the open folder.
    pub arguments: Vec<String>,
    /// The user has allowed it. Never taken over from a profile.
    pub confirmed: bool,
}

impl CustomButton {
    /// Its name in the list of toolbar entries.
    pub fn id(&self) -> String {
        format!("button:{}", self.name)
    }
}

/// Open folders, restored at the next start.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default, rename_all = "kebab-case")]
pub struct Session {
    pub active_pane: usize,
    pub panes: Vec<PaneSession>,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default, rename_all = "kebab-case")]
pub struct PaneSession {
    pub active_tab: usize,
    pub tabs: Vec<PathBuf>,
}

/// Open folders with a name.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default, rename_all = "kebab-case")]
pub struct Workspace {
    pub name: String,
    pub layout: PaneLayout,
    pub session: Session,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default, rename_all = "kebab-case")]
pub struct SavedSearch {
    pub text: String,
    /// `None` searches everywhere.
    pub folder: Option<PathBuf>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default, rename_all = "kebab-case")]
pub struct Settings {
    pub language: Language,
    /// Mirrors the window, for languages such as Arabic and Hebrew.
    pub right_to_left: bool,
    pub theme: ThemeChoice,
    pub density: Density,
    pub show_hidden: bool,
    pub show_extensions: bool,
    pub show_sidebar: bool,
    pub sidebar_width: u32,
    pub show_preview: bool,
    pub preview_width: u32,
    pub show_thumbnails: bool,
    /// Adds up what is in every folder on local drives.
    pub folder_sizes: bool,
    pub pane_layout: PaneLayout,
    pub backdrop: Backdrop,
    /// How much of what is behind the window shines through, in percent. Zero switches it off.
    pub translucency: u32,
    /// The file list is see-through as well, not only the frame around it.
    pub clear_list: bool,
    /// Asks GitHub for a new version at every start.
    pub check_updates: bool,
    /// Compares every copy with its original.
    pub verify_copies: bool,
    /// Folders for the instant search. Empty means all local drives.
    pub search_folders: Vec<PathBuf>,
    pub saved_searches: Vec<SavedSearch>,
    /// Command IDs, separators and own buttons, in order.
    pub toolbar: Vec<String>,
    /// Which changes `upgrade` has made already. Missing in old files.
    #[serde(default)]
    pub toolbar_version: u32,
    pub toolbar_size: ToolSize,
    pub toolbar_place: Place,
    pub toolbar_labels: bool,
    /// The toolbar stands beside the path.
    pub single_row: bool,
    /// Adds buttons that fit the selected files.
    pub smart_toolbar: bool,
    pub buttons: Vec<CustomButton>,
    pub favorites: Vec<PathBuf>,
    pub recent: Vec<PathBuf>,
    /// Repositories in which Git may run.
    pub git_folders: Vec<PathBuf>,
    /// Command ID to key list. Replaces the default keys of that command.
    pub shortcuts: BTreeMap<String, Vec<String>>,
    pub default_view: FolderView,
    /// Folder path to its own view.
    pub folder_views: BTreeMap<String, FolderView>,
    pub workspaces: Vec<Workspace>,
    pub session: Session,
}

impl Default for Settings {
    fn default() -> Self {
        let toolbar = [
            Some(Command::NewItem),
            None,
            Some(Command::Cut),
            Some(Command::Copy),
            Some(Command::Paste),
            Some(Command::Rename),
            Some(Command::Delete),
            None,
            Some(Command::Undo),
            None,
            Some(Command::ViewDetails),
            Some(Command::ViewList),
            Some(Command::ViewGrid),
            None,
            Some(Command::TogglePreview),
            Some(Command::ToggleDualPane),
            Some(Command::OpenTerminal),
            Some(Command::CommandPalette),
        ];
        Self {
            language: Language::default(),
            right_to_left: false,
            theme: ThemeChoice::default(),
            density: Density::default(),
            show_hidden: false,
            show_extensions: true,
            show_sidebar: true,
            sidebar_width: 240,
            show_preview: false,
            preview_width: 340,
            show_thumbnails: true,
            folder_sizes: false,
            pane_layout: PaneLayout::default(),
            backdrop: Backdrop::default(),
            translucency: 60,
            clear_list: true,
            check_updates: false,
            verify_copies: false,
            search_folders: Vec::new(),
            saved_searches: Vec::new(),
            toolbar: toolbar
                .iter()
                .map(|tool| tool.map_or(SEPARATOR, Command::id).to_owned())
                .collect(),
            toolbar_version: TOOLBAR_VERSION,
            toolbar_size: ToolSize::default(),
            toolbar_place: Place::default(),
            toolbar_labels: false,
            single_row: false,
            smart_toolbar: true,
            buttons: Vec::new(),
            favorites: Vec::new(),
            recent: Vec::new(),
            git_folders: Vec::new(),
            shortcuts: BTreeMap::new(),
            default_view: FolderView::default(),
            folder_views: BTreeMap::new(),
            workspaces: Vec::new(),
            session: Session::default(),
        }
    }
}

const MAX_RECENT: usize = 20;
/// 1: "New" with its list took the place of "New folder".
const TOOLBAR_VERSION: u32 = 1;

impl Settings {
    pub fn keys(&self, command: Command) -> Vec<String> {
        match self.shortcuts.get(command.id()) {
            Some(keys) => keys.clone(),
            None => command.default_keys().iter().map(|k| (*k).into()).collect(),
        }
    }

    /// Brings settings of older versions up to date, once. What the user changes later stays.
    fn upgrade(&mut self) {
        let new = Command::NewItem.id();
        if self.toolbar_version < 1 && !self.toolbar.iter().any(|id| id == new) {
            let old = Command::NewFolder.id();
            if let Some(tool) = self.toolbar.iter_mut().find(|id| *id == old) {
                new.clone_into(tool);
            }
        }
        self.toolbar_version = TOOLBAR_VERSION;
    }

    /// Only what describes the look and the keys. No folder or file names.
    pub fn as_profile(&self) -> Self {
        let mut profile = Self::default();
        profile.use_profile(self.clone());
        profile
    }

    /// Takes over the look and the keys, and keeps the user's folders and searches. Buttons
    /// that start programs have to be allowed again.
    pub fn use_profile(&mut self, mut profile: Self) {
        for button in &mut profile.buttons {
            button.confirmed = false;
        }
        profile.search_folders = std::mem::take(&mut self.search_folders);
        profile.saved_searches = std::mem::take(&mut self.saved_searches);
        profile.favorites = std::mem::take(&mut self.favorites);
        profile.recent = std::mem::take(&mut self.recent);
        profile.folder_views = std::mem::take(&mut self.folder_views);
        profile.session = std::mem::take(&mut self.session);
        profile.workspaces = std::mem::take(&mut self.workspaces);
        // A profile must not make the user trust a repository.
        profile.git_folders = std::mem::take(&mut self.git_folders);
        *self = profile;
    }

    pub fn to_text(&self) -> Result<String, toml::ser::Error> {
        toml::to_string_pretty(self)
    }

    pub fn visit(&mut self, folder: &Path) {
        self.recent.retain(|recent| recent != folder);
        self.recent.insert(0, folder.to_owned());
        self.recent.truncate(MAX_RECENT);
    }
}

#[derive(Debug, thiserror::Error)]
pub enum SettingsError {
    #[error("cannot access {path}: {source}")]
    Io {
        path: PathBuf,
        source: std::io::Error,
    },
    #[error("{path} is not valid: {source}")]
    Invalid {
        path: PathBuf,
        source: Box<toml::de::Error>,
    },
    #[error("cannot write the settings: {0}")]
    Encode(#[from] toml::ser::Error),
    #[error("{0} could not be read earlier, so it is left unchanged")]
    Protected(PathBuf),
}

pub struct SettingsFile {
    path: PathBuf,
    /// Set after a failed load, so the user's file is not replaced by defaults.
    protected: bool,
}

/// Writes a new file next to the old one, then swaps it in. The old one is never half written.
pub(crate) fn write_whole(path: &Path, text: &str) -> std::io::Result<()> {
    let temporary = path.with_extension(format!("{}.tmp", std::process::id()));
    if let Some(folder) = path.parent() {
        std::fs::create_dir_all(folder)?;
    }
    let mut file = std::fs::File::create(&temporary)?;
    file.write_all(text.as_bytes())?;
    file.sync_all()?;
    drop(file);
    std::fs::rename(&temporary, path)
}

impl SettingsFile {
    pub fn new(path: PathBuf) -> Self {
        Self {
            path,
            protected: false,
        }
    }

    pub fn path(&self) -> &Path {
        &self.path
    }

    /// Returns defaults if there is no file yet.
    pub fn load(&mut self) -> Result<Settings, SettingsError> {
        self.protected = true;
        let text = match std::fs::read_to_string(&self.path) {
            Ok(text) => text,
            Err(error) if error.kind() == ErrorKind::NotFound => {
                self.protected = false;
                return Ok(Settings::default());
            }
            Err(source) => return Err(self.io(source)),
        };
        let mut settings: Settings =
            toml::from_str(&text).map_err(|source| SettingsError::Invalid {
                path: self.path.clone(),
                source: Box::new(source),
            })?;
        settings.upgrade();
        self.protected = false;
        Ok(settings)
    }

    /// Writes a new file next to the old one, then swaps it in.
    pub fn save(&self, settings: &Settings) -> Result<(), SettingsError> {
        if self.protected {
            return Err(SettingsError::Protected(self.path.clone()));
        }
        let text = settings.to_text()?;
        write_whole(&self.path, &text).map_err(|source| self.io(source))
    }

    fn io(&self, source: std::io::Error) -> SettingsError {
        SettingsError::Io {
            path: self.path.clone(),
            source,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_list_of_new_items_replaces_the_folder_button_once() {
        let folder = tempfile::tempdir().unwrap();
        let path = folder.path().join("settings.toml");
        std::fs::write(&path, r#"toolbar = ["edit.cut", "new.folder"]"#).unwrap();
        let mut file = SettingsFile::new(path);
        let mut settings = file.load().unwrap();
        assert_eq!(settings.toolbar, ["edit.cut", "new.item"]);
        // The user wants the old button back.
        settings.toolbar = vec!["new.folder".into()];
        file.save(&settings).unwrap();
        assert_eq!(file.load().unwrap().toolbar, ["new.folder"]);
    }

    #[test]
    fn columns_return_to_their_place() {
        let mut view = FolderView::default();
        let before = view.columns.clone();
        view.toggle_column(Column::Modified);
        assert_eq!(view.columns, [Column::Status, Column::Type, Column::Size]);
        view.toggle_column(Column::Modified);
        assert_eq!(view.columns, before);
        view.toggle_column(Column::Created);
        assert_eq!(view.columns[2], Column::Created);
    }

    #[test]
    fn settings_round_trip_and_replace_the_old_file() {
        let dir = tempfile::tempdir().unwrap();
        let mut file = SettingsFile::new(dir.path().join("new folder/settings.toml"));
        let mut settings = file.load().unwrap();
        assert_eq!(settings, Settings::default());
        file.save(&settings).unwrap();

        settings.theme = ThemeChoice::Dark;
        settings.favorites.push(r"C:\සිංහල".into());
        settings
            .folder_views
            .insert(r"C:\x".into(), FolderView::default());
        settings.session.panes.push(PaneSession {
            tabs: vec![r"C:\".into()],
            active_tab: 0,
        });
        file.save(&settings).unwrap();
        assert_eq!(file.load().unwrap(), settings);
        let folder = file.path().parent().unwrap();
        assert_eq!(std::fs::read_dir(folder).unwrap().count(), 1);
    }

    #[test]
    fn a_broken_file_is_reported_and_kept() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("settings.toml");
        std::fs::write(&path, "theme = [oops").unwrap();
        let mut file = SettingsFile::new(path.clone());
        assert!(matches!(file.load(), Err(SettingsError::Invalid { .. })));
        let saved = file.save(&Settings::default());
        assert!(matches!(saved, Err(SettingsError::Protected(_))));
        assert_eq!(std::fs::read_to_string(&path).unwrap(), "theme = [oops");
    }

    #[test]
    fn missing_values_use_defaults_and_shortcuts_override() {
        let text = "show-hidden = true\n[shortcuts]\n\"go.back\" = [\"ctrl-[\"]";
        let settings: Settings = toml::from_str(text).unwrap();
        assert!(settings.show_hidden && settings.show_extensions);
        assert_eq!(settings.keys(Command::Back), ["ctrl-["]);
        assert_eq!(settings.keys(Command::NewTab), ["ctrl-t"]);
    }

    #[test]
    fn a_profile_has_no_folders_and_no_permissions() {
        let mut mine = Settings {
            theme: ThemeChoice::Dark,
            buttons: vec![CustomButton {
                name: "x".into(),
                program: "x.exe".into(),
                arguments: Vec::new(),
                confirmed: true,
            }],
            ..Default::default()
        };
        mine.visit(Path::new(r"C:\private"));
        let profile = mine.as_profile();
        assert_eq!(profile.theme, ThemeChoice::Dark);
        assert!(!profile.to_text().unwrap().contains("private"));
        assert!(!profile.buttons[0].confirmed);

        // A file could claim that the user has allowed a button.
        let mut hostile = profile;
        hostile.buttons[0].confirmed = true;
        hostile.theme = ThemeChoice::Light;
        mine.use_profile(hostile);
        assert_eq!(mine.theme, ThemeChoice::Light);
        assert_eq!(mine.recent, [Path::new(r"C:\private")]);
        assert!(!mine.buttons[0].confirmed);
    }

    #[test]
    fn recent_folders_are_unique_and_limited() {
        let mut settings = Settings::default();
        for i in 0..30 {
            settings.visit(Path::new(&format!(r"C:\{i}")));
        }
        settings.visit(Path::new(r"C:\25"));
        assert_eq!(settings.recent.len(), MAX_RECENT);
        assert_eq!(settings.recent[0], Path::new(r"C:\25"));
        let count = settings.recent.iter().filter(|p| p.ends_with("25")).count();
        assert_eq!(count, 1);
    }
}
