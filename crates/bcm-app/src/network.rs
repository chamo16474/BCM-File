// Copyright (c) 2026 Buddhimal Chamod Madagedara. All rights reserved.

//! Computers in the network, such as `\\server`. The window lists the folders that they
//! share. A share cannot be renamed, moved or deleted from here, so only few commands work.

use std::path::Path;

use bcm_core::command::Command;
use bcm_fs::shares::{is_server, server_of, share_name};
use bcm_shell_host::{NetworkAction, Request};
use gpui::Context;

use crate::browser::Browser;
use crate::home::works_at_home;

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

impl Browser {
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
