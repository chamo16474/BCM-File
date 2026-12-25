// Copyright (c) 2026 Buddhimal Chamod Madagedara. All rights reserved.

//! What the helper with administrator rights is asked to do, as its command line.

use std::ffi::{OsStr, OsString};
use std::os::windows::ffi::{OsStrExt, OsStringExt};
use std::path::{Component, Path, PathBuf};

use crate::{Choice, Control, Kind, Operation, Options, items, run};

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Order {
    /// `Kind::Undo` is not possible.
    Files {
        kind: Kind,
        sources: Vec<PathBuf>,
        /// Not used when deleting.
        destination: PathBuf,
    },
    NewFolder(PathBuf, OsString),
    Rename(PathBuf, OsString),
}

/// The exit code of the helper.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[repr(u8)]
pub enum Result {
    Done = 0,
    Failed = 1,
    NotUnderstood = 2,
    /// Something with the same name was there, and stays.
    Skipped = 3,
}

impl Result {
    pub fn from_code(code: u32) -> Self {
        match code {
            0 => Self::Done,
            2 => Self::NotUnderstood,
            3 => Self::Skipped,
            _ => Self::Failed,
        }
    }
}

/// Only full paths without "..", so that the order means the same everywhere.
fn exact(path: &OsStr) -> Option<PathBuf> {
    let path = PathBuf::from(path);
    let plain = path.components().all(|part| part != Component::ParentDir);
    (path.is_absolute() && plain).then_some(path)
}

impl Order {
    pub fn arguments(&self) -> Vec<OsString> {
        match self {
            Self::Files {
                kind,
                sources,
                destination,
            } => {
                let word = match kind {
                    Kind::Copy => "copy",
                    Kind::Move => "move",
                    Kind::DeletePermanently | Kind::Undo => "delete",
                };
                let mut arguments = vec![OsString::from(word)];
                if word != "delete" {
                    arguments.push(destination.clone().into());
                }
                arguments.extend(sources.iter().map(|source| source.clone().into()));
                arguments
            }
            Self::NewFolder(folder, name) => {
                vec!["new-folder".into(), folder.clone().into(), name.clone()]
            }
            Self::Rename(item, name) => vec!["rename".into(), item.clone().into(), name.clone()],
        }
    }

    pub fn parse(mut arguments: impl Iterator<Item = OsString>) -> Option<Self> {
        let word = arguments.next()?;
        let kind = match word.to_str()? {
            "copy" => Kind::Copy,
            "move" => Kind::Move,
            "delete" => Kind::DeletePermanently,
            word @ ("new-folder" | "rename") => {
                let path = exact(&arguments.next()?)?;
                let name = arguments.next()?;
                items::check_name(&name).ok()?;
                let extra = arguments.next().is_some();
                return match word {
                    _ if extra => None,
                    "rename" => Some(Self::Rename(path, name)),
                    _ => Some(Self::NewFolder(path, name)),
                };
            }
            _ => return None,
        };
        let destination = match kind {
            Kind::DeletePermanently => PathBuf::new(),
            _ => exact(&arguments.next()?)?,
        };
        let sources = arguments.map(|source| exact(&source));
        let sources = sources.collect::<Option<Vec<_>>>()?;
        (!sources.is_empty()).then_some(Self::Files {
            kind,
            sources,
            destination,
        })
    }

    /// Never replaces anything.
    pub fn run(self, journals: &Path) -> Result {
        let (kind, sources, destination) = match self {
            Self::NewFolder(folder, name) => {
                return match items::create_folder(&folder, &name) {
                    Ok(_) => Result::Done,
                    Err(items::ItemError::Taken) => Result::Skipped,
                    Err(_) => Result::Failed,
                };
            }
            Self::Rename(item, name) => {
                return match items::rename(&item, &name) {
                    Ok(_) => Result::Done,
                    Err(items::ItemError::Taken) => Result::Skipped,
                    Err(_) => Result::Failed,
                };
            }
            Self::Files {
                kind,
                sources,
                destination,
            } => (kind, sources, destination),
        };
        let operation = Operation::new(kind, sources, destination);
        let (control, options) = (Control::default(), Options::default());
        let report = run(
            &operation,
            journals,
            &control,
            &mut |_| Choice::Skip,
            &options,
        );
        match report {
            Ok(report) if !report.failed.is_empty() => Result::Failed,
            Ok(report) if !report.skipped.is_empty() => Result::Skipped,
            Ok(_) => Result::Done,
            Err(_) => Result::Failed,
        }
    }
}

/// Joins arguments so that `CommandLineToArgvW` and Rust split them the same way again.
pub fn command_line(arguments: &[OsString]) -> OsString {
    const QUOTE: u16 = b'"' as u16;
    const BACKSLASH: u16 = b'\\' as u16;
    let mut line: Vec<u16> = Vec::new();
    for argument in arguments {
        if !line.is_empty() {
            line.push(b' '.into());
        }
        line.push(QUOTE);
        let mut slashes = 0;
        for unit in argument.encode_wide() {
            if unit == QUOTE {
                // Doubles the backslashes before it, and protects the quote itself.
                line.extend(std::iter::repeat_n(BACKSLASH, slashes + 1));
            }
            slashes = if unit == BACKSLASH { slashes + 1 } else { 0 };
            line.push(unit);
        }
        line.extend(std::iter::repeat_n(BACKSLASH, slashes));
        line.push(QUOTE);
    }
    OsString::from_wide(&line)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn orders_survive_the_command_line() {
        let orders = [
            Order::Files {
                kind: Kind::Copy,
                sources: vec![r"C:\a b.txt".into(), r"C:\ක".into()],
                destination: r"C:\".into(),
            },
            Order::Files {
                kind: Kind::DeletePermanently,
                sources: vec![r"\\server\share\x".into()],
                destination: PathBuf::new(),
            },
            Order::NewFolder(r"C:\x".into(), "new one".into()),
            Order::Rename(r"C:\x".into(), "-y".into()),
        ];
        for order in orders {
            let read = Order::parse(order.arguments().into_iter());
            assert_eq!(read, Some(order));
        }
        let parse = |line: &[&str]| Order::parse(line.iter().map(|a| (*a).into()));
        for wrong in [
            &["copy", r"C:\to"][..],
            &["copy", "to", r"C:\a"],
            &["delete", r"C:\a\..\b"],
            &["delete", "a"],
            &["rename", r"C:\a", r"..\b"],
            &["rename", r"C:\a", "b", "c"],
            &["format", r"C:\"],
            &[],
        ] {
            assert_eq!(parse(wrong), None, "{wrong:?}");
        }
    }

    #[test]
    fn arguments_are_quoted() {
        let line = |arguments: &[&str]| {
            let arguments: Vec<OsString> = arguments.iter().map(OsString::from).collect();
            command_line(&arguments).into_string().unwrap()
        };
        assert_eq!(line(&["copy", r"C:\"]), r#""copy" "C:\\""#);
        assert_eq!(line(&[r"a\b c", ""]), r#""a\b c" """#);
        assert_eq!(line(&[r#"a\"b"#]), r#""a\\\"b""#);
    }
}
