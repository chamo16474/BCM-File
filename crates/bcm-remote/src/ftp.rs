// Copyright (c) 2026 Buddhimal Chamod Madagedara. All rights reserved.

//! FTP, with encryption (`ftps://`, by "AUTH TLS") or without it (`ftp://`). The encryption and
//! the check of the certificate are the work of Windows.

use std::io::{BufReader, Read, Write};
use std::net::{Shutdown, TcpStream, ToSocketAddrs};
use std::time::{Duration, SystemTime};

use schannel::schannel_cred::{Direction, Protocol, SchannelCred};
use schannel::tls_stream::{self, HandshakeError, TlsStream};

use crate::storage::{Give, Item, Kind, Storage, Take, changed, split};
use crate::{Error, Result, time};

const PATIENCE: Duration = Duration::from_secs(30);
const ENCRYPTED_PORT: u16 = 990;
const LONGEST_LINE: usize = 8 * 1024;
const LARGEST_LIST: usize = 64 << 20;
const PART: usize = 128 * 1024;

enum Wire {
    Plain(TcpStream),
    Secure(Box<TlsStream<TcpStream>>),
}

impl Read for Wire {
    fn read(&mut self, buffer: &mut [u8]) -> std::io::Result<usize> {
        match self {
            Self::Plain(stream) => stream.read(buffer),
            Self::Secure(stream) => stream.read(buffer),
        }
    }
}

impl Write for Wire {
    fn write(&mut self, buffer: &[u8]) -> std::io::Result<usize> {
        match self {
            Self::Plain(stream) => stream.write(buffer),
            Self::Secure(stream) => stream.write(buffer),
        }
    }

    fn flush(&mut self) -> std::io::Result<()> {
        match self {
            Self::Plain(stream) => stream.flush(),
            Self::Secure(stream) => stream.flush(),
        }
    }
}

impl Wire {
    /// Tells the server that the file is complete.
    fn finish(mut self) -> std::io::Result<()> {
        self.flush()?;
        match &mut self {
            Self::Plain(stream) => stream.shutdown(Shutdown::Write),
            Self::Secure(stream) => {
                stream.shutdown()?;
                stream.get_ref().shutdown(Shutdown::Write)
            }
        }
    }
}

fn no_encryption() -> Error {
    Error::Ended("the server closed it before the encryption began".to_owned())
}

struct Security {
    host: String,
    login: SchannelCred,
}

impl Security {
    fn new(host: &str) -> Result<Self> {
        // Version 1.2, because the others make trouble with two connections at once: many
        // servers want both to belong to the same session.
        let login = SchannelCred::builder()
            .enabled_protocols(&[Protocol::Tls12])
            .acquire(Direction::Outbound)
            .map_err(|error| Error::Local(error.to_string()))?;
        Ok(Self {
            host: host.to_owned(),
            login,
        })
    }

    /// `None` if the server ended the connection before the encryption began. Nothing was sent.
    fn try_wrap(&self, stream: TcpStream) -> Result<Option<Wire>> {
        use std::io::ErrorKind::{BrokenPipe, ConnectionAborted, ConnectionReset, UnexpectedEof};
        let secure = tls_stream::Builder::new()
            .domain(&self.host)
            .connect(self.login.clone(), stream);
        match secure {
            Ok(stream) => Ok(Some(Wire::Secure(Box::new(stream)))),
            Err(HandshakeError::Failure(error))
                if matches!(
                    error.kind(),
                    BrokenPipe | ConnectionAborted | ConnectionReset | UnexpectedEof
                ) =>
            {
                Ok(None)
            }
            Err(error) => {
                let text = "the certificate of the server is not valid for Windows, so nothing \
                            secret was sent";
                Err(Error::Ended(format!("{text} ({error:?})")))
            }
        }
    }

    fn wrap(&self, stream: TcpStream) -> Result<Wire> {
        self.try_wrap(stream)?.ok_or_else(no_encryption)
    }
}

pub struct Ftp {
    control: BufReader<Wire>,
    security: Option<Security>,
    host: String,
    /// The server has lists that are made for programs.
    has_mlst: bool,
    has_mfmt: bool,
    broken: bool,
}

struct Reply {
    code: u32,
    text: String,
}

fn connect(host: &str, port: u16) -> Result<TcpStream> {
    let places = (host, port).to_socket_addrs();
    let places = places.map_err(|_| Error::Ended("there is no server with this name".into()))?;
    for place in places {
        if let Ok(stream) = TcpStream::connect_timeout(&place, PATIENCE / 2) {
            let ready = stream
                .set_read_timeout(Some(PATIENCE))
                .and_then(|()| stream.set_write_timeout(Some(PATIENCE)))
                .and_then(|()| stream.set_nodelay(true));
            ready.map_err(|error| Error::Local(error.to_string()))?;
            return Ok(stream);
        }
    }
    Err(Error::Ended("the server does not answer".to_owned()))
}

fn refused(reply: Reply) -> Error {
    let text = reply.text.lines().last().unwrap_or_default();
    let lower = text.to_lowercase();
    match reply.code {
        530 | 430 => Error::Login,
        550 if [
            "not found",
            "no such",
            "not exist",
            "cannot find",
            "can't find",
        ]
        .iter()
        .any(|words| lower.contains(words)) =>
        {
            Error::NotFound
        }
        550 if lower.contains("permission") || lower.contains("denied") => Error::Denied,
        552 | 452 => Error::Refused("it is full".to_owned()),
        _ => Error::Refused(text.chars().take(200).collect()),
    }
}

impl Ftp {
    pub fn connect(
        host: &str,
        port: u16,
        user: &str,
        password: &str,
        secure: bool,
    ) -> Result<Self> {
        let stream = connect(host, port)?;
        // This port is for the older way, where everything is encrypted from the first byte.
        let at_once = secure && port == ENCRYPTED_PORT;
        let security = secure.then(|| Security::new(host)).transpose()?;
        let wire = match &security {
            Some(security) if at_once => security.wrap(stream)?,
            _ => Wire::Plain(stream),
        };
        let mut client = Self {
            control: BufReader::new(wire),
            security,
            host: host.to_owned(),
            has_mlst: false,
            has_mfmt: false,
            broken: false,
        };
        let hello = client.reply()?;
        if hello.code != 220 {
            return Err(refused(hello));
        }
        if secure && !at_once {
            let reply = client.ask("AUTH TLS")?;
            if reply.code != 234 {
                let text = "it does not offer encryption, so the password was not sent";
                return Err(Error::Refused(text.to_owned()));
            }
            // Anything that came before the encryption could be from somebody else.
            if !client.control.buffer().is_empty() {
                return Err(Error::NotUnderstood);
            }
            let (Wire::Plain(stream), Some(security)) =
                (client.control.into_inner(), &client.security)
            else {
                return Err(Error::NotUnderstood);
            };
            client.control = BufReader::new(security.wrap(stream)?);
        }
        client.log_in(user, password, at_once)?;
        Ok(client)
    }

    fn log_in(&mut self, user: &str, password: &str, at_once: bool) -> Result<()> {
        let mut reply = self.ask(&format!("USER {user}"))?;
        if reply.code == 331 {
            reply = self.ask(&format!("PASS {password}"))?;
        }
        if !matches!(reply.code, 230 | 202) {
            return Err(refused(reply));
        }
        if self.security.is_some() {
            // Both only matter after "AUTH TLS", and some servers refuse them otherwise. Every
            // connection for data is encrypted here in any case, or it fails.
            for command in ["PBSZ 0", "PROT P"] {
                let reply = self.ask(command)?;
                if reply.code >= 400 && !at_once {
                    return Err(refused(reply));
                }
            }
        }
        if let Ok(features) = self.act("FEAT") {
            let features = features.text.to_uppercase();
            let has = |name: &str| features.lines().any(|line| line.trim().starts_with(name));
            (self.has_mlst, self.has_mfmt) = (has("MLST"), has("MFMT"));
            if has("UTF8") {
                // Some use it without being asked, and refuse this.
                self.ask("OPTS UTF8 ON")?;
            }
        }
        self.act("TYPE I").map(drop)
    }

    fn ended(&mut self, error: std::io::Error) -> Error {
        use std::io::ErrorKind::{TimedOut, WouldBlock};
        self.broken = true;
        match error.kind() {
            TimedOut | WouldBlock => Error::Ended("the server took too long to answer".into()),
            _ => Error::Ended(error.to_string()),
        }
    }

    fn line(&mut self) -> Result<String> {
        let mut line = Vec::new();
        loop {
            let mut byte = [0];
            if let Err(error) = self.control.read_exact(&mut byte) {
                return Err(self.ended(error));
            }
            match byte[0] {
                b'\n' => return Ok(String::from_utf8_lossy(&line).trim_end().to_owned()),
                _ if line.len() == LONGEST_LINE => {
                    self.broken = true;
                    return Err(Error::NotUnderstood);
                }
                byte => line.push(byte),
            }
        }
    }

    /// Reads "220 text", or "220-text" with more lines until "220 text".
    fn reply(&mut self) -> Result<Reply> {
        let first = self.line()?;
        let code = first.get(..3).and_then(|code| code.parse().ok());
        let Some(code) = code else {
            self.broken = true;
            return Err(Error::NotUnderstood);
        };
        let mut text = first.get(4..).unwrap_or_default().to_owned();
        if first.as_bytes().get(3) == Some(&b'-') {
            let end = format!("{code} ");
            loop {
                let line = self.line()?;
                text.push('\n');
                if let Some(last) = line.strip_prefix(&end) {
                    text.push_str(last);
                    break;
                }
                if line == end.trim_end() {
                    break;
                }
                text.push_str(&line);
                if text.len() > 100 * LONGEST_LINE {
                    self.broken = true;
                    return Err(Error::NotUnderstood);
                }
            }
        }
        if code == 421 {
            self.broken = true;
            return Err(Error::Ended(text));
        }
        Ok(Reply { code, text })
    }

    fn send(&mut self, command: &str) -> Result<()> {
        // A second line would be a second command.
        if command.contains(['\r', '\n', '\0']) {
            return Err(Error::Local("this name cannot be sent".to_owned()));
        }
        let wire = self.control.get_mut();
        let sent = wire.write_all(format!("{command}\r\n").as_bytes());
        sent.and_then(|()| self.control.get_mut().flush())
            .map_err(|error| self.ended(error))
    }

    fn ask(&mut self, command: &str) -> Result<Reply> {
        self.send(command)?;
        self.reply()
    }

    /// For commands that only succeed or fail.
    fn act(&mut self, command: &str) -> Result<Reply> {
        let reply = self.ask(command)?;
        match reply.code {
            200..=399 => Ok(reply),
            _ => Err(refused(reply)),
        }
    }

    /// Opens the second connection. Always to the same server, whatever address it names.
    fn passive(&mut self) -> Result<TcpStream> {
        let reply = self.ask("EPSV")?;
        let port = match reply.code {
            229 => extended_port(&reply.text),
            _ => passive_port(&self.act("PASV")?.text),
        };
        let port = port.ok_or(Error::NotUnderstood)?;
        // The same address as the first one, also if the name has several.
        let place = match self.control.get_ref() {
            Wire::Plain(stream) => stream.peer_addr(),
            Wire::Secure(stream) => stream.get_ref().peer_addr(),
        };
        match place {
            Ok(place) => connect(&place.ip().to_string(), port),
            Err(_) => connect(&self.host, port),
        }
    }

    /// Runs a command that sends or gets data. `work` must have finished with the connection
    /// before the server says whether all went well.
    fn transfer(&mut self, command: &str, work: impl FnOnce(Wire) -> Result<()>) -> Result<()> {
        let stream = self.passive()?;
        let reply = self.ask(command)?;
        if !matches!(reply.code, 125 | 150) {
            return Err(refused(reply));
        }
        let wire = match &self.security {
            Some(security) => security.try_wrap(stream),
            None => Ok(Some(Wire::Plain(stream))),
        };
        // Some servers close the connection at once if they have nothing to send, such as the
        // list of an empty folder. The answer below comes over the first connection, which is
        // encrypted, so nobody else can pretend that there is nothing.
        let sends_nothing = matches!(wire, Ok(None)) && !command.starts_with("STOR ");
        // Whatever happens, the server answers once more.
        let result = wire.and_then(|wire| match wire {
            Some(wire) => work(wire),
            None if sends_nothing => Ok(()),
            None => Err(no_encryption()),
        });
        let reply = self.reply();
        // The first reason is the one that matters.
        result?;
        let reply = reply?;
        match reply.code {
            200..=299 => Ok(()),
            _ => Err(refused(reply)),
        }
    }

    fn list_text(&mut self, command: &str) -> Result<String> {
        let mut list = Vec::new();
        self.transfer(command, |wire| {
            let most = LARGEST_LIST as u64;
            let read = wire.take(most).read_to_end(&mut list);
            read.map(drop).map_err(|e| Error::Ended(e.to_string()))
        })?;
        Ok(String::from_utf8_lossy(&list).into_owned())
    }

    /// Everything in the folder, with names of every kind.
    fn everything(&mut self, folder: &str) -> Result<Vec<Item>> {
        if self.has_mlst {
            let list = self.list_text(&format!("MLSD {folder}"))?;
            return Ok(list.lines().filter_map(facts).collect());
        }
        // An option or a space in a name could be misread, so the folder is entered first.
        self.act(&format!("CWD {folder}"))?;
        let list = self.list_text("LIST -a")?;
        let year = time::this_year();
        Ok(list.lines().filter_map(|line| listed(line, year)).collect())
    }
}

/// `Entering Extended Passive Mode (|||6446|)`
fn extended_port(text: &str) -> Option<u16> {
    let inside = text.rsplit_once('(')?.1.split_once(')')?.0;
    let separator = inside.chars().next()?;
    inside.split(separator).nth(3)?.parse().ok()
}

/// `Entering Passive Mode (10,0,0,1,25,46)`
fn passive_port(text: &str) -> Option<u16> {
    let numbers: Vec<&str> = text
        .split(|c: char| !c.is_ascii_digit() && c != ',')
        .collect();
    let numbers = numbers.into_iter();
    let numbers = numbers.rev().find(|part| part.matches(',').count() == 5)?;
    let mut last = numbers.rsplit(',').map(|n| n.parse::<u8>().ok());
    let (low, high) = (last.next()??, last.next()??);
    Some(u16::from_be_bytes([high, low]))
}

/// `type=file;size=12;modify=20260131235959; name`
fn facts(line: &str) -> Option<Item> {
    let (facts, name) = line.split_once(' ')?;
    // Otherwise it is only a sentence, such as "End MLST.".
    if !facts.contains('=') {
        return None;
    }
    let mut item = Item::file(name, 0, None);
    item.kind = Kind::Other;
    for fact in facts.split(';') {
        let Some((what, value)) = fact.split_once('=') else {
            continue;
        };
        match &what.to_lowercase()[..] {
            "type" => {
                let value = value.to_lowercase();
                item.kind = match &value[..] {
                    "file" => Kind::File,
                    "dir" => Kind::Folder,
                    // The folder itself, and the one above.
                    "cdir" | "pdir" => return None,
                    other if other.contains("link") => Kind::Link,
                    _ => Kind::Other,
                };
            }
            "size" => item.size = value.parse().unwrap_or(0),
            "modify" => item.modified = time::digits(value),
            _ => {}
        }
    }
    item.leads_to_folder = item.kind == Kind::Folder;
    Some(item)
}

/// Takes the next word, and the spaces after it.
fn word<'a>(rest: &mut &'a str) -> Option<&'a str> {
    let text = rest.trim_start();
    let end = text.find(' ')?;
    *rest = &text[end..];
    Some(&text[..end])
}

/// A line that was made for people, in the way of Unix or of Windows.
fn listed(line: &str, this_year: i64) -> Option<Item> {
    let line = line.trim_end();
    let mut rest = line;
    let first = word(&mut rest)?;
    if first.starts_with(|c: char| c.is_ascii_digit()) {
        return listed_by_windows(first, rest);
    }
    let kind = match first.as_bytes().first()? {
        b'd' => Kind::Folder,
        b'-' => Kind::File,
        b'l' => Kind::Link,
        b'b' | b'c' | b'p' | b's' => Kind::Other,
        _ => return None,
    };
    if first.len() < 10 {
        return None;
    }
    for _ in 0..3 {
        word(&mut rest)?;
    }
    let size = word(&mut rest)?.parse().unwrap_or(0);
    let month = time::month(word(&mut rest)?)?;
    let day = word(&mut rest)?.parse().ok()?;
    let last = word(&mut rest)?;
    let modified = match last.split_once(':') {
        Some((hour, minute)) => {
            let at = |year| {
                let (hour, minute) = (hour.parse().ok()?, minute.parse().ok()?);
                time::from_parts([year, month, day, hour, minute, 0])
            };
            // Without a year it was in the last months. One day for other time zones.
            let soon = SystemTime::now() + Duration::from_secs(86_400);
            at(this_year)
                .filter(|time| *time < soon)
                .or_else(|| at(this_year - 1))
        }
        None => time::from_parts([last.parse().ok()?, month, day, 0, 0, 0]),
    };
    // Exactly one space, because the name can begin with others.
    let name = rest.strip_prefix(' ')?;
    let name = match kind {
        Kind::Link => name.split_once(" -> ").map_or(name, |(name, _)| name),
        _ => name,
    };
    if matches!(name, "." | "..") {
        return None;
    }
    Some(Item {
        name: name.to_owned(),
        kind,
        size,
        modified,
        leads_to_folder: kind == Kind::Folder,
    })
}

/// `01-31-26  11:59PM       <DIR>          name`
fn listed_by_windows(date: &str, mut rest: &str) -> Option<Item> {
    let mut date = date.split('-').map(|part| part.parse::<i64>().ok());
    let (month, day, year) = (date.next()??, date.next()??, date.next()??);
    let year = match year {
        0..70 => year + 2000,
        70..100 => year + 1900,
        year => year,
    };
    let clock = word(&mut rest)?;
    let (hour, minute) = clock.split_once(':')?;
    let hour: i64 = hour.parse().ok()?;
    let hour = match (minute.get(2..), hour) {
        (Some("PM"), 1..12) => hour + 12,
        (Some("AM"), 12) => 0,
        _ => hour,
    };
    let minute = minute.get(..2)?.parse().ok()?;
    let modified = time::from_parts([year, month, day, hour, minute, 0]);
    let what = word(&mut rest)?;
    let name = rest.trim_start();
    match what {
        "<DIR>" => Some(Item {
            modified,
            ..Item::folder(name)
        }),
        size => Some(Item::file(name, size.parse().ok()?, modified)),
    }
}

impl Storage for Ftp {
    fn is_broken(&self) -> bool {
        self.broken
    }

    fn full_path(&mut self, path: &str) -> Result<String> {
        if path != "." {
            return Ok(path.to_owned());
        }
        let reply = self.act("PWD")?;
        // Quotes in the name are doubled.
        let inside = reply
            .text
            .split_once('"')
            .and_then(|(_, rest)| rest.rsplit_once('"'));
        let path = inside.ok_or(Error::NotUnderstood)?.0.replace("\"\"", "\"");
        match path.starts_with('/') {
            true => Ok(path),
            false => Ok("/".to_owned()),
        }
    }

    fn details(&mut self, path: &str) -> Result<Item> {
        let (folder, name) = split(path);
        if name.is_empty() {
            return Ok(Item::folder(name));
        }
        if self.has_mlst {
            let reply = self.ask(&format!("MLST {path}"))?;
            if reply.code == 250 {
                // The line of the item begins with a space, and names it with or without folder.
                let mut lines = reply
                    .text
                    .lines()
                    .filter_map(|line| facts(line.trim_start()));
                let mut item = lines.next_back().ok_or(Error::NotUnderstood)?;
                item.name = name.to_owned();
                return Ok(item);
            }
            // The reason is not always clear, so the folder is asked instead.
        }
        let items = self.everything(folder)?;
        let found = items.into_iter().find(|item| item.name == name);
        found.ok_or(Error::NotFound)
    }

    fn list(&mut self, folder: &str) -> Result<(Vec<Item>, usize)> {
        let items = self.everything(folder)?;
        let (good, bad): (Vec<_>, Vec<_>) = items
            .into_iter()
            .partition(|item| crate::server::is_usable(&item.name));
        Ok((good, bad.len()))
    }

    fn make_folder(&mut self, path: &str) -> Result<()> {
        self.act(&format!("MKD {path}")).map(drop)
    }

    fn remove_folder(&mut self, path: &str) -> Result<()> {
        self.act(&format!("RMD {path}")).map(drop)
    }

    fn remove_file(&mut self, path: &str) -> Result<()> {
        self.act(&format!("DELE {path}")).map(drop)
    }

    fn rename(&mut self, from: &str, to: &str) -> Result<()> {
        // Checked first, because the second command has to follow the first one at once.
        if to.contains(['\r', '\n', '\0']) {
            return Err(Error::Local("this name cannot be sent".to_owned()));
        }
        self.act(&format!("RNFR {from}"))?;
        self.act(&format!("RNTO {to}")).map(drop)
    }

    fn set_modified(&mut self, path: &str, modified: SystemTime) -> Result<()> {
        if !self.has_mfmt {
            return Err(Error::Refused("it does not keep dates".to_owned()));
        }
        let stamp = time::stamp(modified).replace(['T', 'Z'], "");
        self.act(&format!("MFMT {stamp} {path}")).map(drop)
    }

    fn read(&mut self, path: &str, take: Take) -> Result<()> {
        self.transfer(&format!("RETR {path}"), |mut wire| {
            let mut buffer = vec![0; PART];
            loop {
                match wire.read(&mut buffer) {
                    Ok(0) => return Ok(()),
                    Ok(count) => take(&buffer[..count])?,
                    Err(error) => return Err(Error::Ended(error.to_string())),
                }
            }
        })
    }

    fn write(&mut self, path: &str, size: u64, give: Give) -> Result<()> {
        self.transfer(&format!("STOR {path}"), |mut wire| {
            let mut buffer = vec![0; PART];
            let mut total = 0;
            loop {
                let count = match give(&mut buffer) {
                    Ok(count) => count,
                    Err(error) => {
                        // Some servers never answer if the encryption just breaks off. The caller
                        // deletes what is there.
                        let _ = wire.finish();
                        return Err(error);
                    }
                };
                if count == 0 {
                    break;
                }
                total += count as u64;
                let sent = wire.write_all(&buffer[..count]);
                sent.map_err(|error| Error::Ended(error.to_string()))?;
            }
            if total != size {
                return Err(changed());
            }
            wire.finish().map_err(|e| Error::Ended(e.to_string()))
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn lists_for_programs_are_read() {
        let item = facts("Type=file;Size=12;Modify=20260131235959.5; a  b;c.txt").unwrap();
        assert_eq!((item.name.as_str(), item.size), ("a  b;c.txt", 12));
        assert!(item.modified.is_some());
        assert_eq!(facts("type=dir; x").unwrap().kind, Kind::Folder);
        assert_eq!(
            facts("type=OS.unix=slink:/etc; x").unwrap().kind,
            Kind::Link
        );
        assert_eq!(facts("type=cdir; ."), None);
        assert_eq!(facts("End MLST."), None);
    }

    #[test]
    fn lists_for_people_are_read() {
        let line = "-rw-r--r--   1 me   group       12 Nov  6  1994 a  b.txt";
        let item = listed(line, 2026).unwrap();
        assert_eq!((item.name.as_str(), item.size), ("a  b.txt", 12));
        assert_eq!(item.modified, time::digits("19941106000000"));
        let link = "lrwxrwxrwx 1 me group 4 Jan  1 00:00 to -> /etc";
        let link = listed(link, time::this_year()).unwrap();
        assert_eq!((link.name.as_str(), link.kind), ("to", Kind::Link));
        assert!(link.modified.unwrap() < SystemTime::now() + Duration::from_secs(86_400));
        let folder = listed("drwxr-xr-x 2 me g 4096 Jan  1  2020 .x", 2026).unwrap();
        assert!(folder.leads_to_folder);
        for nothing in ["total 12", "", "drwxr-xr-x 2 me g 4096 Jan  1  2020 .."] {
            assert_eq!(listed(nothing, 2026), None);
        }
        let item = listed("01-31-26  11:59PM       <DIR>          my folder", 2026).unwrap();
        assert_eq!((item.name.as_str(), item.kind), ("my folder", Kind::Folder));
        assert_eq!(item.modified, time::digits("20260131235900"));
        let item = listed("01-31-2026  12:05AM   1234 a.txt", 2026).unwrap();
        assert_eq!(
            (item.size, item.modified),
            (1234, time::digits("20260131000500"))
        );
    }

    #[test]
    fn ports_are_read() {
        let text = "Entering Extended Passive Mode (|||6446|)";
        assert_eq!(extended_port(text), Some(6446));
        assert_eq!(
            passive_port("Entering Passive Mode (10,0,0,1,25,46)."),
            Some(6446)
        );
        assert_eq!(passive_port("Entering Passive Mode"), None);
        assert_eq!(extended_port("()"), None);
    }
}
