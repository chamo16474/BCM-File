// Copyright (c) 2026 Buddhimal Chamod Madagedara. All rights reserved.

//! Folders on servers over SFTP, in the window. They have paths like
//! `\\sftp:\user@server\folder`, which no real share can have.

use std::collections::HashMap;
use std::ffi::OsString;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};

use bcm_core::command::Command;
use bcm_fs::entry::Entry;
use bcm_ops::Kind;
use bcm_remote::{Client, Error, Item, Server, Transfer};
use gpui::{Context, Window};
use windows::Win32::UI::WindowsAndMessaging::{ASFW_ANY, AllowSetForegroundWindow};

use crate::archives::{self, files_text};
use crate::browser::{Browser, Overlay, lock, works_in_archives};
use crate::form::Ask;
use crate::operations::{Naming, items_text};
use crate::tab::name_of;
use crate::{history, launch};

/// Connections that wait for more work, for each server.
const MOST_IDLE: usize = 2;

type Connect = Arc<dyn Fn(&Server) -> Result<Client, Error> + Send + Sync>;

/// The open connections. Browsing and copying each take their own, so that a long copy does
/// not stop the browsing.
#[derive(Clone)]
pub struct Remote {
    idle: Arc<Mutex<HashMap<Server, Vec<Client>>>>,
    pub connect: Connect,
}

impl Default for Remote {
    fn default() -> Self {
        Self {
            idle: Arc::default(),
            connect: Arc::new(connect),
        }
    }
}

fn connect(server: &Server) -> Result<Client, Error> {
    if cfg!(test) {
        return Err(Error::Local("tests never use a network".to_owned()));
    }
    // The question about the password may then come to the front.
    // SAFETY: takes only a number.
    let _ = unsafe { AllowSetForegroundWindow(ASFW_ANY) };
    server.connect(&history::host_program())
}

impl Remote {
    /// Runs `work` with a connection. Can take long, so never on the thread of the window.
    fn with<T>(
        &self,
        server: &Server,
        mut work: impl FnMut(&mut Client) -> Result<T, Error>,
    ) -> Result<T, Error> {
        let known = lock(&self.idle).get_mut(server).and_then(Vec::pop);
        // An idle connection may have ended without notice, for example during standby.
        let mut client = match known {
            Some(mut client) => match client.full_path(".") {
                Ok(_) => client,
                Err(_) => (self.connect)(server)?,
            },
            None => (self.connect)(server)?,
        };
        let result = work(&mut client);
        if !client.is_broken() {
            let mut idle = lock(&self.idle);
            let clients = idle.entry(server.clone()).or_default();
            if clients.len() < MOST_IDLE {
                clients.push(client);
            }
        }
        result
    }

    /// Lists a folder, with a note if something in it cannot be shown.
    pub fn read(&self, path: &Path) -> Result<(Vec<Entry>, Option<String>), String> {
        let (server, folder) = locate(path)?;
        let listed = self.with(&server, |client| client.list(&folder));
        let (items, unusable) = listed.map_err(|error| capital(&error))?;
        let note = (unusable > 0).then(|| {
            let items = items_text(unusable);
            format!("Not shown: {items} with names that Windows cannot use.")
        });
        Ok((items.iter().map(entry).collect(), note))
    }
}

fn locate(path: &Path) -> Result<(Server, String), String> {
    Server::locate(path).ok_or_else(|| "This is not the address of a server".to_owned())
}

pub fn is_remote(path: &Path) -> bool {
    Server::is_remote(path)
}

/// The path for people. Folders on servers look like `sftp://user@server/folder`.
pub fn text_of(path: &Path) -> String {
    match Server::locate(path) {
        Some((server, folder)) => server.address(&folder),
        None => path.to_string_lossy().into_owned(),
    }
}

fn capital(error: &Error) -> String {
    let text = error.to_string();
    let mut chars = text.chars();
    let first = chars.next().map(|first| first.to_ascii_uppercase());
    first.into_iter().chain(chars).collect()
}

fn entry(item: &Item) -> Entry {
    const DIRECTORY: u32 = 0x10;
    const REPARSE_POINT: u32 = 0x400;
    /// Previews, thumbnails and so on leave such files alone.
    const OFFLINE: u32 = 0x1000;
    const HIDDEN: u32 = 0x2;
    const SYMLINK: u32 = 0xa000_000c;
    let is_link = item.kind == bcm_remote::Kind::Link;
    let mut attributes = match item.leads_to_folder {
        true => DIRECTORY,
        false => OFFLINE,
    };
    if is_link {
        attributes |= REPARSE_POINT;
    }
    if item.name.starts_with('.') {
        attributes |= HIDDEN;
    }
    Entry {
        name: item.name.clone().into(),
        attributes,
        reparse_tag: if is_link { SYMLINK } else { 0 },
        size: match item.leads_to_folder {
            true => 0,
            false => item.size,
        },
        modified: item.modified.map_or(0, bcm_fs::entry::filetime),
        created: 0,
    }
}

/// Commands that make sense for a folder on a server.
pub fn works(command: Command) -> bool {
    matches!(command, Command::Rename | Command::NewFolder)
        || works_in_archives(command)
            && !matches!(
                command,
                Command::ExtractHere
                    | Command::ExtractToOtherPane
                    | Command::TestArchive
                    | Command::ToggleFlat
            )
}

impl Browser {
    /// Whether the command that is running is about something on a server.
    pub fn on_server(&self) -> bool {
        match &self.acting_on {
            Some(paths) => paths.iter().any(|path| is_remote(path)),
            None => is_remote(&self.tab().path),
        }
    }

    /// True, with a message, if the command cannot work on a server.
    pub fn refuse_remote(&mut self, command: Command) -> bool {
        let other = self.other_pane().map(|pane| &pane.tabs[pane.active].path);
        let other = other.is_some_and(|path| is_remote(path));
        let uses_other = matches!(
            command,
            Command::ExtractToOtherPane | Command::CompareFolders
        );
        let several = command == Command::Rename && self.targets().len() > 1;
        let refused = self.on_server() && (!works(command) || several) || uses_other && other;
        if refused {
            self.message = Some(match several {
                true => "On a server, rename one item at a time.".into(),
                false => "This does not work on a server. Copy the files to this PC first.".into(),
            });
        }
        refused
    }

    pub fn ask_server(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let lines = vec![
            "Such as user@example.com, or user@example.com:2222/folder".to_owned(),
            "The SSH program of Windows connects, with your keys if you have any. Passwords are \
             not saved."
                .to_owned(),
        ];
        let address = Ask::Text {
            label: "Address",
            start: String::new(),
        };
        self.ask(
            "Connect to a server (SFTP)",
            lines,
            vec![address],
            "Connect",
            window,
            cx,
            |this, answers, window, cx| {
                let text = answers.text(0).to_owned();
                this.connect_to(&text, window, cx)
            },
        );
    }

    /// Shows the folder of an address, or the home folder if it has none.
    pub fn connect_to(
        &mut self,
        text: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Result<(), String> {
        let (server, folder) =
            Server::parse(text).ok_or("Type an address, such as user@example.com")?;
        if !folder.is_empty() {
            self.navigate(server.path(&folder), window, cx);
            self.focus_list(window, cx);
            return Ok(());
        }
        let (remote, place) = (self.remote.clone(), server.clone());
        self.run_task(
            format!("Connecting to {}", server.host),
            None,
            window,
            cx,
            move |control| {
                let home = remote.with(&place, |client| client.full_path("."));
                // The user may have lost patience in the meantime.
                match control.is_cancelled() {
                    true => Err(Error::Cancelled),
                    false => home,
                }
            },
            move |this, home, window, cx| match home {
                Ok(home) => {
                    this.navigate(server.path(&home), window, cx);
                    // Not while the user already does something else.
                    if this.overlay == Overlay::None {
                        this.focus_list(window, cx);
                    }
                }
                Err(Error::Cancelled) => this.message = Some("Stopped.".into()),
                Err(error) => {
                    this.message = Some(format!("Not connected: {error}").into());
                }
            },
        );
        Ok(())
    }

    /// Copies between this computer and a server.
    pub fn send_remote(
        &mut self,
        kind: Kind,
        sources: Vec<PathBuf>,
        destination: PathBuf,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if kind != Kind::Copy {
            let text = "Files can only be copied to and from a server, not moved.";
            self.message = Some(text.into());
            return;
        }
        let from: Vec<_> = sources.iter().filter_map(|p| Server::locate(p)).collect();
        let to = Server::locate(&destination);
        let inside = sources
            .first()
            .and_then(|source| source.parent())
            .is_some_and(|folder| self.archive_at(folder).is_some());
        let into_archive = to.is_none() && self.archive_at(&destination).is_some();
        if inside
            || into_archive
            || to.is_some() != from.is_empty()
            || from.len() % sources.len() != 0
        {
            self.message = Some("Copy the files to a folder on this PC first.".into());
            return;
        }
        let remote = self.remote.clone();
        let items = match &sources[..] {
            [one] => name_of(one),
            many => items_text(many.len()),
        };
        let title = format!("Copying {items} to {}", name_of(&destination));
        let target = destination.clone();
        self.run_task(
            title,
            None,
            window,
            cx,
            move |control| match to {
                Some((server, folder)) => remote.with(&server, |client| {
                    bcm_remote::upload(client, &sources, &folder, control)
                }),
                None => {
                    // All come from one folder, so from one server.
                    let server = &from[0].0;
                    let paths: Vec<String> = from.iter().map(|(_, path)| path.clone()).collect();
                    remote.with(server, |client| {
                        bcm_remote::download(client, &paths, &target, control)
                    })
                }
            },
            move |this, result, _, cx| {
                if let Ok(done) = &result
                    && this.tab().path == destination
                {
                    this.tab_mut().reselect = done.results.first().map(OsString::from);
                }
                this.refresh(std::slice::from_ref(&destination), cx);
                this.message = Some(outcome("Copied", result).into());
            },
        );
    }

    pub fn ask_to_delete_remote(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let paths = self.targets();
        let places: Vec<_> = paths.iter().filter_map(|p| Server::locate(p)).collect();
        let Some((server, _)) = places.first().cloned() else {
            self.message = Some("Select something first.".into());
            return;
        };
        let mut lines: Vec<String> = paths.iter().take(5).map(|path| name_of(path)).collect();
        if paths.len() > lines.len() {
            lines.push(format!("and {} more", paths.len() - lines.len()));
        }
        lines.push("A server has no Recycle Bin. This cannot be undone.".to_owned());
        let title = format!(
            "Permanently delete {} on {}?",
            items_text(paths.len()),
            server.host
        );
        let folder = self.tab().path.clone();
        self.confirm(
            title,
            lines,
            "Delete permanently",
            window,
            cx,
            move |this, window, cx| {
                let remote = this.remote.clone();
                let places: Vec<String> = places.into_iter().map(|(_, path)| path).collect();
                this.run_task(
                    format!("Deleting {}", items_text(places.len())),
                    None,
                    window,
                    cx,
                    move |control| {
                        remote.with(&server, |client| {
                            bcm_remote::delete(client, &places, control)
                        })
                    },
                    move |this, result, _, cx| {
                        this.refresh(&[folder], cx);
                        this.message = Some(outcome("Deleted", result).into());
                    },
                );
            },
        );
    }

    /// Creates or renames what the name dialog is about.
    pub fn name_remote(
        &mut self,
        naming: Naming,
        name: OsString,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let (Naming::Folder(place) | Naming::File(place) | Naming::Item(place)) = &naming;
        let (place, remote) = (place.clone(), self.remote.clone());
        let folder = match &naming {
            Naming::Item(path) => path.parent().unwrap_or(path).to_owned(),
            _ => place.clone(),
        };
        let new = name.clone();
        let work = move || {
            let (server, path) = locate(&place)?;
            // Checked before that it can be written as text.
            let name = new.to_string_lossy();
            let done = remote.with(&server, |client| match &naming {
                Naming::Item(_) => {
                    let parent = path.rsplit_once('/').map_or("", |(parent, _)| parent);
                    client.rename(&path, &format!("{parent}/{name}"))
                }
                _ => client.make_folder(&format!("{}/{name}", path.trim_end_matches('/'))),
            });
            done.map_err(|error| capital(&error))
        };
        let place = folder.clone();
        self.ask_disk(&place, work, window, cx, move |this, result, window, cx| {
            match result {
                Ok(()) => {
                    if this.overlay == Overlay::Name {
                        this.dismiss(window, cx);
                    }
                    if this.tab().path == folder {
                        this.tab_mut().reselect = Some(name);
                    }
                    this.refresh(&[folder], cx);
                }
                // The dialog stays open, so that the name can be corrected.
                Err(error) if this.overlay == Overlay::Name => this.name_problem = Some(error),
                Err(error) => this.message = Some(error.into()),
            }
        });
    }

    /// Opens a copy that is not kept.
    pub fn open_remote(&mut self, path: PathBuf, window: &mut Window, cx: &mut Context<Self>) {
        let Some((server, file)) = Server::locate(&path) else {
            return;
        };
        let (remote, to) = (self.remote.clone(), archives::new_opened(&self.data_folder));
        self.run_task(
            format!("Opening {}", name_of(&path)),
            None,
            window,
            cx,
            move |control| {
                std::fs::create_dir_all(&to).map_err(|error| Error::Local(error.to_string()))?;
                let done = remote.with(&server, |client| {
                    bcm_remote::download(client, std::slice::from_ref(&file), &to, control)
                })?;
                match done.results.first() {
                    Some(name) => {
                        let copy = to.join(name);
                        // Windows then checks programs, and Office is careful, as with
                        // everything from the internet. Not every drive can note it.
                        let mut mark = copy.clone().into_os_string();
                        mark.push(":Zone.Identifier");
                        let _ = std::fs::write(mark, "[ZoneTransfer]\r\nZoneId=3\r\n");
                        archives::protect(&copy);
                        Ok(copy)
                    }
                    None => Err(Error::Local(done.problems.join(", "))),
                }
            },
            |this, result, _, cx| match result {
                Ok(copy) => {
                    this.message = Some("Opened a copy. Changes do not reach the server.".into());
                    this.start("Cannot open the file", cx, move || launch::open(&copy));
                }
                Err(Error::Cancelled) => this.message = Some("Stopped.".into()),
                Err(error) => this.message = Some(format!("Not opened: {error}").into()),
            },
        );
    }
}

fn outcome(verb: &str, result: Result<Transfer, Error>) -> String {
    match result {
        Ok(done) => {
            let mut text = format!("{verb} {}.", files_text(done.files));
            archives::add_problems(&mut text, &done.problems);
            text
        }
        Err(Error::Cancelled) => {
            format!(
                "Stopped. What was already {} stays so.",
                verb.to_lowercase()
            )
        }
        Err(error) => format!("Not finished: {error}"),
    }
}
