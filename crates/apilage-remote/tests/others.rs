// Copyright (c) 2026 Buddhimal Chamod Madagedara. MIT License.

//! FTP, WebDAV and S3 against small servers in this program. They only listen on this PC, and
//! keep everything in memory.

use std::collections::BTreeMap;
use std::fs;
use std::io::{BufRead, BufReader, Read, Write};
use std::net::{TcpListener, TcpStream};
use std::path::Path;
use std::sync::{Arc, Mutex};
use std::thread;
use std::time::{Duration, Instant};

use apilage_ops::Control;
use apilage_remote::{Client, Error, Kind, Server, delete, download, upload};

/// Paths begin with `/`. Folders have no content.
type Files = Arc<Mutex<BTreeMap<String, Option<Vec<u8>>>>>;

fn listen(serve: fn(TcpStream, Files)) -> (u16, Files) {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let port = listener.local_addr().unwrap().port();
    let files = Files::default();
    let shared = files.clone();
    thread::spawn(move || {
        for stream in listener.incoming().flatten() {
            let files = shared.clone();
            thread::spawn(move || serve(stream, files));
        }
    });
    (port, files)
}

fn parent(path: &str) -> &str {
    path.rsplit_once('/').map_or("", |(parent, _)| parent)
}

fn children(files: &Files, folder: &str) -> Vec<(String, Option<usize>)> {
    let folder = folder.trim_end_matches('/');
    let files = files.lock().unwrap();
    let inside = files.iter().filter(|(path, _)| parent(path) == folder);
    inside
        .map(|(path, data)| (path.clone(), data.as_ref().map(Vec::len)))
        .collect()
}

fn rename(files: &Files, from: &str, to: &str) {
    let mut files = files.lock().unwrap();
    let below = format!("{from}/");
    let all: Vec<String> = files
        .keys()
        .filter(|path| *path == from || path.starts_with(&below))
        .cloned()
        .collect();
    for path in all {
        let data = files.remove(&path).unwrap();
        files.insert(format!("{to}{}", &path[from.len()..]), data);
    }
}

fn ftp(stream: TcpStream, files: Files, modern: bool) {
    let mut lines = BufReader::new(stream.try_clone().unwrap());
    let mut out = stream;
    let mut say = move |text: &str| write!(out, "{text}\r\n").is_ok();
    say("220-Welcome\r\n220 and hello");
    let (mut data, mut from, mut at) = (None::<TcpListener>, String::new(), String::new());
    let mut line = String::new();
    while lines.read_line(&mut line).is_ok_and(|count| count > 0) {
        let text = line.trim_end_matches(['\r', '\n']).to_owned();
        line.clear();
        let (command, path) = text.split_once(' ').unwrap_or((&text, ""));
        let path = path.to_owned();
        let accept = |data: &mut Option<TcpListener>| data.take().unwrap().accept().unwrap().0;
        let kind = files.lock().unwrap().get(&path).cloned();
        let going_on = match command {
            "USER" => say("331 password"),
            "PASS" if path == "right" => say("230 in"),
            "PASS" => say("530 Login incorrect."),
            "FEAT" if modern => say("211-Features\r\n MLST type*;size*;\r\n MFMT\r\n211 End"),
            "FEAT" => say("500 what?"),
            "TYPE" | "MFMT" => say("213 fine"),
            "PWD" => say("257 \"/home \"\"me\"\"\" is here"),
            "EPSV" if modern => {
                let listener = TcpListener::bind("127.0.0.1:0").unwrap();
                let port = listener.local_addr().unwrap().port();
                data = Some(listener);
                say(&format!("229 Extended (|||{port}|)"))
            }
            "EPSV" => say("500 what?"),
            "PASV" => {
                let listener = TcpListener::bind("127.0.0.1:0").unwrap();
                let port = listener.local_addr().unwrap().port();
                data = Some(listener);
                // A wrong address, which must not be used.
                say(&format!(
                    "227 Passive (10,9,8,7,{},{})",
                    port >> 8,
                    port & 255
                ))
            }
            "CWD" => {
                at = path;
                say("250 fine")
            }
            "LIST" => {
                say("150 now");
                let mut to = accept(&mut data);
                writeln!(to, "total 3").unwrap();
                for (path, size) in children(&files, &at) {
                    let name = path.rsplit('/').next().unwrap();
                    let kind = if size.is_none() { 'd' } else { '-' };
                    let size = size.unwrap_or(0);
                    write!(to, "{kind}rw-r--r-- 1 me us {size} Nov 6 1994 {name}\r\n").unwrap();
                }
                drop(to);
                say("226 done")
            }
            "MLSD" => {
                say("150 now");
                let mut to = accept(&mut data);
                write!(to, "type=cdir; .\r\n").unwrap();
                for (path, size) in children(&files, &path) {
                    let name = path.rsplit('/').next().unwrap();
                    let kind = if size.is_none() { "dir" } else { "file" };
                    write!(to, "type={kind};size={}; {name}\r\n", size.unwrap_or(0)).unwrap();
                }
                drop(to);
                say("226 done")
            }
            "MLST" => match kind {
                Some(data) => {
                    let kind = if data.is_none() { "dir" } else { "file" };
                    let size = data.map_or(0, |data| data.len());
                    say(&format!(
                        "250-Here\r\n type={kind};size={size}; {path}\r\n250 End MLST."
                    ))
                }
                None => say("550 No such file"),
            },
            "RETR" => match kind {
                Some(Some(content)) => {
                    say("150 now");
                    let _ = accept(&mut data).write_all(&content);
                    say("226 done")
                }
                _ => say("550 No such file or directory"),
            },
            "STOR" => {
                say("150 now");
                let mut content = Vec::new();
                accept(&mut data).read_to_end(&mut content).unwrap();
                files.lock().unwrap().insert(path, Some(content));
                say("226 done")
            }
            "MKD" if kind.is_some() => say("550 File exists"),
            "MKD" => {
                files.lock().unwrap().insert(path, None);
                say("257 made")
            }
            "RMD" if !children(&files, &path).is_empty() => say("550 not empty"),
            "RMD" | "DELE" => {
                files.lock().unwrap().remove(&path);
                say("250 gone")
            }
            "RNFR" => {
                from = path;
                say("350 and?")
            }
            "RNTO" => {
                rename(&files, &from, &path);
                say("250 done")
            }
            _ => say("500 what?"),
        };
        if !going_on {
            return;
        }
    }
}

struct Request {
    method: String,
    path: String,
    query: String,
    headers: BTreeMap<String, String>,
    body: Vec<u8>,
}

fn decode(text: &str) -> String {
    let mut bytes = Vec::new();
    let mut rest = text.bytes();
    while let Some(byte) = rest.next() {
        bytes.push(match byte {
            b'%' => {
                let hex = [rest.next().unwrap(), rest.next().unwrap()];
                u8::from_str_radix(std::str::from_utf8(&hex).unwrap(), 16).unwrap()
            }
            byte => byte,
        });
    }
    String::from_utf8(bytes).unwrap()
}

/// Answers requests with a status, headers and content.
fn http(
    stream: TcpStream,
    mut answer: impl FnMut(&Request) -> (u16, Vec<(&'static str, String)>, Vec<u8>),
) {
    let mut input = BufReader::new(stream.try_clone().unwrap());
    let mut out = stream;
    loop {
        let mut first = String::new();
        if input.read_line(&mut first).unwrap_or(0) == 0 {
            return;
        }
        let mut words = first.split(' ');
        let method = words.next().unwrap().to_owned();
        let target = words.next().unwrap();
        let (path, query) = target.split_once('?').unwrap_or((target, ""));
        let mut headers = BTreeMap::new();
        loop {
            let mut line = String::new();
            input.read_line(&mut line).unwrap();
            match line.trim_end().split_once(": ") {
                Some((name, value)) => headers.insert(name.to_lowercase(), value.to_owned()),
                None => break,
            };
        }
        let size = headers
            .get("content-length")
            .map_or(0, |n| n.parse().unwrap());
        let mut body = vec![0; size];
        if input.read_exact(&mut body).is_err() {
            // The other side has given up. A real server keeps nothing, too.
            return;
        }
        let request = Request {
            path: decode(path),
            query: query.to_owned(),
            method,
            headers,
            body,
        };
        let (status, headers, content) = answer(&request);
        let mut head = format!("HTTP/1.1 {status} X\r\n");
        for (name, value) in &headers {
            head.push_str(&format!("{name}: {value}\r\n"));
        }
        if !headers.iter().any(|(name, _)| *name == "Content-Length") {
            head.push_str(&format!("Content-Length: {}\r\n", content.len()));
        }
        let sent = write!(out, "{head}\r\n").and_then(|()| out.write_all(&content));
        if sent.is_err() {
            return;
        }
    }
}

fn dav(stream: TcpStream, files: Files) {
    http(stream, |request| {
        let plain = |status| (status, Vec::new(), Vec::new());
        // "me:right"
        if request.headers.get("authorization").map(String::as_str) != Some("Basic bWU6cmlnaHQ=") {
            return plain(401);
        }
        let path = request.path.trim_end_matches('/').to_owned();
        let here = files.lock().unwrap().get(&path).cloned();
        let here = if path.is_empty() { Some(None) } else { here };
        match request.method.as_str() {
            "PROPFIND" => {
                let Some(data) = here else { return plain(404) };
                let mut all = vec![(path.clone(), data.map(|data| data.len()))];
                if request.headers["depth"] == "1" {
                    all.extend(children(&files, &path));
                }
                let mut text =
                    String::from("<?xml version=\"1.0\"?><D:multistatus xmlns:D=\"DAV:\">");
                for (path, size) in all {
                    let (kind, end) = match size {
                        None => ("<D:collection/>", "/"),
                        Some(_) => ("", ""),
                    };
                    let path = path.replace('%', "%25").replace('&', "&amp;");
                    text.push_str(&format!(
                        "<D:response><D:href>{path}{end}</D:href><D:propstat><D:prop>\
                         <D:resourcetype>{kind}</D:resourcetype><D:getcontentlength>{}\
                         </D:getcontentlength><D:getlastmodified>Sun, 06 Nov 1994 08:49:37 GMT\
                         </D:getlastmodified></D:prop><D:status>HTTP/1.1 200 OK</D:status>\
                         </D:propstat></D:response>",
                        size.unwrap_or(0)
                    ));
                }
                (207, Vec::new(), (text + "</D:multistatus>").into_bytes())
            }
            "GET" => match here {
                Some(Some(content)) => (200, Vec::new(), content),
                _ => plain(404),
            },
            "PUT" if here.is_some() => plain(412),
            "PUT" => {
                files
                    .lock()
                    .unwrap()
                    .insert(path, Some(request.body.clone()));
                plain(201)
            }
            // Wrong, but some servers do it. The app must have looked before.
            "MKCOL" if here.is_some() => plain(201),
            "MKCOL" => {
                files.lock().unwrap().insert(path, None);
                plain(201)
            }
            "DELETE" => {
                files.lock().unwrap().remove(&path);
                plain(204)
            }
            "MOVE" => {
                let to = &request.headers["destination"];
                let to = to.split_once("://").unwrap().1;
                let to = decode(&to[to.find('/').unwrap()..]);
                assert_eq!(request.headers["overwrite"], "F");
                rename(&files, &path, to.trim_end_matches('/'));
                plain(201)
            }
            _ => plain(501),
        }
    });
}

/// Here the names are keys such as `/bucket/a/b`, and only some folders have one.
fn s3(stream: TcpStream, files: Files) {
    http(stream, |request| {
        let login = &request.headers["authorization"];
        let error = |status, code: &str, more: &str| {
            let text = format!("<Error><Code>{code}</Code>{more}</Error>");
            (status, Vec::new(), text.into_bytes())
        };
        if !login.contains("Credential=me/") {
            return error(403, "InvalidAccessKeyId", "");
        }
        if !login.contains("/moon-1/s3/") {
            let more = "<Region>moon-1</Region>";
            return error(400, "AuthorizationHeaderMalformed", more);
        }
        let get = |name: &str| {
            let mut pairs = request
                .query
                .split('&')
                .filter_map(|pair| pair.split_once('='));
            pairs
                .find(|(one, _)| *one == name)
                .map(|(_, value)| decode(value))
        };
        let mut files = files.lock().unwrap();
        let path = request.path.clone();
        let here = files.get(&path).cloned().flatten();
        match request.method.as_str() {
            "GET" if path == "/" => {
                let text = "<ListAllMyBucketsResult><Buckets><Bucket><Name>bucket</Name></Bucket>\
                            </Buckets></ListAllMyBucketsResult>";
                (200, Vec::new(), text.into())
            }
            "GET" if get("list-type").is_some() => {
                let prefix = format!("{path}/{}", get("prefix").unwrap());
                let mut found = Vec::new();
                for (key, data) in files.iter().filter(|(key, _)| key.starts_with(&prefix)) {
                    let rest = &key[prefix.len()..];
                    let start = path.len() + 1;
                    let one = match rest.find('/') {
                        Some(at) => format!(
                            "<CommonPrefixes><Prefix>{}</Prefix></CommonPrefixes>",
                            key[start..prefix.len() + at + 1].replace('&', "&amp;")
                        ),
                        None => format!(
                            "<Contents><Key>{}</Key><Size>{}</Size><LastModified>\
                             2026-01-31T10:00:00.000Z</LastModified></Contents>",
                            key[start..].replace('&', "&amp;"),
                            data.as_ref().map_or(0, Vec::len)
                        ),
                    };
                    if found.last() != Some(&one) {
                        found.push(one);
                    }
                }
                // Two at a time, to see whether the rest is asked for.
                let from = get("continuation-token").map_or(0, |token| token.parse().unwrap());
                let text: String = found.iter().skip(from).take(2).cloned().collect();
                let more = match from + 2 < found.len() {
                    true => format!(
                        "<IsTruncated>true</IsTruncated><NextContinuationToken>{}\
                         </NextContinuationToken>",
                        from + 2
                    ),
                    false => String::new(),
                };
                let text = format!("<ListBucketResult>{text}{more}</ListBucketResult>");
                (200, Vec::new(), text.into_bytes())
            }
            "GET" => match here {
                Some(content) => (200, Vec::new(), content),
                None => error(404, "NoSuchKey", ""),
            },
            "HEAD" => match here {
                Some(content) => (
                    200,
                    vec![("Content-Length", content.len().to_string())],
                    Vec::new(),
                ),
                None => (404, Vec::new(), Vec::new()),
            },
            "PUT" => {
                let content = match request.headers.get("x-amz-copy-source") {
                    Some(source) => files[&decode(source)].clone(),
                    None => Some(request.body.clone()),
                };
                files.insert(path, content);
                (200, Vec::new(), b"<CopyObjectResult/>".to_vec())
            }
            "DELETE" => {
                files.remove(&path);
                (204, Vec::new(), Vec::new())
            }
            _ => error(501, "NotImplemented", ""),
        }
    });
}

fn connect(address: &str, password: &str) -> Result<Client, Error> {
    let (server, _) = Server::parse(address).unwrap();
    server.connect(Path::new("not used"), password)
}

/// What a person would do, in a folder that is there and empty.
fn everything(client: &mut Client, root: &str, renames_folders: bool) {
    let guard = tempfile::tempdir().unwrap();
    let here = guard.path();
    let tree = here.join("tree & 50%");
    fs::create_dir_all(tree.join("inner/empty")).unwrap();
    let big: Vec<u8> = (0..3_000_000u32).map(|n| (n * 7 / 3) as u8).collect();
    fs::write(tree.join("inner/big"), &big).unwrap();
    fs::write(tree.join("සිංහල #1+.txt"), "text").unwrap();
    fs::write(tree.join("nothing"), "").unwrap();
    let control = Control::default();
    let source = std::slice::from_ref(&tree);

    let done = upload(client, source, root, &control).unwrap();
    assert_eq!((done.files, done.problems.len()), (3, 0), "{done:?}");
    // Nothing is replaced.
    let done = upload(client, source, root, &control).unwrap();
    assert_eq!(done.results, ["tree & 50% (2)"], "{done:?}");
    let one = [tree.join("nothing"), tree.join("nothing")];
    let done = upload(client, &one, root, &control).unwrap();
    assert_eq!(done.results, ["nothing", "nothing (2)"], "{done:?}");

    let place = format!("{root}/tree & 50%");
    let (mut items, unusable) = client.list(&place).unwrap();
    items.sort_by(|a, b| a.name.cmp(&b.name));
    let names: Vec<_> = items
        .iter()
        .map(|item| (&item.name[..], item.size))
        .collect();
    let expected = [("inner", 0), ("nothing", 0), ("සිංහල #1+.txt", 4)];
    assert_eq!((&names[..], unusable), (&expected[..], 0));
    assert_eq!(items[0].kind, Kind::Folder);

    let back = here.join("back");
    fs::create_dir(&back).unwrap();
    let done = download(client, std::slice::from_ref(&place), &back, &control).unwrap();
    assert_eq!((done.files, done.problems.len()), (3, 0), "{done:?}");
    let copy = back.join("tree & 50%");
    assert!(fs::read(copy.join("inner/big")).unwrap() == big);
    assert!(copy.join("inner/empty").is_dir());
    assert_eq!(fs::read(copy.join("සිංහල #1+.txt")).unwrap(), b"text");

    // A copy that is stopped leaves nothing.
    let stopped = Control::default();
    stopped.cancel();
    let result = upload(client, &[tree.join("inner/big")], &place, &stopped);
    assert!(matches!(result, Err(Error::Cancelled)), "{result:?}");
    let result = download(client, &[format!("{place}/inner/big")], &back, &stopped);
    assert!(matches!(result, Err(Error::Cancelled)), "{result:?}");
    assert_eq!(client.list(&place).unwrap().0.len(), 3);
    assert_eq!(fs::read_dir(&back).unwrap().count(), 1);

    let (from, to) = (format!("{place}/nothing"), format!("{place}/new name"));
    let taken = client.rename(&from, &format!("{place}/inner"));
    assert!(matches!(taken, Err(Error::Refused(_))), "{taken:?}");
    client.rename(&from, &to).unwrap();
    assert!(client.exists(&to).unwrap() && !client.exists(&from).unwrap());
    let result = client.rename(&place, &format!("{root}/moved"));
    assert_eq!(result.is_ok(), renames_folders, "{result:?}");
    let place = match renames_folders {
        true => format!("{root}/moved"),
        false => place,
    };
    let full = client.remove_folder(&place);
    assert!(matches!(full, Err(Error::Refused(_))), "{full:?}");
    let taken = client.make_folder(&format!("{place}/inner"));
    assert!(matches!(taken, Err(Error::Refused(_))), "{taken:?}");
    assert!(matches!(
        client.details(&format!("{root}/no")),
        Err(Error::NotFound)
    ));

    let done = delete(client, std::slice::from_ref(&place), &control).unwrap();
    assert_eq!((done.files, done.problems.len()), (3, 0), "{done:?}");
    assert!(!client.exists(&place).unwrap());
    assert_eq!(client.list(root).unwrap().0.len(), 3);
}

#[test]
fn ftp_does_everything() {
    for modern in [true, false] {
        let (port, files) = match modern {
            true => listen(|stream, files| ftp(stream, files, true)),
            false => listen(|stream, files| ftp(stream, files, false)),
        };
        files.lock().unwrap().insert("/a b".to_owned(), None);
        let address = format!("ftp://me@127.0.0.1:{port}");
        let mut client = connect(&address, "right").unwrap();
        assert_eq!(client.full_path(".").unwrap(), "/home \"me\"");
        everything(&mut client, "/a b", true);
        // A second command cannot be hidden in a name.
        assert!(client.make_folder("/x\r\nDELE /a b").is_err());
        assert!(matches!(connect(&address, "wrong"), Err(Error::Login)));
        // Without encryption, nothing is sent to a server that should have it.
        let outdated = connect("ftps://me@127.0.0.1:990", "right").err().unwrap();
        assert!(outdated.to_string().contains("outdated"), "{outdated}");
        let secure = format!("ftps://me@127.0.0.1:{port}");
        let refused = connect(&secure, "right").err().unwrap().to_string();
        assert!(refused.contains("does not offer encryption"), "{refused}");
    }
}

#[test]
fn two_downloads_into_one_folder_do_not_disturb_each_other() {
    let (port, files) = listen(|stream, files| ftp(stream, files, true));
    for name in ["one", "two"] {
        let content = Some(name.as_bytes().to_vec());
        files.lock().unwrap().insert(format!("/{name}"), content);
    }
    let address = format!("ftp://me@127.0.0.1:{port}");
    let guard = tempfile::tempdir().unwrap();
    let to = guard.path();
    let control = Control::default();
    control.set_paused(true);
    thread::scope(|scope| {
        let first = scope.spawn(|| {
            let mut client = connect(&address, "right").unwrap();
            download(&mut client, &["/one".to_owned()], to, &control).unwrap()
        });
        // The first one now stands still in the middle of its file.
        let end = Instant::now() + Duration::from_secs(10);
        while control.bytes() == 0 && Instant::now() < end {
            thread::sleep(Duration::from_millis(1));
        }
        let mut client = connect(&address, "right").unwrap();
        let second = download(&mut client, &["/two".to_owned()], to, &Control::default());
        control.set_paused(false);
        for done in [first.join().unwrap(), second.unwrap()] {
            assert_eq!((done.files, done.problems.len()), (1, 0), "{done:?}");
        }
    });
    for name in ["one", "two"] {
        assert_eq!(fs::read_to_string(to.join(name)).unwrap(), name);
    }
    assert_eq!(fs::read_dir(to).unwrap().count(), 2);
}

#[test]
fn webdav_does_everything() {
    let (port, files) = listen(dav);
    files.lock().unwrap().insert("/dav".to_owned(), None);
    let address = format!("http://me@127.0.0.1:{port}");
    everything(&mut connect(&address, "right").unwrap(), "/dav", true);
    let wrong = connect(&address, "wrong").unwrap().list("/dav");
    assert!(matches!(wrong, Err(Error::Login)), "{wrong:?}");
    // The certificate is missing, so the password is not sent.
    let mut secure = connect(&format!("https://me@127.0.0.1:{port}"), "right").unwrap();
    assert!(secure.list("/dav").is_err());
}

/// Like many real servers: creates the file a moment after the other side has given up.
fn late_dav(stream: TcpStream, files: Files) {
    let mut start = [0; 4096];
    let count = loop {
        let count = stream.peek(&mut start).unwrap_or(0);
        if count == 0 || start[..count].windows(9).any(|part| part == b" HTTP/1.1") {
            break count;
        }
        thread::sleep(Duration::from_millis(1));
    };
    let start = String::from_utf8_lossy(&start[..count]).into_owned();
    let Some(path) = start.strip_prefix("PUT ") else {
        return dav(stream, files);
    };
    let path = decode(path.split(' ').next().unwrap());
    let _ = (&stream).read_to_end(&mut Vec::new());
    thread::sleep(Duration::from_millis(250));
    files.lock().unwrap().insert(path, Some(Vec::new()));
}

#[test]
fn a_stopped_upload_leaves_nothing_when_the_server_is_late() {
    let (port, files) = listen(late_dav);
    files.lock().unwrap().insert("/dav".to_owned(), None);
    let mut client = connect(&format!("http://me@127.0.0.1:{port}"), "right").unwrap();
    let guard = tempfile::tempdir().unwrap();
    let source = guard.path().join("big");
    fs::write(&source, vec![7; 60_000_000]).unwrap();
    let control = Arc::new(Control::default());
    let (stop, watched) = (control.clone(), files.clone());
    let stopper = thread::spawn(move || {
        // Before that, the request may not have been sent yet.
        while stop.bytes() < 5_000_000 {
            thread::sleep(Duration::from_millis(1));
        }
        stop.cancel();
        // It does appear, or this test would show nothing.
        let end = Instant::now() + Duration::from_secs(10);
        while watched.lock().unwrap().len() < 2 && Instant::now() < end {
            thread::sleep(Duration::from_millis(1));
        }
        watched.lock().unwrap().len()
    });
    let result = upload(&mut client, &[source], "/dav", &control);
    assert!(matches!(result, Err(Error::Cancelled)), "{result:?}");
    assert_eq!(stopper.join().unwrap(), 2, "the server was not late");
    assert_eq!(client.list("/dav").unwrap().0, []);
}

#[test]
fn s3_does_everything() {
    let (port, _) = listen(s3);
    let address = format!("s3://me@127.0.0.1:{port}");
    let mut client = connect(&address, "secret").unwrap();
    // The server is in another region than expected, and says so.
    let (buckets, _) = client.list("/").unwrap();
    assert_eq!(buckets[0].name, "bucket");
    client.make_folder("/bucket/a b").unwrap();
    everything(&mut client, "/bucket/a b", false);
    assert!(matches!(client.make_folder("/new"), Err(Error::Refused(_))));
    let wrong = connect(&address.replace("me@", "you@"), "x")
        .unwrap()
        .list("/");
    assert!(matches!(wrong, Err(Error::Login)), "{wrong:?}");
}

/// `.github/test-storage.ps1` has started servers that somebody else has written.
fn real(address: &str, root: &str, renames_folders: bool) {
    assert!(std::env::var_os("GITHUB_ACTIONS").is_some());
    let secret = std::env::var("APILAGE_TEST_SECRET").unwrap();
    let mut client = connect(address, &secret).unwrap();
    client.make_folder(root).unwrap();
    everything(&mut client, root, renames_folders);
    let wrong = connect(address, "wrong").and_then(|mut client| client.list("/"));
    assert!(matches!(wrong, Err(Error::Login)), "{wrong:?}");
}

#[test]
#[ignore = "needs servers"]
fn real_ftp_with_encryption() {
    real("ftps://me@localhost:2121", "/a b", true);
}

#[test]
#[ignore = "needs servers"]
fn real_ftp_without_encryption() {
    real("ftp://me@localhost:2122", "/a b", true);
}

#[test]
#[ignore = "needs servers"]
fn real_webdav_with_encryption() {
    real("https://me@localhost:8443", "/a b", true);
}

#[test]
#[ignore = "needs servers"]
fn real_s3() {
    real("s3://tester@localhost:9000", "/bucket/a b", false);
}

#[test]
#[ignore = "changes the Credential Manager"]
fn a_password_is_saved_and_forgotten() {
    use apilage_remote::secret::{forget, load, save};
    assert!(std::env::var_os("GITHUB_ACTIONS").is_some());
    let server = Server::parse("https://me@example.invalid").unwrap().0;
    assert_eq!(load(&server), None);
    save(&server, "secret සි").unwrap();
    assert_eq!(load(&server).as_deref(), Some("secret සි"));
    forget(&server);
    assert_eq!(load(&server), None);
}
