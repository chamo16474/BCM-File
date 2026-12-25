// Copyright (c) 2026 Buddhimal Chamod Madagedara. All rights reserved.

//! Version 3 of the SFTP protocol, as all common servers speak it
//! (draft-ietf-secsh-filexfer-02). Every number and length from the server is checked.

use std::collections::VecDeque;
use std::io::{BufReader, Read, Write};
use std::process::{Child, ChildStderr, ChildStdin, ChildStdout, Command, Stdio};
use std::time::{Duration, SystemTime};

use crate::{Error, Result};

const INIT: u8 = 1;
const VERSION: u8 = 2;
const OPEN: u8 = 3;
const CLOSE: u8 = 4;
const READ: u8 = 5;
const WRITE: u8 = 6;
const LSTAT: u8 = 7;
const SETSTAT: u8 = 9;
const OPENDIR: u8 = 11;
const READDIR: u8 = 12;
const REMOVE: u8 = 13;
const MKDIR: u8 = 14;
const RMDIR: u8 = 15;
const REALPATH: u8 = 16;
const STAT: u8 = 17;
const RENAME: u8 = 18;
const STATUS: u8 = 101;
const HANDLE: u8 = 102;
const DATA: u8 = 103;
const NAME: u8 = 104;
const ATTRS: u8 = 105;

const FOR_READING: u32 = 1;
/// Write, create, and fail if there is such a file.
const FOR_NEW_FILE: u32 = 2 | 8 | 32;

/// Every server accepts parts of this size.
const PART: u32 = 32 * 1024;
/// Parts on the way at the same time, so that a distant server is not slow.
const ON_THE_WAY: usize = 32;
const MOST_LINKS: usize = 1000;
const LARGEST_ANSWER: u32 = 1 << 20;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    Folder,
    File,
    /// Never followed when copying or deleting.
    Link,
    /// Such as a device.
    Other,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Item {
    pub name: String,
    pub kind: Kind,
    pub size: u64,
    pub modified: Option<SystemTime>,
    /// A folder, or a link to one. For links, only `list` knows it.
    pub leads_to_folder: bool,
}

/// One connection. A failure of the connection itself makes all later calls fail, too.
pub struct Client {
    child: Child,
    input: Option<ChildStdin>,
    output: BufReader<ChildStdout>,
    errors: Option<ChildStderr>,
    next: u32,
    broken: bool,
}

impl Drop for Client {
    fn drop(&mut self) {
        // Closing its input ends the program. Killing is for one that hangs.
        self.input = None;
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

/// Builds the content of a message.
#[derive(Default)]
struct Message(Vec<u8>);

impl Message {
    fn number(mut self, number: u32) -> Self {
        self.0.extend(number.to_be_bytes());
        self
    }

    fn long(mut self, number: u64) -> Self {
        self.0.extend(number.to_be_bytes());
        self
    }

    fn bytes(mut self, bytes: &[u8]) -> Self {
        self = self.number(bytes.len() as u32);
        self.0.extend(bytes);
        self
    }

    fn text(self, text: &str) -> Self {
        self.bytes(text.as_bytes())
    }
}

/// Reads the content of a message, which can be damaged.
struct Reader<'a>(&'a [u8]);

impl<'a> Reader<'a> {
    fn take(&mut self, count: usize) -> Result<&'a [u8]> {
        let (first, rest) = self.0.split_at_checked(count).ok_or(Error::NotUnderstood)?;
        self.0 = rest;
        Ok(first)
    }

    fn number(&mut self) -> Result<u32> {
        let bytes = self.take(4)?.try_into().map_err(|_| Error::NotUnderstood)?;
        Ok(u32::from_be_bytes(bytes))
    }

    fn long(&mut self) -> Result<u64> {
        let bytes = self.take(8)?.try_into().map_err(|_| Error::NotUnderstood)?;
        Ok(u64::from_be_bytes(bytes))
    }

    fn bytes(&mut self) -> Result<&'a [u8]> {
        let length = self.number()?;
        self.take(length as usize)
    }

    fn details(&mut self, name: String) -> Result<Item> {
        let flags = self.number()?;
        let size = if flags & 1 != 0 { self.long()? } else { 0 };
        if flags & 2 != 0 {
            self.take(8)?;
        }
        let mode = if flags & 4 != 0 { self.number()? } else { 0 };
        let modified = if flags & 8 != 0 {
            self.number()?;
            let seconds = self.number()?;
            Some(SystemTime::UNIX_EPOCH + Duration::from_secs(seconds.into()))
        } else {
            None
        };
        if flags & 0x8000_0000 != 0 {
            for _ in 0..self.number()? {
                self.bytes()?;
                self.bytes()?;
            }
        }
        let kind = match mode & 0o170_000 {
            0o040_000 => Kind::Folder,
            0o100_000 => Kind::File,
            0o120_000 => Kind::Link,
            _ => Kind::Other,
        };
        Ok(Item {
            name,
            kind,
            size,
            modified,
            leads_to_folder: kind == Kind::Folder,
        })
    }
}

fn status(content: &[u8]) -> Error {
    let mut reader = Reader(content);
    let Ok(code) = reader.number() else {
        return Error::NotUnderstood;
    };
    let text = reader.bytes().unwrap_or_default();
    match code {
        2 => Error::NotFound,
        3 => Error::Denied,
        _ => Error::Refused(String::from_utf8_lossy(text).into_owned()),
    }
}

/// The end of a file or folder is an answer like an error.
fn is_end(kind: u8, content: &[u8]) -> bool {
    kind == STATUS && content.get(..4) == Some(&1u32.to_be_bytes())
}

impl Client {
    /// `command` must start a program that speaks SFTP over its input and output.
    pub fn start(mut command: Command) -> Result<Self> {
        let mut child = command
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .spawn()
            .map_err(|error| Error::Local(error.to_string()))?;
        let (input, output) = (child.stdin.take(), child.stdout.take());
        let (Some(input), Some(output)) = (input, output) else {
            unreachable!("both pipes were requested above");
        };
        let mut client = Self {
            errors: child.stderr.take(),
            child,
            input: Some(input),
            output: BufReader::with_capacity(256 * 1024, output),
            next: 0,
            broken: false,
        };
        client.send(INIT, &3u32.to_be_bytes())?;
        client.flush()?;
        let (kind, content) = client.read_message()?;
        // Later versions answer with 3, because that was asked for.
        if kind != VERSION || Reader(&content).number()? < 3 {
            return Err(client.wrong());
        }
        Ok(client)
    }

    pub fn is_broken(&self) -> bool {
        self.broken
    }

    fn wrong(&mut self) -> Error {
        self.broken = true;
        Error::NotUnderstood
    }

    /// The connection is gone. The program usually says why.
    fn ended(&mut self) -> Error {
        self.broken = true;
        self.input = None;
        // It may still be writing the reason.
        for _ in 0..40 {
            if !matches!(self.child.try_wait(), Ok(None)) {
                break;
            }
            std::thread::sleep(Duration::from_millis(50));
        }
        let _ = self.child.kill();
        let mut text = Vec::new();
        if let Some(errors) = self.errors.take() {
            let _ = errors.take(4000).read_to_end(&mut text);
        }
        let text = String::from_utf8_lossy(&text);
        let lines: Vec<&str> = text.lines().map(str::trim).collect();
        let last: Vec<&str> = lines.into_iter().filter(|line| !line.is_empty()).collect();
        Error::Ended(match last.is_empty() {
            true => "The server does not answer. Check the address and the network.".to_owned(),
            false => last[last.len().saturating_sub(3)..].join(" "),
        })
    }

    fn send(&mut self, kind: u8, content: &[u8]) -> Result<()> {
        let mut message = Vec::with_capacity(content.len() + 5);
        message.extend((content.len() as u32 + 1).to_be_bytes());
        message.push(kind);
        message.extend(content);
        let sent = self.input.as_mut().map(|input| input.write_all(&message));
        match sent {
            Some(Ok(())) => Ok(()),
            _ => Err(self.ended()),
        }
    }

    fn flush(&mut self) -> Result<()> {
        match self.input.as_mut().map(Write::flush) {
            Some(Ok(())) => Ok(()),
            _ => Err(self.ended()),
        }
    }

    fn read_message(&mut self) -> Result<(u8, Vec<u8>)> {
        let mut head = [0; 5];
        if self.output.read_exact(&mut head).is_err() {
            return Err(self.ended());
        }
        let [a, b, c, d, kind] = head;
        let length = u32::from_be_bytes([a, b, c, d]);
        if !(1..=LARGEST_ANSWER).contains(&length) {
            return Err(self.wrong());
        }
        let mut content = vec![0; length as usize - 1];
        if self.output.read_exact(&mut content).is_err() {
            return Err(self.ended());
        }
        Ok((kind, content))
    }

    /// Sends a request, and returns its number.
    fn ask(&mut self, kind: u8, content: Message) -> Result<u32> {
        self.next = self.next.wrapping_add(1);
        let message = [&self.next.to_be_bytes()[..], &content.0].concat();
        self.send(kind, &message)?;
        Ok(self.next)
    }

    /// The answer to the oldest open request. OpenSSH and all other servers known to us keep
    /// the order. If one did not, this would notice.
    fn answer(&mut self, number: u32) -> Result<(u8, Vec<u8>)> {
        let (kind, mut content) = self.read_message()?;
        if Reader(&content).number()? != number {
            return Err(self.wrong());
        }
        content.drain(..4);
        Ok((kind, content))
    }

    fn call(&mut self, kind: u8, content: Message) -> Result<(u8, Vec<u8>)> {
        let number = self.ask(kind, content)?;
        self.flush()?;
        self.answer(number)
    }

    /// For requests that only succeed or fail.
    fn act(&mut self, kind: u8, content: Message) -> Result<()> {
        let answer = self.call(kind, content)?;
        self.done(&answer)
    }

    fn done(&mut self, (kind, content): &(u8, Vec<u8>)) -> Result<()> {
        match *kind {
            STATUS if content.get(..4) == Some(&[0; 4]) => Ok(()),
            STATUS => Err(status(content)),
            _ => Err(self.wrong()),
        }
    }

    fn handle(&mut self, kind: u8, content: Message) -> Result<Vec<u8>> {
        match self.call(kind, content)? {
            (HANDLE, content) => Ok(Reader(&content).bytes()?.to_vec()),
            (STATUS, content) => Err(status(&content)),
            _ => Err(self.wrong()),
        }
    }

    fn close(&mut self, handle: &[u8]) -> Result<()> {
        self.act(CLOSE, Message::default().bytes(handle))
    }

    /// The full form of a path. "." is the folder in which the user starts.
    pub fn full_path(&mut self, path: &str) -> Result<String> {
        match self.call(REALPATH, Message::default().text(path))? {
            (NAME, content) => {
                let mut reader = Reader(&content);
                if reader.number()? != 1 {
                    return Err(self.wrong());
                }
                let name = reader.bytes()?.to_vec();
                String::from_utf8(name).map_err(|_| Error::NotUnderstood)
            }
            (STATUS, content) => Err(status(&content)),
            _ => Err(self.wrong()),
        }
    }

    /// Details of the item itself, not of what a link points to.
    pub fn details(&mut self, path: &str) -> Result<Item> {
        let name = path.rsplit('/').next().unwrap_or(path).to_owned();
        match self.call(LSTAT, Message::default().text(path))? {
            (ATTRS, content) => Reader(&content).details(name),
            (STATUS, content) => Err(status(&content)),
            _ => Err(self.wrong()),
        }
    }

    pub fn exists(&mut self, path: &str) -> Result<bool> {
        match self.details(path) {
            Ok(_) => Ok(true),
            Err(Error::NotFound) => Ok(false),
            Err(error) => Err(error),
        }
    }

    /// The items of a folder, and the number of those with a name that Windows cannot write.
    pub fn list(&mut self, folder: &str) -> Result<(Vec<Item>, usize)> {
        let handle = self.handle(OPENDIR, Message::default().text(folder))?;
        let (mut items, mut unusable) = (Vec::new(), 0);
        let result = loop {
            match self.call(READDIR, Message::default().bytes(&handle)) {
                Ok((NAME, content)) => {
                    let mut reader = Reader(&content);
                    for _ in 0..reader.number()? {
                        let name = String::from_utf8(reader.bytes()?.to_vec());
                        // The line of "ls -l", for people.
                        reader.bytes()?;
                        let item = reader.details(String::new())?;
                        match name {
                            Ok(name) if name == "." || name == ".." => {}
                            Ok(name) if crate::server::is_usable(&name) => {
                                items.push(Item { name, ..item });
                            }
                            _ => unusable += 1,
                        }
                    }
                }
                Ok((kind, content)) if is_end(kind, &content) => break Ok(()),
                Ok((STATUS, content)) => break Err(status(&content)),
                Ok(_) => break Err(self.wrong()),
                Err(error) => break Err(error),
            }
        };
        if !self.broken {
            let _ = self.close(&handle);
        }
        result?;
        self.follow_links(folder, &mut items)?;
        Ok((items, unusable))
    }

    /// Finds out which links lead to folders, only for showing them.
    fn follow_links(&mut self, folder: &str, items: &mut [Item]) -> Result<()> {
        let links = items.iter_mut().filter(|item| item.kind == Kind::Link);
        let mut links: Vec<&mut Item> = links.take(MOST_LINKS).collect();
        for some in links.chunks_mut(ON_THE_WAY) {
            let mut numbers = Vec::new();
            for link in some.iter() {
                let path = format!("{}/{}", folder.trim_end_matches('/'), link.name);
                numbers.push(self.ask(STAT, Message::default().text(&path))?);
            }
            self.flush()?;
            for (link, number) in some.iter_mut().zip(numbers) {
                if let (ATTRS, content) = self.answer(number)? {
                    let target = Reader(&content).details(String::new())?;
                    link.leads_to_folder = target.kind == Kind::Folder;
                }
            }
        }
        Ok(())
    }

    pub fn make_folder(&mut self, path: &str) -> Result<()> {
        self.act(MKDIR, Message::default().text(path).number(0))
    }

    /// Only empty folders.
    pub fn remove_folder(&mut self, path: &str) -> Result<()> {
        self.act(RMDIR, Message::default().text(path))
    }

    /// A file, or a link itself.
    pub fn remove_file(&mut self, path: &str) -> Result<()> {
        self.act(REMOVE, Message::default().text(path))
    }

    /// Fails if there is something with the new name: asked first, and OpenSSH refuses, too.
    pub fn rename(&mut self, from: &str, to: &str) -> Result<()> {
        if self.exists(to)? {
            return Err(Error::Refused("this name is there already".to_owned()));
        }
        self.act(RENAME, Message::default().text(from).text(to))
    }

    pub fn set_modified(&mut self, path: &str, time: SystemTime) -> Result<()> {
        let seconds = time.duration_since(SystemTime::UNIX_EPOCH);
        let seconds = seconds.map_or(0, |time| u32::try_from(time.as_secs()).unwrap_or(u32::MAX));
        let content = Message::default().text(path).number(8);
        self.act(SETSTAT, content.number(seconds).number(seconds))
    }

    /// Reads a whole file. `part` gets the content in order, and can stop it.
    pub fn read(&mut self, path: &str, mut part: impl FnMut(&[u8]) -> Result<()>) -> Result<()> {
        let open = Message::default().text(path).number(FOR_READING).number(0);
        let handle = self.handle(OPEN, open)?;
        let mut waiting: VecDeque<(u32, u64)> = VecDeque::new();
        // The next place that nobody has asked for, and the next that is given to `part`.
        let (mut asked, mut given, mut end) = (0u64, 0u64, false);
        let mut result = Ok(());
        while result.is_ok() || !waiting.is_empty() {
            while !end && result.is_ok() && waiting.len() < ON_THE_WAY {
                let message = Message::default().bytes(&handle).long(asked).number(PART);
                waiting.push_back((self.ask(READ, message)?, asked));
                asked += u64::from(PART);
            }
            self.flush()?;
            let Some((number, at)) = waiting.pop_front() else {
                break;
            };
            match self.answer(number)? {
                // After a failure, or a short part, the rest of the answers is of no use.
                _ if result.is_err() || at != given => {}
                (DATA, content) => {
                    let data = Reader(&content).bytes()?;
                    if data.is_empty() || data.len() > PART as usize {
                        return Err(self.wrong());
                    }
                    given += data.len() as u64;
                    result = part(data);
                    if data.len() < PART as usize {
                        // Allowed also in the middle of a file, so go on from here.
                        while let Some((number, _)) = waiting.pop_front() {
                            self.answer(number)?;
                        }
                        asked = given;
                    }
                }
                (kind, content) if is_end(kind, &content) => end = true,
                (STATUS, content) => result = Err(status(&content)),
                _ => return Err(self.wrong()),
            }
        }
        self.close(&handle)?;
        result
    }

    /// Writes a new file. `part` fills the buffer, and returns zero at the end.
    pub fn write(
        &mut self,
        path: &str,
        mut part: impl FnMut(&mut [u8]) -> Result<usize>,
    ) -> Result<()> {
        let open = Message::default().text(path).number(FOR_NEW_FILE).number(0);
        let handle = self.handle(OPEN, open)?;
        let mut waiting = VecDeque::new();
        let mut buffer = vec![0; PART as usize];
        let (mut at, mut end, mut result) = (0u64, false, Ok(()));
        loop {
            while !end && result.is_ok() && waiting.len() < ON_THE_WAY {
                match part(&mut buffer) {
                    Ok(0) => end = true,
                    Ok(count) => {
                        let message = Message::default().bytes(&handle).long(at);
                        waiting.push_back(self.ask(WRITE, message.bytes(&buffer[..count]))?);
                        at += count as u64;
                    }
                    Err(error) => result = Err(error),
                }
            }
            self.flush()?;
            let Some(number) = waiting.pop_front() else {
                break;
            };
            let answer = self.answer(number)?;
            let written = self.done(&answer);
            result = result.and(written);
        }
        // Some servers report a full disk only here.
        let closed = self.close(&handle);
        result.and(closed)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn damaged_answers_are_errors() {
        assert!(Reader(&[0, 0]).number().is_err());
        assert!(Reader(&[0, 0, 0, 9, 1]).bytes().is_err());
        let endless = Message::default().number(0x8000_0000).number(u32::MAX).0;
        assert!(Reader(&endless).details(String::new()).is_err());
        assert!(matches!(status(&[]), Error::NotUnderstood));
        assert!(matches!(status(&[0, 0, 0, 3]), Error::Denied));
    }

    #[test]
    fn a_program_that_is_not_sftp_is_reported() {
        let mut command = Command::new("cmd.exe");
        command.args(["/c", "echo Permission denied (publickey).>&2"]);
        command.stderr(Stdio::piped());
        let error = Client::start(command).err().unwrap().to_string();
        assert!(error.contains("Permission denied"), "{error}");
        // It ends without a reason.
        let mut command = Command::new("cmd.exe");
        command.args(["/c", "exit 1"]).stderr(Stdio::piped());
        let error = Client::start(command).err().unwrap().to_string();
        assert!(error.contains("does not answer"), "{error}");
        let mut command = Command::new("cmd.exe");
        command.args(["/c", "echo Welcome to this server"]);
        assert!(matches!(Client::start(command), Err(Error::NotUnderstood)));
    }
}
