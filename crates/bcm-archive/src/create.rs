// Copyright (c) 2026 Buddhimal Chamod Madagedara. All rights reserved.

//! Writes archives. The result gets its name only after everything in it was read back.

use std::collections::HashSet;
use std::fs::{self, File};
use std::io::{BufReader, BufWriter, Read, Seek, Write};
use std::path::{Path, PathBuf};
use std::time::SystemTime;

use bcm_ops::items::move_to_free_name;
use flate2::Compression;
use flate2::write::GzEncoder;
use sevenz_rust2::encoder_options::{AesEncoderOptions, Lzma2Options};
use sevenz_rust2::{ArchiveEntry, ArchiveWriter, Password};
use zip::write::{ExtendedFileOptions, FileOptions};
use zip::{AesMode, CompressionMethod, DateTime, ZipArchive, ZipWriter};

use crate::extract::{Part, named};
use crate::names::{clean, inside};
use crate::read::{from_7z, from_zip, list, test_as, visit};
use crate::{Control, Error, Format, Kind, Result, win};

#[derive(Debug)]
pub struct New {
    /// The finished archive. It can have another number than asked for if the name was taken.
    pub path: PathBuf,
    pub files: u64,
    /// Items that are not in the archive, each with the reason.
    pub problems: Vec<String>,
}

/// Packs files and folders into a new archive in `folder`. Links are left out.
pub fn create(
    sources: &[PathBuf],
    folder: &Path,
    name: &str,
    password: Option<&str>,
    control: &Control,
) -> Result<New> {
    let format = Format::of(Path::new(name)).filter(|format| *format != Format::Windows);
    let Some(format) = format else {
        return Err(Error::Refused(
            "Archives of this type can only be opened".into(),
        ));
    };
    if password.is_some() && !format.can_change() {
        return Err(Error::Refused(
            "Only ZIP and 7z files can have a password".into(),
        ));
    }
    let part = Part::new(folder);
    let (sources, problems) = collect(sources, "", &part.0)?;
    let mut output = Output::new(File::create_new(&part.0)?, format, password)?;
    for source in &sources {
        output.add(source, control)?;
    }
    output.finish()?;
    let files = sources.iter().filter(|source| !source.folder).count() as u64;
    check(&part.0, format, password, files, control)?;
    let path = move_to_free_name(&part.0, folder, name.as_ref()).map_err(named)?;
    Ok(New {
        path,
        files,
        problems,
    })
}

/// Adds items to a folder of a ZIP or 7z archive, and leaves others out. The archive is replaced
/// by its new version only after that version was read back completely.
pub fn change(
    archive: &Path,
    password: Option<&str>,
    add: &[PathBuf],
    to: &str,
    remove: &[String],
    control: &Control,
) -> Result<New> {
    let format = Format::of(archive).filter(|format| format.can_change());
    let Some(format) = format else {
        return Err(Error::Refused(
            "Only ZIP and 7z archives can be changed".into(),
        ));
    };
    let before = fs::metadata(archive)?;
    let removed = |path: &str| remove.iter().any(|gone| inside(path, gone));
    let part = Part::new(archive.parent().unwrap_or(archive));
    let (sources, problems) = collect(add, to, &part.0)?;
    let old = list(archive, password, control)?;
    let mut taken = HashSet::new();
    let mut files = 0;
    let mut encrypted = false;
    for item in old.iter().filter(|item| !removed(&item.path)) {
        // Folders may be there already. That is how items are added to them.
        if item.kind != Kind::Folder {
            taken.insert(item.path.to_lowercase());
        }
        files += u64::from(item.kind == Kind::File);
        encrypted |= item.encrypted;
    }
    if encrypted && password.is_none() {
        return Err(Error::PasswordNeeded);
    }
    if let Some(source) = sources
        .iter()
        .find(|s| taken.contains(&s.path.to_lowercase()))
    {
        return Err(Error::Refused(format!(
            "The archive already has {}",
            source.path
        )));
    }

    // A ZIP file can hold open and protected files. New ones are protected if any other is.
    let secret = password.filter(|_| encrypted || format == Format::SevenZip);
    let mut output = Output::new(File::create_new(&part.0)?, format, secret)?;
    match &mut output {
        Output::Zip(writer, _) => {
            // Copied as they are, without decompressing.
            let source = BufReader::new(File::open(archive)?);
            let mut reader = ZipArchive::new(source).map_err(from_zip)?;
            for index in 0..reader.len() {
                let entry = reader.by_index_raw(index).map_err(from_zip)?;
                let name = entry.name().map_err(from_zip)?.into_owned();
                if clean(&name).is_some_and(|path| removed(&path)) {
                    continue;
                }
                let bytes = entry.size();
                writer.raw_copy_file(entry).map_err(from_zip)?;
                if !control.advance(bytes) {
                    return Err(Error::Cancelled);
                }
            }
        }
        Output::SevenZip(writer, secret) => {
            let keep = &mut |item: &crate::Item| !removed(&item.path);
            visit(
                archive,
                format,
                password,
                control,
                keep,
                &mut |item, data| {
                    let mut entry = match item.kind {
                        Kind::Folder => ArchiveEntry::new_directory(&item.path),
                        Kind::File => ArchiveEntry::new_file(&item.path),
                        // The new version would silently lose it.
                        Kind::Link | Kind::Unsafe => {
                            return Err(Error::Refused(
                            "This archive has links, so it cannot be changed without losing them"
                                .into(),
                        ));
                        }
                    };
                    set_time(&mut entry, item.modified);
                    let data = (item.kind == Kind::File).then_some(Counted(data, control));
                    let pushed = writer.push_archive_entry(entry, data);
                    pushed.map_err(|error| stopped(from_7z(error, *secret), control))?;
                    Ok(())
                },
            )?;
        }
        Output::Tar(_) | Output::TarGz(_) => {}
    }
    let known: HashSet<String> = old.iter().map(|item| item.path.to_lowercase()).collect();
    for source in &sources {
        if source.folder && known.contains(&source.path.to_lowercase()) {
            continue;
        }
        output.add(source, control)?;
        files += u64::from(!source.folder);
    }
    output.finish()?;
    check(&part.0, format, password, files, control)?;

    let now = fs::metadata(archive)?;
    if (now.len(), now.modified().ok()) != (before.len(), before.modified().ok()) {
        return Err(Error::Refused("Another program changed the archive".into()));
    }
    bcm_ops::win::replace(archive, &part.0).map_err(std::io::Error::from)?;
    Ok(New {
        path: archive.to_owned(),
        files,
        problems,
    })
}

/// Reads the finished file back.
fn check(
    part: &Path,
    format: Format,
    password: Option<&str>,
    files: u64,
    control: &Control,
) -> Result<()> {
    let tested = test_as(part, format, password, control)?;
    if tested.files != files || !tested.problems.is_empty() {
        let first = tested.problems.first().map_or("files are missing", |p| p);
        return Err(Error::Damaged(format!(
            "the new archive failed its check: {first}"
        )));
    }
    Ok(())
}

struct Source {
    disk: PathBuf,
    /// Path in the archive.
    path: String,
    folder: bool,
    modified: Option<SystemTime>,
}

/// Lists the sources with everything in them, without following links.
fn collect(roots: &[PathBuf], to: &str, except: &Path) -> Result<(Vec<Source>, Vec<String>)> {
    let mut found = Vec::new();
    let mut problems = Vec::new();
    let mut open: Vec<(PathBuf, String)> = roots
        .iter()
        .rev()
        .map(|root| (root.clone(), to.to_owned()))
        .collect();
    while let Some((disk, parent)) = open.pop() {
        if disk == except {
            continue;
        }
        let shown = disk.display();
        let Some(name) = disk.file_name().and_then(|name| name.to_str()) else {
            // Never stored under another name without telling.
            problems.push(format!("{shown}: archives cannot store this name"));
            continue;
        };
        let data = fs::symlink_metadata(&disk)?;
        if data.is_symlink() {
            problems.push(format!("{shown}: links are not stored"));
            continue;
        }
        let path = if parent.is_empty() {
            name.to_owned()
        } else {
            format!("{parent}/{name}")
        };
        if data.is_dir() {
            let mut inside = fs::read_dir(&disk)?
                .map(|entry| entry.map(|entry| (entry.path(), path.clone())))
                .collect::<std::io::Result<Vec<_>>>()?;
            inside.sort_by(|a, b| b.cmp(a));
            open.append(&mut inside);
        }
        found.push(Source {
            disk,
            path,
            folder: data.is_dir(),
            modified: data.modified().ok(),
        });
    }
    Ok((found, problems))
}

/// Counts what is read, and stops when the user cancels.
struct Counted<'a, R>(R, &'a Control);

impl<R: Read> Read for Counted<'_, R> {
    fn read(&mut self, buffer: &mut [u8]) -> std::io::Result<usize> {
        let read = self.0.read(buffer)?;
        if self.1.advance(read as u64) {
            Ok(read)
        } else {
            Err(std::io::Error::other("cancelled"))
        }
    }
}

fn stopped(error: Error, control: &Control) -> Error {
    if control.is_cancelled() {
        Error::Cancelled
    } else {
        error
    }
}

fn set_time(entry: &mut ArchiveEntry, time: Option<SystemTime>) {
    if let Some(time) = time.and_then(|time| time.try_into().ok()) {
        entry.last_modified_date = time;
        entry.has_last_modified_date = true;
    }
}

/// Files that are compressed already. Trying again only costs time.
fn is_packed(path: &str) -> bool {
    const PACKED: [&str; 24] = [
        "7z", "aac", "avi", "docx", "flac", "gif", "gz", "heic", "jpeg", "jpg", "m4a", "m4v",
        "mkv", "mov", "mp3", "mp4", "ogg", "png", "pptx", "rar", "webm", "webp", "xlsx", "zip",
    ];
    let end = path.rsplit('.').next().unwrap_or_default().to_lowercase();
    PACKED.contains(&end.as_str())
}

type Out = BufWriter<File>;

enum Output<'a> {
    Zip(Box<ZipWriter<Out>>, Option<&'a str>),
    /// With whether it has a password.
    SevenZip(Box<ArchiveWriter<Out>>, bool),
    Tar(tar::Builder<Out>),
    TarGz(Box<tar::Builder<GzEncoder<Out>>>),
}

impl<'a> Output<'a> {
    fn new(file: File, format: Format, password: Option<&'a str>) -> Result<Self> {
        let file = BufWriter::with_capacity(1024 * 1024, file);
        Ok(match format {
            Format::Zip => Self::Zip(
                Box::new(ZipWriter::new(file).set_auto_large_file()),
                password,
            ),
            Format::SevenZip => {
                let secret = password.is_some();
                let mut writer =
                    ArchiveWriter::new(file).map_err(|error| from_7z(error, secret))?;
                let mut methods = Vec::new();
                if let Some(password) = password {
                    // Also hides the names, because the header is encrypted by default.
                    methods.push(AesEncoderOptions::new(Password::from(password)).into());
                }
                methods.push(Lzma2Options::from_level(5).into());
                writer.set_content_methods(methods);
                Self::SevenZip(Box::new(writer), secret)
            }
            Format::Tar | Format::Windows => Self::Tar(tar::Builder::new(file)),
            Format::TarGz => {
                let packer = GzEncoder::new(file, Compression::default());
                Self::TarGz(Box::new(tar::Builder::new(packer)))
            }
        })
    }

    fn add(&mut self, source: &Source, control: &Control) -> Result<()> {
        if control.is_cancelled() {
            return Err(Error::Cancelled);
        }
        let open = || {
            File::open(&source.disk).map_err(|error| {
                let path = source.disk.display();
                Error::Refused(format!("{path} cannot be read: {error}"))
            })
        };
        match self {
            Self::Zip(writer, password) => add_zip(writer, source, *password, open, control),
            Self::SevenZip(writer, secret) => {
                let mut entry = if source.folder {
                    ArchiveEntry::new_directory(&source.path)
                } else {
                    ArchiveEntry::new_file(&source.path)
                };
                set_time(&mut entry, source.modified);
                let data = if source.folder {
                    None
                } else {
                    Some(Counted(open()?, control))
                };
                writer
                    .push_archive_entry(entry, data)
                    .map_err(|error| stopped(from_7z(error, *secret), control))?;
                Ok(())
            }
            Self::Tar(builder) => add_tar(builder, source, open, control),
            Self::TarGz(builder) => add_tar(builder, source, open, control),
        }
    }

    fn finish(self) -> Result<()> {
        let file = match self {
            Self::Zip(writer, _) => writer.finish().map_err(from_zip)?,
            Self::SevenZip(writer, secret) => writer
                .finish()
                .map_err(|error| from_7z(error.into(), secret))?,
            Self::Tar(builder) => builder.into_inner()?,
            Self::TarGz(builder) => builder.into_inner()?.finish()?,
        };
        let file = file
            .into_inner()
            .map_err(|error| Error::Io(error.into_error()))?;
        file.sync_all()?;
        Ok(())
    }
}

fn add_zip<W: Write + Seek>(
    writer: &mut ZipWriter<W>,
    source: &Source,
    password: Option<&str>,
    open: impl FnOnce() -> Result<File>,
    control: &Control,
) -> Result<()> {
    let mut options: FileOptions<ExtendedFileOptions> =
        FileOptions::default().compression_method(if source.folder || is_packed(&source.path) {
            CompressionMethod::Stored
        } else {
            CompressionMethod::Deflated
        });
    if let Some(time) = source.modified {
        if let Some((date, time)) = win::to_dos(time)
            && let Ok(time) = DateTime::try_from_msdos(date, time)
        {
            options = options.last_modified_time(time);
        }
        if let Some(exact) = win::to_filetime(time) {
            options = options
                .with_ntfs_times(exact, exact, exact)
                .map_err(from_zip)?;
        }
    }
    if source.folder {
        return writer
            .add_directory(&*source.path, options)
            .map_err(from_zip);
    }
    if let Some(password) = password {
        options = options.with_aes_encryption(AesMode::Aes256, password);
    }
    let mut file = open()?;
    writer
        .start_file(&*source.path, options)
        .map_err(from_zip)?;
    copy(&mut file, writer, control)
}

fn copy(from: &mut File, to: &mut impl Write, control: &Control) -> Result<()> {
    let mut buffer = vec![0; 256 * 1024];
    loop {
        let read = from.read(&mut buffer)?;
        if read == 0 {
            return Ok(());
        }
        to.write_all(&buffer[..read])?;
        if !control.advance(read as u64) {
            return Err(Error::Cancelled);
        }
    }
}

fn add_tar<W: Write>(
    builder: &mut tar::Builder<W>,
    source: &Source,
    open: impl FnOnce() -> Result<File>,
    control: &Control,
) -> Result<()> {
    let mut header = tar::Header::new_gnu();
    let time = source
        .modified
        .and_then(|time| time.duration_since(SystemTime::UNIX_EPOCH).ok())
        .map_or(0, |time| time.as_secs());
    header.set_mtime(time);
    if source.folder {
        header.set_entry_type(tar::EntryType::Directory);
        header.set_mode(0o755);
        header.set_size(0);
        builder.append_data(&mut header, format!("{}/", source.path), std::io::empty())?;
        return Ok(());
    }
    let file = open()?;
    let size = file.metadata()?.len();
    header.set_mode(0o644);
    header.set_size(size);
    // A tar entry starts with its size, so a file that grows meanwhile is cut there, and one
    // that shrinks is found by the check at the end.
    let data = Counted(file.take(size), control);
    let added = builder.append_data(&mut header, &source.path, data);
    added.map_err(|error| stopped(Error::Io(error), control))
}
