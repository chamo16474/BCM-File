// Copyright (c) 2026 Buddhimal Chamod Madagedara. MIT License.

//! Archives in the window: browsing them like folders, extracting, creating and changing.

use std::collections::HashMap;
use std::ffi::OsString;
use std::path::{Component, Path, PathBuf};
use std::rc::Rc;
use std::sync::{Arc, Mutex};
use std::time::{Duration, SystemTime};

use apilage_archive::{Error, Extraction, Format, Item, Kind};
use apilage_fs::entry::Entry;
use apilage_ops::Control;
use gpui::{Context, Window};

use crate::browser::{Browser, lock};
use crate::form::Ask;
use crate::launch;
use crate::operations::items_text;
use crate::tab::name_of;

/// The formats that can be created, in the order of the choice.
const NEW_FORMATS: [(&str, &str); 4] = [
    ("ZIP", "zip"),
    ("7z", "7z"),
    ("tar.gz", "tar.gz"),
    ("tar", "tar"),
];
/// Files opened from an archive are removed after this time.
const KEEP_OPENED: Duration = Duration::from_secs(24 * 3600);
const OPENED: &str = "Opened from archives";

/// A folder inside an archive.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Place {
    pub file: PathBuf,
    /// Empty for the top of the archive, otherwise parts separated by `/`.
    pub inner: String,
}

/// The contents of the archive that was opened last, so that moving inside it is instant.
struct Contents {
    file: PathBuf,
    stamp: (u64, Option<SystemTime>),
    items: Vec<Item>,
}

/// Shared with the threads that list folders.
#[derive(Clone, Default)]
pub struct Archives {
    last: Arc<Mutex<Option<Contents>>>,
    /// Only in memory, and only until the program ends.
    pub passwords: Arc<Mutex<HashMap<PathBuf, String>>>,
}

impl Archives {
    pub fn knows_passwords(&self) -> bool {
        !lock(&self.passwords).is_empty()
    }
}

/// Finds the archive in a path such as `C:\a.zip\folder`. Reads the disk only if a part of the
/// path has the name of an archive.
pub fn locate(path: &Path) -> Option<Place> {
    let file = path.ancestors().find(|part| {
        Format::of(part).is_some() && std::fs::metadata(part).is_ok_and(|data| data.is_file())
    })?;
    let inner = path.strip_prefix(file).ok()?;
    let parts: Option<Vec<&str>> = inner
        .components()
        .map(|part| match part {
            Component::Normal(name) => name.to_str(),
            _ => None,
        })
        .collect();
    Some(Place {
        file: file.to_owned(),
        inner: parts?.join("/"),
    })
}

fn stamp(file: &Path) -> std::io::Result<(u64, Option<SystemTime>)> {
    let data = std::fs::metadata(file)?;
    Ok((data.len(), data.modified().ok()))
}

impl Archives {
    fn password(&self, file: &Path) -> Option<String> {
        lock(&self.passwords).get(file).cloned()
    }

    /// One folder of an archive as a listing.
    pub fn read(&self, place: &Place, control: &Control) -> Result<Vec<Entry>, Error> {
        let now = stamp(&place.file)?;
        let mut last = lock(&self.last);
        let known = last
            .as_ref()
            .is_some_and(|last| last.file == place.file && last.stamp == now);
        if !known {
            // Not held while reading, because another tab may wait for its own archive.
            drop(last);
            let password = self.password(&place.file);
            let items = apilage_archive::list(&place.file, password.as_deref(), control)?;
            last = lock(&self.last);
            *last = Some(Contents {
                file: place.file.clone(),
                stamp: now,
                items,
            });
        }
        let items = last.as_ref().map_or(&[][..], |last| &last.items);
        let found = apilage_archive::children(items, &place.inner);
        let is_folder = |item: &Item| item.path == place.inner && item.kind == Kind::Folder;
        if found.is_empty() && !place.inner.is_empty() && !items.iter().any(is_folder) {
            return Err(Error::Refused("The archive has no such folder".into()));
        }
        Ok(found.iter().map(entry).collect())
    }
}

fn entry(item: &Item) -> Entry {
    const DIRECTORY: u32 = 0x10;
    let modified = item.modified.map_or(0, apilage_fs::entry::filetime);
    Entry {
        name: match item.kind {
            // Shown as it is written, because it has no safe name.
            Kind::Unsafe => item.path.clone().into(),
            _ => item.name().into(),
        },
        attributes: if item.kind == Kind::Folder {
            DIRECTORY
        } else {
            0
        },
        reparse_tag: 0,
        size: item.size,
        modified,
        created: 0,
    }
}

/// What is to be extracted from one archive: chosen paths with their folder, or everything.
type Part = (PathBuf, Option<(String, Vec<String>)>);

impl Browser {
    /// True, with a message, if the shown folder is an archive and so not a real folder.
    pub fn refuse_in_archive(&mut self) -> bool {
        let inside = self.tab().archive.is_some();
        if inside {
            self.message = Some("This does not work inside an archive. Extract it first.".into());
        }
        inside
    }

    fn parts(&self) -> Vec<Part> {
        let targets = self.targets();
        match &self.tab().archive {
            Some(place) if !self.acting_elsewhere || !targets.is_empty() => {
                let chosen = targets.iter().filter_map(|path| inner(&place.file, path));
                let chosen: Vec<String> = chosen.collect();
                let only = match chosen.is_empty() {
                    true if place.inner.is_empty() => None,
                    true => Some((parent(&place.inner), vec![place.inner.clone()])),
                    false => Some((place.inner.clone(), chosen)),
                };
                vec![(place.file.clone(), only)]
            }
            _ => {
                let archives = targets
                    .into_iter()
                    .filter(|path| Format::of(path).is_some());
                archives.map(|path| (path, None)).collect()
            }
        }
    }

    /// Extracts the selected archives, or what is selected inside an archive.
    pub fn extract_to(&mut self, to: Option<PathBuf>, window: &mut Window, cx: &mut Context<Self>) {
        let parts = self.parts();
        let Some((first, _)) = parts.first() else {
            self.message = Some("Select an archive first.".into());
            return;
        };
        let beside = first.parent().unwrap_or(first).to_owned();
        self.extract(parts, to.unwrap_or(beside), window, cx);
    }

    /// Extracts paths that were dragged or copied out of an archive.
    pub fn extract_chosen(
        &mut self,
        place: &Place,
        sources: &[PathBuf],
        to: PathBuf,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let chosen = sources.iter().filter_map(|path| inner(&place.file, path));
        let only = Some((place.inner.clone(), chosen.collect()));
        self.extract(vec![(place.file.clone(), only)], to, window, cx);
    }

    fn extract(
        &mut self,
        parts: Vec<Part>,
        to: PathBuf,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let title = match &parts[..] {
            [(file, None)] => format!("Extracting {}", name_of(file)),
            [(file, Some(_))] => format!("Extracting from {}", name_of(file)),
            many => format!("Extracting {}", items_text(many.len())),
        };
        let archives = self.archives.clone();
        let (work, target) = (parts.clone(), to.clone());
        self.run_task(
            title,
            None,
            window,
            cx,
            move |control| {
                let mut all = Extraction::default();
                for (index, (file, only)) in work.iter().enumerate() {
                    let password = archives.password(file);
                    let only = only.as_ref().map(|(from, only)| (from.as_str(), &only[..]));
                    match apilage_archive::extract(
                        file,
                        password.as_deref(),
                        only,
                        &target,
                        control,
                    ) {
                        Ok(done) => {
                            all.results.extend(done.results);
                            all.files += done.files;
                            all.problems.extend(done.problems);
                        }
                        Err(error) => return (all, Some((index, error))),
                    }
                }
                (all, None)
            },
            move |this, (done, failed), window, cx| {
                this.refresh(std::slice::from_ref(&to), cx);
                if let Some((index, error)) = failed {
                    let file = parts[index].0.clone();
                    // The ones before are finished, so only the rest is tried again.
                    let rest = parts[index..].to_vec();
                    this.explain(&file, error, window, cx, move |this, window, cx| {
                        this.extract(rest.clone(), to.clone(), window, cx);
                    });
                    return;
                }
                if this.tab().path == to {
                    let name = done.results.first().and_then(|path| path.file_name());
                    this.tab_mut().reselect = name.map(OsString::from);
                }
                let into = done.results.first().map(|path| name_of(path));
                let files = files_text(done.files);
                let mut text = match into {
                    Some(into) => format!("Extracted {files} to \"{into}\"."),
                    None => "Nothing was extracted.".to_owned(),
                };
                add_problems(&mut text, &done.problems);
                this.message = Some(text.into());
            },
        );
    }

    /// Asks for the password if that is what is missing, and shows any other error.
    fn explain(
        &mut self,
        file: &Path,
        error: Error,
        window: &mut Window,
        cx: &mut Context<Self>,
        again: impl Fn(&mut Self, &mut Window, &mut Context<Self>) + 'static,
    ) {
        match error {
            error if error.is_about_password() => {
                self.ask_password(file, &error, window, cx, again);
            }
            Error::Cancelled => self.message = Some("Stopped. Nothing was changed.".into()),
            error => self.message = Some(format!("{}: {error}.", name_of(file)).into()),
        }
    }

    pub fn ask_password(
        &mut self,
        file: &Path,
        why: &Error,
        window: &mut Window,
        cx: &mut Context<Self>,
        again: impl Fn(&mut Self, &mut Window, &mut Context<Self>) + 'static,
    ) {
        let owned = file.to_owned();
        let again = Rc::new(again);
        self.ask(
            format!("Password for {}", name_of(file)),
            vec![format!("{why}.")],
            vec![Ask::Secret("Password")],
            "Open",
            window,
            cx,
            move |this, answers, window, cx| {
                let password = answers.text(0).to_owned();
                if password.is_empty() {
                    return Err("Type the password".into());
                }
                lock(&this.archives.passwords).insert(owned.clone(), password);
                again(this, window, cx);
                Ok(())
            },
        );
    }

    pub fn test_archives(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let mut files: Vec<PathBuf> = self.parts().into_iter().map(|(file, _)| file).collect();
        let Some(file) = files.pop() else {
            self.message = Some("Select an archive first.".into());
            return;
        };
        self.test_archive(file, window, cx);
    }

    fn test_archive(&mut self, file: PathBuf, window: &mut Window, cx: &mut Context<Self>) {
        let password = self.archives.password(&file);
        let archive = file.clone();
        self.run_task(
            format!("Testing {}", name_of(&file)),
            None,
            window,
            cx,
            move |control| apilage_archive::test(&archive, password.as_deref(), control),
            move |this, result, window, cx| match result {
                Ok(tested) if tested.problems.is_empty() => {
                    let text = format!("{} is good: {}.", name_of(&file), files_text(tested.files));
                    this.message = Some(text.into());
                }
                Ok(tested) => {
                    let mut text = format!("{} is damaged.", name_of(&file));
                    add_problems(&mut text, &tested.problems);
                    this.message = Some(text.into());
                }
                Err(error) => {
                    let again = file.clone();
                    this.explain(&file, error, window, cx, move |this, window, cx| {
                        this.test_archive(again.clone(), window, cx);
                    });
                }
            },
        );
    }

    /// The name for an archive of these items, without its ending.
    fn archive_name(&self, sources: &[PathBuf]) -> String {
        match sources {
            [] => String::new(),
            // The dot in the name of a folder does not start an ending.
            [one] if self.tab().marked_entries().all(Entry::is_dir) => name_of(one),
            [one] => one
                .file_stem()
                .unwrap_or_default()
                .to_string_lossy()
                .into_owned(),
            [first, ..] => match name_of(&self.tab().path) {
                drive if drive.contains([':', '\\']) => name_of(first),
                name => name,
            },
        }
    }

    /// Without questions. A file with the same name stays, and the new one gets a number.
    pub fn compress_now(&mut self, format: &str, window: &mut Window, cx: &mut Context<Self>) {
        let sources = self.targets();
        if sources.is_empty() {
            self.message = Some("Select something first.".into());
            return;
        }
        let name = format!("{}.{format}", self.archive_name(&sources));
        let folder = self.tab().path.clone();
        self.run_task(
            format!("Compressing to {name}"),
            None,
            window,
            cx,
            move |control| apilage_archive::create(&sources, &folder, &name, None, control),
            Self::archive_written,
        );
    }

    pub fn ask_to_compress(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let sources = self.targets();
        if sources.is_empty() {
            self.message = Some("Select something first.".into());
            return;
        }
        let folder = self.tab().path.clone();
        let name = self.archive_name(&sources);
        self.ask(
            format!("Compress {}", items_text(sources.len())),
            Vec::new(),
            vec![
                Ask::Text {
                    label: "Name",
                    start: name,
                },
                Ask::Choice {
                    label: "Format",
                    options: NEW_FORMATS
                        .iter()
                        .map(|(name, _)| (*name).to_owned())
                        .collect(),
                    start: 0,
                },
                Ask::Secret("Password (only ZIP and 7z, may stay empty)"),
                Ask::Secret("Password again"),
            ],
            "Compress",
            window,
            cx,
            move |this, answers, window, cx| {
                let format = NEW_FORMATS[answers.choice(1).min(NEW_FORMATS.len() - 1)].1;
                let name = format!("{}.{format}", answers.text(0).trim());
                apilage_ops::items::check_name(name.as_ref()).map_err(|error| error.to_string())?;
                let password = Some(answers.text(2).to_owned()).filter(|text| !text.is_empty());
                if answers.text(2) != answers.text(3) {
                    return Err("The passwords are not the same".into());
                }
                if password.is_some() && format.starts_with("tar") {
                    return Err("tar files cannot have a password. Choose ZIP or 7z.".into());
                }
                let (sources, to) = (sources.clone(), folder.clone());
                this.run_task(
                    format!("Compressing to {name}"),
                    None,
                    window,
                    cx,
                    move |control| {
                        apilage_archive::create(&sources, &to, &name, password.as_deref(), control)
                    },
                    Self::archive_written,
                );
                Ok(())
            },
        );
    }

    fn archive_written(
        &mut self,
        result: Result<apilage_archive::New, Error>,
        _: &mut Window,
        cx: &mut Context<Self>,
    ) {
        match result {
            Ok(new) => {
                let mut text = format!(
                    "{}: {}, checked.",
                    name_of(&new.path),
                    files_text(new.files)
                );
                add_problems(&mut text, &new.problems);
                self.message = Some(text.into());
                if let Some(folder) = new.path.parent().map(Path::to_owned) {
                    if self.tab().path == folder {
                        self.tab_mut().reselect = new.path.file_name().map(OsString::from);
                    }
                    self.refresh(&[folder], cx);
                }
                self.refresh_archive(&new.path, cx);
            }
            Err(Error::Cancelled) => self.message = Some("Stopped. Nothing was changed.".into()),
            Err(error) => self.message = Some(format!("Not done: {error}.").into()),
        }
    }

    fn refresh_archive(&mut self, file: &Path, cx: &mut Context<Self>) {
        let shown = self.panes.iter().map(|pane| &pane.tabs[pane.active]);
        let ids: Vec<u64> = shown
            .filter(|tab| tab.archive.as_ref().is_some_and(|place| place.file == file))
            .map(|tab| tab.id)
            .collect();
        for id in ids {
            self.load(id, cx);
        }
    }

    /// The archive that a folder shown in one of the panes belongs to.
    pub fn archive_at(&self, folder: &Path) -> Option<Place> {
        let shown = self.panes.iter().map(|pane| &pane.tabs[pane.active]);
        shown
            .filter(|tab| tab.path == folder)
            .find_map(|tab| tab.archive.clone())
            .or_else(|| {
                // The files were dragged out of it, and another folder opened on the way.
                let from = self.dragged_from.as_ref()?;
                from.archive.clone().filter(|_| from.folder == folder)
            })
            .or_else(|| {
                // A closed archive in the list, on which something was dropped.
                Format::of(folder).map(|_| Place {
                    file: folder.to_owned(),
                    inner: String::new(),
                })
            })
    }

    /// Adds files to an archive, or removes entries from it, after asking.
    pub fn change_archive(
        &mut self,
        place: Place,
        add: Vec<PathBuf>,
        remove: Vec<String>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let name = name_of(&place.file);
        let (title, yes) = match remove.is_empty() {
            true => (format!("Add {} to {name}?", items_text(add.len())), "Add"),
            false => (
                format!("Remove {} from {name}?", items_text(remove.len())),
                "Remove",
            ),
        };
        let mut lines = vec!["The archive is written anew and checked before it changes.".into()];
        if !remove.is_empty() {
            lines.push("This cannot be undone.".into());
        }
        self.confirm(title, lines, yes, window, cx, move |this, window, cx| {
            this.write_archive(place, add, remove, window, cx);
        });
    }

    fn write_archive(
        &mut self,
        place: Place,
        add: Vec<PathBuf>,
        remove: Vec<String>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let password = self.archives.password(&place.file);
        let (work, adds, removes) = (place.clone(), add.clone(), remove.clone());
        self.run_task(
            format!("Changing {}", name_of(&place.file)),
            None,
            window,
            cx,
            move |control| {
                let password = password.as_deref();
                apilage_archive::change(&work.file, password, &adds, &work.inner, &removes, control)
            },
            move |this, result, window, cx| match result {
                Err(error) if error.is_about_password() => {
                    let file = place.file.clone();
                    this.explain(&file, error, window, cx, move |this, window, cx| {
                        this.write_archive(place.clone(), add.clone(), remove.clone(), window, cx);
                    });
                }
                result => this.archive_written(result, window, cx),
            },
        );
    }

    pub fn remove_from_archive(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(place) = self.tab().archive.clone() else {
            return;
        };
        let targets = self.targets();
        let remove = targets.iter().filter_map(|path| inner(&place.file, path));
        let remove: Vec<String> = remove.collect();
        if remove.is_empty() {
            self.message = Some("Select something first.".into());
            return;
        }
        self.change_archive(place, Vec::new(), remove, window, cx);
    }

    /// Extracts one file to a private folder and opens it from there. An archive in an archive
    /// is opened in this tab.
    pub fn open_from_archive(
        &mut self,
        path: PathBuf,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(place) = self.tab().archive.clone() else {
            return;
        };
        let Some(inner) = inner(&place.file, &path) else {
            return;
        };
        let to = new_opened(&self.data_folder);
        let password = self.archives.password(&place.file);
        let file = place.file.clone();
        self.run_task(
            format!("Opening {}", name_of(&path)),
            None,
            window,
            cx,
            move |control| {
                std::fs::create_dir_all(&to)?;
                let from = parent(&inner);
                let only = [inner];
                let only = Some((from.as_str(), &only[..]));
                let done =
                    apilage_archive::extract(&file, password.as_deref(), only, &to, control)?;
                match done.results.into_iter().next() {
                    Some(result) => {
                        protect(&result);
                        Ok(result)
                    }
                    None => Err(Error::Damaged(done.problems.join(", "))),
                }
            },
            move |this, result, window, cx| match result {
                Ok(result) if Format::of(&result).is_some() => this.navigate(result, window, cx),
                Ok(result) => {
                    this.message = Some("Opened a copy. Changes stay out of the archive.".into());
                    this.start("Cannot open the file", cx, move || launch::open(&result));
                }
                Err(error) => {
                    this.explain(&place.file, error, window, cx, move |this, window, cx| {
                        this.open_from_archive(path.clone(), window, cx);
                    });
                }
            },
        );
    }
}

/// A new folder for a file that is only opened, not kept.
pub fn new_opened(data_folder: &Path) -> PathBuf {
    data_folder.join(OPENED).join(format!(
        "{:x}",
        SystemTime::now()
            .duration_since(SystemTime::UNIX_EPOCH)
            .map_or(0, |time| time.as_nanos())
    ))
}

/// A hint for editors, because changes would not reach the original.
pub fn protect(copy: &Path) {
    if let Ok(data) = std::fs::metadata(copy) {
        let mut permissions = data.permissions();
        permissions.set_readonly(true);
        let _ = std::fs::set_permissions(copy, permissions);
    }
}

/// Removes files that were opened from archives long ago.
pub fn clean_opened(data_folder: &Path) {
    let Ok(folders) = std::fs::read_dir(data_folder.join(OPENED)) else {
        return;
    };
    for folder in folders.flatten() {
        let old = folder
            .metadata()
            .and_then(|data| data.modified())
            .is_ok_and(|time| time.elapsed().is_ok_and(|age| age > KEEP_OPENED));
        if old {
            let _ = std::fs::remove_dir_all(folder.path());
        }
    }
}

/// The path of an entry in its archive.
fn inner(archive: &Path, path: &Path) -> Option<String> {
    let rest = path.strip_prefix(archive).ok()?.to_str()?;
    Some(rest.replace('\\', "/"))
}

fn parent(inner: &str) -> String {
    inner
        .rsplit_once('/')
        .map_or("", |(parent, _)| parent)
        .to_owned()
}

pub fn files_text(count: u64) -> String {
    match count {
        1 => "1 file".to_owned(),
        count => format!("{count} files"),
    }
}

pub fn add_problems(text: &mut String, problems: &[String]) {
    if let Some(first) = problems.first() {
        *text += &format!(" Left out {}: {first}.", items_text(problems.len()));
    }
}
