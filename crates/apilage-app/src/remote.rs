// Copyright (c) 2026 Buddhimal Chamod Madagedara. MIT License.

//! Folders on servers and phones, in the window. They have paths like
//! `\\sftp:\user@server\folder`, which no real share can have.

use std::collections::{HashMap, HashSet};
use std::ffi::OsString;
use std::os::windows::process::CommandExt;
use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::sync::{Arc, Mutex};

use apilage_core::command::Command;
use apilage_fs::entry::Entry;
use apilage_ops::Kind;
use apilage_remote::{Client, Error, Item, Scheme, Server, Transfer, secret};
use gpui::{Context, Window};
use windows::Win32::UI::WindowsAndMessaging::{ASFW_ANY, AllowSetForegroundWindow};

use crate::archives::{self, files_text};
use crate::browser::{Browser, Overlay, lock, works_in_archives};
use crate::form::{Ask, Tone};
use crate::format;
use crate::naming::Naming;
use crate::operations::items_text;
use crate::tab::name_of;
use crate::{history, launch};

/// Connections that wait for more work, for each server.
const MOST_IDLE: usize = 2;

const PASSWORD: &str = "The password can be saved in Windows, if you want it.";
const OPEN: &str = "Without encryption. Others in the network can read everything.";

/// For the dialog: name, example and notes.
const KINDS: [(Scheme, &str, &str, &[&str]); 6] = [
    (
        Scheme::Sftp,
        "SFTP",
        "me@example.com:2222/folder",
        &[
            "Uses the SSH program of Windows, and your keys.",
            "Passwords are not saved.",
        ],
    ),
    (
        Scheme::Ftps,
        "FTPS",
        "me@ftp.example.com",
        &["FTP with encryption (AUTH TLS).", PASSWORD],
    ),
    (
        Scheme::Ftp,
        "FTP",
        "ftp.example.com or me@example.com",
        &[OPEN],
    ),
    (
        Scheme::Https,
        "WebDAV",
        "me@cloud.example.com/remote.php/dav/files/me",
        &["Nextcloud, ownCloud, and many NAS devices.", PASSWORD],
    ),
    (Scheme::Http, "WebDAV (http)", "me@nas/dav", &[OPEN]),
    (
        Scheme::S3,
        "S3",
        "ACCESSKEY@s3.eu-west-1.amazonaws.com/bucket",
        &[
            "Amazon S3, MinIO, Backblaze B2, Cloudflare R2, Wasabi.",
            PASSWORD,
        ],
    ),
];

type Connect = Arc<dyn Fn(&Server, &str) -> Result<Client, Error> + Send + Sync>;

/// A password that was typed or loaded. Only in memory, until the program ends.
#[derive(Clone)]
struct Password {
    text: String,
    /// The user wants it to be saved, once it has worked.
    save: bool,
}

#[derive(Default)]
struct Passwords {
    known: HashMap<Server, Password>,
    /// The saved one was wrong.
    refused: HashSet<Server>,
}

/// The open connections. Browsing and copying each take their own, so that a long copy does
/// not stop the browsing.
#[derive(Clone)]
pub struct Remote {
    idle: Arc<Mutex<HashMap<Server, Vec<Client>>>>,
    passwords: Arc<Mutex<Passwords>>,
    pub connect: Connect,
}

impl Default for Remote {
    fn default() -> Self {
        Self {
            idle: Arc::default(),
            passwords: Arc::default(),
            connect: Arc::new(connect),
        }
    }
}

fn connect(server: &Server, password: &str) -> Result<Client, Error> {
    if cfg!(test) {
        return Err(Error::Local("tests never use a network".to_owned()));
    }
    let_ask();
    server.connect(&history::host_program(), password)
}

/// The question about a password may then come to the front.
fn let_ask() {
    // SAFETY: takes only a number.
    let _ = unsafe { AllowSetForegroundWindow(ASFW_ANY) };
}

/// Asks in a window of its own, with the dialog of Windows for passwords.
fn ask_password(server: &Server) -> Result<Password, Error> {
    const CREATE_NO_WINDOW: u32 = 0x0800_0000;
    let none = || Error::Local("no password was given".to_owned());
    if cfg!(test) {
        return Err(none());
    }
    let_ask();
    let question = match (server.scheme, server.scheme.is_open()) {
        (Scheme::S3, _) => "The secret access key for",
        (_, true) => "Others in the network can read this password. The password for",
        _ => "The password for",
    };
    let place = server.address("");
    let answer = std::process::Command::new(history::host_program())
        .arg(format!("{question} {place}"))
        .env(
            "APILAGE_ASKPASS",
            format!("{}@{}", server.user, server.host),
        )
        .env("APILAGE_ASKPASS_SAVE", "1")
        .stdin(Stdio::null())
        .creation_flags(CREATE_NO_WINDOW)
        .output()
        .map_err(|error| Error::Local(error.to_string()))?;
    let text = String::from_utf8(answer.stdout).map_err(|_| none())?;
    let mut lines = text.lines();
    let password = lines.next().filter(|_| answer.status.success());
    Ok(Password {
        text: password.ok_or_else(none)?.to_owned(),
        save: lines.next() == Some("save"),
    })
}

impl Remote {
    fn password(&self, server: &Server) -> Result<Password, Error> {
        /// One question at a time. The second one may already have its answer then.
        static ASKING: Mutex<()> = Mutex::new(());
        if !server.needs_password() {
            return Ok(Password {
                text: String::new(),
                save: false,
            });
        }
        let _asking = lock(&ASKING);
        let refused = {
            let passwords = lock(&self.passwords);
            if let Some(password) = passwords.known.get(server) {
                return Ok(password.clone());
            }
            passwords.refused.contains(server)
        };
        let saved = (!refused && !cfg!(test)).then(|| secret::load(server));
        let password = match saved.flatten() {
            Some(text) => Password { text, save: false },
            None => ask_password(server)?,
        };
        let passwords = &mut *lock(&self.passwords);
        passwords.known.insert(server.clone(), password.clone());
        Ok(password)
    }

    fn open(&self, server: &Server) -> Result<Client, Error> {
        (self.connect)(server, &self.password(server)?.text)
    }

    /// Asks once more after a wrong password.
    fn with<T>(
        &self,
        server: &Server,
        mut work: impl FnMut(&mut Client) -> Result<T, Error>,
    ) -> Result<T, Error> {
        let mut result = self.try_with(server, &mut work);
        if matches!(result, Err(Error::Login)) && server.needs_password() {
            {
                let passwords = &mut *lock(&self.passwords);
                passwords.known.remove(server);
                passwords.refused.insert(server.clone());
            }
            lock(&self.idle).remove(server);
            result = self.try_with(server, &mut work);
        }
        if result.is_ok() {
            let mut passwords = lock(&self.passwords);
            let password = passwords.known.get_mut(server);
            if let Some(password) = password.filter(|password| password.save) {
                password.save = false;
                // Without it, the question comes again the next time. Nothing else is lost.
                let _ = secret::save(server, &password.text);
                passwords.refused.remove(server);
            }
        } else if matches!(result, Err(Error::Login)) {
            lock(&self.passwords).known.remove(server);
        }
        result
    }

    /// Runs `work` with a connection. Can take long, so never on the thread of the window.
    fn try_with<T>(
        &self,
        server: &Server,
        work: &mut impl FnMut(&mut Client) -> Result<T, Error>,
    ) -> Result<T, Error> {
        let known = lock(&self.idle).get_mut(server).and_then(Vec::pop);
        // An idle connection may have ended without notice, for example during standby.
        let mut client = match known {
            Some(mut client) => match client.full_path(".") {
                Ok(_) => client,
                Err(_) => self.open(server)?,
            },
            None => self.open(server)?,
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
        let room = items.iter().filter_map(|item| {
            let (free, total) = item.room?;
            let (free, total) = (format::bytes(free), format::bytes(total));
            Some(format!("{}: {free} free of {total}", item.name))
        });
        let room: Vec<String> = room.collect();
        let note = note.or_else(|| (!room.is_empty()).then(|| room.join("  |  ")));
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

/// The picture of a server, a phone or the storage of a phone. `None` for a folder in them.
pub fn look_of(path: &Path) -> Option<&'static str> {
    let (server, folder) = Server::locate(path)?;
    let depth = folder.split('/').filter(|name| !name.is_empty()).count();
    match (server.scheme, depth) {
        (Scheme::Phone, 0) => Some("phone"),
        (Scheme::Phone, 1) => Some("phone-storage"),
        (_, 0) => Some("server"),
        _ => None,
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
    let is_link = item.kind == apilage_remote::Kind::Link;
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
        modified: item.modified.map_or(0, apilage_fs::entry::filetime),
        created: 0,
    }
}

const NOT_MOVED: &str = "Files can only be copied to and from there, not moved.";

/// Commands that make sense for a folder on a server.
pub fn works(command: Command) -> bool {
    matches!(
        command,
        Command::Rename | Command::NewItem | Command::NewFolder
    ) || works_in_archives(command)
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
            self.message = Some(match command {
                Command::Rename => "Here, rename one item at a time.".into(),
                Command::Cut | Command::MoveToOtherPane => NOT_MOVED.into(),
                _ => "This does not work here. Copy the files to this PC first.".into(),
            });
        }
        refused
    }

    pub fn ask_server(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let kinds = Ask::Choice {
            label: "Kind",
            options: KINDS.iter().map(|kind| kind.1.to_owned()).collect(),
            start: 0,
        };
        let address = Ask::Text {
            label: "Address",
            start: String::new(),
        };
        self.ask(
            "Connect to a server",
            Vec::new(),
            vec![kinds, address],
            "Connect",
            window,
            cx,
            |this, answers, window, cx| {
                let text = answers.text(1).trim();
                let text = match text.contains("://") {
                    true => text.to_owned(),
                    false => format!("{}://{text}", KINDS[answers.choice(0)].0.text()),
                };
                this.connect_to(&text, window, cx)
            },
        );
        self.show_outlook(|answers| {
            let (scheme, _, example, note) = KINDS[answers.choice(0)];
            let tone = match scheme.is_open() {
                true => Tone::Problem,
                false => Tone::Quiet,
            };
            let mut lines = vec![(format!("Such as {example}"), Tone::Normal)];
            lines.extend(note.iter().map(|line| ((*line).to_owned(), tone)));
            lines
        });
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
            self.message = Some(NOT_MOVED.into());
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
                    apilage_remote::upload(client, &sources, &folder, control)
                }),
                None => {
                    // All come from one folder, so from one server.
                    let server = &from[0].0;
                    let paths: Vec<String> = from.iter().map(|(_, path)| path.clone()).collect();
                    remote.with(server, |client| {
                        apilage_remote::download(client, &paths, &target, control)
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
        lines.push("There is no Recycle Bin for it. This cannot be undone.".to_owned());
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
                            apilage_remote::delete(client, &places, control)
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
        self.ask_disk(
            &place,
            work,
            window,
            cx,
            move |this, result, window, cx| match result {
                Ok(()) => {
                    this.name_accepted(window, cx);
                    if this.tab().path == folder {
                        this.tab_mut().reselect = Some(name);
                    }
                    this.refresh(&[folder], cx);
                }
                Err(error) => this.name_refused(error),
            },
        );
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
                    apilage_remote::download(client, std::slice::from_ref(&file), &to, control)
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
                    this.message = Some("Opened a copy. Changes do not reach the original.".into());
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
            if done.undated > 0 {
                text.push_str(" The other side has kept no dates, only the time of the copy.");
            }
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
