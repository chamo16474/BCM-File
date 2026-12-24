// Copyright (c) 2026 Buddhimal Chamod Madagedara. All rights reserved.

//! Line protocol between the app and the shell host. Strings travel as UTF-16 hex, so any
//! valid Windows file name survives unchanged, including unpaired surrogates.

use std::ffi::{OsStr, OsString};
use std::fmt::Write;
use std::os::windows::ffi::{OsStrExt, OsStringExt};
use std::path::PathBuf;

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Request {
    /// Moves items to the Recycle Bin. Never deletes anything permanently.
    Recycle(Vec<PathBuf>),
    /// Moves items out of the Recycle Bin: where they are now, and where they were.
    Restore(Vec<(PathBuf, PathBuf)>),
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
    Refused(Refusal),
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
    pub fn encode(&self) -> String {
        let (word, paths): (_, Vec<&PathBuf>) = match self {
            Self::Recycle(paths) => ("recycle", paths.iter().collect()),
            Self::Restore(pairs) => (
                "restore",
                pairs.iter().flat_map(|(bin, to)| [bin, to]).collect(),
            ),
        };
        let mut line = word.to_owned();
        for path in paths {
            line.push(' ');
            line += &hex(path.as_os_str());
        }
        line
    }

    pub fn decode(line: &str) -> Option<Self> {
        let mut words = line.split_ascii_whitespace();
        let word = words.next()?;
        let paths = words.map(path).collect::<Option<Vec<_>>>()?;
        match word {
            "recycle" => Some(Self::Recycle(paths)),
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
            Self::Refused(refusal) => format!(
                "refused {} {} {}",
                u8::from(refusal.no_bin),
                hex(refusal.path.as_ref()),
                hex(OsStr::new(&refusal.message))
            ),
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
            ["refused", no_bin, item, message] => Self::Refused(Refusal {
                path: path(item)?,
                no_bin: no_bin == "1",
                message: path(message)?.to_string_lossy().into_owned(),
            }),
            ["done"] => Self::Done,
            _ => return None,
        })
    }
}

fn hex(text: &OsStr) -> String {
    let mut out = String::new();
    for unit in text.encode_wide() {
        // Writing to a String cannot fail.
        let _ = write!(out, "{unit:04x}");
    }
    out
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
        ] {
            assert_eq!(Request::decode(&request.encode()), Some(request));
        }
        for response in [
            Response::Recycled {
                original: odd.clone(),
                bin: r"C:\y".into(),
            },
            Response::Restored(odd.clone()),
            Response::Refused(Refusal {
                path: odd,
                no_bin: true,
                message: "In use".into(),
            }),
            Response::Done,
        ] {
            assert_eq!(Response::decode(&response.encode()), Some(response));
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
        ] {
            assert_eq!(Request::decode(line), None, "{line}");
        }
    }
}
