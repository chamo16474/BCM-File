// Copyright (c) 2026 Buddhimal Chamod Madagedara. All rights reserved.

//! What every command does, and finding one by its words.

use std::path::PathBuf;

use bcm_core::command::Command;
use bcm_core::settings::{Column, SortKey, ThemeChoice, ViewMode};
use bcm_ops::Kind;
use bcm_ops::cloud::Keep;
use bcm_shell_host::{NetworkAction, Request};
use gpui::{Context, ScrollStrategy, Window};

use crate::background;
use crate::home::{home, is_home, is_page};
use crate::language::tr;
use crate::launch;
use crate::naming::Naming;
use crate::pages::Page;
use crate::remote;
use crate::trash::{bin, is_bin};

use super::{Browser, Overlay};

impl Browser {
    pub fn palette_matches(&self, cx: &gpui::App) -> Vec<Command> {
        matches(&self.palette_input.read(cx).value())
    }

    pub fn run(&mut self, command: Command, window: &mut Window, cx: &mut Context<Self>) {
        if !works_in_archives(command) && !self.acting_elsewhere && self.refuse_in_archive() {
            cx.notify();
            return;
        }
        if self.refuse_remote(command)
            || self.refuse_at_home(command)
            || self.refuse_at_server(command)
        {
            cx.notify();
            return;
        }
        let in_bin = is_bin(&self.tab().path) && !self.acting_elsewhere;
        if in_bin && self.run_in_bin(command, window, cx) {
            cx.notify();
            return;
        }
        let settings = self.settings.clone();
        match command {
            Command::CommandPalette => {
                self.overlay = Overlay::Palette;
                self.palette_selected = 0;
                self.palette_scroll.scroll_to_item(0, ScrollStrategy::Top);
                self.palette_input.update(cx, |input, cx| {
                    input.set_value("", window, cx);
                    input.focus(window, cx);
                });
            }
            Command::Search => self.open_search(None, window, cx),
            Command::SearchHere => {
                let folder = Some(self.tab().path.clone()).filter(|folder| !is_page(folder));
                self.open_search(folder, window, cx);
            }
            Command::OpenSettings => self.open_settings(window, cx),
            Command::UseAsDefault => self.ask_default(window, cx),
            Command::ExportProfile => self.export_profile(cx),
            Command::ImportProfile => match self.targets().pop() {
                Some(path) => self.import_profile(path, window, cx),
                None => self.message = Some("Select a profile file first.".into()),
            },
            Command::ResetSettings => self.reset_settings(window, cx),
            // Later, because this window is one of those that have to be asked.
            Command::Quit => cx.defer(background::quit),
            Command::About => {
                self.overlay = Overlay::About;
                self.about_focus.focus(window, cx);
            }
            Command::NewTab => {
                let path = self.tab().path.clone();
                self.open_tab(path, cx);
                self.show_tab(window, cx);
            }
            Command::MoveTabBack | Command::MoveTabOn => {
                let (id, pane) = (self.tab().id, self.active_pane);
                let at = self.panes[pane].active;
                let to = match command == Command::MoveTabOn {
                    true => at + 1,
                    false => at.saturating_sub(1),
                };
                self.move_tab(id, pane, to, window, cx);
            }
            Command::MoveTabToWindow => {
                let id = self.tab().id;
                self.take_apart(id, None, window, cx);
            }
            Command::CloseTab => {
                let tab = self.panes[self.active_pane].active;
                self.close_tab(self.active_pane, tab, window, cx);
            }
            Command::NextTab | Command::PreviousTab => {
                let pane = &self.panes[self.active_pane];
                let step = if command == Command::NextTab {
                    1
                } else {
                    pane.tabs.len() - 1
                };
                let next = (pane.active + step) % pane.tabs.len();
                self.select_tab(self.active_pane, next, window, cx);
            }
            Command::ToggleDualPane => {
                if self.panes.len() == 1 {
                    let path = self.tab().path.clone();
                    self.add_pane(vec![path], 0, cx);
                    self.active_pane = 1;
                } else {
                    let keep = self.panes.swap_remove(self.active_pane);
                    self.panes = vec![keep];
                    self.active_pane = 0;
                }
                self.show_tab(window, cx);
            }
            Command::AddPane => self.new_pane(window, cx),
            Command::ClosePane => self.close_pane(self.active_pane, window, cx),
            Command::PaneLayout => self.next_layout(cx),
            Command::SaveWorkspace => self.ask_workspace(window, cx),
            Command::ShowWorkspaces => self.open_page(Page::Workspaces, window, cx),
            Command::SwitchPane => {
                let next = (self.active_pane + 1) % self.panes.len();
                self.activate_pane(next, window, cx);
            }
            Command::Back if self.tab_mut().go_back(&settings) => self.arrived(window, cx),
            Command::Forward if self.tab_mut().go_forward(&settings) => self.arrived(window, cx),
            Command::Up if self.tab_mut().go_up(&settings) => self.arrived(window, cx),
            // Above the drives and servers is Home, as in Windows.
            Command::GoHome | Command::Up if !is_home(&self.tab().path) => {
                self.navigate(home(), window, cx);
                self.focus_list(window, cx);
            }
            Command::GoHome | Command::Back | Command::Forward | Command::Up => {}
            Command::ShowBin | Command::RestoreFromBin => {
                self.navigate(bin(), window, cx);
                self.focus_list(window, cx);
            }
            Command::EmptyBin => self.ask_to_empty_bin(window, cx),
            Command::Refresh => {
                let id = self.tab().id;
                self.forget_program_icons();
                self.load(id, cx);
                self.find_places(cx);
            }
            Command::GoToFolder => self.open_jump(window, cx),
            Command::EditPath => {
                self.editing_path = true;
                let text = match is_page(&self.tab().path) {
                    true => String::new(),
                    false => remote::text_of(&self.tab().path),
                };
                self.path_input.update(cx, |input, cx| {
                    input.set_value(text, window, cx);
                    input.focus(window, cx);
                    input.select_all(window, cx);
                });
            }
            Command::Filter => {
                self.filtering = true;
                self.filter_input
                    .update(cx, |input, cx| input.focus(window, cx));
            }
            Command::ViewDetails => self.change_view(cx, |view| view.mode = ViewMode::Details),
            Command::ViewList => self.change_view(cx, |view| view.mode = ViewMode::List),
            Command::ViewGrid => self.change_view(cx, |view| view.mode = ViewMode::Grid),
            Command::ViewExtraLarge => {
                self.change_view(cx, |view| view.mode = ViewMode::ExtraLarge);
            }
            Command::ViewLarge => self.change_view(cx, |view| view.mode = ViewMode::Large),
            Command::ViewSmall => self.change_view(cx, |view| view.mode = ViewMode::Small),
            Command::ViewTiles => self.change_view(cx, |view| view.mode = ViewMode::Tiles),
            Command::ViewContent => self.change_view(cx, |view| view.mode = ViewMode::Content),
            Command::ViewGallery => self.change_view(cx, |view| view.mode = ViewMode::Gallery),
            Command::ViewColumns => self.change_view(cx, |view| view.mode = ViewMode::Columns),
            Command::ViewLarger => self.zoom(true, None, cx),
            Command::ViewSmaller => self.zoom(false, None, cx),
            Command::ToggleFlat => self.toggle_flat(cx),
            Command::ToggleFolderSizes => self.toggle_folder_sizes(cx),
            Command::SortByName => self.sort_by(SortKey::Name, cx),
            Command::SortByModified => self.sort_by(SortKey::Modified, cx),
            Command::SortByType => self.sort_by(SortKey::Type, cx),
            Command::SortBySize => self.sort_by(SortKey::Size, cx),
            Command::ThenByName => self.sort_also_by(SortKey::Name, cx),
            Command::ThenByModified => self.sort_also_by(SortKey::Modified, cx),
            Command::ThenByType => self.sort_also_by(SortKey::Type, cx),
            Command::ThenBySize => self.sort_also_by(SortKey::Size, cx),
            Command::SortAscending => self.change_view(cx, |view| view.descending = false),
            Command::SortDescending => self.change_view(cx, |view| view.descending = true),
            Command::ColumnStatus => self.toggle_column(Column::Status, cx),
            Command::ColumnModified => self.toggle_column(Column::Modified, cx),
            Command::ColumnType => self.toggle_column(Column::Type, cx),
            Command::ColumnSize => self.toggle_column(Column::Size, cx),
            Command::ColumnCreated => self.toggle_column(Column::Created, cx),
            Command::ResetColumns => self.reset_columns(cx),
            Command::ToggleGroups => self.change_view(cx, |view| view.grouped = !view.grouped),
            Command::ToggleHidden => {
                self.settings.show_hidden = !self.settings.show_hidden;
                self.rearrange_all(cx);
                self.save(cx);
            }
            Command::ToggleExtensions => {
                self.settings.show_extensions = !self.settings.show_extensions;
                self.save(cx);
            }
            Command::TogglePreview => {
                self.settings.show_preview = !self.settings.show_preview;
                self.save(cx);
            }
            Command::QuickPreview => self.toggle_quick_preview(window, cx),
            Command::ToggleThumbnails => {
                self.settings.show_thumbnails = !self.settings.show_thumbnails;
                self.save(cx);
            }
            Command::ToggleSidebar => {
                self.settings.show_sidebar = !self.settings.show_sidebar;
                self.save(cx);
            }
            Command::ToggleDensity => {
                self.settings.set_compact(!self.settings.is_compact());
                self.show_sizes(window, cx);
                self.save(cx);
            }
            Command::ThemeLight => self.set_theme(ThemeChoice::Light, window, cx),
            Command::ThemeDark => self.set_theme(ThemeChoice::Dark, window, cx),
            Command::ThemeSystem => self.set_theme(ThemeChoice::System, window, cx),
            Command::Cut => self.put_on_clipboard(true, cx),
            Command::Copy => self.put_on_clipboard(false, cx),
            Command::Paste => self.paste(window, cx),
            Command::CopyToOtherPane => self.transfer_to_other_pane(Kind::Copy, window, cx),
            Command::MoveToOtherPane => self.transfer_to_other_pane(Kind::Move, window, cx),
            Command::Rename if !self.acting_elsewhere && self.tab().marked.len() > 1 => {
                self.ask_batch_rename(window, cx);
            }
            Command::Rename => {
                let tab = self.tab();
                let entry = tab.selected.and_then(|selected| tab.entry(selected));
                let current = entry.map(|entry| tab.path.join(&entry.name));
                let target = self.acting_on.as_ref().and_then(|paths| paths.first());
                match target.cloned().or(current) {
                    Some(path) => self.ask_name(Naming::Item(path), window, cx),
                    None => self.message = Some("Select something first.".into()),
                }
            }
            Command::NewItem | Command::ViewMenu | Command::SortMenu => {
                self.open_button_menu(command, window, cx);
            }
            Command::NewFolder => {
                let folder = self.tab().path.clone();
                self.ask_name(Naming::Folder(folder), window, cx);
            }
            Command::NewFile => {
                let folder = self.tab().path.clone();
                self.ask_name(Naming::File(folder), window, cx);
            }
            Command::ExtractHere => self.extract_to(None, window, cx),
            Command::ExtractToOtherPane => match self.other_pane() {
                Some(other) => {
                    let to = other.tabs[other.active].path.clone();
                    self.extract_to(Some(to), window, cx);
                }
                None => self.message = Some("Open the second pane first.".into()),
            },
            Command::Compress => self.ask_to_compress(window, cx),
            Command::CompressZip => self.compress_now("zip", window, cx),
            Command::CompressSevenZip => self.compress_now("7z", window, cx),
            Command::TestArchive => self.test_archives(window, cx),
            Command::ShowChanges => self.show_changes(window, cx),
            Command::ShowHiddenData => self.show_hidden_data(window, cx),
            Command::EditDetails => self.ask_details(window, cx),
            Command::EditMarks => self.ask_marks(window, cx),
            Command::ShowMarked => self.show_marked(window, cx),
            Command::Lock => self.ask_lock(window, cx),
            Command::Unlock => self.unlock_selected(window, cx),
            Command::LookInside => self.look_inside(None, window, cx),
            Command::ChangeLockPassword => self.ask_new_password(window, cx),
            Command::Shred => self.ask_shred(window, cx),
            Command::ForgetPasswords => self.forget_passwords(),
            Command::CheckForUpdates => self.check_for_updates(true, window, cx),
            Command::ReportProblem => self.report_problem(cx),
            Command::Checksums => self.ask_checksums(window, cx),
            Command::SplitFile => self.ask_split(window, cx),
            Command::JoinParts => self.join_parts(window, cx),
            Command::FindDuplicates => self.ask_duplicates(window, cx),
            Command::MeasureSpace => self.measure_space(window, cx),
            Command::OrganizeFolder => self.open_organize(window, cx),
            Command::CompareFolders => self.ask_compare_folders(window, cx),
            Command::CompareFiles => self.compare_files(window, cx),
            Command::RenameWithPlugin => self.ask_plugins(window, cx),
            Command::ReportWithPlugin => self.ask_reports(window, cx),
            Command::ConvertImages => self.ask_images(window, cx),
            Command::Undo => self.undo(false, window, cx),
            Command::Redo => self.undo(true, window, cx),
            Command::Delete | Command::DeletePermanently if self.tab().archive.is_some() => {
                self.remove_from_archive(window, cx);
            }
            Command::Delete | Command::DeletePermanently if self.on_server() => {
                self.ask_to_delete_remote(window, cx);
            }
            Command::Delete => self.recycle_selection(window, cx),
            Command::DeletePermanently => self.ask_to_delete(window, cx),
            Command::SelectAll => self.tab_mut().pick_all(),
            Command::InvertSelection => self.tab_mut().invert(),
            Command::Open => self.open_targets(false, window, cx),
            Command::OpenInNewTab => self.open_targets(true, window, cx),
            Command::ShowInFolder => {
                if let Some(path) = self.targets().pop() {
                    self.show_item(&path, window, cx);
                }
            }
            Command::OpenWith => match self.targets().pop() {
                Some(path) => self.ask_menu_host(Request::OpenWith(path), cx),
                None => self.message = Some("Select a file first.".into()),
            },
            Command::Share => {
                let files = self.targets();
                match files.is_empty() {
                    true => self.message = Some("Select a file first.".into()),
                    false => self.ask_menu_host(Request::Share(files), cx),
                }
            }
            Command::Properties => self.ask_windows(Request::Properties, cx),
            Command::CopyPath => self.copy_paths(cx),
            Command::ContextMenu => self.open_menu_by_key(window, cx),
            Command::VerifyCopies => {
                self.settings.verify_copies = !self.settings.verify_copies;
                self.message = Some(match self.settings.verify_copies {
                    true => "Copies are read again and compared with the original.".into(),
                    false => "Copies are no longer verified by checksum.".into(),
                });
                self.save(cx);
            }
            Command::KeepOnDevice => self.mark_for_cloud(Keep::Always, cx),
            Command::FreeUpSpace => self.mark_for_cloud(Keep::Online, cx),
            Command::ConnectServer => self.ask_server(window, cx),
            Command::MapDrive => {
                // The new drive appears by itself.
                let request = Request::Network(NetworkAction::Map, PathBuf::new());
                self.ask_host(self.network_shell.clone(), request, cx, |_, _| {});
            }
            Command::SignIn => self.sign_in(cx),
            Command::ReconnectDrive => self.change_drive(NetworkAction::Reconnect, cx),
            Command::EjectDrive => self.eject_drive(cx),
            Command::DisconnectDrive => self.change_drive(NetworkAction::Disconnect, cx),
            Command::ToggleFavorite => {
                let path = self.tab().path.clone();
                let before = self.settings.favorites.len();
                self.settings.favorites.retain(|favorite| *favorite != path);
                if self.settings.favorites.len() == before {
                    self.settings.favorites.push(path);
                }
                self.save(cx);
            }
            Command::OpenTerminal => {
                let path = match &self.acting_on {
                    Some(paths) => paths[0].clone(),
                    None => self.tab().path.clone(),
                };
                self.start("Cannot open a terminal", cx, move || {
                    launch::terminal(&path)
                });
            }
        }
        cx.notify();
    }
}

/// Commands that make sense for a folder inside an archive.
pub fn works_in_archives(command: Command) -> bool {
    !matches!(
        command,
        Command::Cut
            | Command::Rename
            | Command::NewItem
            | Command::NewFolder
            | Command::NewFile
            | Command::MoveToOtherPane
            | Command::Properties
            | Command::OpenWith
            | Command::OpenTerminal
            | Command::SearchHere
            | Command::Compress
            | Command::CompressZip
            | Command::CompressSevenZip
            | Command::Share
            | Command::ExportProfile
            | Command::ImportProfile
            | Command::KeepOnDevice
            | Command::FreeUpSpace
            | Command::EditMarks
            | Command::ShowChanges
            | Command::ShowHiddenData
            | Command::EditDetails
            | Command::Lock
            | Command::Unlock
            | Command::LookInside
            | Command::ChangeLockPassword
            | Command::Shred
            | Command::Checksums
            | Command::SplitFile
            | Command::JoinParts
            | Command::FindDuplicates
            | Command::MeasureSpace
            | Command::OrganizeFolder
            | Command::CompareFolders
            | Command::CompareFiles
            | Command::ConvertImages
            | Command::RenameWithPlugin
            | Command::ReportWithPlugin
    )
}

/// Commands whose title contains every typed word, in any order.
fn matches(text: &str) -> Vec<Command> {
    let text = text.to_lowercase();
    Command::ALL
        .iter()
        .copied()
        .filter(|command| *command != Command::CommandPalette)
        .filter(|command| {
            let title = command.title();
            // The English title still works, for guides and for habits.
            let title = format!("{title} {}", tr(title)).to_lowercase();
            text.split_whitespace().all(|word| title.contains(word))
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_palette_matches_words_in_any_order() {
        assert_eq!(matches("theme dark"), [Command::ThemeDark]);
        assert_eq!(matches("").len(), Command::ALL.len() - 1);
        assert!(matches("no such command").is_empty());
    }
}
