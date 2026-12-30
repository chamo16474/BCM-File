// Copyright (c) 2026 Buddhimal Chamod Madagedara. All rights reserved.

//! Line protocol between the app and the shell host. Strings travel as UTF-16 hex, so any
//! valid Windows file name survives unchanged, including unpaired surrogates.

use std::ffi::{OsStr, OsString};
use std::fmt::Write;
use std::os::windows::ffi::{OsStrExt, OsStringExt};
use std::path::{Path, PathBuf};

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Request {
    /// Ends the request that runs, after the item that it is busy with. Has no answer of its own.
    Stop,
    /// Moves items to the Recycle Bin. Never deletes anything permanently.
    Recycle(Vec<PathBuf>),
    /// Moves items out of the Recycle Bin: where they are now, and where they were.
    Restore(Vec<(PathBuf, PathBuf)>),
    /// Lists what is in the Recycle Bin.
    Bin,
    /// Deletes items of the Recycle Bin for good.
    RemoveFromBin(Vec<PathBuf>),
    /// Deletes everything in the Recycle Bin for good.
    EmptyBin,
    /// Reads Explorer's context menu for these items.
    Menu(Vec<PathBuf>),
    /// Reads the menu of the empty space in this folder.
    FolderMenu(PathBuf),
    /// Runs an item of one of these menus.
    Invoke {
        /// Of the empty space in the folder, which is then the only path.
        inside: bool,
        paths: Vec<PathBuf>,
        id: u32,
        text: String,
    },
    Properties(Vec<PathBuf>),
    /// Asks Windows to eject a drive, if Windows offers that for it.
    Eject(PathBuf),
    OpenWith(PathBuf),
    /// With the drive, such as "Z:".
    Network(NetworkAction, PathBuf),
    /// Gives a shared folder a drive letter.
    MapDrive(Mapping),
    /// A picture of the content, at least this wide or high if there is one of that size.
    Thumbnail(PathBuf, u32),
    /// Like `Thumbnail`, but only what Windows has already stored. Never reads the file, so it
    /// is safe for files that are only online.
    StoredThumbnail(PathBuf, u32),
    /// The icon of this very file, such as a program or a shortcut.
    Icon(PathBuf, u32),
    /// The icon of the program that opens files with this ending, in this size. Needs no file
    /// of this type and reads none.
    AppIcon(String, u32),
    /// The programs for files with this ending, as menu items.
    Apps(String),
    /// Opens files with the program that has this `verb` in that list.
    OpenIn(String, Vec<PathBuf>),
    /// What Windows and installed programs know about a file.
    Facts(PathBuf),
    /// Shows the dialog of Windows that sends files to people and apps.
    Share(Vec<PathBuf>),
    /// Copies the items on the clipboard into this folder, which must be empty.
    Paste(PathBuf),
    /// A page of a document, counted from zero, with the length of its longer side.
    Page(PathBuf, u32, u32),
}

/// Rows from top to bottom, four bytes per pixel: blue, green, red and opacity.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Picture {
    pub width: u32,
    pub height: u32,
    pub bytes: Vec<u8>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Mapping {
    /// Such as `\\server\share`, or a folder in it.
    pub folder: PathBuf,
    /// Such as "Z:".
    pub letter: String,
    /// Windows connects it again the next time that the user signs in.
    pub lasting: bool,
    /// Windows asks for a user name even if the one of this user would do.
    pub other_user: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum NetworkAction {
    Reconnect,
    Disconnect,
    /// Asks for a user name and a password for a server, such as `\\server`.
    SignIn,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct MenuItem {
    /// `None` for a separator or a submenu.
    pub id: Option<u32>,
    pub depth: u32,
    pub enabled: bool,
    pub submenu: bool,
    pub text: String,
    /// A name that does not depend on the language. Many items have none.
    pub verb: String,
    pub icon: Option<Picture>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct BinItem {
    /// Its name in the Recycle Bin, for `Request::Restore`.
    pub bin: PathBuf,
    /// Where it was.
    pub original: PathBuf,
    /// As Windows counts: 100 nanoseconds since 1601.
    pub deleted: u64,
    pub size: u64,
    pub folder: bool,
}

/// One answer per item, then `Done`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Response {
    Recycled {
        original: PathBuf,
        /// Its name in the Recycle Bin, for `Request::Restore`.
        bin: PathBuf,
    },
    Restored(PathBuf),
    /// Deleted from the Recycle Bin for good.
    Removed(PathBuf),
    InBin(BinItem),
    /// A drive whose Recycle Bin cannot be read. Empty if it is about some items.
    Unreadable {
        place: PathBuf,
        message: String,
    },
    /// The work goes on, but there is nothing to say yet.
    Busy,
    Refused(Refusal),
    Item(MenuItem),
    /// The name and the value, in the language of Windows.
    Fact(String, String),
    Picture(Picture),
    /// How many pages the document has.
    Pages(u32),
    /// The whole request failed.
    Failed(String),
    Done,
}

/// An item that was left as it is.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Refusal {
    pub path: PathBuf,
    /// Windows would have deleted it permanently.
    pub no_bin: bool,
    pub message: String,
}

impl Request {
    /// True if it stops between two items when it is told to.
    pub fn can_stop(&self) -> bool {
        matches!(
            self,
            Self::Recycle(_) | Self::Restore(_) | Self::RemoveFromBin(_)
        )
    }

    /// The file whose content is needed for the answer. Such a request would download a file
    /// that is only online.
    pub fn reads(&self) -> Option<&Path> {
        match self {
            Self::Thumbnail(path, _)
            | Self::Icon(path, _)
            | Self::Facts(path)
            | Self::Page(path, ..) => Some(path),
            _ => None,
        }
    }

    pub fn encode(&self) -> String {
        let (mut line, paths): (_, Vec<&PathBuf>) = match self {
            Self::Stop => return "stop".to_owned(),
            Self::Recycle(paths) => ("recycle".to_owned(), paths.iter().collect()),
            Self::Restore(pairs) => (
                "restore".to_owned(),
                pairs.iter().flat_map(|(bin, to)| [bin, to]).collect(),
            ),
            Self::Bin => return "bin".to_owned(),
            Self::EmptyBin => return "empty-bin".to_owned(),
            Self::RemoveFromBin(paths) => ("remove-from-bin".to_owned(), paths.iter().collect()),
            Self::Menu(paths) => ("menu".to_owned(), paths.iter().collect()),
            Self::FolderMenu(path) => ("folder-menu".to_owned(), vec![path]),
            Self::Facts(path) => ("facts".to_owned(), vec![path]),
            Self::Share(paths) => ("share".to_owned(), paths.iter().collect()),
            Self::Icon(path, size) => (format!("icon {size}"), vec![path]),
            Self::AppIcon(ending, size) => {
                return format!("app-icon {size} {}", word(OsStr::new(ending)));
            }
            Self::Apps(ending) => return format!("apps {}", word(OsStr::new(ending))),
            Self::OpenIn(app, paths) => (
                format!("open-in {}", word(OsStr::new(app))),
                paths.iter().collect(),
            ),
            Self::Invoke {
                inside,
                paths,
                id,
                text,
            } => (
                format!(
                    "invoke {} {id:04x} {}",
                    u8::from(*inside),
                    word(OsStr::new(text))
                ),
                paths.iter().collect(),
            ),
            Self::Properties(paths) => ("properties".to_owned(), paths.iter().collect()),
            Self::Paste(folder) => ("paste".to_owned(), vec![folder]),
            Self::OpenWith(path) => ("open-with".to_owned(), vec![path]),
            Self::Eject(drive) => ("eject".to_owned(), vec![drive]),
            Self::Network(action, drive) => {
                let word = match action {
                    NetworkAction::Reconnect => "reconnect",
                    NetworkAction::Disconnect => "disconnect",
                    NetworkAction::SignIn => "sign-in",
                };
                (word.to_owned(), vec![drive])
            }
            Self::MapDrive(mapping) => (
                format!(
                    "map-drive {} {} {}",
                    u8::from(mapping.lasting),
                    u8::from(mapping.other_user),
                    word(OsStr::new(&mapping.letter))
                ),
                vec![&mapping.folder],
            ),
            Self::Page(path, page, size) => (format!("page {page} {size}"), vec![path]),
            Self::Thumbnail(path, size) => (format!("thumbnail {size}"), vec![path]),
            Self::StoredThumbnail(path, size) => (format!("stored-thumbnail {size}"), vec![path]),
        };
        for path in paths {
            line.push(' ');
            line += &hex(path.as_os_str());
        }
        line
    }

    pub fn decode(line: &str) -> Option<Self> {
        let mut words = line.split_ascii_whitespace();
        let word = words.next()?;
        if word == "invoke" {
            return Some(Self::Invoke {
                inside: words.next()? == "1",
                id: u32::from_str_radix(words.next()?, 16).ok()?,
                text: text(words.next()?)?,
                paths: words.map(path).collect::<Option<_>>()?,
            });
        }
        if word == "map-drive" {
            return Some(Self::MapDrive(Mapping {
                lasting: words.next()? == "1",
                other_user: words.next()? == "1",
                letter: text(words.next()?)?,
                folder: path(words.next()?)?,
            }));
        }
        if word == "page" {
            let (page, size) = (words.next()?.parse().ok()?, words.next()?.parse().ok()?);
            return Some(Self::Page(path(words.next()?)?, page, size));
        }
        if word == "apps" {
            return text(words.next()?).map(Self::Apps);
        }
        if word == "open-in" {
            let app = text(words.next()?)?;
            let paths = words.map(path).collect::<Option<_>>()?;
            return Some(Self::OpenIn(app, paths));
        }
        if word == "app-icon" {
            let size = words.next()?.parse().ok()?;
            return Some(Self::AppIcon(text(words.next()?)?, size));
        }
        if matches!(word, "thumbnail" | "stored-thumbnail" | "icon") {
            let (size, path) = (words.next()?.parse().ok()?, path(words.next()?)?);
            return Some(match word {
                "icon" => Self::Icon(path, size),
                "stored-thumbnail" => Self::StoredThumbnail(path, size),
                _ => Self::Thumbnail(path, size),
            });
        }
        let mut paths = words.map(path).collect::<Option<Vec<_>>>()?;
        match word {
            "stop" if paths.is_empty() => Some(Self::Stop),
            "recycle" => Some(Self::Recycle(paths)),
            "bin" if paths.is_empty() => Some(Self::Bin),
            // Without this, a damaged line with paths could empty everything.
            "empty-bin" if paths.is_empty() => Some(Self::EmptyBin),
            "remove-from-bin" => Some(Self::RemoveFromBin(paths)),
            "menu" => Some(Self::Menu(paths)),
            "share" => Some(Self::Share(paths)),
            "folder-menu" if paths.len() == 1 => paths.pop().map(Self::FolderMenu),
            "facts" if paths.len() == 1 => paths.pop().map(Self::Facts),
            "properties" => Some(Self::Properties(paths)),
            "reconnect" if paths.len() == 1 => {
                Some(Self::Network(NetworkAction::Reconnect, paths.pop()?))
            }
            "disconnect" if paths.len() == 1 => {
                Some(Self::Network(NetworkAction::Disconnect, paths.pop()?))
            }
            "sign-in" if paths.len() == 1 => {
                Some(Self::Network(NetworkAction::SignIn, paths.pop()?))
            }
            "paste" if paths.len() == 1 => paths.pop().map(Self::Paste),
            "open-with" if paths.len() == 1 => paths.pop().map(Self::OpenWith),
            "eject" if paths.len() == 1 => paths.pop().map(Self::Eject),
            "restore" => {
                let (pairs, rest) = paths.as_chunks::<2>();
                rest.is_empty().then(|| {
                    let pairs = pairs.iter().cloned();
                    Self::Restore(pairs.map(|[bin, to]| (bin, to)).collect())
                })
            }
            _ => None,
        }
    }
}

impl Response {
    pub fn encode(&self) -> String {
        match self {
            Self::Recycled { original, bin } => {
                format!("recycled {} {}", hex(original.as_ref()), hex(bin.as_ref()))
            }
            Self::Restored(path) => format!("restored {}", hex(path.as_ref())),
            Self::Removed(path) => format!("removed {}", hex(path.as_ref())),
            Self::InBin(item) => format!(
                "in-bin {} {} {} {} {}",
                item.deleted,
                item.size,
                u8::from(item.folder),
                hex(item.bin.as_ref()),
                hex(item.original.as_ref())
            ),
            Self::Unreadable { place, message } => {
                format!(
                    "unreadable {} {}",
                    word(place.as_ref()),
                    word(OsStr::new(message))
                )
            }
            Self::Busy => "busy".to_owned(),
            Self::Refused(refusal) => format!(
                "refused {} {} {}",
                u8::from(refusal.no_bin),
                hex(refusal.path.as_ref()),
                word(OsStr::new(&refusal.message))
            ),
            Self::Item(item) => format!(
                "item {} {} {} {} {} {} {}",
                item.id.map_or("-".to_owned(), |id| id.to_string()),
                item.depth,
                u8::from(item.enabled),
                u8::from(item.submenu),
                word(OsStr::new(&item.text)),
                word(OsStr::new(&item.verb)),
                item.icon.as_ref().map_or("-".to_owned(), digits)
            ),
            Self::Fact(name, value) => {
                format!(
                    "fact {} {}",
                    word(OsStr::new(name)),
                    word(OsStr::new(value))
                )
            }
            Self::Pages(count) => format!("pages {count}"),
            Self::Picture(picture) => format!("picture {}", digits(picture)),
            Self::Failed(message) => format!("failed {}", word(OsStr::new(message))),
            Self::Done => "done".to_owned(),
        }
    }

    pub fn decode(line: &str) -> Option<Self> {
        let words: Vec<&str> = line.split_ascii_whitespace().collect();
        Some(match words[..] {
            ["recycled", original, bin] => Self::Recycled {
                original: path(original)?,
                bin: path(bin)?,
            },
            ["restored", to] => Self::Restored(path(to)?),
            ["removed", from] => Self::Removed(path(from)?),
            ["in-bin", deleted, size, folder, bin, original] => Self::InBin(BinItem {
                bin: path(bin)?,
                original: path(original)?,
                deleted: deleted.parse().ok()?,
                size: size.parse().ok()?,
                folder: folder == "1",
            }),
            ["unreadable", place, message] => Self::Unreadable {
                place: match place {
                    "-" => PathBuf::new(),
                    place => path(place)?,
                },
                message: text(message)?,
            },
            ["busy"] => Self::Busy,
            ["refused", no_bin, item, message] => Self::Refused(Refusal {
                path: path(item)?,
                no_bin: no_bin == "1",
                message: text(message)?,
            }),
            [
                "item",
                id,
                depth,
                enabled,
                submenu,
                label,
                verb,
                ref icon @ ..,
            ] => Self::Item(MenuItem {
                id: match id {
                    "-" => None,
                    id => Some(id.parse().ok()?),
                },
                depth: depth.parse().ok()?,
                enabled: enabled == "1",
                submenu: submenu == "1",
                text: text(label)?,
                verb: text(verb)?,
                icon: match icon {
                    ["-"] => None,
                    [width, height, digits] => Some(picture(width, height, digits)?),
                    _ => return None,
                },
            }),
            ["fact", name, value] => Self::Fact(text(name)?, text(value)?),
            ["picture", width, height, digits] => Self::Picture(picture(width, height, digits)?),
            ["pages", count] => Self::Pages(count.parse().ok()?),
            ["failed", message] => Self::Failed(text(message)?),
            ["done"] => Self::Done,
            _ => return None,
        })
    }
}

/// The size and the bytes of a picture, as three words.
fn digits(picture: &Picture) -> String {
    const DIGITS: &[u8; 16] = b"0123456789abcdef";
    let mut line = format!("{} {} ", picture.width, picture.height);
    line.reserve(picture.bytes.len() * 2);
    for byte in &picture.bytes {
        line.push(DIGITS[usize::from(byte >> 4)] as char);
        line.push(DIGITS[usize::from(byte & 15)] as char);
    }
    line
}

fn picture(width: &str, height: &str, digits: &str) -> Option<Picture> {
    let digit = |c: u8| (c as char).to_digit(16);
    let bytes = digits.as_bytes().as_chunks::<2>().0.iter();
    let bytes: Vec<u8> = bytes
        .map(|pair| Some((digit(pair[0])? * 16 + digit(pair[1])?) as u8))
        .collect::<Option<_>>()?;
    let (width, height): (u32, u32) = (width.parse().ok()?, height.parse().ok()?);
    let needed = u64::from(width) * u64::from(height) * 4;
    (needed != 0 && needed == bytes.len() as u64).then_some(Picture {
        width,
        height,
        bytes,
    })
}

fn hex(text: &OsStr) -> String {
    let mut out = String::new();
    for unit in text.encode_wide() {
        // Writing to a String cannot fail.
        let _ = write!(out, "{unit:04x}");
    }
    out
}

/// Like `hex`, but an empty string is still a word.
fn word(text: &OsStr) -> String {
    if text.is_empty() {
        "-".to_owned()
    } else {
        hex(text)
    }
}

fn text(word: &str) -> Option<String> {
    if word == "-" {
        return Some(String::new());
    }
    Some(path(word)?.to_string_lossy().into_owned())
}

fn path(text: &str) -> Option<PathBuf> {
    let (chunks, []) = text.as_bytes().as_chunks::<4>() else {
        return None;
    };
    let units = chunks
        .iter()
        .map(|digits| u16::from_str_radix(std::str::from_utf8(digits).ok()?, 16).ok())
        .collect::<Option<Vec<u16>>>()?;
    Some(OsString::from_wide(&units).into())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn everything_survives_the_way() {
        let odd: PathBuf =
            OsString::from_wide(&[0x43, 0x3a, 0x5c, 0xd800, 0x20, 0x0dc1, 0x0a]).into();
        for request in [
            Request::Recycle(vec![odd.clone(), r"C:\b c".into()]),
            Request::Restore(vec![(odd.clone(), r"C:\x".into())]),
            Request::Bin,
            Request::EmptyBin,
            Request::RemoveFromBin(vec![odd.clone(), r"C:\b c".into()]),
            Request::Menu(vec![odd.clone()]),
            Request::FolderMenu(odd.clone()),
            Request::Facts(odd.clone()),
            Request::Share(vec![odd.clone(), r"C:\x".into()]),
            Request::Apps("txt".into()),
            Request::OpenIn(r"C:\b c.exe".into(), vec![odd.clone()]),
            Request::Icon(odd.clone(), 64),
            Request::AppIcon("docx".into(), 40),
            Request::AppIcon(String::new(), 192),
            Request::Invoke {
                inside: true,
                paths: vec![odd.clone(), r"C:\x".into()],
                id: 0x7fff,
                text: "Zip & send".into(),
            },
            Request::Properties(vec![odd.clone()]),
            Request::Eject(odd.clone()),
            Request::OpenWith(odd.clone()),
            Request::Paste(odd.clone()),
            Request::Thumbnail(odd.clone(), 256),
            Request::StoredThumbnail(odd.clone(), 256),
            Request::Page(odd.clone(), 3, 900),
            Request::Stop,
            Request::MapDrive(Mapping {
                folder: r"\\server\my share\ගොනු".into(),
                letter: "Z:".to_owned(),
                lasting: true,
                other_user: false,
            }),
            Request::Network(NetworkAction::Reconnect, "Z:".into()),
            Request::Network(NetworkAction::Disconnect, "Z:".into()),
            Request::Network(NetworkAction::SignIn, r"\\server".into()),
        ] {
            assert_eq!(Request::decode(&request.encode()), Some(request));
        }
        for response in [
            Response::Recycled {
                original: odd.clone(),
                bin: r"C:\y".into(),
            },
            Response::Restored(odd.clone()),
            Response::Removed(odd.clone()),
            Response::InBin(BinItem {
                bin: r"C:\y".into(),
                original: odd.clone(),
                deleted: u64::MAX,
                size: 5_000_000_000,
                folder: true,
            }),
            Response::Unreadable {
                place: PathBuf::new(),
                message: "2 items".into(),
            },
            Response::Unreadable {
                place: r"D:\".into(),
                message: String::new(),
            },
            Response::Busy,
            Response::Refused(Refusal {
                path: odd,
                no_bin: true,
                message: "In use".into(),
            }),
            Response::Item(MenuItem {
                id: None,
                depth: 1,
                enabled: true,
                submenu: false,
                text: String::new(),
                verb: String::new(),
                icon: None,
            }),
            Response::Fact("Camera".into(), String::new()),
            Response::Item(MenuItem {
                id: Some(7),
                depth: 0,
                enabled: false,
                submenu: false,
                text: "සිංහල".into(),
                verb: "print".into(),
                icon: Some(Picture {
                    width: 1,
                    height: 1,
                    bytes: vec![1, 2, 3, 4],
                }),
            }),
            Response::Failed("no".into()),
            Response::Pages(12),
            Response::Picture(Picture {
                width: 2,
                height: 1,
                bytes: vec![0, 1, 0x7f, 0x80, 0xfe, 0xff, 9, 10],
            }),
            Response::Done,
        ] {
            assert_eq!(Response::decode(&response.encode()), Some(response));
        }
    }

    #[test]
    fn requests_that_read_a_file_are_known() {
        let file = PathBuf::from(r"C:\a.jpg");
        for request in [
            Request::Thumbnail(file.clone(), 256),
            Request::Icon(file.clone(), 64),
            Request::Facts(file.clone()),
            Request::Page(file.clone(), 0, 900),
        ] {
            assert_eq!(request.reads(), Some(file.as_path()), "{request:?}");
        }
        for request in [
            Request::StoredThumbnail(file.clone(), 256),
            Request::AppIcon("jpg".into(), 64),
            Request::Properties(vec![file]),
        ] {
            assert_eq!(request.reads(), None, "{request:?}");
        }
    }

    #[test]
    fn malformed_lines_are_rejected() {
        for line in [
            "",
            "recycle 00g0",
            "recycle 004",
            "restore 0043",
            "delete 0043",
            "empty-bin 0043",
            "bin 0043",
        ] {
            assert_eq!(Request::decode(line), None, "{line}");
        }
    }
}
