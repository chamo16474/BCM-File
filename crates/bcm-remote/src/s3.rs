// Copyright (c) 2026 Buddhimal Chamod Madagedara. All rights reserved.

//! Storage that works like Amazon S3: also MinIO, Backblaze B2, Cloudflare R2, Wasabi and others.
//! The first folder of a path is the bucket. There are no real folders, only names with `/`.

use std::time::SystemTime;

use hmac::{Hmac, KeyInit, Mac};
use sha2::{Digest, Sha256};

use crate::http::{Answer, Body, Http, encode};
use crate::storage::{Give, Item, Kind, Storage, Take, fill, split};
use crate::{Error, Result, time, xml};

/// Larger files are sent in parts. One request may have at most 5 GB.
const LARGEST: u64 = 1 << 30;
const SMALLEST_PART: u64 = 64 << 20;
/// 10,000 are allowed.
const MOST_PARTS: u64 = 9000;
const MOST_ITEMS: usize = 1_000_000;

pub struct S3 {
    http: Http,
    host: String,
    region: String,
    key: String,
    secret: String,
}

/// What a signature is made of.
struct Request<'a> {
    method: &'a str,
    path: &'a str,
    query: &'a str,
    /// With names in lowercase.
    headers: Vec<(String, String)>,
    content: &'a str,
}

fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|byte| format!("{byte:02x}")).collect()
}

fn mac(key: &[u8], text: &str) -> Vec<u8> {
    let mut mac = Hmac::<Sha256>::new_from_slice(key).expect("every length is allowed");
    mac.update(text.as_bytes());
    mac.finalize().into_bytes().to_vec()
}

/// The value of "Authorization", after "Signature Version 4" of Amazon.
fn sign(request: &mut Request, key: &str, secret: &str, region: &str, stamp: &str) -> String {
    request.headers.sort();
    let names: Vec<&str> = request.headers.iter().map(|(name, _)| &name[..]).collect();
    let names = names.join(";");
    let lines: String = request
        .headers
        .iter()
        .map(|(name, value)| format!("{name}:{}\n", value.trim()))
        .collect();
    let canonical = format!(
        "{}\n{}\n{}\n{lines}\n{names}\n{}",
        request.method, request.path, request.query, request.content
    );
    let day = &stamp[..8];
    let scope = format!("{day}/{region}/s3/aws4_request");
    let hash = hex(&Sha256::digest(canonical.as_bytes()));
    let text = format!("AWS4-HMAC-SHA256\n{stamp}\n{scope}\n{hash}");
    let mut signing = mac(format!("AWS4{secret}").as_bytes(), day);
    for part in [region, "s3", "aws4_request"] {
        signing = mac(&signing, part);
    }
    let signature = hex(&mac(&signing, &text));
    format!("AWS4-HMAC-SHA256 Credential={key}/{scope},SignedHeaders={names},Signature={signature}")
}

/// Such as `s3.eu-west-1.amazonaws.com`. Others accept the name that Amazon began with.
fn region_of(host: &str) -> String {
    let parts: Vec<&str> = host.split('.').collect();
    match parts[..] {
        ["s3", region, _, _, ..] => region,
        [.., "r2", "cloudflarestorage", "com"] => "auto",
        _ => "us-east-1",
    }
    .to_owned()
}

/// The bucket and the rest, which can be empty.
fn parts(path: &str) -> (&str, &str) {
    let path = path.trim_matches('/');
    path.split_once('/').unwrap_or((path, ""))
}

fn no_bucket() -> Error {
    Error::Refused("buckets are made and deleted on the website of the provider".to_owned())
}

impl S3 {
    pub fn new(http: Http, host: String, port: u16, key: &str, secret: &str) -> Self {
        Self {
            http,
            region: region_of(&host),
            host: match port {
                443 => host,
                port => format!("{host}:{port}"),
            },
            key: key.to_owned(),
            secret: secret.to_owned(),
        }
    }

    fn send(
        &self,
        method: &str,
        path: &str,
        query: &str,
        more: &[(&str, String)],
        body: Body,
    ) -> Result<Answer> {
        let stamp = time::stamp(SystemTime::now());
        // The encryption of the connection protects the content of files.
        let content = match &body {
            Body::Empty => hex(&Sha256::digest(b"")),
            Body::Text(text) => hex(&Sha256::digest(text.as_bytes())),
            Body::File(..) => "UNSIGNED-PAYLOAD".to_owned(),
        };
        let mut headers = vec![
            ("x-amz-content-sha256".to_owned(), content.clone()),
            ("x-amz-date".to_owned(), stamp.clone()),
        ];
        let more = more.iter();
        headers.extend(more.map(|(name, value)| (name.to_lowercase(), value.clone())));
        let path = encode(path, true);
        let mut request = Request {
            method,
            path: &path,
            query,
            headers: headers.clone(),
            content: &content,
        };
        request.headers.push(("host".to_owned(), self.host.clone()));
        let login = sign(&mut request, &self.key, &self.secret, &self.region, &stamp);
        headers.push(("authorization".to_owned(), login));
        let headers: Vec<_> = headers.iter().map(|(n, v)| (&n[..], v.clone())).collect();
        let target = match query {
            "" => path,
            query => format!("{path}?{query}"),
        };
        self.http.send(method, &target, &headers, body)
    }

    /// Sends it again if the answer names another region.
    fn ask(&mut self, method: &str, path: &str, query: &str, text: Option<&str>) -> Result<Answer> {
        for _ in 0..2 {
            let body = text.map_or(Body::Empty, Body::Text);
            let answer = self.send(method, path, query, &[], body)?;
            let region = match answer.status {
                300..=499 => answer.header("x-amz-bucket-region"),
                _ => return Ok(answer),
            };
            match region {
                Some(region) if region != self.region => self.region = region,
                _ if method == "HEAD" || answer.status == 404 => return Ok(answer),
                _ => {
                    let problem = answer.text()?;
                    let tree = xml::parse(&problem).unwrap_or_default();
                    match tree.get("Region") {
                        "" => return Err(refusal(answer.status, &tree)),
                        region if region == self.region => {
                            return Err(refusal(answer.status, &tree));
                        }
                        region => self.region = region.to_owned(),
                    }
                }
            }
        }
        Err(Error::Refused(
            "the region of the bucket is not known".to_owned(),
        ))
    }

    fn text(
        &mut self,
        method: &str,
        path: &str,
        query: &str,
        text: Option<&str>,
    ) -> Result<String> {
        let answer = self.ask(method, path, query, text)?;
        match answer.status {
            200..=299 => answer.text(),
            _ => Err(failure(&answer)),
        }
    }

    /// Files and "folders" that begin with `prefix`.
    fn find(&mut self, bucket: &str, prefix: &str, most: usize) -> Result<Vec<(String, Item)>> {
        let (mut items, mut token) = (Vec::new(), String::new());
        loop {
            let mut query = String::new();
            // Must be in alphabetical order for the signature.
            if !token.is_empty() {
                query = format!("continuation-token={}&", encode(&token, false));
            }
            query.push_str("delimiter=%2F&list-type=2");
            if most < 1000 {
                query.push_str(&format!("&max-keys={most}"));
            }
            query.push_str(&format!("&prefix={}", encode(prefix, false)));
            let text = self.text("GET", &format!("/{bucket}"), &query, None)?;
            let tree = xml::parse(&text)?;
            for content in tree.all("Contents") {
                // Not trimmed, because names can begin and end with spaces.
                let key = content.child("Key").map_or("", |key| &key.text);
                let size = content.get("Size").parse().unwrap_or(0);
                let modified = time::digits(content.get("LastModified"));
                let name = key.strip_prefix(prefix).unwrap_or(key);
                items.push((key.to_owned(), Item::file(name, size, modified)));
            }
            for folder in tree.all("CommonPrefixes") {
                let key = folder.child("Prefix").map_or("", |key| &key.text);
                let name = key.strip_prefix(prefix).unwrap_or(key);
                let name = name.strip_suffix('/').unwrap_or(name);
                items.push((key.to_owned(), Item::folder(name)));
            }
            token = tree.get("NextContinuationToken").to_owned();
            let more = tree.get("IsTruncated") == "true" && !token.is_empty();
            if !more || items.len() >= most {
                return Ok(items);
            }
        }
    }

    fn buckets(&mut self) -> Result<(Vec<Item>, usize)> {
        let tree = xml::parse(&self.text("GET", "/", "", None)?)?;
        let buckets = tree.child("Buckets").into_iter();
        let names = buckets.flat_map(|list| list.all("Bucket").map(|one| one.get("Name")));
        let names = names.filter(|name| crate::server::is_usable(name));
        Ok((names.map(Item::folder).collect(), 0))
    }

    fn put(&self, path: &str, query: &str, size: u64, give: Give) -> Result<Answer> {
        let mut headers = Vec::new();
        // Not all others know it. The name was found free a moment ago.
        if query.is_empty() && self.host.ends_with(".amazonaws.com") {
            headers.push(("If-None-Match", "*".to_owned()));
        }
        let answer = self.send("PUT", path, query, &headers, Body::File(size, give))?;
        match answer.status {
            200..=299 => Ok(answer),
            _ => Err(failure(&answer)),
        }
    }

    fn write_parts(&mut self, path: &str, size: u64, give: Give) -> Result<()> {
        let started = self.text("POST", path, "uploads=", None)?;
        let id = encode(xml::parse(&started)?.get("UploadId"), false);
        if id.is_empty() {
            return Err(Error::NotUnderstood);
        }
        let result = self.send_parts(path, &id, size, give);
        if result.is_err() {
            // Parts that nobody can see would cost money.
            let _ = self.ask("DELETE", path, &format!("uploadId={id}"), None);
        }
        result
    }

    fn send_parts(&mut self, path: &str, id: &str, size: u64, give: Give) -> Result<()> {
        let part = SMALLEST_PART.max(size / MOST_PARTS + 1);
        let mut list = String::from("<CompleteMultipartUpload>");
        let (mut left, mut number) = (size, 0);
        while left > 0 {
            number += 1;
            let mut of_part = left.min(part);
            left -= of_part;
            // Ends at the end of the part, so that the file goes on in the next one.
            let mut some = |buffer: &mut [u8]| {
                let most = buffer
                    .len()
                    .min(usize::try_from(of_part).unwrap_or(usize::MAX));
                if most == 0 {
                    // After the last part there must be nothing left.
                    return if left == 0 { give(buffer) } else { Ok(0) };
                }
                let count = give(&mut buffer[..most])?;
                of_part -= count as u64;
                Ok(count)
            };
            let query = format!("partNumber={number}&uploadId={id}");
            let answer = self.put(path, &query, of_part_size(size, part, number), &mut some)?;
            let tag = answer.header("ETag").ok_or(Error::NotUnderstood)?;
            list.push_str(&format!(
                "<Part><PartNumber>{number}</PartNumber><ETag>{}</ETag></Part>",
                xml::escape(&tag)
            ));
        }
        list.push_str("</CompleteMultipartUpload>");
        let text = self.text("POST", path, &format!("uploadId={id}"), Some(&list))?;
        // An error can come after the good status.
        let tree = xml::parse(&text)?;
        match tree.name.as_str() {
            "Error" => Err(refusal(200, &tree)),
            _ => Ok(()),
        }
    }
}

fn of_part_size(size: u64, part: u64, number: u64) -> u64 {
    part.min(size - part * (number - 1))
}

fn refusal(status: u32, tree: &xml::Node) -> Error {
    match (tree.get("Code"), status) {
        ("InvalidAccessKeyId" | "SignatureDoesNotMatch", _) | (_, 401) => Error::Login,
        ("RequestTimeTooSkewed", _) => Error::Refused("the clock of this PC is wrong".to_owned()),
        ("PreconditionFailed", _) => Error::Refused("this name is there already".to_owned()),
        ("NoSuchBucket" | "NoSuchKey", _) | (_, 404) => Error::NotFound,
        ("AccessDenied", _) => Error::Denied,
        ("", status) => Error::Refused(format!("error {status}")),
        (code, _) => Error::Refused(format!("{code}. {}", tree.get("Message"))),
    }
}

fn failure(answer: &Answer) -> Error {
    let text = answer.text().unwrap_or_default();
    let tree = xml::parse(&text).unwrap_or_default();
    match (tree.name.is_empty(), answer.status) {
        // Questions about details have no text.
        (true, 403) => Error::Denied,
        _ => refusal(answer.status, &tree),
    }
}

impl Storage for S3 {
    /// Every request stands for itself.
    fn is_broken(&self) -> bool {
        false
    }

    fn full_path(&mut self, path: &str) -> Result<String> {
        Ok(if path == "." { "/" } else { path }.to_owned())
    }

    fn details(&mut self, path: &str) -> Result<Item> {
        let (bucket, key) = parts(path);
        let name = split(path).1;
        if key.is_empty() {
            if !bucket.is_empty() {
                self.find(bucket, "", 1)?;
            }
            return Ok(Item::folder(name));
        }
        let answer = self.ask("HEAD", path, "", None)?;
        match answer.status {
            200..=299 => {
                let size = answer.header("Content-Length");
                let size = size.and_then(|size| size.parse().ok());
                let modified = answer.header("Last-Modified");
                let modified = modified.and_then(|text| time::http(&text));
                Ok(Item::file(
                    name,
                    size.ok_or(Error::NotUnderstood)?,
                    modified,
                ))
            }
            // Some answer so to a question about something that is not there.
            403 | 404 => match self.find(bucket, &format!("{key}/"), 1)?.is_empty() {
                true => Err(Error::NotFound),
                false => Ok(Item::folder(name)),
            },
            _ => Err(failure(&answer)),
        }
    }

    fn list(&mut self, folder: &str) -> Result<(Vec<Item>, usize)> {
        let (bucket, key) = parts(folder);
        if bucket.is_empty() {
            return self.buckets();
        }
        let prefix = match key {
            "" => String::new(),
            key => format!("{key}/"),
        };
        let found = self.find(bucket, &prefix, MOST_ITEMS)?;
        if found.is_empty() && !key.is_empty() {
            return Err(Error::NotFound);
        }
        let mut names = std::collections::HashSet::new();
        // The empty name is the folder itself. A file and a folder can have the same name.
        let inside = found.into_iter().filter(|(key, _)| *key != prefix);
        let (good, bad): (Vec<_>, Vec<_>) = inside.map(|(_, item)| item).partition(|item| {
            crate::server::is_usable(&item.name) && names.insert(item.name.clone())
        });
        Ok((good, bad.len()))
    }

    fn make_folder(&mut self, path: &str) -> Result<()> {
        if parts(path).1.is_empty() {
            return Err(no_bucket());
        }
        match self.details(path) {
            Err(Error::NotFound) => {}
            Ok(_) => return Err(Error::Refused("this name is there already".to_owned())),
            Err(error) => return Err(error),
        }
        self.put(&format!("{path}/"), "", 0, &mut |_| Ok(0))
            .map(drop)
    }

    fn remove_folder(&mut self, path: &str) -> Result<()> {
        let (bucket, key) = parts(path);
        if key.is_empty() {
            return Err(no_bucket());
        }
        let itself = format!("{key}/");
        let found = self.find(bucket, &itself, 2)?;
        if found.iter().any(|(key, _)| *key != itself) {
            return Err(Error::Refused("the folder is not empty".to_owned()));
        }
        // It is gone with its last file, unless it was made as a folder.
        match found.is_empty() {
            true => Ok(()),
            false => self.text("DELETE", &format!("{path}/"), "", None).map(drop),
        }
    }

    fn remove_file(&mut self, path: &str) -> Result<()> {
        if parts(path).1.is_empty() {
            return Err(no_bucket());
        }
        self.text("DELETE", path, "", None).map(drop)
    }

    fn rename(&mut self, from: &str, to: &str) -> Result<()> {
        let item = self.details(from)?;
        if item.kind == Kind::Folder {
            let text = "S3 has no way to rename a folder. Copy it under the new name";
            return Err(Error::Refused(text.to_owned()));
        }
        if item.size >= 5 << 30 {
            let text = "S3 cannot rename files from 5 GB";
            return Err(Error::Refused(text.to_owned()));
        }
        let source = [("x-amz-copy-source", encode(from, true))];
        let answer = self.send("PUT", to, "", &source, Body::Empty)?;
        let text = match answer.status {
            200..=299 => answer.text()?,
            _ => return Err(failure(&answer)),
        };
        // An error can come after the good status.
        if xml::parse(&text)?.name != "CopyObjectResult" || self.details(to)?.size != item.size {
            return Err(Error::Refused("the copy is not complete".to_owned()));
        }
        self.remove_file(from)
    }

    /// The date of an object is always that of its upload.
    fn set_modified(&mut self, _: &str, _: SystemTime) -> Result<()> {
        Err(Error::Refused("it does not keep dates".to_owned()))
    }

    fn read(&mut self, path: &str, take: Take) -> Result<()> {
        let answer = self.send("GET", path, "", &[], Body::Empty)?;
        match answer.status {
            200 => answer.read(take),
            _ => Err(failure(&answer)),
        }
    }

    fn write(&mut self, path: &str, size: u64, give: Give) -> Result<()> {
        if parts(path).1.is_empty() {
            return Err(Error::Refused("files must be in a bucket".to_owned()));
        }
        if size > LARGEST {
            return self.write_parts(path, size, give);
        }
        if size == 0 && fill(give, &mut [0])? != 0 {
            return Err(crate::storage::changed());
        }
        self.put(path, "", size, give).map(drop)
    }

    fn is_whole(&self) -> bool {
        true
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The example "GET Object" in the documentation of Amazon.
    #[test]
    fn the_signature_is_the_one_of_amazon() {
        let content = hex(&Sha256::digest(b""));
        let header = |name: &str, value: &str| (name.to_owned(), value.to_owned());
        let mut request = Request {
            method: "GET",
            path: "/test.txt",
            query: "",
            headers: vec![
                header("host", "examplebucket.s3.amazonaws.com"),
                header("range", "bytes=0-9"),
                header("x-amz-content-sha256", &content),
                header("x-amz-date", "20130524T000000Z"),
            ],
            content: &content,
        };
        let login = sign(
            &mut request,
            "AKIAIOSFODNN7EXAMPLE",
            "wJalrXUtnFEMI/K7MDENG/bPxRfiCYEXAMPLEKEY",
            "us-east-1",
            "20130524T000000Z",
        );
        let signature = "f0e8bdb87c964420e857bd35b5d6ed310bd44f0170aba48dd91039c6036bdb41";
        assert!(login.ends_with(signature), "{login}");
    }

    #[test]
    fn regions_and_parts() {
        assert_eq!(region_of("s3.eu-west-1.amazonaws.com"), "eu-west-1");
        assert_eq!(region_of("s3.us-west-004.backblazeb2.com"), "us-west-004");
        assert_eq!(region_of("s3.amazonaws.com"), "us-east-1");
        assert_eq!(region_of("x.r2.cloudflarestorage.com"), "auto");
        assert_eq!(region_of("localhost"), "us-east-1");
        assert_eq!(parts("/bucket/a/b"), ("bucket", "a/b"));
        assert_eq!(parts("/bucket"), ("bucket", ""));
        assert_eq!(parts("/"), ("", ""));
        let (size, part) = (150, 64);
        let sizes: Vec<u64> = (1..=3).map(|n| of_part_size(size, part, n)).collect();
        assert_eq!(sizes, [64, 64, 22]);
    }
}
