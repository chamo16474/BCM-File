// Copyright (c) 2026 Buddhimal Chamod Madagedara. All rights reserved.

//! What every kind of server and device can do, so that copying and browsing are the same.

use std::process::Command;
use std::time::SystemTime;

use crate::sftp::Sftp;
use crate::{Error, Result};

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
    /// Free and all bytes, for the storage of a phone.
    pub room: Option<(u64, u64)>,
}

impl Item {
    pub(crate) fn folder(name: &str) -> Self {
        Self {
            name: name.to_owned(),
            kind: Kind::Folder,
            size: 0,
            modified: None,
            leads_to_folder: true,
            room: None,
        }
    }

    pub(crate) fn file(name: &str, size: u64, modified: Option<SystemTime>) -> Self {
        Self {
            name: name.to_owned(),
            kind: Kind::File,
            size,
            modified,
            leads_to_folder: false,
            room: None,
        }
    }
}

/// Gets the content of a file in order, and can stop it.
pub(crate) type Take<'a> = &'a mut dyn FnMut(&[u8]) -> Result<()>;
/// Fills the buffer, and returns zero at the end.
pub(crate) type Give<'a> = &'a mut dyn FnMut(&mut [u8]) -> Result<usize>;

/// Paths begin with `/` and have no `/` at the end.
pub(crate) trait Storage: Send {
    /// A failure of the connection itself makes all later calls fail, too.
    fn is_broken(&self) -> bool;
    /// The full form of a path. "." is the folder in which the user starts.
    fn full_path(&mut self, path: &str) -> Result<String>;
    /// Details of the item itself, not of what a link points to.
    fn details(&mut self, path: &str) -> Result<Item>;
    /// The items of a folder, and the number of those with a name that Windows cannot write.
    fn list(&mut self, folder: &str) -> Result<(Vec<Item>, usize)>;
    fn make_folder(&mut self, path: &str) -> Result<()>;
    /// Only empty folders.
    fn remove_folder(&mut self, path: &str) -> Result<()>;
    /// A file, or a link itself.
    fn remove_file(&mut self, path: &str) -> Result<()>;
    /// `Client` has already asked whether the new name is free.
    fn rename(&mut self, from: &str, to: &str) -> Result<()>;
    fn set_modified(&mut self, path: &str, time: SystemTime) -> Result<()>;
    fn read(&mut self, path: &str, take: Take) -> Result<()>;
    /// Writes a new file. `size` is what the file had at the start.
    fn write(&mut self, path: &str, size: u64, give: Give) -> Result<()>;
    /// Whether a file only appears when it is complete, so that it needs no temporary name.
    fn is_whole(&self) -> bool {
        false
    }
    /// Whether the server can still create a file shortly after its upload was given up,
    /// because every request goes its own way.
    fn is_late(&self) -> bool {
        false
    }
}

/// One connection to a server or device.
pub struct Client(Box<dyn Storage>);

impl Client {
    pub(crate) fn new(storage: impl Storage + 'static) -> Self {
        Self(Box::new(storage))
    }

    /// `command` must start a program that speaks SFTP over its input and output.
    pub fn start(command: Command) -> Result<Self> {
        Sftp::start(command).map(Self::new)
    }

    pub fn is_broken(&self) -> bool {
        self.0.is_broken()
    }

    pub(crate) fn is_whole(&self) -> bool {
        self.0.is_whole()
    }

    pub(crate) fn is_late(&self) -> bool {
        self.0.is_late()
    }

    pub fn full_path(&mut self, path: &str) -> Result<String> {
        self.0.full_path(path)
    }

    pub fn details(&mut self, path: &str) -> Result<Item> {
        self.0.details(path)
    }

    pub fn exists(&mut self, path: &str) -> Result<bool> {
        match self.details(path) {
            Ok(_) => Ok(true),
            Err(Error::NotFound) => Ok(false),
            Err(error) => Err(error),
        }
    }

    pub fn list(&mut self, folder: &str) -> Result<(Vec<Item>, usize)> {
        self.0.list(folder)
    }

    pub fn make_folder(&mut self, path: &str) -> Result<()> {
        self.0.make_folder(path)
    }

    pub fn remove_folder(&mut self, path: &str) -> Result<()> {
        self.0.remove_folder(path)
    }

    pub fn remove_file(&mut self, path: &str) -> Result<()> {
        self.0.remove_file(path)
    }

    /// Fails if there is something with the new name.
    pub fn rename(&mut self, from: &str, to: &str) -> Result<()> {
        // Many servers see "a" and "A" as the same, and changing that must be possible.
        let same = from.to_lowercase() == to.to_lowercase();
        if !same && self.exists(to)? {
            return Err(Error::Refused("this name is there already".to_owned()));
        }
        if same && from != to && self.exists(to)? {
            // Either the same item, or another one on a server that tells them apart.
            let (parent, name) = split(to);
            if self.list(parent)?.0.iter().any(|item| item.name == name) {
                return Err(Error::Refused("this name is there already".to_owned()));
            }
        }
        self.0.rename(from, to)
    }

    pub fn set_modified(&mut self, path: &str, time: SystemTime) -> Result<()> {
        self.0.set_modified(path, time)
    }

    pub fn read(&mut self, path: &str, mut take: impl FnMut(&[u8]) -> Result<()>) -> Result<()> {
        self.0.read(path, &mut take)
    }

    pub fn write(
        &mut self,
        path: &str,
        size: u64,
        mut give: impl FnMut(&mut [u8]) -> Result<usize>,
    ) -> Result<()> {
        self.0.write(path, size, &mut give)
    }
}

/// The folder, which is at least "/", and the name.
pub(crate) fn split(path: &str) -> (&str, &str) {
    match path.trim_end_matches('/').rsplit_once('/') {
        Some(("", name)) => ("/", name),
        Some((folder, name)) => (folder, name),
        None => ("/", path),
    }
}

/// Fills the buffer as far as the file goes.
pub(crate) fn fill(give: Give, buffer: &mut [u8]) -> Result<usize> {
    let mut filled = 0;
    while filled < buffer.len() {
        match give(&mut buffer[filled..])? {
            0 => break,
            count => filled += count,
        }
    }
    Ok(filled)
}

pub(crate) fn changed() -> Error {
    Error::Local("the file changed while it was copied".to_owned())
}
