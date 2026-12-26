// Copyright (c) 2026 Buddhimal Chamod Madagedara. All rights reserved.

//! WebDAV, as Nextcloud, ownCloud and many NAS devices offer it.

use std::time::SystemTime;

use crate::http::{Answer, Body, Http, base64, decode, encode};
use crate::storage::{Give, Item, Kind, Storage, Take, split};
use crate::{Error, Result, time, xml};

const ASK: &str = "<?xml version=\"1.0\" encoding=\"utf-8\"?><propfind xmlns=\"DAV:\"><prop>\
                   <resourcetype/><getcontentlength/><getlastmodified/></prop></propfind>";

pub struct Dav {
    http: Http,
    /// Such as `https://example.com:8443`.
    origin: String,
    login: String,
}

pub fn failure(answer: &Answer) -> Error {
    match answer.status {
        401 => Error::Login,
        403 => Error::Denied,
        404 | 410 => Error::NotFound,
        405 => Error::Refused("it does not allow this here".to_owned()),
        409 => Error::Refused("the folder for it is not there".to_owned()),
        412 => Error::Refused("this name is there already".to_owned()),
        413 => Error::Refused("the file is too large for it".to_owned()),
        423 => Error::Refused("somebody else is using it".to_owned()),
        507 => Error::Refused("it is full".to_owned()),
        301 | 302 | 307 | 308 => {
            let place = answer.header("Location").unwrap_or_default();
            Error::Refused(format!("the address has moved to {place}"))
        }
        status => Error::Refused(format!("error {status}")),
    }
}

impl Dav {
    pub fn new(http: Http, origin: String, user: &str, password: &str) -> Self {
        let login = base64(format!("{user}:{password}").as_bytes());
        Self {
            http,
            origin,
            login: format!("Basic {login}"),
        }
    }

    fn send(
        &self,
        method: &str,
        path: &str,
        headers: &[(&str, String)],
        body: Body,
    ) -> Result<Answer> {
        let mut all = vec![("Authorization", self.login.clone())];
        all.extend_from_slice(headers);
        self.http.send(method, &encode(path, true), &all, body)
    }

    /// For requests that only succeed or fail.
    fn act(&self, method: &str, path: &str, headers: &[(&str, String)], body: Body) -> Result<()> {
        let answer = self.send(method, path, headers, body)?;
        match answer.status {
            // Several answers mean that a part of it failed.
            200..=206 => Ok(()),
            207 => Err(Error::Refused("a part of it was not possible".to_owned())),
            _ => Err(failure(&answer)),
        }
    }

    /// Each with its path.
    fn find(&self, path: &str, depth: &str) -> Result<Vec<(String, Item)>> {
        let headers = [
            ("Depth", depth.to_owned()),
            ("Content-Type", "application/xml; charset=utf-8".to_owned()),
        ];
        let answer = self.send("PROPFIND", path, &headers, Body::Text(ASK))?;
        match answer.status {
            207 => read_items(&answer.text()?),
            200..300 => Err(Error::Refused("it does not offer WebDAV here".to_owned())),
            405 => Err(Error::Refused("it does not offer WebDAV here".to_owned())),
            _ => Err(failure(&answer)),
        }
    }
}

/// The path of an address, without the server and without a `/` at the end.
fn path_of(href: &str) -> Option<String> {
    let path = match href.find("://") {
        Some(at) => {
            let rest = &href[at + 3..];
            rest.find('/').map_or("/", |at| &rest[at..])
        }
        None => href,
    };
    let path = decode(path)?;
    Some(format!("/{}", path.trim_matches('/')))
}

fn read_items(text: &str) -> Result<Vec<(String, Item)>> {
    let tree = xml::parse(text)?;
    let mut items = Vec::new();
    for response in tree.all("response") {
        let Some(path) = path_of(response.get("href")) else {
            // Not text, so Windows cannot use it. The caller counts it.
            items.push((String::new(), Item::file("", 0, None)));
            continue;
        };
        let found = response.all("propstat");
        // Properties that are not there come in another part with "404".
        let good = found.filter(|part| part.get("status").contains(" 200"));
        let (mut folder, mut size, mut modified) = (false, 0, None);
        for prop in good.filter_map(|part| part.child("prop")) {
            if let Some(kind) = prop.child("resourcetype") {
                folder = kind.child("collection").is_some();
            }
            size = prop.get("getcontentlength").parse().unwrap_or(size);
            modified = time::http(prop.get("getlastmodified")).or(modified);
        }
        let name = split(&path).1.to_owned();
        let item = match folder {
            true => Item {
                modified,
                ..Item::folder(&name)
            },
            false => Item::file(&name, size, modified),
        };
        items.push((path, item));
    }
    Ok(items)
}

/// Many servers want a folder to end with `/`.
fn as_folder(path: &str) -> String {
    format!("{}/", path.trim_end_matches('/'))
}

impl Dav {
    fn must_be_free(&mut self, path: &str) -> Result<()> {
        match self.details(path) {
            Ok(_) => Err(Error::Refused("this name is there already".to_owned())),
            Err(Error::NotFound) => Ok(()),
            Err(error) => Err(error),
        }
    }
}

impl Storage for Dav {
    /// Every request stands for itself.
    fn is_broken(&self) -> bool {
        false
    }

    fn is_late(&self) -> bool {
        true
    }

    fn full_path(&mut self, path: &str) -> Result<String> {
        Ok(if path == "." { "/" } else { path }.to_owned())
    }

    fn details(&mut self, path: &str) -> Result<Item> {
        let found = match self.find(path, "0") {
            // Some servers send to the address with a `/` at the end.
            Err(Error::Refused(_)) => self.find(&as_folder(path), "0")?,
            found => found?,
        };
        let first = found.into_iter().next().ok_or(Error::NotUnderstood)?;
        Ok(first.1)
    }

    fn list(&mut self, folder: &str) -> Result<(Vec<Item>, usize)> {
        let found = self.find(&as_folder(folder), "1")?;
        let itself = format!("/{}", folder.trim_matches('/'));
        if let [(_, item)] = &found[..]
            && item.kind == Kind::File
        {
            return Err(Error::Refused("it is not a folder".to_owned()));
        }
        let inside = found.into_iter().filter(|(path, _)| *path != itself);
        // A server can only name what is directly in the folder.
        let (good, bad): (Vec<_>, Vec<_>) = inside.partition(|(path, item)| {
            split(path).0 == itself && crate::server::is_usable(&item.name)
        });
        Ok((good.into_iter().map(|(_, item)| item).collect(), bad.len()))
    }

    fn make_folder(&mut self, path: &str) -> Result<()> {
        // Some servers answer that all went well if the folder was there before.
        self.must_be_free(path)?;
        self.act("MKCOL", &as_folder(path), &[], Body::Empty)
    }

    fn remove_folder(&mut self, path: &str) -> Result<()> {
        // The server would delete everything in it, so look again.
        let (items, unusable) = self.list(path)?;
        if !items.is_empty() || unusable > 0 {
            return Err(Error::Refused("the folder is not empty".to_owned()));
        }
        self.act("DELETE", &as_folder(path), &[], Body::Empty)
    }

    fn remove_file(&mut self, path: &str) -> Result<()> {
        self.act("DELETE", path, &[], Body::Empty)
    }

    fn rename(&mut self, from: &str, to: &str) -> Result<()> {
        self.must_be_free(to)?;
        let folder = self.details(from)?.kind == Kind::Folder;
        let form = |path: &str| match folder {
            true => as_folder(path),
            false => path.to_owned(),
        };
        let headers = [
            (
                "Destination",
                format!("{}{}", self.origin, encode(&form(to), true)),
            ),
            // The server refuses to replace anything.
            ("Overwrite", "F".to_owned()),
        ];
        self.act("MOVE", &form(from), &headers, Body::Empty)
    }

    /// There is no common way. Such servers have the time of the copy.
    fn set_modified(&mut self, _: &str, _: SystemTime) -> Result<()> {
        Err(Error::Refused("it does not keep dates".to_owned()))
    }

    fn read(&mut self, path: &str, take: Take) -> Result<()> {
        let answer = self.send("GET", path, &[], Body::Empty)?;
        match answer.status {
            200 => answer.read(take),
            _ => Err(failure(&answer)),
        }
    }

    fn write(&mut self, path: &str, size: u64, give: Give) -> Result<()> {
        let headers = [
            ("Content-Type", "application/octet-stream".to_owned()),
            // Only if there is nothing with this name.
            ("If-None-Match", "*".to_owned()),
        ];
        self.act("PUT", path, &headers, Body::File(size, give))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn answers_of_servers_are_read() {
        let text = "<?xml version=\"1.0\"?><d:multistatus xmlns:d=\"DAV:\">\
            <d:response><d:href>/dav/a%20b/</d:href><d:propstat><d:prop><d:resourcetype>\
            <d:collection/></d:resourcetype><d:getlastmodified>Sun, 06 Nov 1994 08:49:37 GMT\
            </d:getlastmodified></d:prop><d:status>HTTP/1.1 200 OK</d:status></d:propstat>\
            <d:propstat><d:prop><d:getcontentlength/></d:prop><d:status>HTTP/1.1 404 Not Found\
            </d:status></d:propstat></d:response>\
            <d:response><d:href>http://x:80/dav/a%20b/%C3%A9.txt</d:href><d:propstat><d:prop>\
            <d:resourcetype/><d:getcontentlength>12</d:getcontentlength></d:prop>\
            <d:status>HTTP/1.1 200 OK</d:status></d:propstat></d:response></d:multistatus>";
        let items = read_items(text).unwrap();
        assert_eq!(items[0].0, "/dav/a b");
        assert_eq!(items[0].1.kind, Kind::Folder);
        assert!(items[0].1.modified.is_some());
        assert_eq!(
            items[1],
            ("/dav/a b/é.txt".to_owned(), Item::file("é.txt", 12, None))
        );
        assert!(read_items("<html>").is_err());
        assert_eq!(path_of("https://example.com").unwrap(), "/");
    }
}
