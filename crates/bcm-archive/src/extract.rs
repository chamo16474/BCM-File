// Copyright (c) 2026 Buddhimal Chamod Madagedara. All rights reserved.

//! Extracts into a new temporary folder first, and moves the result to free names at the end.

use std::fs::{self, File, FileTimes, OpenOptions};
use std::io::Write;
use std::os::windows::fs::OpenOptionsExt;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU32, Ordering};
use std::time::SystemTime;

use bcm_ops::items::{ItemError, move_to_free_name};

use crate::names::inside;
use crate::read::{format, pour, visit};
use crate::{Control, Error, Item, Kind, Result, stem, win};

/// Space that always stays free, so that a small archive with huge contents cannot fill a drive.
const RESERVE: u64 = 64 * 1024 * 1024;

#[derive(Debug, Default)]
pub struct Extraction {
    /// The new files and folders in the destination.
    pub results: Vec<PathBuf>,
    pub files: u64,
    pub bytes: u64,
    /// Entries that were not extracted, each with the reason.
    pub problems: Vec<String>,
}

/// A folder or file that disappears again unless it is renamed. Its name marks it as unfinished.
pub(crate) struct Part(pub PathBuf);

impl Part {
    pub fn new(folder: &Path) -> Self {
        static NUMBER: AtomicU32 = AtomicU32::new(0);
        let time = SystemTime::now()
            .duration_since(SystemTime::UNIX_EPOCH)
            .map_or(0, |time| time.as_nanos() as u64);
        let number = NUMBER.fetch_add(1, Ordering::Relaxed);
        Self(folder.join(format!(
            ".bcm-x{time:x}{number:x}{:x}.part",
            std::process::id()
        )))
    }
}

impl Drop for Part {
    fn drop(&mut self) {
        // Nothing in here is a link, because links are never extracted.
        let _ = if self.0.is_dir() {
            fs::remove_dir_all(&self.0)
        } else {
            fs::remove_file(&self.0)
        };
    }
}

pub(crate) fn named(error: ItemError) -> Error {
    Error::Refused(error.to_string())
}

/// Extracts all entries, or only the paths in `only` with everything in them.
///
/// Several items at the top of the archive go into one new folder with the name of the archive,
/// so that they never mix with other files. `from` is the folder in the archive that chosen
/// paths are relative to.
pub fn extract(
    archive: &Path,
    password: Option<&str>,
    only: Option<(&str, &[String])>,
    destination: &Path,
    control: &Control,
) -> Result<Extraction> {
    let part = Part::new(destination);
    fs::create_dir(&part.0)?;
    let from = only.map_or("", |(from, _)| from);
    let wanted = |item: &Item| match only {
        Some((_, only)) => only.iter().any(|chosen| inside(&item.path, chosen)),
        None => true,
    };
    let mark = fs::read(stream(archive)).ok();
    let mut work = Work {
        root: &part.0,
        from,
        mark: mark.as_deref(),
        control,
        done: Extraction::default(),
        folders: Vec::new(),
        checked: 0,
    };
    let format = format(archive)?;
    visit(
        archive,
        format,
        password,
        control,
        &mut |item| wanted(item),
        &mut |item, data| work.add(item, data),
    )?;
    let Work {
        mut done, folders, ..
    } = work;
    // Last, because adding files changes the time of a folder.
    for (folder, time) in folders.iter().rev() {
        const BACKUP_SEMANTICS: u32 = 0x0200_0000;
        let opened = OpenOptions::new()
            .write(true)
            .custom_flags(BACKUP_SEMANTICS)
            .open(folder);
        let _ = opened.and_then(|f| f.set_times(FileTimes::new().set_modified(*time)));
    }

    let mut roots = fs::read_dir(&part.0)?.collect::<std::io::Result<Vec<_>>>()?;
    if roots.is_empty() {
        return Ok(done);
    }
    if only.is_none() && roots.len() > 1 {
        // An archive name can always be a folder name, except for a few device names.
        let name = std::ffi::OsString::from(stem(archive));
        done.results
            .push(move_to_free_name(&part.0, destination, &name).map_err(named)?);
        return Ok(done);
    }
    roots.sort_by_key(fs::DirEntry::file_name);
    for root in roots {
        done.results
            .push(move_to_free_name(&root.path(), destination, &root.file_name()).map_err(named)?);
    }
    Ok(done)
}

/// Where Windows notes that a file came from the internet.
fn stream(path: &Path) -> PathBuf {
    let mut name = path.as_os_str().to_owned();
    name.push(":Zone.Identifier");
    name.into()
}

struct Work<'a> {
    root: &'a Path,
    from: &'a str,
    mark: Option<&'a [u8]>,
    control: &'a Control,
    done: Extraction,
    folders: Vec<(PathBuf, SystemTime)>,
    /// Bytes written when the free space was last checked.
    checked: u64,
}

impl Work<'_> {
    fn add(&mut self, item: &Item, data: &mut dyn std::io::Read) -> Result<()> {
        let problem = match item.kind {
            Kind::Link => "links are not extracted, because they can lead anywhere",
            Kind::Unsafe => "its path leads outside the archive",
            Kind::Folder | Kind::File => match self.write(item, data) {
                Err(Error::Damaged(why)) => &*format!("damaged: {why}"),
                other => return other,
            },
        };
        self.done.problems.push(format!("{}: {problem}", item.path));
        Ok(())
    }

    fn write(&mut self, item: &Item, data: &mut dyn std::io::Read) -> Result<()> {
        let relative = item.path[self.from.len()..].trim_start_matches('/');
        let path = relative
            .split('/')
            .fold(self.root.to_owned(), |path, part| path.join(part));
        let clash = || Error::Damaged("another item has the same name".into());
        if item.kind == Kind::Folder {
            fs::create_dir_all(&path).map_err(|error| match error.kind() {
                std::io::ErrorKind::AlreadyExists => clash(),
                _ => Error::Io(error),
            })?;
            if let Some(time) = item.modified {
                self.folders.push((path, time));
            }
            return Ok(());
        }
        let too_large = |item: &Item| {
            win::free_space(self.root).is_some_and(|free| free < item.size.saturating_add(RESERVE))
        };
        if (item.size > RESERVE || self.done.bytes - self.checked > RESERVE) && too_large(item) {
            return Err(Error::NoSpace);
        }
        self.checked = self.done.bytes;
        if let Some(parent) = path.parent() {
            fs::create_dir_all(parent).map_err(|error| match error.kind() {
                std::io::ErrorKind::AlreadyExists | std::io::ErrorKind::NotADirectory => clash(),
                _ => Error::Io(error),
            })?;
        }
        let mut file = match OpenOptions::new().write(true).create_new(true).open(&path) {
            Ok(file) => file,
            Err(error) if error.kind() == std::io::ErrorKind::AlreadyExists => return Err(clash()),
            Err(error) => return Err(error.into()),
        };
        let bytes = match self.fill(&mut file, &path, item, data) {
            Ok(bytes) => bytes,
            Err(error) => {
                // A damaged file must not look like a good one.
                drop(file);
                fs::remove_file(&path)?;
                return Err(error);
            }
        };
        self.done.files += 1;
        self.done.bytes += bytes;
        Ok(())
    }

    fn fill(
        &self,
        file: &mut File,
        path: &Path,
        item: &Item,
        data: &mut dyn std::io::Read,
    ) -> Result<u64> {
        let bytes = pour(data, file, item, self.control).map_err(|error| match error {
            Error::Io(e) if e.kind() == std::io::ErrorKind::StorageFull => Error::NoSpace,
            error => error,
        })?;
        if let Some(mark) = self.mark {
            // Drives such as FAT32 have no streams, and then the archive had no mark either.
            let _ = File::create(stream(path)).and_then(|mut file| file.write_all(mark));
        }
        if let Some(time) = item.modified {
            let _ = file.set_times(FileTimes::new().set_modified(time));
        }
        Ok(bytes)
    }
}
