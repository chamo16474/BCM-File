// Copyright (c) 2026 Buddhimal Chamod Madagedara. MIT License.

//! Says for every command whether it has a purpose where the user is, and with what is selected.
//! The buttons of the toolbar are faint without one, and the smart part of the toolbar shows
//! commands only while they have one.

use std::path::Path;

use apilage_archive::Format;
use apilage_core::category::Category;
use apilage_core::command::Command;
use apilage_core::settings::ViewMode;
use apilage_fs::entry::Entry;
use apilage_fs::places::{Drive, DriveKind};
use apilage_fs::shares::{is_server, server_of, share_name};
use apilage_ops::split::first_part;

use crate::browser::{Browser, MOST_PANES, works_in_archives};
use crate::clipboard;
use crate::home::{is_home, is_page, works_on_page};
use crate::media::Media;
use crate::network;
use crate::remote::{self, is_remote};
use crate::trash::is_bin;
use crate::ui::category_of;
use crate::vault::is_locked;

/// Every frame asks, so only the beginning of a very long selection is looked at.
const LOOKED_AT: usize = 200;
/// More would push the buttons that the user has chosen out of sight.
const MOST_FITTING: usize = 8;

/// What the buttons that come by themselves can be about.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Subject {
    Folder,
    Locked,
    /// The first part of a file that was split.
    Part,
    Archive,
    Photo,
    Picture,
    Music,
    File,
}

fn subject(entry: &Entry) -> Subject {
    let path = Path::new(&entry.name);
    match category_of(entry) {
        Category::Folder => Subject::Folder,
        _ if is_locked(path) => Subject::Locked,
        _ if first_part(path).is_some() => Subject::Part,
        _ if Format::of(path).is_some() => Subject::Archive,
        category => match Media::of(path) {
            Some(Media::Photo) => Subject::Photo,
            Some(Media::Music) => Subject::Music,
            None if category == Category::Image => Subject::Picture,
            None => Subject::File,
        },
    }
}

/// What fits these items best comes first. Whether it is possible is asked later.
fn fitting_items(subjects: &[Subject]) -> Vec<Command> {
    let Some(first) = subjects.first() else {
        return Vec::new();
    };
    let same = subjects.iter().all(|other| other == first);
    let mut commands = match first {
        _ if !same => Vec::new(),
        Subject::Folder => vec![
            Command::OpenInNewTab,
            Command::MeasureSpace,
            Command::CompareFolders,
        ],
        Subject::Locked => vec![Command::Unlock, Command::LookInside],
        Subject::Part => vec![Command::JoinParts],
        Subject::Archive => vec![
            Command::ExtractHere,
            Command::ExtractToOtherPane,
            Command::TestArchive,
        ],
        Subject::Photo => vec![Command::ConvertImages, Command::EditDetails],
        Subject::Picture => vec![Command::ConvertImages],
        Subject::Music => vec![Command::EditDetails],
        Subject::File => Vec::new(),
    };
    commands.extend([
        Command::KeepOnDevice,
        Command::FreeUpSpace,
        Command::OpenWith,
        Command::QuickPreview,
        Command::CompareFiles,
        Command::CopyPath,
        Command::Properties,
    ]);
    commands
}

impl Browser {
    /// The drive that this path is on.
    fn drive_of(&self, path: &Path) -> Option<&Drive> {
        self.drives
            .iter()
            .find(|drive| path.starts_with(&drive.root))
    }

    /// Whether the drive was plugged in, so that it is worth to offer to eject it.
    pub fn is_plugged_in(&self, path: &Path) -> bool {
        self.drive_of(path)
            .is_some_and(|drive| drive.is_pluggable() && self.can_eject(&drive.root))
    }

    /// Whether the command can do something now. Others are drawn faintly.
    pub fn is_enabled(&self, command: Command) -> bool {
        let tab = self.tab();
        let path = &tab.path;
        let refused = is_page(path) && !works_on_page(path, command)
            || is_server(path) && !network::works(command)
            || is_remote(path) && !remote::works(command)
            || tab.archive.is_some() && !works_in_archives(command);
        !refused && self.has_purpose(command)
    }

    fn has_purpose(&self, command: Command) -> bool {
        let tab = self.tab();
        let path = &tab.path;
        let count = tab.marked.len();
        let (any, one) = (count > 0, count == 1);
        let all =
            |fits: &dyn Fn(&Entry) -> bool| any && tab.marked_entries().take(LOOKED_AT).all(fits);
        let folders = || all(&|entry| entry.is_dir());
        let files = || all(&|entry| !entry.is_dir());
        let named =
            |fits: fn(&Path) -> bool| all(&|entry| !entry.is_dir() && fits(Path::new(&entry.name)));
        let archives = || tab.archive.is_some() || named(|name| Format::of(name).is_some());
        let other = self.other_pane().map(|pane| &pane.tabs[pane.active]);
        let other_folder = other.is_some_and(|tab| !is_page(&tab.path));
        let pane = &self.panes[self.active_pane];
        let several_tabs = pane.tabs.len() > 1;
        match command {
            // ---- Tabs and panes ----
            Command::NextTab | Command::PreviousTab => several_tabs,
            Command::MoveTabBack => pane.active > 0,
            Command::MoveTabOn => pane.active + 1 < pane.tabs.len(),
            Command::MoveTabToWindow => several_tabs || self.panes.len() > 1,
            Command::AddPane => self.panes.len() < MOST_PANES,
            Command::ClosePane | Command::PaneLayout | Command::SwitchPane => self.panes.len() > 1,

            // ---- Going somewhere ----
            Command::Back => tab.can_go_back(),
            Command::Forward => tab.can_go_forward(),
            Command::Up => !is_home(path),
            Command::ShowInFolder => tab.flat && one,

            // ---- The list ----
            Command::SelectAll | Command::InvertSelection if is_bin(path) => {
                !self.trash.order.is_empty()
            }
            Command::SelectAll | Command::InvertSelection | Command::Filter => {
                !tab.entries.is_empty()
            }
            Command::ColumnStatus
            | Command::ColumnModified
            | Command::ColumnType
            | Command::ColumnSize
            | Command::ColumnCreated
            | Command::ResetColumns => {
                matches!(tab.view.mode, ViewMode::Details | ViewMode::Columns)
            }

            // ---- The Recycle Bin ----
            Command::RestoreFromBin => is_bin(path) && self.trash.has_chosen(),
            Command::EmptyBin => !is_bin(path) || !self.trash.order.is_empty(),
            Command::Delete | Command::DeletePermanently if is_bin(path) => self.trash.has_chosen(),

            // ---- What is selected ----
            Command::Rename if is_remote(path) => one,
            Command::Cut
            | Command::Copy
            | Command::Rename
            | Command::Delete
            | Command::DeletePermanently
            | Command::Open
            | Command::QuickPreview
            | Command::EditMarks
            | Command::Shred
            | Command::Compress
            | Command::CompressZip
            | Command::CompressSevenZip
            | Command::RenameWithPlugin
            | Command::ReportWithPlugin => any,
            Command::CopyToOtherPane | Command::MoveToOtherPane => any && other_folder,
            Command::OpenInNewTab => folders(),
            Command::OpenWith | Command::SplitFile => one && files(),
            Command::Share | Command::Checksums => files(),
            Command::ShowHiddenData => count < 2,
            Command::ExtractHere => archives(),
            Command::ExtractToOtherPane => archives() && other_folder,
            Command::TestArchive => archives() && count < 2,
            Command::ConvertImages => all(&|entry| category_of(entry) == Category::Image),
            Command::EditDetails => {
                let kind = |entry: &Entry| Media::of(Path::new(&entry.name));
                let first = tab.marked_entries().next().and_then(kind);
                first.is_some() && all(&|entry| !entry.is_dir() && kind(entry) == first)
            }
            Command::JoinParts => one && named(|name| first_part(name).is_some()),
            Command::Lock => one && !named(is_locked),
            Command::Unlock | Command::LookInside | Command::ChangeLockPassword => {
                one && named(is_locked)
            }
            Command::ImportProfile => {
                one && named(|name| name.extension().is_some_and(|ending| ending == "toml"))
            }
            Command::MeasureSpace => !any || one && folders(),
            Command::CompareFolders => count == 2 && folders() || other_folder,
            Command::CompareFiles => {
                let elsewhere = other.is_some_and(|tab| tab.marked.len() == 1);
                files() && (count == 2 || one && elsewhere)
            }
            Command::KeepOnDevice | Command::FreeUpSpace => any && self.in_onedrive(path),

            // ---- What there is to paste, undo or forget ----
            Command::Paste => self.copied.is_some() || clipboard::has_files(),
            Command::Undo => self.history.can_undo(),
            Command::Redo => self.history.can_redo(),
            Command::ForgetPasswords => self.archives.knows_passwords(),

            // ---- The place itself ----
            Command::ShowChanges => self.git.contains_key(path),
            Command::SignIn => server_of(path).is_some(),
            Command::ReconnectDrive | Command::DisconnectDrive => self
                .drive_of(path)
                .is_some_and(|drive| drive.kind == DriveKind::Network),
            Command::EjectDrive => self
                .drive_of(path)
                .is_some_and(|drive| self.can_eject(&drive.root)),
            _ => true,
        }
    }

    /// The commands that fit the place and the selected items, for the smart part of the toolbar.
    /// The ones that the toolbar has anyway are not repeated.
    pub fn fitting(&self) -> Vec<Command> {
        let tab = self.tab();
        let path = &tab.path;
        let mut commands = Vec::new();
        if self.is_plugged_in(path) {
            commands.push(Command::EjectDrive);
        }
        match self.drive_of(path).map(|drive| drive.kind) {
            Some(DriveKind::Network) if tab.has_failed() => commands.push(Command::ReconnectDrive),
            Some(DriveKind::Network) if self.is_root(path) => {
                commands.push(Command::DisconnectDrive);
            }
            _ => {}
        }
        if server_of(path).is_some() && tab.has_failed() {
            commands.push(Command::SignIn);
        }
        let share = is_server(path) && tab.marked.len() == 1 || share_name(path).is_some();
        if share && !tab.has_failed() {
            commands.push(Command::MapDrive);
        }
        if tab.archive.is_some() {
            commands.extend([Command::ExtractHere, Command::ExtractToOtherPane]);
        }
        let chosen: Vec<_> = tab.marked_entries().take(LOOKED_AT).map(subject).collect();
        commands.extend(fitting_items(&chosen));
        if chosen.is_empty() {
            if self.is_root(path) {
                commands.push(Command::MeasureSpace);
            }
            commands.push(Command::ShowChanges);
        }
        let shown = &self.settings.toolbar;
        let is_shown = |command: Command| shown.iter().any(|id| id == command.id());
        commands.retain(|command| !is_shown(*command) && self.is_enabled(*command));
        commands.truncate(MOST_FITTING);
        commands
    }

    /// Whether this is a whole drive.
    fn is_root(&self, path: &Path) -> bool {
        self.drives.iter().any(|drive| drive.root == path)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_smart_part_follows_the_selection() {
        assert!(fitting_items(&[]).is_empty());
        let photo = fitting_items(&[Subject::Photo]);
        assert_eq!(photo[..2], [Command::ConvertImages, Command::EditDetails]);
        assert!(photo.contains(&Command::QuickPreview));
        assert!(fitting_items(&[Subject::Folder]).contains(&Command::OpenInNewTab));
        // Different things have only the general commands in common.
        let mixed = fitting_items(&[Subject::Photo, Subject::Archive]);
        assert!(!mixed.contains(&Command::ConvertImages) && mixed.contains(&Command::CopyPath));
    }
}
