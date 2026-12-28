// Copyright (c) 2026 Buddhimal Chamod Madagedara. All rights reserved.

//! Copying, moving, deleting, creating and renaming from the window. The work itself runs in
//! `bcm_ops`; this follows it and shows questions.

use std::ffi::OsString;
use std::io::ErrorKind;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use bcm_fs::places::{self, DriveKind};
use bcm_fs::shares::is_server;
use bcm_ops::admin::Order;
use bcm_ops::cloud::{Keep, mark};
use bcm_ops::engine::Details;
use bcm_ops::items::{self, ItemError};
use bcm_ops::{Change, Choice, Control, Job, Kind, Operation, Phase, Report};
use bcm_shell_host::{HostError, NetworkAction, Request};
use gpui::{ClipboardItem, Context, Entity, Window};
use gpui_component::input::{InputEvent, InputState};

use crate::archives::Place;
use crate::browser::{Browser, Overlay, POLL_LOADING, lock};
use crate::clipboard::{self, Files};
use crate::context;
use crate::format;
use crate::history::Action;
use crate::network::is_whole_share;
use crate::remote;
use crate::tab::name_of;

const FOLLOW: Duration = Duration::from_millis(100);
/// The clipboard belongs to the person at this PC.
const PRIVATE: &str = "Tests of the window never use the real clipboard.";
const LIMITS: [u64; 4] = [0, 50 << 20, 10 << 20, 1 << 20];

/// Copied items that other programs cannot read: on a phone, on a server or in an archive.
#[derive(Clone)]
pub struct Copied {
    paths: Vec<PathBuf>,
    /// The archive that they are in.
    place: Option<Place>,
    /// Of the clipboard at that time. A later copy in any program counts more.
    number: u32,
}

/// What the name dialog is for.
#[derive(Clone, Debug)]
pub enum Naming {
    /// Create a folder in this one.
    Folder(PathBuf),
    File(PathBuf),
    /// Rename this item.
    Item(PathBuf),
}

/// What a button in a dialog does.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Reply {
    Answer(Choice),
    /// Switches "do this for all" on or off.
    ForAll,
    Delete,
    /// Does what was asked with `Browser::confirm`.
    Yes,
    StopAndClose,
    Close,
}

pub struct Dialog {
    pub title: String,
    pub lines: Vec<String>,
    /// The first one has the focus, so it must be harmless.
    pub buttons: Vec<(&'static str, Reply)>,
}

/// What happens after the user agrees.
type Then = Box<dyn FnOnce(&mut Browser, &mut Window, &mut Context<Browser>)>;

/// A question that is not about a running operation.
pub struct Confirmation {
    title: String,
    lines: Vec<String>,
    yes: &'static str,
    then: Then,
}

/// Measures the speed of a job between two looks at it.
pub struct Rate {
    at: Instant,
    bytes: u64,
    pub per_second: f64,
}

impl Browser {
    pub fn add_operation(
        &mut self,
        mut operation: Operation,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> Arc<Job> {
        operation.verify = self.settings.verify_copies;
        self.message = None;
        let job = self.queue.add(operation);
        self.follow_jobs(window, cx);
        cx.notify();
        job
    }

    /// Copies or moves, where one side may be a folder inside an archive.
    pub fn send(
        &mut self,
        kind: Kind,
        sources: Vec<PathBuf>,
        destination: PathBuf,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<Arc<Job>> {
        if crate::home::is_home(&destination) {
            self.message = Some("Drop the files on a folder or a drive.".into());
            cx.notify();
            return None;
        }
        if is_server(&destination) || sources.iter().any(|path| is_whole_share(path)) {
            self.message = Some("Open one of the shared folders first.".into());
            cx.notify();
            return None;
        }
        if remote::is_remote(&destination) || sources.iter().any(|path| remote::is_remote(path)) {
            self.send_remote(kind, sources, destination, window, cx);
            cx.notify();
            return None;
        }
        let from = sources
            .first()
            .and_then(|source| source.parent())
            .and_then(|folder| self.archive_at(folder));
        let to = self.archive_at(&destination);
        match (from, to) {
            (None, None) => {
                let operation = Operation::new(kind, sources, destination);
                return Some(self.add_operation(operation, window, cx));
            }
            (None, Some(place)) if kind == Kind::Copy => {
                self.change_archive(place, sources, Vec::new(), window, cx);
            }
            (None, Some(_)) => {
                let text = "Files can only be copied into an archive. Hold Ctrl to copy.";
                self.message = Some(text.into());
            }
            (Some(place), None) => self.extract_chosen(&place, &sources, destination, window, cx),
            (Some(_), Some(_)) => {
                self.message = Some("Extract the files to a folder first.".into());
            }
        }
        cx.notify();
        None
    }

    /// Looks at the jobs until none is left that can still change.
    fn follow_jobs(&mut self, window: &Window, cx: &mut Context<Self>) {
        if std::mem::replace(&mut self.following, true) {
            return;
        }
        cx.spawn_in(window, async move |this, cx| {
            loop {
                cx.background_executor().timer(FOLLOW).await;
                let more = this.update_in(cx, |this, window, cx| {
                    // Asked first, so that the end of the last job is still looked at.
                    this.following =
                        this.queue.is_busy() || (this.quitting && !this.tasks.is_empty());
                    this.look_at_jobs(window, cx);
                    if !this.following && this.quitting {
                        window.remove_window();
                    }
                    this.following
                });
                if !more.unwrap_or(false) {
                    return;
                }
            }
        })
        .detach();
    }

    pub fn look_at_jobs(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if matches!(self.overlay, Overlay::Question(_)) && self.dialog().is_none() {
            self.close_overlay(window, cx);
        }
        for job in self.queue.jobs() {
            match job.phase() {
                Phase::Done(report) => {
                    self.rates.remove(&job.id);
                    if self.reported.insert(job.id) {
                        self.finished(&job, &report, cx);
                        self.offer_admin(job.id, &job.operation, &report, window, cx);
                    }
                }
                Phase::Asking(_) if self.overlay == Overlay::None && !self.quitting => {
                    self.for_all = false;
                    self.open_dialog(Overlay::Question(job.id), window, cx);
                }
                Phase::Waiting | Phase::Running | Phase::Asking(_) => {
                    let (now, bytes) = (Instant::now(), job.control.bytes());
                    let rate = self.rates.entry(job.id).or_insert(Rate {
                        at: now,
                        bytes,
                        per_second: 0.,
                    });
                    let seconds = now.duration_since(rate.at).as_secs_f64();
                    if seconds >= 0.5 {
                        let speed = (bytes - rate.bytes) as f64 / seconds;
                        // Smoothed, so that the number can be read.
                        rate.per_second = if rate.per_second == 0. {
                            speed
                        } else {
                            rate.per_second * 0.7 + speed * 0.3
                        };
                        (rate.at, rate.bytes) = (now, bytes);
                    }
                }
                Phase::Failed(_) => {}
            }
        }
        cx.notify();
    }

    fn finished(&mut self, job: &Job, report: &Report, cx: &mut Context<Self>) {
        if let Some(number) = self.cuts.remove(&job.id)
            && !report.changes.is_empty()
        {
            // The cut files are no longer where the clipboard says.
            cx.background_executor()
                .spawn(async move {
                    if let Err(error) = clipboard::clear(number) {
                        tracing::warn!("clipboard: {error}");
                    }
                })
                .detach();
        }
        if report.failed.is_empty() && report.warnings.is_empty() {
            // An undo reports itself, because it may include the Recycle Bin.
            if job.operation.kind != Kind::Undo {
                self.message = Some(summary(&job.operation, report).into());
            }
            self.queue.forget(job.id);
        }
        if job.operation.kind != Kind::Undo {
            let mut changes = report.changes.clone();
            let is_deleted = |change: &&Change| matches!(change, Change::Deleted(_));
            let deleted: Vec<Change> = changes.iter().filter(is_deleted).cloned().collect();
            self.move_marks(&deleted, cx);
            // This cannot be taken back.
            changes.retain(|change| !matches!(change, Change::Deleted(_)));
            self.remember(
                Action {
                    changes,
                    ..Default::default()
                },
                cx,
            );
        }
        let mut folders: Vec<PathBuf> = job
            .operation
            .sources
            .iter()
            .filter_map(|source| source.parent().map(Path::to_owned))
            .collect();
        folders.push(job.operation.destination.clone());
        folders.dedup();
        self.refresh(&folders, cx);
    }

    /// Lists shown folders again. Needed where Windows does not report changes.
    pub fn refresh(&mut self, folders: &[PathBuf], cx: &mut Context<Self>) {
        let shown = self.panes.iter().map(|pane| &pane.tabs[pane.active]);
        let ids: Vec<u64> = shown
            .filter(|tab| folders.contains(&tab.path))
            .map(|tab| tab.id)
            .collect();
        for id in ids {
            self.load(id, cx);
        }
    }

    pub fn transfer_to_other_pane(
        &mut self,
        kind: Kind,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let sources = self.tab().marked_paths();
        let Some(other) = self.other_pane() else {
            self.message = Some("Open the second pane first.".into());
            return;
        };
        if sources.is_empty() {
            self.message = Some("Select something first.".into());
            return;
        }
        let destination = other.tabs[other.active].path.clone();
        self.send(kind, sources, destination, window, cx);
    }

    // ---- OneDrive and network drives ----

    pub fn mark_for_cloud(&mut self, keep: Keep, cx: &mut Context<Self>) {
        let mut targets = self.targets();
        // Elsewhere the mark would mean nothing.
        targets.retain(|path| self.in_onedrive(path));
        if targets.is_empty() {
            self.message = Some("Select something in a OneDrive folder first.".into());
            return;
        }
        let folder = self.tab().path.clone();
        cx.spawn(async move |this, cx| {
            let work = async move {
                let control = Control::default();
                let marks = targets.iter().map(|path| mark(path, keep, &control));
                marks.sum::<Result<usize, String>>()
            };
            let result = cx.background_executor().spawn(work).await;
            let _ = this.update(cx, |this, cx| {
                let what = match keep {
                    Keep::Always => "always kept on this device",
                    Keep::Online => "online only",
                };
                this.message = Some(match result {
                    Ok(count) => format!("{} will be {what}.", items_text(count)).into(),
                    Err(error) => error.into(),
                });
                this.refresh(&[folder], cx);
                cx.notify();
            });
        })
        .detach();
    }

    /// Reconnects or disconnects the drive of this folder.
    pub fn change_drive(&mut self, action: NetworkAction, cx: &mut Context<Self>) {
        let path = self
            .targets()
            .pop()
            .unwrap_or_else(|| self.tab().path.clone());
        let drive = self
            .drives
            .iter()
            .find(|drive| drive.kind == DriveKind::Network && path.starts_with(&drive.root));
        let Some(drive) = drive else {
            self.message = Some("This is not a mapped network drive.".into());
            return;
        };
        let root = drive.root.clone();
        let letter = name_of(&root);
        if action == NetworkAction::Disconnect {
            if self.queue.is_busy() {
                self.message = Some("Wait until the running operations are finished.".into());
                return;
            }
            self.leave(&root, cx);
        }
        let request = Request::Network(action, letter.clone().into());
        self.message = Some(format!("Waiting for Windows and {letter}").into());
        let shell = self.network_shell.clone();
        self.ask_host(shell, request, cx, move |this, cx| {
            let done = match action {
                NetworkAction::Disconnect => "disconnected",
                _ => "connected",
            };
            this.message = Some(format!("{letter} is {done}.").into());
            this.reload_below(&root, cx);
        });
    }

    // ---- Clipboard ----

    /// Puts the full paths on the clipboard as text, one per line.
    pub fn copy_paths(&mut self, cx: &mut Context<Self>) {
        let mut paths = self.targets();
        if paths.is_empty() {
            paths.push(self.tab().path.clone());
        }
        let lines: Option<Vec<String>> = paths
            .iter()
            .map(|path| path.to_str().map(|_| remote::text_of(path)))
            .collect();
        self.message = Some(match lines {
            Some(lines) => {
                cx.write_to_clipboard(ClipboardItem::new_string(lines.join("\r\n")));
                format!("Copied the path of {}.", items_text(paths.len())).into()
            }
            // Text would name another file.
            None => "A name here cannot be written as text.".into(),
        });
    }

    pub fn put_on_clipboard(&mut self, cut: bool, cx: &mut Context<Self>) {
        let paths = self.targets();
        if paths.is_empty() {
            self.message = Some("Select something first.".into());
            return;
        }
        let place = match self.acting_elsewhere {
            true => None,
            false => self.tab().archive.clone(),
        };
        if place.is_some() || paths.iter().any(|path| remote::is_remote(path)) {
            let text = format!("Ready to paste in BCM Files: {}", items_text(paths.len()));
            self.message = Some(text.into());
            self.copied = Some(Copied {
                paths,
                place,
                number: clipboard::number(),
            });
            return;
        }
        self.copied = None;
        if cfg!(test) {
            self.message = Some(PRIVATE.into());
            return;
        }
        let verb = if cut { "Cut" } else { "Copied" };
        let text = format!("{verb}: {}", items_text(paths.len()));
        let files = Files { paths, cut };
        cx.spawn(async move |this, cx| {
            let work = async move { clipboard::put(&files) };
            let result = cx.background_executor().spawn(work).await;
            let _ = this.update(cx, |this, cx| {
                this.message = Some(match result {
                    Ok(()) => text.into(),
                    Err(error) => format!("Clipboard not available: {error}").into(),
                });
                cx.notify();
            });
        })
        .detach();
    }

    pub fn paste(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let destination = self.tab().path.clone();
        let copied = self.copied.clone();
        if let Some(copied) = copied.filter(|copied| copied.number == clipboard::number()) {
            self.paste_copied(copied, destination, window, cx);
            return;
        }
        self.copied = None;
        if cfg!(test) {
            self.message = Some(PRIVATE.into());
            return;
        }
        cx.spawn_in(window, async move |this, cx| {
            let result = cx
                .background_executor()
                .spawn(async {
                    clipboard::get().map(|files| (files, clipboard::has_windows_items()))
                })
                .await;
            let _ = this.update_in(cx, |this, window, cx| match result {
                Ok((Some((files, number)), _)) => {
                    let kind = if files.cut { Kind::Move } else { Kind::Copy };
                    let job = this.send(kind, files.paths, destination, window, cx);
                    if let Some(job) = job.filter(|_| files.cut) {
                        this.cuts.insert(job.id, number);
                    }
                }
                Ok((None, true)) => this.paste_from_windows(destination, window, cx),
                Ok((None, false)) => {
                    this.message = Some("There are no files on the clipboard.".into());
                    cx.notify();
                }
                Err(error) => {
                    this.message = Some(format!("Clipboard not available: {error}").into());
                    cx.notify();
                }
            });
        })
        .detach();
    }

    fn paste_copied(
        &mut self,
        copied: Copied,
        destination: PathBuf,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(place) = copied.place else {
            self.send(Kind::Copy, copied.paths, destination, window, cx);
            return;
        };
        if remote::is_remote(&destination) || self.archive_at(&destination).is_some() {
            self.message = Some("Extract the files to a folder first.".into());
            cx.notify();
            return;
        }
        self.extract_chosen(&place, &copied.paths, destination, window, cx);
    }

    /// Windows copies what has no path, such as files of a phone that were copied in Explorer.
    fn paste_from_windows(
        &mut self,
        destination: PathBuf,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if remote::is_remote(&destination) || self.archive_at(&destination).is_some() {
            self.message = Some("Copy the files to a folder on this PC first.".into());
            cx.notify();
            return;
        }
        let mut client = context::paste_client();
        let target = destination.clone();
        self.run_task(
            format!("Copying to {}", name_of(&destination)),
            None,
            window,
            cx,
            move |control| {
                take_over(&target, |folder| {
                    let request = Request::Paste(folder.to_owned());
                    client.call_until(&request, |_| {}, || control.is_cancelled())
                })
            },
            move |this, (names, problem), _, cx| {
                if this.tab().path == destination {
                    this.tab_mut().reselect = names.first().cloned();
                }
                this.refresh(std::slice::from_ref(&destination), cx);
                let done = format!("Copied {}.", items_text(names.len()));
                this.message = Some(match problem {
                    None => done.into(),
                    Some(problem) if names.is_empty() => format!("Not copied: {problem}").into(),
                    Some(problem) => format!("{done} Not everything: {problem}").into(),
                });
            },
        );
    }

    // ---- Names ----

    pub fn ask_name(&mut self, naming: Naming, window: &mut Window, cx: &mut Context<Self>) {
        let text = match &naming {
            Naming::Folder(_) => "New folder".to_owned(),
            Naming::File(_) => "New file.txt".to_owned(),
            Naming::Item(path) => {
                let name = path.file_name().unwrap_or_default();
                let Some(name) = name.to_str() else {
                    // Editing would replace the characters that cannot be shown.
                    self.message = Some("This name cannot be edited as text.".into());
                    return;
                };
                name.to_owned()
            }
        };
        // The ending of a file is rarely changed, so typing leaves it as it is.
        let folder = match &naming {
            Naming::Folder(_) => true,
            Naming::File(_) => false,
            Naming::Item(path) => {
                let name = path.file_name();
                let mut entries = self.tab().marked_entries();
                entries.any(|entry| Some(entry.name.as_os_str()) == name && entry.is_dir())
            }
        };
        let stem = match Path::new(&text).file_stem().and_then(|stem| stem.to_str()) {
            Some(stem) if !folder => stem.len(),
            _ => text.len(),
        };
        self.naming = Some(naming);
        self.name_problem = None;
        self.overlay = Overlay::Name;
        self.name_input.update(cx, |input, cx| {
            input.set_value(text, window, cx);
            input.focus(window, cx);
            input.set_selected_range(0..stem, cx);
        });
        cx.notify();
    }

    pub fn on_name_input(
        &mut self,
        input: &Entity<InputState>,
        event: &InputEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        match event {
            InputEvent::Change => {
                self.name_problem = None;
                cx.notify();
            }
            InputEvent::PressEnter { .. } => {
                let name = OsString::from(input.read(cx).value().to_string());
                self.apply_name(name, window, cx);
            }
            _ => {}
        }
    }

    fn apply_name(&mut self, name: OsString, window: &mut Window, cx: &mut Context<Self>) {
        let Some(naming) = self.naming.clone() else {
            return;
        };
        cx.notify();
        if let Err(error) = items::check_name(&name) {
            self.name_problem = Some(error.to_string());
            return;
        }
        if matches!(&naming, Naming::Item(path) if path.file_name() == Some(&name)) {
            self.dismiss(window, cx);
            return;
        }
        let place = match &naming {
            Naming::Folder(path) | Naming::File(path) | Naming::Item(path) => path.clone(),
        };
        if remote::is_remote(&place) {
            self.name_remote(naming, name, window, cx);
            return;
        }
        let work = move || match naming {
            Naming::Folder(parent) => {
                items::create_folder(&parent, &name).map(Change::CreatedFolder)
            }
            Naming::File(parent) => items::create_file(&parent, &name).map(Change::Created),
            Naming::Item(from) => items::rename(&from, &name).map(|to| Change::Moved { from, to }),
        };
        self.ask_disk(&place, work, window, cx, Self::named);
    }

    fn named(
        &mut self,
        result: Result<Change, ItemError>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let change = match result {
            Ok(change) => change,
            Err(ItemError::Denied(_)) if self.overlay == Overlay::Name => {
                let name = OsString::from(self.name_input.read(cx).value().to_string());
                let order = match self.naming.clone() {
                    Some(Naming::Folder(parent)) => Order::NewFolder(parent, name),
                    Some(Naming::Item(path)) => Order::Rename(path, name),
                    Some(Naming::File(_)) | None => {
                        self.name_problem = Some("Windows does not allow it here.".to_owned());
                        return;
                    }
                };
                self.dismiss(window, cx);
                self.offer_admin_for(order, window, cx);
                return;
            }
            // The dialog stays open, so that the name can be corrected.
            Err(error) if self.overlay == Overlay::Name => {
                self.name_problem = Some(error.to_string());
                return;
            }
            Err(error) => {
                self.message = Some(error.to_string().into());
                return;
            }
        };
        if self.overlay == Overlay::Name {
            self.dismiss(window, cx);
        }
        let path = match &change {
            Change::Moved { to, .. } => to.clone(),
            change => change.paths()[0].to_owned(),
        };
        self.remember(
            Action {
                changes: vec![change],
                ..Default::default()
            },
            cx,
        );
        let Some(folder) = path.parent().map(Path::to_owned) else {
            return;
        };
        if self.tab().path == folder {
            self.tab_mut().reselect = path.file_name().map(OsString::from);
        }
        self.refresh(&[folder], cx);
    }

    /// Runs `work` on the thread of the drive that `path` is on, then `then` in the window.
    pub fn ask_disk<T: Send + 'static>(
        &mut self,
        path: &Path,
        work: impl FnOnce() -> T + Send + 'static,
        window: &Window,
        cx: &mut Context<Self>,
        then: impl FnOnce(&mut Self, T, &mut Window, &mut Context<Self>) + 'static,
    ) {
        let result = Arc::new(Mutex::new(None));
        let place = result.clone();
        let submitted = self.workers.submit(path, move || {
            let value = work();
            *lock(&place) = Some(value);
        });
        if let Err(error) = submitted {
            self.message = Some(error.to_string().into());
            cx.notify();
            return;
        }
        cx.spawn_in(window, async move |this, cx| {
            let value = loop {
                cx.background_executor().timer(POLL_LOADING).await;
                if let Some(value) = lock(&result).take() {
                    break value;
                }
                // The worker is gone without a result, for example after a panic.
                if Arc::strong_count(&result) == 1 {
                    return;
                }
            };
            let _ = this.update_in(cx, |this, window, cx| {
                then(this, value, window, cx);
                cx.notify();
            });
        })
        .detach();
    }

    // ---- Dialogs ----

    pub fn ask_to_delete(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let sources = self.targets();
        if sources.is_empty() {
            self.message = Some("Select something first.".into());
            return;
        }
        self.pending = Some(Operation::new(
            Kind::DeletePermanently,
            sources,
            PathBuf::new(),
        ));
        self.no_bin = false;
        self.open_dialog(Overlay::Delete, window, cx);
    }

    /// Closes the window, or asks first if operations are running or a recovery key is shown.
    pub fn quit(&mut self, window: &mut Window, cx: &mut Context<Self>) -> bool {
        if self.shows_key() && !self.quitting {
            self.ask_about_key(window, cx, |this, window, cx| {
                this.close_page(window, cx);
                if this.quit(window, cx) {
                    window.remove_window();
                }
            });
            return false;
        }
        let busy = (self.queue.is_busy() || !self.tasks.is_empty()) && !self.quitting;
        if busy {
            self.open_dialog(Overlay::Quit, window, cx);
        }
        !busy
    }

    pub fn open_dialog(&mut self, overlay: Overlay, window: &mut Window, cx: &mut Context<Self>) {
        self.overlay = overlay;
        self.dialog_focus[0].focus(window, cx);
        cx.notify();
    }

    /// Asks, and runs `then` only if the user agrees.
    #[allow(clippy::too_many_arguments, reason = "each is used once by name")]
    pub fn confirm(
        &mut self,
        title: String,
        lines: Vec<String>,
        yes: &'static str,
        window: &mut Window,
        cx: &mut Context<Self>,
        then: impl FnOnce(&mut Self, &mut Window, &mut Context<Self>) + 'static,
    ) {
        self.confirmation = Some(Confirmation {
            title,
            lines,
            yes,
            then: Box::new(then),
        });
        self.open_dialog(Overlay::Confirm, window, cx);
    }

    pub fn dialog(&self) -> Option<Dialog> {
        let close = ("Cancel", Reply::Close);
        Some(match self.overlay {
            Overlay::Delete => {
                let sources = &self.pending.as_ref()?.sources;
                let mut lines: Vec<String> = sources.iter().take(5).map(|p| name_of(p)).collect();
                if sources.len() > lines.len() {
                    lines.push(format!("and {} more", sources.len() - lines.len()));
                }
                if self.no_bin {
                    lines.push("Windows cannot move this to the Recycle Bin.".to_owned());
                }
                lines.push("This cannot be undone.".to_owned());
                if places::is_network(sources.first()?, &self.drives) {
                    let text = "This is a network location: everybody who uses it loses them.";
                    lines.push(text.to_owned());
                }
                Dialog {
                    title: format!("Permanently delete {}?", items_text(sources.len())),
                    lines,
                    buttons: vec![close, ("Delete permanently", Reply::Delete)],
                }
            }
            Overlay::Question(id) => {
                let job = self.queue.jobs().into_iter().find(|job| job.id == id)?;
                let Phase::Asking(question) = job.phase() else {
                    return None;
                };
                let details = |text: &str, path: &Path, details: &Details| {
                    let folder = path.parent().unwrap_or(path).display().to_string();
                    let (date, size) = (format::date(details.modified), details.size);
                    format!("{text}: {date}, {}, in {folder}", format::bytes(size))
                };
                let mut buttons = vec![
                    ("Keep both", Reply::Answer(Choice::KeepBoth)),
                    ("Skip", Reply::Answer(Choice::Skip)),
                ];
                if question.can_replace {
                    buttons.push(("Replace", Reply::Answer(Choice::Replace)));
                }
                buttons.push(("Stop", Reply::Answer(Choice::Cancel)));
                buttons.push(("Do this for all", Reply::ForAll));
                Dialog {
                    title: format!("\"{}\" already exists", name_of(&question.existing)),
                    lines: vec![
                        details("New", &question.source, &question.source_details),
                        details("Existing", &question.existing, &question.existing_details),
                    ],
                    buttons,
                }
            }
            Overlay::Confirm => {
                let question = self.confirmation.as_ref()?;
                Dialog {
                    title: question.title.clone(),
                    lines: question.lines.clone(),
                    buttons: vec![close, (question.yes, Reply::Yes)],
                }
            }
            Overlay::Quit => Dialog {
                title: "Operations are still running".to_owned(),
                lines: vec!["Stopping them leaves no incomplete files behind.".to_owned()],
                buttons: vec![
                    ("Keep running", Reply::Close),
                    ("Stop and close", Reply::StopAndClose),
                ],
            },
            _ => return None,
        })
    }

    pub fn reply(&mut self, reply: Reply, window: &mut Window, cx: &mut Context<Self>) {
        cx.notify();
        if reply == Reply::ForAll {
            self.for_all = !self.for_all;
            return;
        }
        let overlay = self.overlay;
        self.close_overlay(window, cx);
        match reply {
            Reply::Answer(choice) => {
                if let Overlay::Question(id) = overlay
                    && let Some(job) = self.queue.jobs().iter().find(|job| job.id == id)
                {
                    job.answer(choice, self.for_all);
                }
            }
            Reply::Delete => {
                if let Some(operation) = self.pending.take() {
                    self.add_operation(operation, window, cx);
                }
            }
            Reply::Yes => {
                if let Some(question) = self.confirmation.take() {
                    (question.then)(self, window, cx);
                }
            }
            Reply::StopAndClose => {
                self.quitting = true;
                for job in self.queue.jobs() {
                    job.control.cancel();
                }
                for task in &self.tasks {
                    task.control.cancel();
                }
                // Closes the window once the jobs have cleaned up.
                self.follow_jobs(window, cx);
            }
            Reply::Close | Reply::ForAll => {
                self.pending = None;
                self.confirmation = None;
            }
        }
    }

    /// Moves the focus to the next or previous button of an open dialog.
    pub fn focus_in_dialog(&self, step: isize, window: &mut Window, cx: &mut Context<Self>) {
        if self.overlay == Overlay::Form {
            self.focus_in_form(step, window, cx);
            return;
        }
        if self.overlay == Overlay::Settings {
            self.focus_in_settings(step, window, cx);
            return;
        }
        let Some(dialog) = self.dialog() else {
            return;
        };
        let handles = &self.dialog_focus[..dialog.buttons.len()];
        let current = handles.iter().position(|focus| focus.is_focused(window));
        let next = current.map_or(0, |current| {
            (current as isize + step).rem_euclid(handles.len() as isize) as usize
        });
        handles[next].focus(window, cx);
    }

    pub fn next_limit(&mut self, job: &Job, cx: &mut Context<Self>) {
        let current = LIMITS
            .iter()
            .position(|limit| *limit == job.control.limit());
        let next = current.map_or(0, |index| (index + 1) % LIMITS.len());
        job.control.set_limit(LIMITS[next]);
        cx.notify();
    }
}

pub fn limit_text(limit: u64) -> String {
    match limit {
        0 => "No speed limit".to_owned(),
        limit => format!("At most {}/s", format::bytes(limit)),
    }
}

pub fn items_text(count: usize) -> String {
    match count {
        1 => "1 item".to_owned(),
        count => format!("{count} items"),
    }
}

/// "Copying 3 items to Documents"
pub fn job_title(operation: &Operation) -> String {
    let items = match &operation.sources[..] {
        [one] => name_of(one),
        many => items_text(many.len()),
    };
    let to = name_of(&operation.destination);
    match operation.kind {
        Kind::Copy => format!("Copying {items} to {to}"),
        Kind::Move => format!("Moving {items} to {to}"),
        Kind::DeletePermanently => format!("Deleting {items}"),
        Kind::Undo => "Undoing".to_owned(),
    }
}

/// Lets `copy` fill a new folder in `target`, and then moves everything out of it to names that
/// are free. Gives the new names, and what went wrong.
fn take_over(
    target: &Path,
    copy: impl FnOnce(&Path) -> Result<(), HostError>,
) -> (Vec<OsString>, Option<String>) {
    let mut part = PathBuf::new();
    for number in 0..100 {
        part = target.join(format!(".bcm-w{:x}-{number}.part", std::process::id()));
        match std::fs::create_dir(&part) {
            Ok(()) => break,
            Err(error) if error.kind() == ErrorKind::AlreadyExists && number < 99 => {}
            Err(error) => return (Vec::new(), Some(error.to_string())),
        }
    }
    let mut problem = match copy(&part) {
        Ok(()) => None,
        // Windows has ended by itself, so what is there is complete.
        Err(HostError::Shell(text)) => Some(text),
        Err(error) => {
            // Made above, so all of it is ours. Links in it are not followed.
            let _ = std::fs::remove_dir_all(&part);
            return (Vec::new(), Some(error.to_string()));
        }
    };
    let mut names = Vec::new();
    let mut take = || -> Result<(), String> {
        for entry in std::fs::read_dir(&part).map_err(|error| error.to_string())? {
            let entry = entry.map_err(|error| error.to_string())?;
            let path = items::move_to_free_name(&entry.path(), target, &entry.file_name())
                .map_err(|error| error.to_string())?;
            names.extend(path.file_name().map(OsString::from));
        }
        Ok(())
    };
    if let Err(error) = take() {
        problem = Some(format!("{error}. The rest is in {}", part.display()));
    }
    // Only works if it is empty.
    let _ = std::fs::remove_dir(&part);
    names.sort();
    (names, problem)
}

fn summary(operation: &Operation, report: &Report) -> String {
    let verb = match operation.kind {
        Kind::Copy => "Copied",
        Kind::Move => "Moved",
        Kind::DeletePermanently => "Deleted",
        Kind::Undo => "Undone",
    };
    if report.cancelled {
        return match report.changes.is_empty() {
            true => "Stopped. Nothing was changed.".to_owned(),
            false => format!(
                "Stopped. What was already {} stays so.",
                verb.to_lowercase()
            ),
        };
    }
    let done = operation
        .sources
        .iter()
        .filter(|source| !report.skipped.contains(source))
        .count();
    let mut text = if report.changes.is_empty() {
        "Nothing was changed.".to_owned()
    } else {
        format!("{verb} {}.", items_text(done))
    };
    if !report.skipped.is_empty() {
        text += &format!(" Skipped {}.", items_text(report.skipped.len()));
    }
    text
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn items_from_windows_replace_nothing_and_leave_no_parts() {
        let guard = tempfile::tempdir().unwrap();
        let target = guard.path();
        std::fs::write(target.join("a.jpg"), "old").unwrap();
        let fill = |folder: &Path| {
            std::fs::write(folder.join("a.jpg"), "new").unwrap();
            std::fs::create_dir(folder.join("DCIM")).unwrap();
            std::fs::write(folder.join("DCIM/b.jpg"), "b").unwrap();
        };
        let count = || std::fs::read_dir(target).unwrap().count();
        // Stopped, or Windows has crashed: everything of it goes.
        let (names, problem) = take_over(target, |folder| {
            fill(folder);
            Err(HostError::Stopped)
        });
        assert_eq!((names.len(), problem.as_deref()), (0, Some("stopped")));
        assert_eq!(count(), 1);
        // One item was skipped in the window of Windows: the others stay.
        let (names, problem) = take_over(target, |folder| {
            fill(folder);
            Err(HostError::Shell("skipped".into()))
        });
        assert_eq!(names, ["DCIM", "a (2).jpg"]);
        assert_eq!((problem.as_deref(), count()), (Some("skipped"), 3));
        let read = |name: &str| std::fs::read_to_string(target.join(name)).unwrap();
        assert_eq!(
            (read("a.jpg"), read("a (2).jpg")),
            ("old".into(), "new".into())
        );
        assert_eq!(read("DCIM/b.jpg"), "b");
    }

    #[test]
    fn operations_are_described_honestly() {
        let sources = vec![r"C:\a.txt".into()];
        let mut operation = Operation::new(Kind::Move, sources, r"C:\to".into());
        assert_eq!(job_title(&operation), "Moving a.txt to to");
        let mut report = Report::default();
        assert_eq!(summary(&operation, &report), "Nothing was changed.");
        report.changes.push(Change::Deleted(r"C:\a.txt".into()));
        assert_eq!(summary(&operation, &report), "Moved 1 item.");
        report.skipped.push(r"C:\b.txt".into());
        operation.sources.push(r"C:\b.txt".into());
        let text = summary(&operation, &report);
        assert_eq!(text, "Moved 1 item. Skipped 1 item.");
        report.cancelled = true;
        assert!(summary(&operation, &report).starts_with("Stopped."));
    }
}
