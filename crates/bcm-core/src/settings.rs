// Copyright (c) 2026 Buddhimal Chamod Madagedara. All rights reserved.

//! User settings in a TOML file. A file that cannot be read is never overwritten.

use std::collections::BTreeMap;
use std::io::{ErrorKind, Write};
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

use crate::command::Command;
use crate::merge::{lock_beside, merge};
use crate::rules::Rule;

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

/// The height of rows in settings of older versions. `Measure` took its place.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum Density {
    Compact,
    Comfortable,
}

/// What stands for a file where there is no picture of its content.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum FileIcons {
    /// The icon of the program that opens it. Types without a program get a drawn page.
    #[default]
    Programs,
    /// A page in the color of its type.
    Drawn,
}

/// Every size that the user can choose, in pixels unless it says otherwise.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Measure {
    /// How bright the gray behind the files is in the dark theme, from black to 255.
    Shade,
    InterfaceText,
    FileText,
    SidebarText,
    ListIcon,
    /// Added to the height that text and icon need.
    RowSpacing,
    SidebarSpacing,
    /// The longer side of a picture in the grid.
    GridPicture,
    GridSpacing,
    /// Lines of a name in the grid.
    NameLines,
}

impl Measure {
    pub const ALL: [Self; 10] = [
        Self::Shade,
        Self::InterfaceText,
        Self::FileText,
        Self::SidebarText,
        Self::ListIcon,
        Self::RowSpacing,
        Self::SidebarSpacing,
        Self::GridPicture,
        Self::GridSpacing,
        Self::NameLines,
    ];

    /// The least, the most, and the step between two values.
    pub const fn range(self) -> (u32, u32, u32) {
        match self {
            Self::Shade => (0, 48, 2),
            // More would not fit into the buttons and lines around it.
            Self::InterfaceText => (12, 20, 1),
            Self::FileText => (10, 28, 1),
            Self::SidebarText => (10, 24, 1),
            Self::ListIcon => (12, 48, 2),
            Self::RowSpacing | Self::SidebarSpacing => (0, 32, 1),
            Self::GridPicture => (48, 256, 8),
            Self::GridSpacing => (0, 48, 2),
            Self::NameLines => (1, 4, 1),
        }
    }

    pub const fn get(self, settings: &Settings) -> u32 {
        match self {
            Self::Shade => settings.dark_shade,
            Self::InterfaceText => settings.interface_text,
            Self::FileText => settings.file_text,
            Self::SidebarText => settings.sidebar_text,
            Self::ListIcon => settings.list_icon,
            Self::RowSpacing => settings.row_spacing,
            Self::SidebarSpacing => settings.sidebar_spacing,
            Self::GridPicture => settings.grid_picture,
            Self::GridSpacing => settings.grid_spacing,
            Self::NameLines => settings.name_lines,
        }
    }

    /// Values outside the range become the nearest one inside.
    pub fn set(self, settings: &mut Settings, value: u32) {
        let (least, most, _) = self.range();
        let place = match self {
            Self::Shade => &mut settings.dark_shade,
            Self::InterfaceText => &mut settings.interface_text,
            Self::FileText => &mut settings.file_text,
            Self::SidebarText => &mut settings.sidebar_text,
            Self::ListIcon => &mut settings.list_icon,
            Self::RowSpacing => &mut settings.row_spacing,
            Self::SidebarSpacing => &mut settings.sidebar_spacing,
            Self::GridPicture => &mut settings.grid_picture,
            Self::GridSpacing => &mut settings.grid_spacing,
            Self::NameLines => &mut settings.name_lines,
        };
        *place = value.clamp(least, most);
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum ViewMode {
    #[default]
    Details,
    List,
    /// Medium icons. The user chooses their size, and the larger ones follow it.
    Grid,
    ExtraLarge,
    Large,
    Small,
    /// A picture with the name, the type and the size beside it.
    Tiles,
    /// Wide rows with a picture and the details in two lines.
    Content,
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

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum Column {
    Modified,
    Type,
    Size,
    Created,
    Status,
}

/// One of the columns after the first one.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub struct SortOrder {
    pub key: SortKey,
    #[serde(default)]
    pub descending: bool,
}

/// How one folder is shown.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default, rename_all = "kebab-case")]
pub struct FolderView {
    pub mode: ViewMode,
    pub sort: SortKey,
    pub descending: bool,
    /// Orders items that are equal so far, one column after the other.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub then: Vec<SortOrder>,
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
            then: Vec::new(),
            grouped: false,
            columns: vec![Column::Status, Column::Modified, Column::Type, Column::Size],
        }
    }
}

impl FolderView {
    /// Orders by this column only. The same column again turns its direction.
    pub fn sort_by(&mut self, key: SortKey) {
        let again = self.sort == key;
        self.descending = again && !self.descending;
        self.sort = key;
        self.then.clear();
    }

    /// Orders equal items by one more column, or turns the direction of a column that is
    /// already used.
    pub fn sort_also_by(&mut self, key: SortKey) {
        if self.sort == key {
            self.descending = !self.descending;
        } else if let Some(order) = self.then.iter_mut().find(|order| order.key == key) {
            order.descending = !order.descending;
        } else {
            self.then.push(SortOrder {
                key,
                descending: false,
            });
        }
    }

    /// The place of a column in the order, counted from 0, and whether it is descending.
    pub fn order_of(&self, key: SortKey) -> Option<(usize, bool)> {
        if self.sort == key {
            return Some((0, self.descending));
        }
        let at = self.then.iter().position(|order| order.key == key)?;
        Some((at + 1, self.then[at].descending))
    }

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
    /// Shows whatever is behind the window as it is. Works where Windows does not blur.
    Clear,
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
    pub window: Option<WindowPlace>,
    pub panes: Vec<PaneSession>,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default, rename_all = "kebab-case")]
pub struct PaneSession {
    pub active_tab: usize,
    pub tabs: Vec<PathBuf>,
}

/// Where the window is, in the units of its screen, also while it is maximized.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default, rename_all = "kebab-case")]
pub struct WindowPlace {
    pub x: i32,
    pub y: i32,
    pub width: u32,
    pub height: u32,
    pub maximized: bool,
    /// How Windows calls the screen.
    pub screen: String,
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
    /// Only read, from older versions.
    #[serde(skip_serializing)]
    pub density: Option<Density>,
    pub file_icons: FileIcons,
    /// The icon of the program in the corner of a thumbnail.
    pub program_badge: bool,
    // The sizes. `Measure` has their limits.
    pub dark_shade: u32,
    pub interface_text: u32,
    pub file_text: u32,
    pub sidebar_text: u32,
    pub list_icon: u32,
    pub row_spacing: u32,
    pub sidebar_spacing: u32,
    pub grid_picture: u32,
    pub grid_spacing: u32,
    pub name_lines: u32,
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
    /// The first choices on the Home page were made or closed.
    pub quick_setup_done: bool,
    /// Asks GitHub for a new version at every start.
    pub check_updates: bool,
    /// Goes on without a window after the last one is closed.
    pub keep_running: bool,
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
    /// Only those that were changed, for the usual size of the text.
    pub column_widths: BTreeMap<Column, u32>,
    pub default_view: FolderView,
    /// Folder path to its own view.
    pub folder_views: BTreeMap<String, FolderView>,
    pub workspaces: Vec<Workspace>,
    /// For tidying up a folder. They only run after a preview, when the user agrees.
    pub rules: Vec<Rule>,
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
            Some(Command::SortMenu),
            Some(Command::ViewMenu),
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
            density: None,
            file_icons: FileIcons::default(),
            program_badge: true,
            dark_shade: 24,
            interface_text: 16,
            file_text: 15,
            sidebar_text: 14,
            list_icon: 20,
            row_spacing: COMFORTABLE.0,
            sidebar_spacing: COMFORTABLE.1,
            grid_picture: 96,
            grid_spacing: 12,
            name_lines: 2,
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
            quick_setup_done: false,
            check_updates: false,
            keep_running: false,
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
            column_widths: BTreeMap::new(),
            default_view: FolderView::default(),
            folder_views: BTreeMap::new(),
            workspaces: Vec::new(),
            rules: Vec::new(),
            session: Session::default(),
        }
    }
}

const MAX_RECENT: usize = 20;
/// The spacing of rows in the list and in the sidebar.
const COMFORTABLE: (u32, u32) = (12, 13);
const COMPACT: (u32, u32) = (4, 5);
/// 1: "New" with its list took the place of "New folder".
/// 2: "Sort" and "View" with their lists took the place of one button for each view.
const TOOLBAR_VERSION: u32 = 2;
/// The toolbar of the first version, which nobody has changed if it still looks like this.
const FIRST_TOOLBAR: [Command; 6] = [
    Command::Back,
    Command::Forward,
    Command::Up,
    Command::Refresh,
    Command::ToggleDualPane,
    Command::CommandPalette,
];
/// They are all in the list of "View".
const VIEWS: [Command; 5] = [
    Command::ViewDetails,
    Command::ViewList,
    Command::ViewGrid,
    Command::ViewGallery,
    Command::ViewColumns,
];

impl Settings {
    pub fn keys(&self, command: Command) -> Vec<String> {
        match self.shortcuts.get(command.id()) {
            Some(keys) => keys.clone(),
            None => command.default_keys().iter().map(|k| (*k).into()).collect(),
        }
    }

    pub fn is_compact(&self) -> bool {
        self.row_spacing <= (COMPACT.0 + COMFORTABLE.0) / 2
    }

    pub fn set_compact(&mut self, compact: bool) {
        (self.row_spacing, self.sidebar_spacing) = if compact { COMPACT } else { COMFORTABLE };
    }

    /// Brings settings of older versions up to date, once. What the user changes later stays.
    fn upgrade(&mut self) {
        if let Some(density) = self.density.take() {
            self.set_compact(density == Density::Compact);
        }
        // Somebody can have written anything into the file.
        for measure in Measure::ALL {
            measure.set(self, measure.get(self));
        }
        let new = Command::NewItem.id();
        if self.toolbar_version < 1 && !self.toolbar.iter().any(|id| id == new) {
            let old = Command::NewFolder.id();
            if let Some(tool) = self.toolbar.iter_mut().find(|id| *id == old) {
                new.clone_into(tool);
            }
        }
        if self.toolbar_version < 2 {
            self.add_view_menus();
        }
        self.toolbar_version = TOOLBAR_VERSION;
    }

    fn add_view_menus(&mut self) {
        let menus = [Command::SortMenu, Command::ViewMenu].map(|menu| menu.id().to_owned());
        if self.toolbar.is_empty() || menus.iter().any(|menu| self.toolbar.contains(menu)) {
            return;
        }
        if self.toolbar == FIRST_TOOLBAR.map(Command::id) {
            self.toolbar = Self::default().toolbar;
            return;
        }
        let is_view = |id: &String| VIEWS.iter().any(|view| view.id() == id);
        match self.toolbar.iter().position(is_view) {
            Some(at) => {
                self.toolbar.retain(|id| !is_view(id));
                self.toolbar.splice(at..at, menus);
            }
            None => {
                self.toolbar.push(SEPARATOR.to_owned());
                self.toolbar.extend(menus);
            }
        }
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
        // Nor move files.
        profile.rules = std::mem::take(&mut self.rules);
        profile.quick_setup_done = self.quick_setup_done;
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
    /// What this window has read or written last. Only what differs from it is written.
    base: Option<toml::Table>,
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
            base: None,
        }
    }

    pub fn path(&self) -> &Path {
        &self.path
    }

    /// Returns defaults if there is no file yet.
    pub fn load(&mut self) -> Result<Settings, SettingsError> {
        self.protected = true;
        let mut settings = self.read()?.unwrap_or_default();
        // Before the upgrade, which is a change that has to be written, too.
        self.base = Some(toml::Table::try_from(&settings)?);
        settings.upgrade();
        self.protected = false;
        Ok(settings)
    }

    /// `None` if there is no file yet.
    fn read(&self) -> Result<Option<Settings>, SettingsError> {
        let text = match std::fs::read_to_string(&self.path) {
            Ok(text) => text,
            Err(error) if error.kind() == ErrorKind::NotFound => return Ok(None),
            Err(source) => return Err(self.io(source)),
        };
        let settings = toml::from_str(&text).map_err(|source| SettingsError::Invalid {
            path: self.path.clone(),
            source: Box::new(source),
        })?;
        Ok(Some(settings))
    }

    /// Writes what was changed since the last time. What other windows have written meanwhile
    /// stays. A new file is written next to the old one, and then swapped in.
    pub fn save(&mut self, settings: &Settings) -> Result<(), SettingsError> {
        if self.protected {
            return Err(SettingsError::Protected(self.path.clone()));
        }
        let ours = toml::Table::try_from(settings)?;
        let _lock = lock_beside(&self.path).map_err(|source| self.io(source))?;
        let theirs = match &self.base {
            Some(_) => self.read()?,
            None => None,
        };
        let text = match (&self.base, theirs) {
            (Some(base), Some(theirs)) => {
                let mut merged = merge(base, &ours, &toml::Table::try_from(&theirs)?);
                // The open folders of two windows make no sense together.
                merged.extend(
                    ours.get_key_value("session")
                        .map(|(k, v)| (k.clone(), v.clone())),
                );
                let mut merged: Settings =
                    merged.try_into().map_err(|source| SettingsError::Invalid {
                        path: self.path.clone(),
                        source: Box::new(source),
                    })?;
                merged.recent.truncate(MAX_RECENT);
                merged.to_text()?
            }
            _ => settings.to_text()?,
        };
        write_whole(&self.path, &text).map_err(|source| self.io(source))?;
        self.base = Some(ours);
        Ok(())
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
        let menus = ["edit.cut", "new.item", SEPARATOR, "sort.menu", "view.menu"];
        assert_eq!(settings.toolbar, menus);
        // The user wants the old button back.
        settings.toolbar = vec!["new.folder".into()];
        file.save(&settings).unwrap();
        assert_eq!(file.load().unwrap().toolbar, ["new.folder"]);
    }

    #[test]
    fn one_button_replaces_those_of_the_views_once() {
        let upgraded = |toolbar: &[&str], version| {
            let mut settings = Settings {
                toolbar: toolbar.iter().map(|id| (*id).to_owned()).collect(),
                toolbar_version: version,
                ..Default::default()
            };
            settings.upgrade();
            settings.toolbar
        };
        let old = [
            "edit.cut",
            "view.details",
            "view.list",
            "view.grid",
            "edit.undo",
        ];
        let new = ["edit.cut", "sort.menu", "view.menu", "edit.undo"];
        assert_eq!(upgraded(&old, 1), new);
        assert_eq!(upgraded(&old, 2), old, "the user wants them back");
        assert_eq!(upgraded(&["sort.menu"], 1), ["sort.menu"]);
        assert!(upgraded(&[], 1).is_empty());
        let first = FIRST_TOOLBAR.map(Command::id);
        assert_eq!(upgraded(&first, 0), Settings::default().toolbar);
    }

    #[test]
    fn sizes_come_from_older_settings_and_stay_in_their_limits() {
        let folder = tempfile::tempdir().unwrap();
        let path = folder.path().join("settings.toml");
        std::fs::write(&path, "density = \"compact\"\ngrid-picture = 100000\n").unwrap();
        let mut file = SettingsFile::new(path);
        let mut settings = file.load().unwrap();
        assert!(settings.is_compact() && settings.density.is_none());
        assert_eq!(settings.grid_picture, 256);
        // The old value is gone, so it cannot undo what the user chooses now.
        settings.row_spacing = 20;
        file.save(&settings).unwrap();
        assert_eq!(file.load().unwrap(), settings);
    }

    #[test]
    fn every_size_has_a_usual_value_that_the_slider_can_reach() {
        let mut settings = Settings::default();
        for measure in Measure::ALL {
            let (least, most, step) = measure.range();
            let usual = measure.get(&settings);
            assert!((least..=most).contains(&usual), "{measure:?}");
            assert_eq!((usual - least) % step, 0, "{measure:?}");
            measure.set(&mut settings, most + 1);
            assert_eq!(measure.get(&settings), most, "{measure:?}");
        }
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
    fn two_windows_keep_the_changes_of_each_other() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("settings.toml");
        // From an older version, so both windows upgrade it.
        std::fs::write(&path, r#"favorites = ["C:\\old"]"#).unwrap();
        let (mut a, mut b) = (SettingsFile::new(path.clone()), SettingsFile::new(path));
        let (mut in_a, mut in_b) = (a.load().unwrap(), b.load().unwrap());
        in_b.favorites.push(r"C:\b".into());
        in_b.theme = ThemeChoice::Dark;
        in_b.visit(Path::new(r"C:\seen in b"));
        b.save(&in_b).unwrap();
        in_a.favorites.insert(0, r"C:\a".into());
        in_a.show_hidden = true;
        in_a.visit(Path::new(r"C:\seen in a"));
        a.save(&in_a).unwrap();
        // Also when a window saves again that does not know the changes of the other one.
        in_a.favorites.retain(|path| path != Path::new(r"C:\old"));
        a.save(&in_a).unwrap();
        b.save(&in_b).unwrap();

        let both = a.load().unwrap();
        assert_eq!(both.favorites, [r"C:\a", r"C:\b"].map(PathBuf::from));
        assert_eq!(both.recent.len(), 2);
        assert!(both.show_hidden && both.theme == ThemeChoice::Dark);
        assert_eq!(both.toolbar, in_a.toolbar);
    }

    #[test]
    fn a_file_that_was_damaged_meanwhile_is_not_replaced() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("settings.toml");
        let mut file = SettingsFile::new(path.clone());
        let settings = file.load().unwrap();
        file.save(&settings).unwrap();
        std::fs::write(&path, "theme = [oops").unwrap();
        let saved = file.save(&settings);
        assert!(matches!(saved, Err(SettingsError::Invalid { .. })));
        assert_eq!(std::fs::read_to_string(&path).unwrap(), "theme = [oops");
        // If the file is gone, everything is written again.
        std::fs::remove_file(&path).unwrap();
        file.save(&settings).unwrap();
        assert_eq!(file.load().unwrap(), settings);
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
    fn a_view_is_ordered_by_several_columns_and_kept() {
        let mut view = FolderView::default();
        view.sort_also_by(SortKey::Size);
        view.sort_also_by(SortKey::Type);
        view.sort_also_by(SortKey::Size);
        view.sort_also_by(SortKey::Name);
        assert_eq!(view.order_of(SortKey::Name), Some((0, true)));
        assert_eq!(view.order_of(SortKey::Size), Some((1, true)));
        assert_eq!(view.order_of(SortKey::Type), Some((2, false)));
        assert_eq!(view.order_of(SortKey::Modified), None);
        let mut settings = Settings::default();
        settings.folder_views.insert(r"C:\a".into(), view.clone());
        let text = settings.to_text().unwrap();
        let read: Settings = toml::from_str(&text).unwrap();
        assert_eq!(read.folder_views[r"C:\a"], view);

        // One column alone turns with every click.
        view.sort_by(SortKey::Size);
        assert!(view.then.is_empty() && !view.descending);
        view.sort_by(SortKey::Size);
        assert!(view.descending);
        // Files of older versions know only one column, and still get no other line.
        let old = "[default-view]\nsort = \"size\"\ndescending = true";
        let old: Settings = toml::from_str(old).unwrap();
        assert_eq!(old.default_view, view);
        assert!(!old.to_text().unwrap().contains(".then"));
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
