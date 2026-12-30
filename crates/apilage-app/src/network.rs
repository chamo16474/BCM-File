// Copyright (c) 2026 Buddhimal Chamod Madagedara. MIT License.

//! Computers in the network, such as `\\server`. The window lists the folders that they
//! share. A share cannot be renamed, moved or deleted from here, so only few commands work.

use std::path::{Path, PathBuf};

use apilage_core::command::Command;
use apilage_fs::places::free_letters;
use apilage_fs::shares::{is_server, server_of, share_name};
use apilage_shell_host::{Mapping, NetworkAction, Request};
use gpui::{Context, Window};

use crate::browser::Browser;
use crate::form::Ask;
use crate::home::works_at_home;
use crate::language::tr;

/// Commands that make sense where the shares of a server are listed.
pub fn works(command: Command) -> bool {
    matches!(
        command,
        Command::Open
            | Command::OpenInNewTab
            | Command::CopyPath
            | Command::SelectAll
            | Command::ToggleFavorite
            | Command::Filter
            | Command::SignIn
            | Command::ViewMenu
            | Command::ViewExtraLarge
            | Command::ViewLarge
            | Command::ViewGrid
            | Command::ViewSmall
            | Command::ViewList
            | Command::ViewDetails
            | Command::ViewTiles
            | Command::ViewContent
            | Command::ViewGallery
            | Command::ViewColumns
            | Command::ViewLarger
            | Command::ViewSmaller
            | Command::SortMenu
            | Command::SortByName
            | Command::SortByModified
            | Command::SortByType
            | Command::SortBySize
            | Command::ThenByName
            | Command::ThenByModified
            | Command::ThenByType
            | Command::ThenBySize
            | Command::SortAscending
            | Command::SortDescending
            | Command::ToggleGroups
            | Command::ColumnStatus
            | Command::ColumnModified
            | Command::ColumnType
            | Command::ColumnSize
            | Command::ColumnCreated
            | Command::ResetColumns
    ) || works_at_home(command) && command != Command::SearchHere
        // Those are for another place.
        && command != Command::RestoreFromBin
}

/// Whether this is a server, or everything that one of its shares has.
pub fn is_whole_share(path: &Path) -> bool {
    is_server(path) || share_name(path).is_some()
}

/// Whether this is a shared folder or a folder in one, by its name in the network. Only such a
/// folder can become a drive.
pub fn can_be_drive(path: &Path) -> bool {
    server_of(path).is_some() && !is_server(path)
}

/// The shared folder that somebody typed or pasted.
fn typed_folder(text: &str) -> Result<PathBuf, &'static str> {
    let text = text.trim().trim_matches('"').replace('/', r"\");
    let folder = PathBuf::from(text.trim_end_matches('\\'));
    match can_be_drive(&folder) {
        true => Ok(folder),
        false if is_server(&folder) => {
            Err(r"Add the name of a shared folder, such as \\server\folder")
        }
        false => Err(r"Type a shared folder, such as \\server\folder"),
    }
}

impl Browser {
    /// The shared folder that is chosen or shown, by its name in the network.
    pub fn folder_to_map(&self) -> Option<PathBuf> {
        let tab = self.tab();
        let chosen = match &self.acting_on {
            Some(paths) => paths.first().cloned(),
            None => {
                let mut marked = tab.marked_entries();
                let first = marked.next().filter(|entry| entry.is_dir());
                let only = first.filter(|_| marked.next().is_none());
                only.map(|entry| tab.path.join(&entry.name))
            }
        };
        let path = chosen.unwrap_or_else(|| tab.path.clone());
        if can_be_drive(&path) {
            return Some(path);
        }
        // A folder on a network drive has such a name, too.
        let drive = self
            .drives
            .iter()
            .find(|drive| path.starts_with(&drive.root))?;
        let below = path.strip_prefix(&drive.root).ok()?;
        Some(drive.target.as_ref()?.join(below))
    }

    /// Asks which shared folder becomes a drive, and with which letter.
    pub fn ask_to_map(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let letters = free_letters(&self.drives);
        if letters.is_empty() {
            self.message = Some("All drive letters are in use.".into());
            return;
        }
        let folder = self.folder_to_map();
        let folder = folder.map(|folder| folder.to_string_lossy().into_owned());
        let asks = vec![
            Ask::Text {
                label: "Shared folder",
                start: folder.unwrap_or_default(),
            },
            Ask::Choice {
                label: "Drive letter",
                options: letters.clone(),
                start: 0,
            },
            Ask::Switch {
                label: "Connect it again every time I sign in",
                start: true,
            },
            Ask::Switch {
                label: "Use another user name",
                start: false,
            },
        ];
        let lines = vec![
            "The folder becomes a drive on Home and in the sidebar.".to_owned(),
            "Windows asks for a user name and a password if the server needs one.".to_owned(),
        ];
        self.ask(
            "Map a network drive",
            lines,
            asks,
            "Connect",
            window,
            cx,
            move |this, answers, _, cx| {
                let folder = typed_folder(answers.text(0)).map_err(|text| tr(text).to_string())?;
                let letter = letters.get(answers.choice(1)).cloned();
                this.map_drive(
                    Mapping {
                        folder,
                        letter: letter.unwrap_or_default(),
                        lasting: answers.on(2),
                        other_user: answers.on(3),
                    },
                    cx,
                );
                Ok(())
            },
        );
    }

    fn map_drive(&mut self, mapping: Mapping, cx: &mut Context<Self>) {
        let letter = mapping.letter.clone();
        self.message = Some(format!("Waiting for Windows and {letter}").into());
        let shell = self.network_shell.clone();
        self.ask_host(shell, Request::MapDrive(mapping), cx, move |this, cx| {
            this.message = Some(format!("{letter} is connected.").into());
            // Now, and not only when the drives are looked at the next time.
            this.find_places(cx);
        });
    }

    /// True, with a message, if the command cannot work with a server or its shares.
    pub fn refuse_at_server(&mut self, command: Command) -> bool {
        let here = match &self.acting_on {
            Some(paths) if self.acting_elsewhere => paths.iter().any(|path| is_server(path)),
            _ => is_server(&self.tab().path),
        };
        let other = self.other_pane();
        let other = other.is_some_and(|pane| is_server(&pane.tabs[pane.active].path));
        let uses_other = matches!(
            command,
            Command::CopyToOtherPane
                | Command::MoveToOtherPane
                | Command::ExtractToOtherPane
                | Command::CompareFolders
        );
        let refused = here && !works(command) || uses_other && other;
        if refused {
            self.message = Some("Open one of the shared folders first.".into());
        }
        refused
    }

    /// Lets Windows ask for the user name and the password of the shown server.
    pub fn sign_in(&mut self, cx: &mut Context<Self>) {
        let Some(server) = server_of(&self.tab().path) else {
            self.message = Some(r"Open a server first, such as \\server.".into());
            return;
        };
        self.message = Some("Windows asks for the user name and the password.".into());
        let request = Request::Network(NetworkAction::SignIn, server.clone());
        self.ask_host(self.network_shell.clone(), request, cx, move |this, cx| {
            this.message = None;
            let tabs = this.panes.iter().flat_map(|pane| &pane.tabs);
            let same = tabs.filter(|tab| server_of(&tab.path).as_ref() == Some(&server));
            for id in same.map(|tab| tab.id).collect::<Vec<_>>() {
                this.load(id, cx);
            }
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_shared_folder_is_understood_as_people_type_it() {
        for text in [
            r"\\ad\Common",
            r" \\ad\Common\ ",
            "//ad/Common",
            r#""\\ad\Common""#,
        ] {
            assert_eq!(typed_folder(text), Ok(r"\\ad\Common".into()), "{text}");
        }
        assert!(typed_folder(r"\\ad\Common\Projects 2026").is_ok());
        for text in [
            "",
            r"\\ad",
            r"C:\Windows",
            "Common",
            r"\\wsl.localhost\Ubuntu",
        ] {
            assert!(typed_folder(text).is_err(), "{text}");
        }
    }
}
