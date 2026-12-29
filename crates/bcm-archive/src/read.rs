// Copyright (c) 2026 Buddhimal Chamod Madagedara. All rights reserved.

//! Walks through the entries of an archive of any format.

use std::collections::HashMap;
use std::fs::File;
use std::io::{self, BufReader, Read};
use std::path::Path;
use std::time::{Duration, SystemTime};

use flate2::read::MultiGzDecoder;
use sevenz_rust2::{ArchiveEntry, ArchiveReader, EntryDecision, Password};
use zip::ZipArchive;
use zip::read::ZipReadOptions;
use zip::result::ZipError;

use crate::names::clean;
use crate::{Control, Error, Format, Item, Kind, Result, host, win};

/// Chooses entries. The contents of the others are not read where the format allows that.
pub(crate) type Want<'a> = &'a mut dyn FnMut(&Item) -> bool;
/// Gets each chosen entry with its contents.
pub(crate) type Each<'a> = &'a mut dyn FnMut(&Item, &mut dyn Read) -> Result<()>;

/// Every entry, in the order of the archive.
pub fn list(path: &Path, password: Option<&str>, control: &Control) -> Result<Vec<Item>> {
    let mut items = Vec::new();
    let format = format(path)?;
    if format == Format::SevenZip {
        // The directory of a 7z file is complete, so nothing has to be decompressed.
        let reader = open_7z(path, password)?;
        items.extend(reader.archive().files.iter().map(item_7z));
        return Ok(items);
    }
    let mut want = |item: &Item| {
        items.push(item.clone());
        false
    };
    if format == Format::Windows {
        host::visit(path, password, control, &mut want, None)?;
        return Ok(items);
    }
    visit(path, format, password, control, &mut want, &mut |_, _| {
        Ok(())
    })?;
    Ok(items)
}

#[derive(Debug, Default, PartialEq, Eq)]
pub struct Tested {
    pub files: u64,
    pub bytes: u64,
    /// Damaged entries, each with the reason.
    pub problems: Vec<String>,
}

/// Decompresses everything without writing it, so that every checksum is compared.
pub fn test(path: &Path, password: Option<&str>, control: &Control) -> Result<Tested> {
    test_as(path, format(path)?, password, control)
}

/// For an archive whose name does not tell its format yet.
pub(crate) fn test_as(
    path: &Path,
    format: Format,
    password: Option<&str>,
    control: &Control,
) -> Result<Tested> {
    let mut tested = Tested::default();
    let mut each = |item: &Item, data: &mut dyn Read| {
        match pour(data, &mut io::sink(), item, control) {
            Ok(bytes) => {
                tested.files += 1;
                tested.bytes += bytes;
            }
            Err(Error::Damaged(why)) => tested.problems.push(format!("{}: {why}", item.path)),
            Err(error) => return Err(error),
        }
        Ok(())
    };
    visit(
        path,
        format,
        password,
        control,
        &mut |item| item.kind == Kind::File,
        &mut each,
    )?;
    Ok(tested)
}

/// Copies the contents of one entry, and refuses more than the archive promised.
pub(crate) fn pour(
    data: &mut dyn Read,
    to: &mut dyn io::Write,
    item: &Item,
    control: &Control,
) -> Result<u64> {
    let mut buffer = vec![0; 256 * 1024];
    let mut total = 0;
    loop {
        let read = match data.read(&mut buffer) {
            Ok(0) => break,
            Ok(read) => read,
            Err(error) if error.kind() == io::ErrorKind::Interrupted => continue,
            Err(_) if control.is_cancelled() => return Err(Error::Cancelled),
            Err(error) => return Err(unreadable(&error, item.encrypted)),
        };
        total += read as u64;
        if total > item.size {
            return Err(Error::Damaged("it is larger than the archive says".into()));
        }
        to.write_all(&buffer[..read])?;
        if !control.advance(read as u64) {
            return Err(Error::Cancelled);
        }
    }
    if total < item.size {
        return Err(Error::Damaged("it is incomplete".into()));
    }
    Ok(total)
}

fn unreadable(error: &io::Error, encrypted: bool) -> Error {
    if let Some(about) = host::about_password(error) {
        return about;
    }
    // With old ZIP encryption a wrong password may show only here.
    let hint = if encrypted {
        ", or the password is wrong"
    } else {
        ""
    };
    Error::Damaged(format!("{error}{hint}"))
}

pub(crate) fn format(path: &Path) -> Result<Format> {
    Format::of(path).ok_or_else(|| Error::Refused("This is not a known archive format".into()))
}

pub(crate) fn visit(
    path: &Path,
    format: Format,
    password: Option<&str>,
    control: &Control,
    want: Want,
    each: Each,
) -> Result<()> {
    let open = || File::open(path).map(BufReader::new);
    match format {
        Format::Zip => visit_zip(path, password, control, want, each),
        Format::SevenZip => visit_7z(path, password, control, want, each),
        Format::Tar => visit_tar(open()?, control, want, each),
        Format::TarGz => visit_tar(MultiGzDecoder::new(open()?), control, want, each),
        Format::Windows => host::visit(path, password, control, want, Some(each)),
    }
}

pub(crate) fn from_zip(error: ZipError) -> Error {
    match error {
        ZipError::Io(error) => Error::Io(error),
        ZipError::InvalidPassword => Error::WrongPassword,
        ZipError::UnsupportedArchive(ZipError::PASSWORD_REQUIRED) => Error::PasswordNeeded,
        ZipError::UnsupportedArchive(why) => Error::Refused(format!("Not supported: {why}")),
        ZipError::CompressionMethodNotSupported(id) => {
            Error::Refused(format!("Compression method {id} is not supported"))
        }
        error => Error::Damaged(error.to_string()),
    }
}

fn visit_zip(
    path: &Path,
    password: Option<&str>,
    control: &Control,
    want: Want,
    each: Each,
) -> Result<()> {
    let mut archive = ZipArchive::new(BufReader::new(File::open(path)?)).map_err(from_zip)?;
    for index in 0..archive.len() {
        if control.is_cancelled() {
            return Err(Error::Cancelled);
        }
        let entry = archive.by_index_data(index).map_err(from_zip)?;
        let name = match entry.name() {
            Ok(name) => name.into_owned(),
            Err(_) => String::from_utf8_lossy(entry.name_raw()).into_owned(),
        };
        let kind = if entry.is_dir() {
            Kind::Folder
        } else if entry.is_symlink() {
            Kind::Link
        } else {
            Kind::File
        };
        let modified = entry.last_modified();
        let item = Item {
            modified: modified.and_then(|t| win::from_dos(t.datepart(), t.timepart())),
            ..item(&name, kind, entry.size(), entry.encrypted())
        };
        let method = entry.compression();
        if !want(&item) {
            continue;
        }
        if kind != Kind::File {
            each(&item, &mut io::empty())?;
            continue;
        }
        let options = match (item.encrypted, password) {
            (true, None) => return Err(Error::PasswordNeeded),
            (true, Some(password)) => ZipReadOptions::new().password(Some(password.as_bytes())),
            _ => ZipReadOptions::new(),
        };
        match archive.by_index_with_options(index, options) {
            Ok(mut data) => each(&item, &mut data)?,
            Err(ZipError::CompressionMethodNotSupported(_)) => {
                let text = format!("its compression ({method}) is not supported");
                each(&item, &mut Broken(text))?;
            }
            Err(ZipError::InvalidArchive(why)) => each(&item, &mut Broken(why.into_owned()))?,
            Err(error) => return Err(from_zip(error)),
        }
    }
    Ok(())
}

/// An entry that cannot be read. The others still can.
struct Broken(String);

impl Read for Broken {
    fn read(&mut self, _: &mut [u8]) -> io::Result<usize> {
        Err(io::Error::other(self.0.clone()))
    }
}

pub(crate) fn item(name: &str, kind: Kind, size: u64, encrypted: bool) -> Item {
    let (path, kind) = match clean(name) {
        Some(path) => (path, kind),
        None => (name.to_owned(), Kind::Unsafe),
    };
    Item {
        path,
        kind,
        size,
        modified: None,
        encrypted,
    }
}

pub(crate) fn from_7z(error: sevenz_rust2::Error, password: bool) -> Error {
    use sevenz_rust2::Error as E;
    match error {
        E::PasswordRequired => Error::PasswordNeeded,
        E::MaybeBadPassword(_) if password => Error::WrongPassword,
        E::MaybeBadPassword(_) => Error::PasswordNeeded,
        // Without the right password the directory of the archive is noise.
        E::ChecksumVerificationFailed | E::NextHeaderCrcMismatch if password => {
            Error::WrongPassword
        }
        E::FileOpen(error, _) => Error::Io(error),
        E::Io(error, _) => match error.kind() {
            io::ErrorKind::InvalidData | io::ErrorKind::UnexpectedEof | io::ErrorKind::Other => {
                Error::Damaged(error.to_string())
            }
            _ => Error::Io(error),
        },
        E::UnsupportedCompressionMethod(name) => {
            Error::Refused(format!("Compression method {name} is not supported"))
        }
        E::MaxMemLimited { .. } => Error::Refused("It needs too much memory".into()),
        error => Error::Damaged(error.to_string()),
    }
}

fn open_7z(path: &Path, password: Option<&str>) -> Result<ArchiveReader<File>> {
    let secret = password.map_or_else(Password::empty, Password::from);
    ArchiveReader::new(File::open(path)?, secret).map_err(|e| from_7z(e, password.is_some()))
}

fn item_7z(entry: &ArchiveEntry) -> Item {
    const REPARSE_POINT: u32 = 0x400;
    // 7-Zip stores the Unix file type in the upper half.
    const UNIX_EXTENSION: u32 = 0x8000;
    let attributes = entry.windows_attributes;
    let unix_link = attributes & UNIX_EXTENSION != 0 && (attributes >> 16) & 0o170_000 == 0o120_000;
    let kind = if entry.has_windows_attributes && (attributes & REPARSE_POINT != 0 || unix_link) {
        Kind::Link
    } else if entry.is_directory {
        Kind::Folder
    } else if entry.is_anti_item {
        Kind::Unsafe
    } else {
        Kind::File
    };
    Item {
        modified: entry
            .has_last_modified_date
            .then(|| entry.last_modified_date.into()),
        ..item(&entry.name, kind, entry.size, false)
    }
}

fn visit_7z(
    path: &Path,
    password: Option<&str>,
    control: &Control,
    want: Want,
    each: Each,
) -> Result<()> {
    let mut reader = open_7z(path, password)?;
    // Files can be packed together, so chosen ones may need those in front of them.
    let wanted: Vec<bool> = {
        let files = &reader.archive().files;
        files.iter().map(|entry| want(&item_7z(entry))).collect()
    };
    if !wanted.contains(&true) {
        return Ok(());
    }
    // By name and count, because a broken archive can hold the same name twice.
    let mut chosen: HashMap<String, usize> = HashMap::new();
    for (entry, _) in reader.archive().files.iter().zip(&wanted).filter(|w| *w.1) {
        *chosen.entry(entry.name.clone()).or_default() += 1;
    }
    let mut failed = None;
    let walked = reader.for_each_entries_with_decision(|entry, data| {
        if control.is_cancelled() {
            failed = Some(Error::Cancelled);
            return Ok(EntryDecision::Stop);
        }
        if let Some(left) = chosen.get_mut(&entry.name) {
            *left -= 1;
            if *left == 0 {
                chosen.remove(&entry.name);
            }
            if let Err(error) = each(&item_7z(entry), data) {
                failed = Some(error);
                return Ok(EntryDecision::Stop);
            }
        }
        Ok(if chosen.is_empty() {
            EntryDecision::Stop
        } else {
            EntryDecision::Continue
        })
    });
    match failed {
        Some(error) => Err(error),
        None => walked.map_err(|error| from_7z(error, password.is_some())),
    }
}

/// Ends reading when the user cancels, also while a large entry is being skipped.
struct Watched<'a, R>(R, &'a Control);

impl<R: Read> Read for Watched<'_, R> {
    fn read(&mut self, buffer: &mut [u8]) -> io::Result<usize> {
        if self.1.is_cancelled() {
            return Err(io::Error::other("cancelled"));
        }
        self.0.read(buffer)
    }
}

fn visit_tar(source: impl Read, control: &Control, want: Want, each: Each) -> Result<()> {
    let broken = |error: io::Error| {
        if control.is_cancelled() {
            Error::Cancelled
        } else {
            Error::Damaged(error.to_string())
        }
    };
    let mut archive = tar::Archive::new(Watched(source, control));
    for entry in archive.entries().map_err(broken)? {
        let mut entry = entry.map_err(broken)?;
        let kind = match entry.header().entry_type() {
            kind if kind.is_dir() => Kind::Folder,
            kind if kind.is_file() || kind.is_contiguous() || kind.is_gnu_sparse() => Kind::File,
            kind if kind.is_symlink() || kind.is_hard_link() => Kind::Link,
            kind if kind.is_pax_global_extensions() => continue,
            _ => Kind::Unsafe,
        };
        let raw = entry.path_bytes();
        // `./` stands for the archive itself.
        if kind == Kind::Folder && raw.iter().all(|byte| b"./".contains(byte)) {
            continue;
        }
        let modified = entry.header().mtime().ok();
        let item = Item {
            modified: modified
                .and_then(|time| SystemTime::UNIX_EPOCH.checked_add(Duration::from_secs(time))),
            ..item(&String::from_utf8_lossy(&raw), kind, entry.size(), false)
        };
        drop(raw);
        if want(&item) {
            if kind == Kind::File {
                each(&item, &mut entry)?;
            } else {
                each(&item, &mut io::empty())?;
            }
        }
    }
    Ok(())
}
