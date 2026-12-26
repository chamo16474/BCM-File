// Copyright (c) 2026 Buddhimal Chamod Madagedara. All rights reserved.

//! Copies files and folders between a server and this computer, and deletes on the server.
//! Nothing is ever replaced: a taken name gets a number. A file gets its real name only when
//! it is complete.

use std::fs::{self, File};
use std::io::{ErrorKind, Read, Write};
use std::path::{Path, PathBuf};
use std::time::Duration;

use bcm_ops::Control;
use bcm_ops::items::move_to_free_name;

use crate::storage::changed;
use crate::{Client, Error, Item, Kind, Result};

const DEEPEST: usize = 100;

#[derive(Debug, Default, PartialEq, Eq)]
pub struct Transfer {
    pub files: u64,
    /// What was not copied or deleted, and why.
    pub problems: Vec<String>,
    /// The new names of what was asked for.
    pub results: Vec<String>,
    /// The other side has another date for them. Common for some kinds of servers.
    pub undated: u64,
}

fn local(error: std::io::Error) -> Error {
    Error::Local(error.to_string())
}

/// Whether nothing after this can work either.
fn is_final(client: &Client, error: &Error) -> bool {
    client.is_broken() || matches!(error, Error::Cancelled)
}

/// "a.txt", "a (2).txt" and so on.
fn numbered(name: &str, number: usize) -> String {
    if number == 1 {
        return name.to_owned();
    }
    match name.rfind('.').filter(|at| *at > 0) {
        Some(at) => format!("{} ({number}){}", &name[..at], &name[at..]),
        None => format!("{name} ({number})"),
    }
}

fn join(folder: &str, name: &str) -> String {
    format!("{}/{name}", folder.trim_end_matches('/'))
}

fn part_name(number: usize) -> String {
    format!(".bcm-{}-{number}.part", std::process::id())
}

/// Copies from the server into a folder of this computer.
pub fn download(
    client: &mut Client,
    sources: &[String],
    to: &Path,
    control: &Control,
) -> Result<Transfer> {
    let mut done = Transfer::default();
    for source in sources {
        let result = client
            .details(source)
            .and_then(|item| get(client, source, &item, to, control, &mut done, 0));
        match result {
            Ok(Some(name)) => done.results.push(name),
            Ok(None) => {}
            Err(error) if is_final(client, &error) => return Err(error),
            Err(error) => done.problems.push(format!("{source}: {error}")),
        }
    }
    Ok(done)
}

fn get(
    client: &mut Client,
    source: &str,
    item: &Item,
    to: &Path,
    control: &Control,
    done: &mut Transfer,
    depth: usize,
) -> Result<Option<String>> {
    if !crate::server::is_usable(&item.name) {
        done.problems
            .push(format!("{source}: Windows cannot use this name"));
        return Ok(None);
    }
    match item.kind {
        Kind::Folder if depth < DEEPEST => {
            let (path, name) = new_folder(to, &item.name)?;
            let (items, unusable) = client.list(source)?;
            if unusable > 0 {
                let text = format!("{source}: Windows cannot use {unusable} names in it");
                done.problems.push(text);
            }
            for item in items {
                let source = join(source, &item.name);
                match get(client, &source, &item, &path, control, done, depth + 1) {
                    Ok(_) => {}
                    Err(error) if is_final(client, &error) => return Err(error),
                    Err(error) => done.problems.push(format!("{source}: {error}")),
                }
            }
            Ok(Some(name))
        }
        Kind::File => get_file(client, source, item, to, control, done).map(Some),
        kind => {
            let what = match kind {
                Kind::Folder => "it is too deep",
                Kind::Link => "links are not followed",
                _ => "it is not a file",
            };
            done.problems.push(format!("{source}: {what}"));
            Ok(None)
        }
    }
}

fn new_folder(to: &Path, name: &str) -> Result<(PathBuf, String)> {
    for number in 1..10_000 {
        let name = numbered(name, number);
        let path = to.join(&name);
        match fs::create_dir(&path) {
            Ok(()) => return Ok((path, name)),
            Err(error) if error.kind() == ErrorKind::AlreadyExists => {}
            Err(error) => return Err(local(error)),
        }
    }
    Err(Error::Local("there are too many of this name".to_owned()))
}

fn get_file(
    client: &mut Client,
    source: &str,
    item: &Item,
    to: &Path,
    control: &Control,
    done: &mut Transfer,
) -> Result<String> {
    let part = to.join(part_name(done.files as usize));
    let mut file = File::create_new(&part).map_err(local)?;
    let mut size = 0;
    let read = client.read(source, |data| {
        size += data.len() as u64;
        file.write_all(data).map_err(local)?;
        match control.advance(data.len() as u64) {
            true => Ok(()),
            false => Err(Error::Cancelled),
        }
    });
    let finish = || {
        read?;
        if let Some(time) = item.modified {
            file.set_modified(time).map_err(local)?;
        }
        file.sync_all().map_err(local)?;
        drop(file);
        let copy = move_to_free_name(&part, to, item.name.as_ref())
            .map_err(|error| Error::Local(error.to_string()))?;
        let name = copy.file_name().unwrap_or_default();
        Ok(name.to_string_lossy().into_owned())
    };
    let result = finish();
    if result.is_err() {
        // Made above, so it is ours.
        let _ = fs::remove_file(&part);
    } else {
        done.files += 1;
        if size != item.size {
            let text = "it changed while it was copied, so look at it again";
            done.problems.push(format!("{source}: {text}"));
        }
    }
    result
}

/// Copies from this computer into a folder of the server.
pub fn upload(
    client: &mut Client,
    sources: &[PathBuf],
    to: &str,
    control: &Control,
) -> Result<Transfer> {
    let mut done = Transfer::default();
    for source in sources {
        match put(client, source, to, control, &mut done, 0) {
            Ok(Some(name)) => done.results.push(name),
            Ok(None) => {}
            Err(error) if is_final(client, &error) => return Err(error),
            Err(error) => done.problems.push(format!("{}: {error}", source.display())),
        }
    }
    Ok(done)
}

/// A file that is only online is downloaded by Windows, because the user has asked for a copy.
fn put(
    client: &mut Client,
    source: &Path,
    to: &str,
    control: &Control,
    done: &mut Transfer,
    depth: usize,
) -> Result<Option<String>> {
    let mut skip = |why: &str| {
        done.problems.push(format!("{}: {why}", source.display()));
        Ok(None)
    };
    let details = fs::symlink_metadata(source).map_err(local)?;
    let Some(name) = source.file_name().and_then(|name| name.to_str()) else {
        return skip("this name cannot be sent");
    };
    if details.is_symlink() {
        return skip("links are not followed");
    }
    if details.is_file() {
        return put_file(client, source, name, to, control, done).map(Some);
    }
    if depth >= DEEPEST {
        return skip("it is too deep");
    }
    let name = free_name(client, to, name)?;
    let folder = join(to, &name);
    client.make_folder(&folder)?;
    for entry in fs::read_dir(source).map_err(local)? {
        let path = entry.map_err(local)?.path();
        match put(client, &path, &folder, control, done, depth + 1) {
            Ok(_) => {}
            Err(error) if is_final(client, &error) => return Err(error),
            Err(error) => done.problems.push(format!("{}: {error}", path.display())),
        }
    }
    Ok(Some(name))
}

fn free_name(client: &mut Client, folder: &str, name: &str) -> Result<String> {
    for number in 1..1000 {
        let name = numbered(name, number);
        if !client.exists(&join(folder, &name))? {
            return Ok(name);
        }
    }
    Err(Error::Refused("there are too many of this name".to_owned()))
}

fn put_file(
    client: &mut Client,
    source: &Path,
    name: &str,
    to: &str,
    control: &Control,
    done: &mut Transfer,
) -> Result<String> {
    let mut file = File::open(source).map_err(local)?;
    let details = file.metadata().map_err(local)?;
    let expected = details.len();
    let whole = client.is_whole();
    let part = match whole {
        true => join(to, &free_name(client, to, name)?),
        false => join(to, &part_name(done.files as usize)),
    };
    let mut size = 0;
    let written = client.write(&part, expected, |buffer| {
        let count = file.read(buffer).map_err(local)?;
        size += count as u64;
        match control.advance(count as u64) {
            true => Ok(count),
            false => Err(Error::Cancelled),
        }
    });
    let finish = |client: &mut Client| {
        written?;
        if size != expected {
            return Err(changed());
        }
        if client.details(&part)?.size != size {
            return Err(Error::Refused("the copy has another size".to_owned()));
        }
        // Not every server allows it, and the content is complete.
        let dated = details.modified().map_err(local);
        if dated
            .and_then(|time| client.set_modified(&part, time))
            .is_err()
        {
            done.undated += 1;
        }
        if whole {
            return Ok(part.rsplit('/').next().unwrap_or(name).to_owned());
        }
        let name = free_name(client, to, name)?;
        client.rename(&part, &join(to, &name))?;
        Ok(name)
    };
    let result = finish(client);
    match &result {
        Ok(_) => done.files += 1,
        // Has the name from above, so it can only be ours. A name without our mark could be
        // that of somebody else, and nothing appears there before it is complete.
        Err(_) if !whole && !client.is_broken() => remove_part(client, &part),
        Err(_) => {}
    }
    result
}

/// The pauses in milliseconds before looking again for a file that a server created late.
const LATE: [u64; 4] = [100, 200, 400, 800];

fn remove_part(client: &mut Client, part: &str) {
    let _ = client.remove_file(part);
    if !client.is_late() {
        return;
    }
    for pause in LATE {
        std::thread::sleep(Duration::from_millis(pause));
        match client.exists(part) {
            Ok(true) => drop(client.remove_file(part)),
            Ok(false) => {}
            // The connection is gone, and more would only wait.
            Err(_) => return,
        }
    }
}

/// Deletes for good. Links are removed, and what they point to stays.
pub fn delete(client: &mut Client, paths: &[String], control: &Control) -> Result<Transfer> {
    let mut done = Transfer::default();
    for path in paths {
        let result = client
            .details(path)
            .and_then(|item| remove(client, path, item.kind, control, &mut done, 0));
        match result {
            Ok(()) => {}
            Err(error) if is_final(client, &error) => return Err(error),
            Err(error) => done.problems.push(format!("{path}: {error}")),
        }
    }
    Ok(done)
}

fn remove(
    client: &mut Client,
    path: &str,
    kind: Kind,
    control: &Control,
    done: &mut Transfer,
    depth: usize,
) -> Result<()> {
    if control.is_cancelled() {
        return Err(Error::Cancelled);
    }
    if kind != Kind::Folder {
        client.remove_file(path)?;
        done.files += 1;
        return Ok(());
    }
    if depth >= DEEPEST {
        return Err(Error::Refused("it is too deep".to_owned()));
    }
    let (items, unusable) = client.list(path)?;
    if unusable > 0 {
        let text = "it has files with names that Windows cannot use";
        return Err(Error::Refused(text.to_owned()));
    }
    for item in items {
        remove(
            client,
            &join(path, &item.name),
            item.kind,
            control,
            done,
            depth + 1,
        )?;
    }
    client.remove_folder(path)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn numbers_stand_before_the_ending() {
        assert_eq!(numbered("a.b.txt", 1), "a.b.txt");
        assert_eq!(numbered("a.b.txt", 2), "a.b (2).txt");
        assert_eq!(numbered(".profile", 3), ".profile (3)");
        assert_eq!(join("/", "a"), "/a");
        assert_eq!(join("/a/", "b"), "/a/b");
    }
}
