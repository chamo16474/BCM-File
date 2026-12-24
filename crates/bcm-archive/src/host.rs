// Copyright (c) 2026 Buddhimal Chamod Madagedara. All rights reserved.

//! Archives that only Windows can read are opened by the shell host, a separate process.
//!
//! It writes an entry, waits for one byte that says whether the contents are wanted, and then
//! writes them in pieces. An empty piece ends the contents, and an entry of kind 1 the archive.
//! All numbers are little-endian. Names and messages are UTF-8 after their length.

use std::ffi::OsStr;
use std::io::{self, BufReader, Read, Write};
use std::os::windows::process::CommandExt;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::OnceLock;
use std::time::{Duration, SystemTime};

use crate::read::{Each, Want, item};
use crate::{Control, Error, Item, Kind, Result};

/// The first argument for the host, followed by the archive.
pub const ARGUMENT: &str = "--unpack";
/// A length that announces a message about a failure instead of contents.
const FAILED: u32 = u32::MAX;
const LONGEST_NAME: u32 = 1024 * 1024;
const LARGEST_PIECE: u32 = 16 * 1024 * 1024;

const PROTECTED: &str = "Windows cannot open archives of this type that have a password";

const ENTRY: u8 = 0;
const END: u8 = 1;

static PROGRAM: OnceLock<PathBuf> = OnceLock::new();

/// For tests, where the host is not next to the running program.
pub fn set_program(path: PathBuf) {
    let _ = PROGRAM.set(path);
}

fn program() -> PathBuf {
    PROGRAM.get().cloned().unwrap_or_else(|| {
        let exe = std::env::current_exe().unwrap_or_default();
        exe.with_file_name("bcm-shell-host.exe")
    })
}

/// An entry as libarchive describes it.
#[derive(Debug, Default, PartialEq, Eq)]
pub struct Head {
    pub path: String,
    /// The Unix file type.
    pub kind: u16,
    /// True for a hard link.
    pub link: bool,
    pub size: u64,
    /// Seconds since 1970.
    pub modified: i64,
    pub encrypted: bool,
}

fn write_text(out: &mut impl Write, text: &str) -> io::Result<()> {
    let length = u32::try_from(text.len()).map_err(io::Error::other)?;
    out.write_all(&length.to_le_bytes())?;
    out.write_all(text.as_bytes())
}

pub fn write_head(out: &mut impl Write, head: &Head) -> io::Result<()> {
    out.write_all(&[ENTRY, u8::from(head.link), u8::from(head.encrypted)])?;
    out.write_all(&head.kind.to_le_bytes())?;
    out.write_all(&head.size.to_le_bytes())?;
    out.write_all(&head.modified.to_le_bytes())?;
    write_text(out, &head.path)
}

/// A piece of the contents, or why there is no more.
pub fn write_data(out: &mut impl Write, data: Result<&[u8], &str>) -> io::Result<()> {
    match data {
        Ok(data) => {
            let length = u32::try_from(data.len()).map_err(io::Error::other)?;
            out.write_all(&length.to_le_bytes())?;
            out.write_all(data)
        }
        Err(message) => {
            out.write_all(&FAILED.to_le_bytes())?;
            write_text(out, message)
        }
    }
}

/// The end of the archive, or why it cannot be read further.
pub fn write_end(out: &mut impl Write, message: Option<&str>) -> io::Result<()> {
    out.write_all(&[END])?;
    write_text(out, message.unwrap_or_default())
}

fn read<const N: usize>(from: &mut impl Read) -> io::Result<[u8; N]> {
    let mut bytes = [0; N];
    from.read_exact(&mut bytes)?;
    Ok(bytes)
}

fn read_text(from: &mut impl Read) -> io::Result<String> {
    let length = u32::from_le_bytes(read(from)?);
    if length > LONGEST_NAME {
        return Err(io::Error::other("a name is too long"));
    }
    let mut bytes = vec![0; length as usize];
    from.read_exact(&mut bytes)?;
    Ok(String::from_utf8_lossy(&bytes).into_owned())
}

/// The contents of one entry.
struct Pieces<'a, R> {
    from: &'a mut R,
    control: &'a Control,
    left: u32,
    ended: bool,
}

impl<R: Read> Read for Pieces<'_, R> {
    fn read(&mut self, buffer: &mut [u8]) -> io::Result<usize> {
        if self.control.is_cancelled() {
            return Err(io::Error::other("cancelled"));
        }
        if self.left == 0 && !self.ended && !buffer.is_empty() {
            self.left = u32::from_le_bytes(read(self.from)?);
            self.ended = self.left == 0 || self.left == FAILED;
            if self.left == FAILED {
                self.left = 0;
                return Err(io::Error::other(read_text(self.from)?));
            }
            if self.left > LARGEST_PIECE {
                return Err(io::Error::other("the answer of the shell host is damaged"));
            }
        }
        let length = buffer.len().min(self.left as usize);
        let read = self.from.read(&mut buffer[..length])?;
        if read == 0 && length > 0 {
            return Err(io::ErrorKind::UnexpectedEof.into());
        }
        self.left -= read as u32;
        Ok(read)
    }
}

pub(crate) fn visit(path: &Path, control: &Control, want: Want, each: Each) -> Result<()> {
    const CREATE_NO_WINDOW: u32 = 0x0800_0000;
    // Gives a clear message when the file is missing or locked.
    std::fs::File::open(path)?;
    let mut child = Command::new(program())
        .args([OsStr::new(ARGUMENT), std::path::absolute(path)?.as_os_str()])
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .creation_flags(CREATE_NO_WINDOW)
        .spawn()
        .map_err(|error| Error::Refused(format!("The shell host did not start: {error}")))?;
    let result = match (child.stdin.take(), child.stdout.take()) {
        (Some(mut answers), Some(output)) => {
            let mut output = BufReader::with_capacity(256 * 1024, output);
            talk(&mut output, &mut answers, control, want, each)
        }
        _ => Err(Error::Refused("The shell host has no output".into())),
    };
    // It has nothing left to do, and it writes no files that could stay unfinished.
    let _ = child.kill();
    let _ = child.wait();
    result
}

fn talk(
    from: &mut impl Read,
    answers: &mut impl Write,
    control: &Control,
    want: Want,
    each: Each,
) -> Result<()> {
    let lost = |error: io::Error| match error.kind() {
        io::ErrorKind::UnexpectedEof | io::ErrorKind::BrokenPipe => {
            Error::Damaged("reading it ended the shell host".into())
        }
        _ => Error::Damaged(error.to_string()),
    };
    loop {
        if control.is_cancelled() {
            return Err(Error::Cancelled);
        }
        if read::<1>(from).map_err(lost)? == [END] {
            let message = read_text(from).map_err(lost)?;
            return match message.as_str() {
                "" => Ok(()),
                text if text.to_lowercase().contains("encrypt") => {
                    Err(Error::Refused(PROTECTED.into()))
                }
                _ => Err(Error::Damaged(message)),
            };
        }
        let head = read_head(from).map_err(lost)?;
        let kind = match (head.link, head.kind & 0o170_000) {
            (true, _) | (_, 0o120_000) => Kind::Link,
            (_, 0o040_000) => Kind::Folder,
            (_, 0o100_000) => Kind::File,
            _ => Kind::Unsafe,
        };
        // A disc starts with its own root folder.
        let is_root = kind == Kind::Folder && matches!(head.path.as_str(), "." | "./" | "/");
        let modified = u64::try_from(head.modified).ok().filter(|time| *time > 0);
        let item = Item {
            modified: modified
                .and_then(|time| SystemTime::UNIX_EPOCH.checked_add(Duration::from_secs(time))),
            ..item(&head.path, kind, head.size, head.encrypted)
        };
        let wanted = !is_root && want(&item);
        if wanted && item.encrypted {
            return Err(Error::Refused(PROTECTED.into()));
        }
        let send = wanted && item.kind == Kind::File;
        answers.write_all(&[u8::from(send)]).map_err(lost)?;
        answers.flush().map_err(lost)?;
        if !wanted {
            continue;
        }
        if !send {
            each(&item, &mut io::empty())?;
            continue;
        }
        let mut data = Pieces {
            from,
            control,
            left: 0,
            ended: false,
        };
        each(&item, &mut data)?;
        // What was left unread belongs to this entry, not to the next one.
        while !data.ended {
            if let Err(error) = io::copy(&mut data, &mut io::sink())
                && !data.ended
            {
                return Err(lost(error));
            }
        }
    }
}

fn read_head(from: &mut impl Read) -> io::Result<Head> {
    let [link, encrypted] = read(from)?;
    Ok(Head {
        link: link != 0,
        encrypted: encrypted != 0,
        kind: u16::from_le_bytes(read(from)?),
        size: u64::from_le_bytes(read(from)?),
        modified: i64::from_le_bytes(read(from)?),
        path: read_text(from)?,
    })
}
