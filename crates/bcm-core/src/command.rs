// Copyright (c) 2026 Buddhimal Chamod Madagedara. All rights reserved.

//! Every user action, defined once. Menus, shortcuts and the command palette all read this.

macro_rules! commands {
    ($($name:ident, $id:literal, $title:literal, [$($key:literal),*];)*) => {
        #[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
        pub enum Command { $($name),* }

        impl Command {
            pub const ALL: &[Self] = &[$(Self::$name),*];

            /// Stable name used in the settings file.
            pub const fn id(self) -> &'static str {
                match self { $(Self::$name => $id),* }
            }

            pub const fn title(self) -> &'static str {
                match self { $(Self::$name => $title),* }
            }

            pub const fn default_keys(self) -> &'static [&'static str] {
                match self { $(Self::$name => &[$($key),*]),* }
            }
        }
    };
}

commands! {
    CommandPalette, "palette.open", "Command palette", ["ctrl-shift-p"];
    Search, "search.everywhere", "Search files and folders", ["ctrl-p", "ctrl-shift-f"];
    SearchHere, "search.here", "Search in this folder", ["ctrl-e"];
    NewTab, "tab.new", "New tab", ["ctrl-t"];
    NewWindow, "window.new", "New window", ["ctrl-n"];
    CloseTab, "tab.close", "Close tab", ["ctrl-w"];
    NextTab, "tab.next", "Next tab", ["ctrl-tab"];
    PreviousTab, "tab.previous", "Previous tab", ["ctrl-shift-tab"];
    MoveTabBack, "tab.back", "Move the tab one place back", ["ctrl-shift-pageup"];
    MoveTabOn, "tab.on", "Move the tab one place forward", ["ctrl-shift-pagedown"];
    MoveTabToWindow, "tab.window", "Move the tab to a new window", ["ctrl-shift-w"];
    ToggleDualPane, "view.dual-pane", "Toggle dual pane", ["f3"];
    AddPane, "pane.add", "Add another pane, up to four", ["shift-f3"];
    ClosePane, "pane.close", "Close this pane", ["ctrl-f3"];
    PaneLayout, "pane.layout", "Arrange the panes: grid, side by side or stacked", [];
    SwitchPane, "pane.switch", "Switch pane", ["f6"];
    SaveWorkspace, "workspace.save", "Save the open panes and tabs as a workspace...", [];
    ShowWorkspaces, "workspace.show", "Open a workspace...", ["ctrl-shift-o"];
    GoHome, "go.home", "Home: your folders and the drives of this PC", ["alt-home"];
    ShowBin, "go.recycle-bin", "Recycle Bin: restore or delete for good", [];
    Back, "go.back", "Back", ["alt-left"];
    Forward, "go.forward", "Forward", ["alt-right"];
    Up, "go.up", "Up one folder", ["alt-up"];
    Refresh, "go.refresh", "Refresh", ["f5", "ctrl-r"];
    GoToFolder, "go.folder", "Jump to any folder", ["ctrl-j"];
    EditPath, "go.edit-path", "Edit path", ["ctrl-l", "alt-d"];
    Filter, "view.filter", "Filter this folder", ["ctrl-f"];
    ViewMenu, "view.menu", "View: icons, list, details, tiles and more", [];
    ViewExtraLarge, "view.extra-large", "Extra large icons", [];
    ViewLarge, "view.large", "Large icons", [];
    ViewGrid, "view.grid", "Medium icons", ["ctrl-shift-2"];
    ViewSmall, "view.small", "Small icons", ["ctrl-shift-4"];
    ViewDetails, "view.details", "Details view", ["ctrl-shift-6"];
    ViewList, "view.list", "List view", ["ctrl-shift-5"];
    ViewTiles, "view.tiles", "Tiles view", [];
    ViewContent, "view.content", "Content view", [];
    ViewLarger, "view.larger", "Larger items", ["ctrl-=", "ctrl-+"];
    ViewSmaller, "view.smaller", "Smaller items", ["ctrl--"];
    ViewGallery, "view.gallery", "Gallery view", ["ctrl-shift-1"];
    ViewColumns, "view.columns", "Column view: parent and child folders side by side", ["ctrl-shift-7"];
    ToggleFlat, "view.flat", "Flat view: the files of all subfolders, on or off", ["ctrl-shift-8"];
    ToggleFolderSizes, "view.folder-sizes", "Show or hide the sizes of folders", [];
    SortMenu, "sort.menu", "Sort: by name, date, type or size", [];
    SortByName, "sort.name", "Sort by name", [];
    SortByModified, "sort.modified", "Sort by date modified", [];
    SortByType, "sort.type", "Sort by type", [];
    SortBySize, "sort.size", "Sort by size", [];
    ThenByName, "sort.then-name", "Then by name", [];
    ThenByModified, "sort.then-modified", "Then by date modified", [];
    ThenByType, "sort.then-type", "Then by type", [];
    ThenBySize, "sort.then-size", "Then by size", [];
    SortAscending, "sort.ascending", "Sort in ascending order", [];
    SortDescending, "sort.descending", "Sort in descending order", [];
    ToggleGroups, "view.groups", "Group or ungroup by the sort order", ["ctrl-g"];
    ColumnStatus, "column.status", "Show or hide the status column", [];
    ColumnModified, "column.modified", "Show or hide the date modified column", [];
    ColumnType, "column.type", "Show or hide the type column", [];
    ColumnSize, "column.size", "Show or hide the size column", [];
    ColumnCreated, "column.created", "Show or hide the date created column", [];
    ResetColumns, "column.reset", "Reset the order and width of the columns", [];
    ToggleHidden, "view.hidden", "Show or hide hidden files", ["ctrl-h"];
    ToggleExtensions, "view.extensions", "Show or hide file extensions", [];
    TogglePreview, "view.preview", "Show or hide the preview pane", ["alt-p"];
    QuickPreview, "item.preview", "Quick preview (Space)", [];
    ToggleThumbnails, "view.thumbnails", "Show or hide thumbnails", [];
    ToggleSidebar, "view.sidebar", "Show or hide the sidebar", ["ctrl-b"];
    ToggleDensity, "view.density", "Switch compact or comfortable", [];
    ThemeLight, "theme.light", "Light theme", [];
    ThemeDark, "theme.dark", "Dark theme", [];
    ThemeSystem, "theme.system", "Follow the Windows theme", [];
    Open, "item.open", "Open", [];
    OpenInNewTab, "item.open-tab", "Open in new tab", ["ctrl-enter"];
    ShowInFolder, "item.show", "Show in its folder", [];
    OpenWith, "item.open-with", "Open with...", [];
    Share, "item.share", "Share...", [];
    Properties, "item.properties", "Properties", ["alt-enter"];
    ContextMenu, "menu.show", "Show the right-click menu", ["shift-f10", "menu"];
    CopyPath, "edit.copy-path", "Copy as path", ["ctrl-shift-c"];
    Cut, "edit.cut", "Cut", ["ctrl-x"];
    Copy, "edit.copy", "Copy", ["ctrl-c"];
    Paste, "edit.paste", "Paste", ["ctrl-v"];
    CopyToOtherPane, "edit.copy-to-pane", "Copy to the other pane", [];
    MoveToOtherPane, "edit.move-to-pane", "Move to the other pane", [];
    Rename, "edit.rename", "Rename", ["f2"];
    Undo, "edit.undo", "Undo", ["ctrl-z"];
    Redo, "edit.redo", "Redo", ["ctrl-y"];
    Delete, "edit.delete", "Delete to the Recycle Bin", ["delete"];
    DeletePermanently, "edit.delete-permanently", "Delete permanently", ["shift-delete"];
    RestoreFromBin, "bin.restore", "Restore the selected items of the Recycle Bin", [];
    EmptyBin, "bin.empty", "Empty the Recycle Bin...", [];
    SelectAll, "edit.select-all", "Select all", ["ctrl-a"];
    InvertSelection, "edit.invert-selection", "Invert selection", [];
    NewItem, "new.item", "New: a folder, text file and more", [];
    NewFolder, "new.folder", "New folder", ["ctrl-shift-n"];
    NewFile, "new.file", "New file", [];
    ExtractHere, "archive.extract", "Extract here", ["ctrl-shift-x"];
    ExtractToOtherPane, "archive.extract-to-pane", "Extract to the other pane", [];
    Compress, "archive.create", "Compress to an archive...", [];
    CompressZip, "archive.zip", "Compress to ZIP", [];
    CompressSevenZip, "archive.7z", "Compress to 7z", [];
    TestArchive, "archive.test", "Test this archive for damage", [];
    Checksums, "tools.checksums", "Checksums...", [];
    SplitFile, "tools.split", "Split this file into parts...", [];
    JoinParts, "tools.join", "Join the parts of a file", [];
    FindDuplicates, "tools.duplicates", "Find duplicate files...", [];
    MeasureSpace, "tools.space", "Show what uses the space here", [];
    OrganizeFolder, "tools.organize", "Tidy up this folder with rules...", [];
    CompareFolders, "tools.compare-folders", "Compare and synchronize folders...", [];
    CompareFiles, "tools.compare-files", "Compare two files", [];
    ConvertImages, "tools.images", "Convert, resize or rotate pictures...", [];
    RenameWithPlugin, "tools.plugin", "Rename with a plugin...", [];
    ReportWithPlugin, "tools.report", "Report from a plugin...", [];
    EditDetails, "tools.details", "Details of photos and music...", [];
    ShowHiddenData, "tools.hidden", "Hidden data and permissions", [];
    ShowChanges, "git.changes", "Git: changes and commits", ["ctrl-shift-g"];
    EditMarks, "marks.edit", "Tags, color and rating...", ["ctrl-shift-m"];
    ShowMarked, "marks.show", "Show marked items", [];
    Lock, "security.lock", "Lock with a password (beta)...", [];
    Unlock, "security.unlock", "Unlock...", [];
    LookInside, "security.look", "Look inside a locked file...", [];
    ChangeLockPassword, "security.password", "Change the password of a locked file...", [];
    Shred, "security.shred", "Shred for good...", [];
    ForgetPasswords, "security.forget", "Forget the passwords of archives", [];
    VerifyCopies, "edit.verify-copies", "Verify copies by checksum, on or off", [];
    KeepOnDevice, "cloud.keep", "Always keep on this device", [];
    FreeUpSpace, "cloud.free", "Free up space", [];
    ConnectServer, "network.connect", "Connect to a server...", [];
    MapDrive, "network.map", "Map a network drive...", [];
    SignIn, "network.sign-in", "Sign in to this server...", [];
    ReconnectDrive, "network.reconnect", "Reconnect this network drive", [];
    DisconnectDrive, "network.disconnect", "Disconnect this network drive", [];
    EjectDrive, "drive.eject", "Eject this drive", [];
    ToggleFavorite, "favorite.toggle", "Add or remove this folder in favorites", ["ctrl-d"];
    OpenTerminal, "tools.terminal", "Open terminal here", ["ctrl-shift-t"];
    OpenSettings, "app.settings", "Settings", ["ctrl-,"];
    QuickSetup, "app.quick-setup", "Quick setup", [];
    UseAsDefault, "app.default", "Open folders and Win+E with BCM Files, or go back...", [];
    ExportProfile, "profile.export", "Export the settings as a profile to this folder", [];
    ImportProfile, "profile.import", "Import the selected profile", [];
    ResetSettings, "profile.reset", "Go back to the original settings", [];
    CheckForUpdates, "app.updates", "Check for updates", [];
    ReportProblem, "app.report", "Report a problem", [];
    About, "app.about", "About BCM Files", ["f1"];
    Quit, "app.quit", "Quit BCM Files", [];
}

impl Command {
    /// For the text beside a toolbar icon.
    pub fn short_title(self) -> &'static str {
        match self {
            Self::NewItem => "New",
            Self::NewFolder => "Folder",
            Self::GoHome => "Home",
            Self::ShowBin => "Recycle Bin",
            Self::RestoreFromBin => "Restore",
            Self::EmptyBin => "Empty the bin",
            Self::Delete => "Delete",
            Self::ViewDetails => "Details",
            Self::ViewList => "List",
            Self::ViewTiles => "Tiles",
            Self::ViewContent => "Content",
            Self::ViewMenu => "View",
            Self::SortMenu => "Sort",
            Self::SortAscending => "Ascending",
            Self::SortDescending => "Descending",
            Self::ViewGallery => "Gallery",
            Self::ViewColumns => "Columns",
            Self::ToggleFlat => "Flat",
            Self::ToggleFolderSizes => "Folder sizes",
            Self::AddPane => "Add pane",
            Self::PaneLayout => "Arrange",
            Self::ShowWorkspaces => "Workspaces",
            Self::GoToFolder => "Jump",
            Self::EjectDrive => "Eject",
            Self::TogglePreview => "Preview",
            Self::ToggleDualPane => "Two panes",
            Self::OpenTerminal => "Terminal",
            Self::CommandPalette => "Commands",
            Self::CopyPath => "Copy path",
            Self::OpenInNewTab => "New tab",
            Self::OpenWith => "Open with",
            Self::ToggleFavorite => "Favorite",
            Self::Share => "Share",
            Self::QuickPreview => "Look",
            Self::KeepOnDevice => "Keep",
            Self::FreeUpSpace => "Free up",
            Self::ExtractHere => "Extract",
            Self::Compress => "Compress",
            Self::Lock => "Lock",
            Self::EditMarks => "Tags",
            Self::EditDetails => "Details",
            Self::ShowChanges => "Git",
            Self::ShowMarked => "Marked",
            Self::Shred => "Shred",
            Self::FindDuplicates => "Duplicates",
            Self::MeasureSpace => "Space",
            Self::OrganizeFolder => "Tidy up",
            Self::CompareFolders => "Compare",
            Self::ConvertImages => "Convert",
            Self::Checksums => "Checksums",
            other => other.title(),
        }
    }

    pub fn from_id(id: &str) -> Option<Self> {
        Self::ALL.iter().copied().find(|command| command.id() == id)
    }
}

#[cfg(test)]
mod tests {
    use std::collections::HashSet;

    use super::*;

    #[test]
    fn ids_and_default_keys_are_unique() {
        let ids: HashSet<_> = Command::ALL.iter().map(|c| c.id()).collect();
        assert_eq!(ids.len(), Command::ALL.len());
        let keys: Vec<_> = Command::ALL.iter().flat_map(|c| c.default_keys()).collect();
        assert_eq!(keys.iter().collect::<HashSet<_>>().len(), keys.len());
        assert_eq!(Command::from_id("go.back"), Some(Command::Back));
        assert_eq!(Command::from_id("nope"), None);
    }
}
