// Copyright (c) 2026 Buddhimal Chamod Madagedara. All rights reserved.

//! Turns a file or folder into one stream and back, without losing anything that matters:
//! names, contents, times, attributes and extra data streams. Encryption is not done here.
//!
//! The stream is a list of records, little-endian:
//! kind (1 byte), path length in UTF-16 units (4), path, attributes (4), created (8),
//! modified (8), data length (8), data. Extra streams follow the item that they belong to.
//! The last record has the kind 0 and the number of items before it (8).

use std::collections::HashSet;
use std::ffi::{OsStr, OsString};
use std::fs::{self, File, FileTimes, OpenOptions};
use std::io::{Read, Write};
use std::os::windows::ffi::{OsStrExt as _, OsStringExt as _};
use std::os::windows::fs::{FileTimesExt as _, OpenOptionsExt as _};
use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime};

use bcm_fs::path::verbatim;
use bcm_ops::win::{self, Identity, Item};
use windows::Win32::Storage::FileSystem::{
    FILE_ATTRIBUTE_NORMAL, FILE_ATTRIBUTE_OFFLINE, FILE_ATTRIBUTE_RECALL_ON_DATA_ACCESS,
    FILE_ATTRIBUTE_RECALL_ON_OPEN, FILE_FLAG_BACKUP_SEMANTICS, FILE_FLAG_OPEN_NO_RECALL,
    FILE_SHARE_READ,
};

use crate::{Control, Error, Result};

const END: u8 = 0;
const FOLDER: u8 = 1;
const FILE: u8 = 2;
const STREAM: u8 = 3;

/// Windows allows no longer paths.
const LONGEST_PATH: u32 = 32_767;
const BUFFER: usize = 256 * 1024;

/// What was packed, to remove exactly that later.
#[derive(Clone, Debug)]
pub struct Seen {
    pub path: PathBuf,
    pub folder: bool,
    pub identity: Identity,
}

pub(crate) fn long(path: &Path) -> Result<PathBuf> {
    let long = verbatim(path);
    let long = long.ok_or_else(|| Error::Refused(format!("{} is no full path", path.display())))?;
    Ok(PathBuf::from(OsString::from(&long)))
}

pub(crate) fn stream_path(path: &Path, stream: &OsStr) -> PathBuf {
    let mut whole = path.as_os_str().to_owned();
    whole.push(stream);
    whole.into()
}

/// Lists the source with everything in it, folders before their contents. Refuses anything that
/// could not be restored later.
pub fn collect(source: &Path) -> Result<Vec<Seen>> {
    let mut found = Vec::new();
    let mut open = vec![long(source)?];
    while let Some(path) = open.pop() {
        let item = Item::look(&path)?;
        let shown = || display(&path);
        if item.link {
            return Err(Error::Refused(format!(
                "{} is a link. Links cannot be locked",
                shown()
            )));
        }
        let online = FILE_ATTRIBUTE_OFFLINE.0
            | FILE_ATTRIBUTE_RECALL_ON_OPEN.0
            | FILE_ATTRIBUTE_RECALL_ON_DATA_ACCESS.0;
        if item.attributes & online != 0 {
            return Err(Error::Refused(format!(
                "{} is only online. Download it first",
                shown()
            )));
        }
        if item.is_dir() {
            let inside = fs::read_dir(&path)?.map(|entry| entry.map(|entry| entry.path()));
            let mut inside = inside.collect::<std::io::Result<Vec<_>>>()?;
            inside.sort_by(|a, b| b.cmp(a));
            open.append(&mut inside);
        }
        found.push(Seen {
            folder: item.is_dir(),
            identity: item.identity,
            path,
        });
    }
    Ok(found)
}

pub(crate) fn display(path: &Path) -> String {
    let text = path.to_string_lossy();
    text.strip_prefix(r"\\?\").unwrap_or(&text).to_owned()
}

/// Writes all items. Fails if one changes in the meantime, or cannot be read completely.
pub fn pack(items: &[Seen], to: &mut impl Write, control: &Control) -> Result<u64> {
    let root = items.first().and_then(|item| item.path.parent());
    let root = root.ok_or_else(|| Error::Refused("a whole drive cannot be locked".into()))?;
    let mut bytes = 0;
    for seen in items {
        if control.is_cancelled() {
            return Err(Error::Cancelled);
        }
        let changed = || Error::Refused(format!("{} was changed meanwhile", display(&seen.path)));
        let item = Item::look(&seen.path)?;
        if item.identity != seen.identity {
            return Err(changed());
        }
        let path = seen.path.strip_prefix(root).map_err(|_| changed())?;
        let kind = if seen.folder { FOLDER } else { FILE };
        let length = if seen.folder { 0 } else { seen.identity.size };
        let header = Header {
            kind,
            path: path.to_owned(),
            attributes: item.attributes & win::COPIED_ATTRIBUTES,
            created: item.created(),
            modified: seen.identity.modified,
            length,
        };
        header.write(to)?;
        if !seen.folder {
            bytes += pour(&seen.path, length, to, control)?;
        }
        for (name, length) in win::streams(&seen.path)? {
            let header = Header {
                kind: STREAM,
                path: stream_path(path, &name),
                length: u64::try_from(length).unwrap_or(0),
                attributes: 0,
                created: 0,
                modified: 0,
            };
            header.write(to)?;
            let from = stream_path(&seen.path, &name);
            bytes += pour(&from, header.length, to, control)?;
        }
        if Item::look(&seen.path)?.identity != seen.identity {
            return Err(changed());
        }
    }
    to.write_all(&[END])?;
    to.write_all(&(items.len() as u64).to_le_bytes())?;
    Ok(bytes)
}

fn pour(path: &Path, length: u64, to: &mut impl Write, control: &Control) -> Result<u64> {
    let problem = |error| Error::Refused(format!("{} cannot be read: {error}", display(path)));
    let mut file = OpenOptions::new()
        .read(true)
        // Nobody may write to it while it is read.
        .share_mode(FILE_SHARE_READ.0)
        .custom_flags(FILE_FLAG_OPEN_NO_RECALL.0 | FILE_FLAG_BACKUP_SEMANTICS.0)
        .open(path)
        .map_err(problem)?;
    let mut buffer = vec![0; BUFFER];
    let mut done = 0;
    loop {
        let read = file.read(&mut buffer).map_err(problem)?;
        done += read as u64;
        if done > length || (read == 0 && done < length) {
            return Err(Error::Refused(format!(
                "{} was changed meanwhile",
                display(path)
            )));
        }
        if read == 0 {
            return Ok(done);
        }
        to.write_all(&buffer[..read])?;
        if !control.advance(read as u64) {
            return Err(Error::Cancelled);
        }
    }
}

struct Header {
    kind: u8,
    path: PathBuf,
    attributes: u32,
    created: i64,
    modified: i64,
    length: u64,
}

impl Header {
    fn write(&self, to: &mut impl Write) -> Result<()> {
        let units: Vec<u16> = self.path.as_os_str().encode_wide().collect();
        let mut out = vec![self.kind];
        out.extend((units.len() as u32).to_le_bytes());
        out.extend(units.iter().flat_map(|unit| unit.to_le_bytes()));
        out.extend(self.attributes.to_le_bytes());
        out.extend(self.created.to_le_bytes());
        out.extend(self.modified.to_le_bytes());
        out.extend(self.length.to_le_bytes());
        Ok(to.write_all(&out)?)
    }

    /// Returns the number of items at the end.
    fn read(from: &mut impl Read) -> Result<std::result::Result<Self, u64>> {
        let [kind] = array(from)?;
        if kind == END {
            return Ok(Err(u64::from_le_bytes(array(from)?)));
        }
        let length = u32::from_le_bytes(array(from)?);
        if kind > STREAM || length > LONGEST_PATH {
            return Err(Error::Damaged("unknown record".into()));
        }
        let mut path = vec![0; length as usize * 2];
        from.read_exact(&mut path).map_err(damaged)?;
        let units: Vec<u16> = path
            .as_chunks::<2>()
            .0
            .iter()
            .map(|unit| u16::from_le_bytes(*unit))
            .collect();
        Ok(Ok(Self {
            kind,
            path: OsString::from_wide(&units).into(),
            attributes: u32::from_le_bytes(array(from)?),
            created: i64::from_le_bytes(array(from)?),
            modified: i64::from_le_bytes(array(from)?),
            length: u64::from_le_bytes(array(from)?),
        }))
    }
}

fn array<const N: usize>(from: &mut impl Read) -> Result<[u8; N]> {
    let mut out = [0; N];
    from.read_exact(&mut out).map_err(damaged)?;
    Ok(out)
}

/// `age` reports changed and missing data as errors of reading.
pub(crate) fn damaged(error: std::io::Error) -> Error {
    match error.raw_os_error() {
        Some(_) => Error::Io(error),
        None => Error::Damaged(error.to_string()),
    }
}

/// A path is taken only if it is exactly what `pack` writes: names below a folder that came
/// before. Nothing can lead outside, whoever made the file.
fn is_safe(path: &Path, stream: bool, folders: &HashSet<PathBuf>) -> bool {
    let units: Vec<u16> = path.as_os_str().encode_wide().collect();
    let mut names: Vec<&[u16]> = units.split(|unit| *unit == u16::from(b'\\')).collect();
    let mut stream_ok = true;
    if stream && let Some(last) = names.last_mut() {
        let colon = u16::from(b':');
        let at = last.iter().position(|unit| *unit == colon);
        let (item, stream) = last.split_at(at.unwrap_or(last.len()));
        *last = item;
        // ":name:$DATA"
        let parts: Vec<&[u16]> = stream.split(|unit| *unit == colon).collect();
        let data: Vec<u16> = "$DATA".encode_utf16().collect();
        stream_ok = parts.len() == 3
            && !parts[1].is_empty()
            && parts[1]
                .iter()
                .all(|unit| is_name_unit(*unit) || *unit < 32)
            && parts[1].iter().all(|unit| *unit != 0)
            && parts[2] == data;
    }
    let dot = u16::from(b'.');
    let good = names.iter().all(|name| {
        !name.is_empty()
            && **name != [dot]
            && **name != [dot, dot]
            && name.iter().all(|u| is_name_unit(*u))
    });
    let parent = path.parent().unwrap_or(Path::new(""));
    let known = stream || parent.as_os_str().is_empty() || folders.contains(parent);
    good && stream_ok && known
}

fn is_name_unit(unit: u16) -> bool {
    unit >= 32 && !"\\/:*?\"<>|".encode_utf16().any(|bad| bad == unit)
}

/// The path of the item that an extra stream belongs to.
fn owner(header: &Header) -> PathBuf {
    if header.kind != STREAM {
        return header.path.clone();
    }
    let units: Vec<u16> = header.path.as_os_str().encode_wide().collect();
    let colon = units.iter().position(|unit| *unit == u16::from(b':'));
    OsString::from_wide(&units[..colon.unwrap_or(units.len())]).into()
}

/// One item of a locked file.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Inside {
    pub path: PathBuf,
    pub folder: bool,
    pub size: u64,
    pub modified: Option<SystemTime>,
}

/// Lists all items. Nothing is written, and everything is checked.
pub fn list(from: &mut impl Read, control: &Control) -> Result<Vec<Inside>> {
    let mut items = Vec::new();
    visit(from, control, |header, _| {
        if header.kind != STREAM {
            items.push(Inside {
                path: header.path.clone(),
                folder: header.kind == FOLDER,
                size: header.length,
                modified: system_time(header.modified),
            });
        }
        Ok(true)
    })?;
    Ok(items)
}

/// The start of one file, in memory only.
pub fn read(from: &mut impl Read, item: &Path, most: u64, control: &Control) -> Result<Vec<u8>> {
    let mut found = None;
    visit(from, control, |header, data| {
        if header.kind != FILE || header.path != item {
            return Ok(true);
        }
        let mut bytes = Vec::new();
        data.take(most).read_to_end(&mut bytes).map_err(damaged)?;
        if bytes.len() as u64 != header.length.min(most) {
            return Err(Error::Damaged("it ends too early".into()));
        }
        found = Some(bytes);
        Ok(false)
    })?;
    found.ok_or_else(|| Error::Refused("this file is not in it".into()))
}

/// Goes through all items without writing. `each` may read the data, and says whether to go on.
fn visit<R: Read>(
    from: &mut R,
    control: &Control,
    mut each: impl FnMut(&Header, &mut dyn Read) -> Result<bool>,
) -> Result<()> {
    let mut items = 0;
    let mut folders = HashSet::new();
    loop {
        let header = match Header::read(from)? {
            Ok(header) => header,
            Err(count) if count == items => break,
            Err(_) => return Err(Error::Damaged("items are missing".into())),
        };
        allowed(&header, items, &folders)?;
        items += u64::from(header.kind != STREAM);
        if header.kind == FOLDER {
            folders.insert(header.path.clone());
        }
        let mut data = from.by_ref().take(header.length);
        if !each(&header, &mut data)? {
            return Ok(());
        }
        let left = data.limit();
        copy(from, left, &mut std::io::sink(), control)?;
    }
    end(from)
}

/// There is one item at the top. Everything else is below it.
fn allowed(header: &Header, items: u64, folders: &HashSet<PathBuf>) -> Result<()> {
    let stream = header.kind == STREAM;
    let top = header.path.components().count() == 1;
    let good = is_safe(&header.path, stream, folders)
        && match stream {
            true => items > 0,
            false => top == (items == 0),
        };
    match good {
        true => Ok(()),
        false => Err(Error::Damaged("a path in it is not allowed".into())),
    }
}

/// Reads everything without writing, to check that it is complete.
pub fn check(from: &mut impl Read, control: &Control) -> Result<u64> {
    let mut items = 0;
    loop {
        let header = match Header::read(from)? {
            Ok(header) => header,
            Err(count) if count == items => break,
            Err(_) => return Err(Error::Damaged("items are missing".into())),
        };
        items += u64::from(header.kind != STREAM);
        copy(from, header.length, &mut std::io::sink(), control)?;
    }
    end(from)?;
    Ok(items)
}

fn end(from: &mut impl Read) -> Result<()> {
    match from.read(&mut [0]).map_err(damaged)? {
        0 => Ok(()),
        _ => Err(Error::Damaged("there is data after the end".into())),
    }
}

fn copy(from: &mut impl Read, length: u64, to: &mut impl Write, control: &Control) -> Result<()> {
    let mut buffer = vec![0; BUFFER.min(length as usize)];
    let mut left = length;
    while left > 0 {
        let most = buffer
            .len()
            .min(usize::try_from(left).unwrap_or(usize::MAX));
        let read = from.read(&mut buffer[..most]).map_err(damaged)?;
        if read == 0 {
            return Err(Error::Damaged("it ends too early".into()));
        }
        to.write_all(&buffer[..read])?;
        left -= read as u64;
        if !control.advance(read as u64) {
            return Err(Error::Cancelled);
        }
    }
    Ok(())
}

/// Items and bytes, and what could not be restored exactly.
#[derive(Debug, Default)]
pub struct Unpacked {
    pub name: OsString,
    pub files: u64,
    pub bytes: u64,
    pub problems: Vec<String>,
}

/// Writes all items into an empty folder, or only one item with everything in it.
pub fn unpack(
    from: &mut impl Read,
    only: Option<&Path>,
    folder: &Path,
    control: &Control,
) -> Result<Unpacked> {
    let folder = long(folder)?;
    let above = only.and_then(Path::parent).unwrap_or(Path::new(""));
    let place =
        |header: &Header| folder.join(header.path.strip_prefix(above).unwrap_or(&header.path));
    let mut done = Unpacked::default();
    let mut items = 0;
    let mut folders = HashSet::new();
    // Set at the end, because writing below a folder changes its time, and a read-only file
    // takes no more streams.
    let mut finish: Vec<Header> = Vec::new();
    loop {
        let header = match Header::read(from)? {
            Ok(header) => header,
            Err(count) if count == items => break,
            Err(_) => return Err(Error::Damaged("items are missing".into())),
        };
        let stream = header.kind == STREAM;
        allowed(&header, items, &folders)?;
        items += u64::from(!stream);
        if header.kind == FOLDER {
            folders.insert(header.path.clone());
        }
        let owner = owner(&header);
        if only.is_some_and(|only| !owner.starts_with(only)) {
            copy(from, header.length, &mut std::io::sink(), control)?;
            continue;
        }
        let path = place(&header);
        done.bytes += header.length;
        match header.kind {
            FOLDER => fs::create_dir(&path)?,
            FILE => {
                let mut file = File::create_new(&path)?;
                copy(from, header.length, &mut file, control)?;
                file.sync_data()?;
                done.files += 1;
            }
            _ => {
                match File::create_new(&path) {
                    Ok(mut file) => copy(from, header.length, &mut file, control)?,
                    Err(error) => {
                        // FAT drives have no streams. The content itself is safe.
                        let shown = header.path.display();
                        done.problems
                            .push(format!("{shown}: extra data not restored: {error}"));
                        copy(from, header.length, &mut std::io::sink(), control)?;
                    }
                }
                continue;
            }
        }
        if done.name.is_empty() {
            done.name = header.path.file_name().unwrap_or_default().to_owned();
        }
        finish.push(header);
    }
    end(from)?;
    if finish.is_empty() {
        return Err(Error::Refused("this item is not in it".into()));
    }
    for header in finish.iter().rev() {
        let path = place(header);
        if let Err(error) = restore(&path, header) {
            let shown = header.path.display();
            done.problems.push(format!(
                "{shown}: times or attributes not restored: {error}"
            ));
        }
    }
    Ok(done)
}

fn restore(path: &Path, header: &Header) -> Result<()> {
    let file = OpenOptions::new()
        .write(true)
        .custom_flags(FILE_FLAG_BACKUP_SEMANTICS.0)
        .open(path)?;
    let mut times = FileTimes::new();
    if let Some(time) = system_time(header.created) {
        times = times.set_created(time);
    }
    if let Some(time) = system_time(header.modified) {
        times = times.set_modified(time);
    }
    file.set_times(times)?;
    drop(file);
    let attributes = match header.attributes & win::COPIED_ATTRIBUTES {
        0 => FILE_ATTRIBUTE_NORMAL.0,
        some => some,
    };
    win::set_attributes(path, attributes)?;
    Ok(())
}

/// From the time that Windows uses, in tenths of microseconds since 1601.
fn system_time(ticks: i64) -> Option<SystemTime> {
    let since = |ticks: u64| Duration::new(ticks / 10_000_000, (ticks % 10_000_000) as u32 * 100);
    let epoch = SystemTime::UNIX_EPOCH.checked_sub(Duration::from_secs(11_644_473_600))?;
    epoch.checked_add(since(u64::try_from(ticks).ok().filter(|ticks| *ticks > 0)?))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn hostile_paths_are_refused() {
        let folders: HashSet<PathBuf> = ["top".into(), r"top\in".into()].into();
        let safe = |path: &str| is_safe(Path::new(path), false, &folders);
        for good in [
            "top",
            r"top\a.txt",
            r"top\in\ශ්‍රී ",
            r"top\con",
            r"top\in\dot.",
        ] {
            assert!(safe(good), "{good}");
        }
        for bad in [
            "",
            "..",
            r"top\..",
            r"top\..\x",
            r"\top",
            r"C:\x",
            "C:x",
            "top/../x",
            r"top\\x",
            r"other\x",
            r"\\server\share",
            "top\\a\0b",
            r"top\a:b",
        ] {
            assert!(!safe(bad), "{bad}");
        }
        let stream = |path: &str| is_safe(Path::new(path), true, &folders);
        assert!(stream("top:Zone.Identifier:$DATA"));
        for bad in [
            "top",
            "top:x",
            r"top:a\b:$DATA",
            "top::$DATA",
            "top:x:$INDEX_ALLOCATION",
        ] {
            assert!(!stream(bad), "{bad}");
        }
    }
}
