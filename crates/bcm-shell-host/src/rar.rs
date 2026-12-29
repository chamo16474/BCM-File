// Copyright (c) 2026 Buddhimal Chamod Madagedara. All rights reserved.

//! Reads RAR files that have a password, which the library of Windows cannot. See ADR 0025.
//!
//! It speaks the protocol of [`bcm_archive::host`], like `unpack.rs`. The decryption is the one
//! of the RAR format, done by the `rars` crate. It runs in this process for the same reason as
//! the library of Windows: the files can come from strangers.

use std::cell::RefCell;
use std::io::{self, BufWriter, Read, Stdout, Write};
use std::path::Path;
use std::rc::Rc;

use bcm_archive::host::{self, Head};
use rars::{
    Archive, ArchiveFamily, ArchiveMember, ArchiveReadOptions, ArchiveReader, AttrSource, Error,
    ErrorKind, ExtractionDecision, ExtractionErrorAction,
};

/// A file can ask for more memory than this only to do harm, or with settings that are rare.
const LARGEST_DICTIONARY: u64 = 1024 * 1024 * 1024;
const FILE: u16 = 0o100_000;
const FOLDER: u16 = 0o040_000;
const LINK: u16 = 0o120_000;

/// The pipe to the app, and whether it waits for the contents of an entry.
struct Pipe {
    out: BufWriter<Stdout>,
    open: bool,
}

type Shared = Rc<RefCell<Pipe>>;

impl Pipe {
    /// Ends the contents of an entry that was read well.
    fn close(&mut self) -> io::Result<()> {
        if std::mem::take(&mut self.open) {
            host::write_data(&mut self.out, Ok(&[]))?;
        }
        Ok(())
    }

    /// Ends the contents, or the archive if no entry is being read, with the reason.
    fn fail(&mut self, error: &Error, sure: bool) -> io::Result<()> {
        let wrong = is_wrong_password(error);
        match (std::mem::take(&mut self.open), wrong) {
            (true, true) => host::write_locked(&mut self.out, sure),
            (true, false) => host::write_data(&mut self.out, Err(&reason(error))),
            (false, true) => host::write_end_locked(&mut self.out, sure),
            (false, false) => host::write_end(&mut self.out, Some(&reason(error))),
        }
    }
}

/// Passes contents on while they are decoded.
struct Contents(Shared);

impl Write for Contents {
    fn write(&mut self, data: &[u8]) -> io::Result<usize> {
        // An empty piece would end the contents.
        if !data.is_empty() {
            host::write_data(&mut self.0.borrow_mut().out, Ok(data))?;
        }
        Ok(data.len())
    }

    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}

/// True if the password opens nothing in the archive. A single entry can have another one.
fn is_wrong_password(error: &Error) -> bool {
    error.kind() == ErrorKind::BadPassword && error.ends_extraction()
}

fn reason(error: &Error) -> String {
    match error.kind() {
        ErrorKind::BadPassword => "it has another password, or it is damaged".to_owned(),
        ErrorKind::ResourceLimit => "it needs too much memory".to_owned(),
        _ => error.root_cause().to_string(),
    }
}

pub fn run(path: &Path, password: &str, only_names: bool) -> io::Result<()> {
    let pipe = Rc::new(RefCell::new(Pipe {
        out: BufWriter::with_capacity(256 * 1024, io::stdout()),
        open: false,
    }));
    let options = ArchiveReadOptions::with_password(password.as_bytes())
        .with_max_rar50_dictionary_bytes(LARGEST_DICTIONARY)
        // What follows in a solid archive needs the entries before it.
        .with_solid_skip_budget(u64::MAX);
    match ArchiveReader::read_path_with_options(path, options) {
        Ok(archive) => entries(&archive, options, only_names, &pipe)?,
        // Without a check value, a wrong password only makes noise of the names.
        Err(error) => {
            let mut start = [0; 7];
            let is_new =
                std::fs::File::open(path)?.read_exact(&mut start).is_ok() && start.ends_with(&[1]);
            pipe.borrow_mut().fail(&error, is_new)?;
        }
    }
    pipe.borrow_mut().out.flush()
}

fn entries(
    archive: &Archive,
    options: ArchiveReadOptions,
    only_names: bool,
    pipe: &Shared,
) -> io::Result<()> {
    let split = |member: &ArchiveMember| member.meta.is_split_before || member.meta.is_split_after;
    if archive.members().any(|member| split(&member)) {
        let text = "it is one part of several, and those cannot be opened with a password";
        return host::write_end(&mut pipe.borrow_mut().out, Some(text));
    }
    if only_names {
        for member in archive.members() {
            // The answer is always no.
            offer(&member, pipe)?;
        }
        return host::write_end(&mut pipe.borrow_mut().out, None);
    }
    let done = archive.extract_with_control_and_errors(
        options,
        |member| {
            pipe.borrow_mut().close()?;
            Ok(if offer(member, pipe)? {
                pipe.borrow_mut().open = true;
                ExtractionDecision::Extract(Box::new(Contents(pipe.clone())))
            } else {
                ExtractionDecision::Skip
            })
        },
        |_, error| {
            let ends = error.ends_extraction() || !pipe.borrow().open;
            if ends {
                return Ok(ExtractionErrorAction::Abort);
            }
            pipe.borrow_mut().fail(error, false)?;
            Ok(ExtractionErrorAction::Continue)
        },
    );
    let mut pipe = pipe.borrow_mut();
    match done {
        Ok(_) => {
            pipe.close()?;
            host::write_end(&mut pipe.out, None)
        }
        Err(error) => {
            let was_open = pipe.open;
            pipe.fail(&error, archive.family() == ArchiveFamily::Rar50Plus)?;
            // The app goes on to the next entry, and there is none.
            match was_open {
                true => host::write_end(&mut pipe.out, Some(&reason(&error))),
                false => Ok(()),
            }
        }
    }
}

/// Sends an entry. True if the app wants its contents.
fn offer(member: &ArchiveMember, pipe: &Shared) -> io::Result<bool> {
    let out = &mut pipe.borrow_mut().out;
    host::write_head(out, &head(member))?;
    out.flush()?;
    let mut wanted = [0];
    io::stdin().read_exact(&mut wanted)?;
    Ok(wanted != [0])
}

fn head(member: &ArchiveMember) -> Head {
    let meta = &member.meta;
    let name = member.decoded_name(None);
    let name = name.as_deref().unwrap_or(&meta.name);
    let is_link = meta.is_redirection
        || (meta.attr_source() == AttrSource::Unix
            && meta.file_attr & 0o170_000 == u64::from(LINK));
    let times = member.times().unwrap_or_default();
    Head {
        path: String::from_utf8_lossy(name).replace('\\', "/"),
        kind: match (is_link, meta.is_directory) {
            (true, _) => LINK,
            (_, true) => FOLDER,
            _ => FILE,
        },
        link: false,
        size: meta.unpacked_size,
        modified: times.modified.map_or(0, |time| time.unix_seconds()),
        encrypted: meta.is_encrypted,
    }
}
