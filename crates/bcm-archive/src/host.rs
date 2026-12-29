// Copyright (c) 2026 Buddhimal Chamod Madagedara. All rights reserved.

//! Archives that only Windows can read are opened by the shell host, a separate process.
//!
//! It writes an entry, waits for one byte that says whether the contents are wanted, and then
//! writes them in pieces. An empty piece ends the contents, and an entry of kind 1 the archive.
//! All numbers are little-endian. Names and messages are UTF-8 after their length.
//!
//! If there is a password, the host first gets a byte that says whether only the names are
//! wanted, and then the password. It goes through the pipe, because other programs can see the
//! arguments of a process.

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
/// The same for an archive with a password, which follows through the pipe.
pub const WITH_PASSWORD: &str = "--unpack-with-password";
/// A length that announces a message about a failure instead of contents.
const FAILED: u32 = u32::MAX;
const LONGEST_NAME: u32 = 1024 * 1024;
const LARGEST_PIECE: u32 = 16 * 1024 * 1024;

const PROTECTED: &str = "Windows cannot open archives of this type that have a password";
/// How every RAR file since version 1.5 starts.
const RAR: &[u8] = b"Rar!\x1a\x07";

const ENTRY: u8 = 0;
const END: u8 = 1;
/// Instead of [`END`], or after [`LOCKED`].
const WRONG: u8 = 2;
const WRONG_OR_DAMAGED: u8 = 3;
/// A length that announces one of the two above instead of contents.
const LOCKED: u32 = u32::MAX - 1;

/// What the host needs for an archive with a password.
#[derive(PartialEq, Eq)]
pub struct Order {
    pub only_names: bool,
    pub password: String,
}

fn write_order(out: &mut impl Write, only_names: bool, password: &str) -> io::Result<()> {
    out.write_all(&[u8::from(only_names)])?;
    write_text(out, password)?;
    out.flush()
}

pub fn read_order(from: &mut impl Read) -> io::Result<Order> {
    let [only_names] = read(from)?;
    Ok(Order {
        only_names: only_names != 0,
        password: read_text(from)?,
    })
}

/// By the contents, because libarchive also reads other formats with this ending.
pub fn is_rar(file: &mut impl Read) -> bool {
    read(file).is_ok_and(|start: [u8; 6]| start == *RAR)
}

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

/// The password does not open the contents. With `sure`, that is certain.
pub fn write_locked(out: &mut impl Write, sure: bool) -> io::Result<()> {
    out.write_all(&LOCKED.to_le_bytes())?;
    out.write_all(&[if sure { WRONG } else { WRONG_OR_DAMAGED }])
}

/// The password does not open the archive. With `sure`, that is certain.
pub fn write_end_locked(out: &mut impl Write, sure: bool) -> io::Result<()> {
    out.write_all(&[if sure { WRONG } else { WRONG_OR_DAMAGED }])
}

fn locked(code: u8) -> Option<Error> {
    match code {
        WRONG => Some(Error::WrongPassword),
        WRONG_OR_DAMAGED => Some(Error::WrongOrDamaged),
        _ => None,
    }
}

/// The reason that [`Pieces`] put into the error of a read.
pub(crate) fn about_password(error: &io::Error) -> Option<Error> {
    match error.get_ref()?.downcast_ref()? {
        Error::WrongPassword => Some(Error::WrongPassword),
        Error::WrongOrDamaged => Some(Error::WrongOrDamaged),
        _ => None,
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
            self.ended = self.left == 0 || self.left >= LOCKED;
            if self.left == LOCKED {
                self.left = 0;
                let [code] = read(self.from)?;
                let why = locked(code).unwrap_or(Error::WrongOrDamaged);
                return Err(io::Error::other(why));
            }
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

/// Without `each`, only the names are read, so nothing has to be decompressed.
pub(crate) fn visit(
    path: &Path,
    password: Option<&str>,
    control: &Control,
    want: Want,
    each: Option<Each>,
) -> Result<()> {
    const CREATE_NO_WINDOW: u32 = 0x0800_0000;
    // Gives a clear message when the file is missing or locked.
    let access = Access {
        rar: is_rar(&mut std::fs::File::open(path)?),
        password: password.is_some(),
    };
    let only_names = each.is_none();
    fn nothing(_: &Item, _: &mut dyn Read) -> Result<()> {
        Ok(())
    }
    let mut nothing = nothing;
    let each = each.unwrap_or(&mut nothing);
    let argument = match password {
        Some(_) => WITH_PASSWORD,
        None => ARGUMENT,
    };
    let mut child = Command::new(program())
        .args([OsStr::new(argument), std::path::absolute(path)?.as_os_str()])
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .creation_flags(CREATE_NO_WINDOW)
        .spawn()
        .map_err(|error| Error::Refused(format!("The shell host did not start: {error}")))?;
    let result = match (child.stdin.take(), child.stdout.take()) {
        (Some(mut answers), Some(output)) => {
            let mut output = BufReader::with_capacity(256 * 1024, output);
            if let Some(password) = password {
                // If the host is gone already, reading its answer says so.
                let _ = write_order(&mut answers, only_names, password);
            }
            talk(&mut output, &mut answers, &access, control, want, each)
        }
        _ => Err(Error::Refused("The shell host has no output".into())),
    };
    // It has nothing left to do, and it writes no files that could stay unfinished.
    let _ = child.kill();
    let _ = child.wait();
    result
}

/// What is known about protected contents.
struct Access {
    rar: bool,
    password: bool,
}

impl Access {
    /// Why protected contents cannot be read, if so.
    fn refusal(&self) -> Option<Error> {
        match (self.rar, self.password) {
            (true, true) => None,
            (true, false) => Some(Error::PasswordNeeded),
            (false, _) => Some(Error::Refused(PROTECTED.into())),
        }
    }
}

fn talk(
    from: &mut impl Read,
    answers: &mut impl Write,
    access: &Access,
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
        let [code] = read(from).map_err(lost)?;
        if let Some(why) = locked(code) {
            return Err(why);
        }
        if code == END {
            let message = read_text(from).map_err(lost)?;
            // The words of libarchive.
            let protected = message.to_lowercase().contains("encrypt");
            return match access.refusal() {
                _ if message.is_empty() => Ok(()),
                Some(refusal) if protected => Err(refusal),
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
        if wanted
            && item.encrypted
            && let Some(refusal) = access.refusal()
        {
            return Err(refusal);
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
