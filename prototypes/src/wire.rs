// Copyright (c) 2026 Buddhimal Chamod Madagedara. All rights reserved.

//! Line protocol between the app and the shell host. Strings travel as UTF-16 hex, so
//! any valid Windows file name survives unchanged, including unpaired surrogates.

use std::ffi::{OsStr, OsString};
use std::fmt::Write;
use std::os::windows::ffi::{OsStrExt, OsStringExt};
use std::path::PathBuf;

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Request {
    Query(PathBuf),
    Invoke {
        path: PathBuf,
        id: u32,
    },
    /// Fault injection for the Phase 0 tests.
    Hang,
    /// Fault injection for the Phase 0 tests.
    Crash,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct MenuItem {
    /// `None` for a separator or a submenu.
    pub id: Option<u32>,
    pub depth: u32,
    pub text: String,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Response {
    Item(MenuItem),
    Done,
    Failed(String),
}

impl Request {
    pub fn encode(&self) -> String {
        match self {
            Self::Query(path) => format!("query {}", hex(path.as_os_str())),
            Self::Invoke { path, id } => format!("invoke {id} {}", hex(path.as_os_str())),
            Self::Hang => "hang".to_owned(),
            Self::Crash => "crash".to_owned(),
        }
    }

    pub fn decode(line: &str) -> Option<Self> {
        let words: Vec<&str> = line.split_whitespace().collect();
        Some(match words[..] {
            ["query", path] => Self::Query(unhex(path)?.into()),
            ["invoke", id, path] => Self::Invoke {
                path: unhex(path)?.into(),
                id: id.parse().ok()?,
            },
            ["hang"] => Self::Hang,
            ["crash"] => Self::Crash,
            _ => return None,
        })
    }
}

impl Response {
    pub fn encode(&self) -> String {
        match self {
            Self::Item(item) => {
                let id = item.id.map_or("-".to_owned(), |id| id.to_string());
                format!("item {id} {} {}", item.depth, hex(OsStr::new(&item.text)))
            }
            Self::Done => "done".to_owned(),
            Self::Failed(message) => format!("failed {}", hex(OsStr::new(message))),
        }
    }

    pub fn decode(line: &str) -> Option<Self> {
        // An empty string encodes to nothing, so the last word may be absent.
        let words: Vec<&str> = line.split_whitespace().collect();
        let text = |word: Option<&&str>| {
            Some(
                unhex(word.copied().unwrap_or(""))?
                    .to_string_lossy()
                    .into_owned(),
            )
        };
        Some(match *words.first()? {
            "item" => Self::Item(MenuItem {
                id: match *words.get(1)? {
                    "-" => None,
                    id => Some(id.parse().ok()?),
                },
                depth: words.get(2)?.parse().ok()?,
                text: text(words.get(3))?,
            }),
            "done" => Self::Done,
            "failed" => Self::Failed(text(words.get(1))?),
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

fn unhex(text: &str) -> Option<OsString> {
    let units = text
        .as_bytes()
        .chunks(4)
        .map(|chunk| {
            let digits = std::str::from_utf8(chunk).ok().filter(|d| d.len() == 4)?;
            u16::from_str_radix(digits, 16).ok()
        })
        .collect::<Option<Vec<u16>>>()?;
    Some(OsString::from_wide(&units))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn paths_survive_even_with_unpaired_surrogates() {
        let odd = OsString::from_wide(&[0x43, 0x3a, 0x5c, 0xd800, 0x20, 0x0dc1, 0x0a]);
        let request = Request::Invoke {
            path: odd.into(),
            id: 42,
        };
        assert_eq!(Request::decode(&request.encode()), Some(request));
    }

    #[test]
    fn responses_round_trip() {
        for response in [
            Response::Item(MenuItem {
                id: Some(3),
                depth: 1,
                text: "&Open".into(),
            }),
            Response::Item(MenuItem {
                id: None,
                depth: 0,
                text: String::new(),
            }),
            Response::Failed("Access denied".into()),
            Response::Done,
        ] {
            assert_eq!(Response::decode(&response.encode()), Some(response));
        }
    }

    #[test]
    fn malformed_lines_are_rejected() {
        for line in [
            "",
            "query",
            "query 00g0",
            "query 004",
            "invoke x 0043",
            "delete 0043",
        ] {
            assert_eq!(Request::decode(line), None, "{line}");
        }
    }
}
