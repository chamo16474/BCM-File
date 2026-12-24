// Copyright (c) 2026 Buddhimal Chamod Madagedara. All rights reserved.

//! Turns names from archives, which anybody may have written, into safe Windows names.

use std::collections::BTreeMap;
use std::ffi::OsStr;

use bcm_ops::items::check_name;

use crate::{Item, Kind};

/// The path inside the destination folder. `None` if it tries to leave that folder, or is empty.
pub(crate) fn clean(raw: &str) -> Option<String> {
    let mut parts = Vec::new();
    for part in raw.split(['/', '\\']) {
        match part {
            "" | "." => {}
            ".." => return None,
            part => parts.push(valid(part)),
        }
    }
    (!parts.is_empty()).then(|| parts.join("/"))
}

/// Replaces what Windows does not allow in a name.
fn valid(part: &str) -> String {
    let mut name: String = part
        .chars()
        .map(|c| {
            if c < ' ' || r#":*?"<>|"#.contains(c) {
                '_'
            } else {
                c
            }
        })
        .collect();
    if name.ends_with(['.', ' ']) {
        name.pop();
        name.push('_');
    }
    while name.encode_utf16().count() > 255 {
        name.pop();
    }
    if check_name(OsStr::new(&name)).is_err() {
        name.insert(0, '_');
    }
    name
}

/// True if `path` is `folder` itself or lies in it. Every path lies in the empty folder.
pub fn inside(path: &str, folder: &str) -> bool {
    folder.is_empty()
        || path
            .strip_prefix(folder)
            .is_some_and(|rest| rest.is_empty() || rest.starts_with('/'))
}

/// What a folder of the archive holds, with folders that the archive only implies.
pub fn children(items: &[Item], folder: &str) -> Vec<Item> {
    let start = if folder.is_empty() {
        0
    } else {
        folder.len() + 1
    };
    let mut found: BTreeMap<&str, Item> = BTreeMap::new();
    for item in items {
        if !inside(&item.path, folder) || item.path.len() <= start {
            continue;
        }
        let rest = &item.path[start..];
        let name = rest.split('/').next().unwrap_or(rest);
        if name.len() == rest.len() {
            found.insert(name, item.clone());
        } else {
            found.entry(name).or_insert_with(|| Item {
                path: item.path[..start + name.len()].to_owned(),
                kind: Kind::Folder,
                size: 0,
                modified: None,
                encrypted: false,
            });
        }
    }
    found.into_values().collect()
}
