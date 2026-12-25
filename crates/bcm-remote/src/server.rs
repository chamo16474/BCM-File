// Copyright (c) 2026 Buddhimal Chamod Madagedara. All rights reserved.

//! Where a server or a device is, and how a connection to it begins.

use std::ffi::OsStr;
use std::os::windows::process::CommandExt;
use std::path::{Component, Path, PathBuf};
use std::process::{Command, Stdio};

use crate::dav::Dav;
use crate::ftp::Ftp;
use crate::http::{Http, decode};
use crate::s3::S3;
use crate::{Client, Error, Result, wpd};

/// The user of FTP servers that are open for everybody.
const NOBODY: &str = "anonymous";

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Scheme {
    Sftp,
    /// FTP with encryption.
    Ftps,
    Ftp,
    /// WebDAV.
    Https,
    Http,
    S3,
    /// A phone, camera or player with a cable.
    Phone,
}

impl Scheme {
    pub const ALL: [Self; 7] = [
        Self::Sftp,
        Self::Ftps,
        Self::Ftp,
        Self::Https,
        Self::Http,
        Self::S3,
        Self::Phone,
    ];

    /// The beginning of an address. In a path it comes after `\\`, and a colon follows. So it
    /// looks like a share, and all paths work as usual. No real server can have such a name,
    /// so such a path never reaches the network by accident.
    pub fn text(self) -> &'static str {
        match self {
            Self::Sftp => "sftp",
            Self::Ftps => "ftps",
            Self::Ftp => "ftp",
            Self::Https => "https",
            Self::Http => "http",
            Self::S3 => "s3",
            Self::Phone => "phone",
        }
    }

    fn port(self) -> u16 {
        match self {
            Self::Sftp => 22,
            // The encryption begins after the greeting, on the usual port.
            Self::Ftps | Self::Ftp => 21,
            Self::Https | Self::S3 => 443,
            Self::Http => 80,
            Self::Phone => 0,
        }
    }

    /// Also the names that other programs use.
    fn read(text: &str) -> Option<Self> {
        let text = match &text.to_lowercase()[..] {
            "ftpes" => "ftps",
            "davs" | "webdavs" => "https",
            "dav" | "webdav" => "http",
            other => other,
        }
        .to_owned();
        let mut all = Self::ALL.into_iter();
        all.find(|scheme| scheme.text() == text)
    }

    /// Whether everybody on the way can read the password and the files.
    pub fn is_open(self) -> bool {
        matches!(self, Self::Ftp | Self::Http)
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub struct Server {
    pub scheme: Scheme,
    /// The access key for S3. Empty for a device.
    pub user: String,
    /// The name of a device.
    pub host: String,
    pub port: u16,
}

/// Letters that have no meaning for a command line or a path. A leading "-" would be an option.
fn is_word(text: &str, others: &str) -> bool {
    !text.is_empty()
        && text.len() <= 255
        && !text.starts_with('-')
        && text
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || others.contains(c))
}

impl Server {
    /// Reads `user@host`, `user@host:port` or `sftp://user@host:port/folder`, and the same with
    /// the other schemes. The folder is empty if there is none.
    pub fn parse(text: &str) -> Option<(Self, String)> {
        let text = text.trim();
        let (scheme, text) = match text.split_once("://") {
            Some((scheme, rest)) => (Scheme::read(scheme)?, rest),
            None => (Scheme::Sftp, text),
        };
        let (address, folder) = match text.find('/') {
            Some(at) => (&text[..at], &text[at..]),
            None => (text, ""),
        };
        let web = matches!(scheme, Scheme::Https | Scheme::Http);
        // Such addresses are copied from a browser.
        let folder = match web {
            true => decode(folder)?,
            false => folder.to_owned(),
        };
        if scheme == Scheme::Phone {
            return is_usable(address).then(|| (Self::phone(address), folder));
        }
        let (user, place) = match address.rsplit_once('@') {
            Some(parts) => parts,
            None if matches!(scheme, Scheme::Ftp | Scheme::Ftps) => (NOBODY, address),
            None => return None,
        };
        let (host, port) = match place.rsplit_once(':') {
            Some((host, port)) => (host, port.parse().ok().filter(|port| *port != 0)?),
            None => (place, scheme.port()),
        };
        let others = match scheme {
            Scheme::Sftp => "._-",
            // Often a mail address.
            _ => "._-@+",
        };
        let good = is_word(user, others) && is_word(host, ".-");
        good.then(|| {
            let server = Self {
                scheme,
                user: user.to_owned(),
                host: host.to_lowercase(),
                port,
            };
            (server, folder)
        })
    }

    /// `name` is one of `phones`.
    pub fn phone(name: &str) -> Self {
        Self {
            scheme: Scheme::Phone,
            user: String::new(),
            host: name.to_owned(),
            port: 0,
        }
    }

    /// `user@host:port`, with another separator before the port.
    fn place(&self, separator: char) -> String {
        let port = match self.port == self.scheme.port() {
            true => String::new(),
            false => format!("{separator}{}", self.port),
        };
        match self.scheme {
            Scheme::Phone => self.host.clone(),
            _ => format!("{}@{}{port}", self.user, self.host),
        }
    }

    /// The path of a folder on this server, as the rest of the program sees it.
    pub fn path(&self, folder: &str) -> PathBuf {
        let folder = folder.replace('/', r"\");
        format!(
            r"\\{}:\{}\{}",
            self.scheme.text(),
            self.place(','),
            folder.trim_matches('\\')
        )
        .into()
    }

    /// The usual way to write it. `parse` reads it.
    pub fn address(&self, folder: &str) -> String {
        let folder = match self.scheme {
            Scheme::Https | Scheme::Http => folder.replace('%', "%25"),
            _ => folder.to_owned(),
        };
        format!("{}://{}{folder}", self.scheme.text(), self.place(':'))
    }

    /// The server and its folder, which begins with `/`. `None` for every other path.
    pub fn locate(path: &Path) -> Option<(Self, String)> {
        let mut parts = path.components();
        let Component::Prefix(prefix) = parts.next()? else {
            return None;
        };
        let address = prefix.as_os_str().to_str()?.strip_prefix(r"\\")?;
        let (scheme, address) = address.split_once(r":\")?;
        let address = match scheme {
            "phone" => address.to_owned(),
            _ => address.replace(',', ":"),
        };
        Scheme::read(scheme).filter(|known| known.text() == scheme)?;
        let (server, _) = Self::parse(&format!("{scheme}://{address}"))?;
        let mut folder = String::new();
        for part in parts {
            match part {
                Component::RootDir => {}
                Component::Normal(name) => {
                    folder.push('/');
                    folder.push_str(name.to_str()?);
                }
                _ => return None,
            }
        }
        if folder.is_empty() {
            folder.push('/');
        }
        Some((server, folder))
    }

    /// Whether the path belongs to a server or device, without looking closer.
    pub fn is_remote(path: &Path) -> bool {
        let text = path.as_os_str().to_string_lossy();
        let Some(rest) = text.strip_prefix(r"\\") else {
            return false;
        };
        let scheme = rest.split_once(r":\").map(|(scheme, _)| scheme);
        scheme.is_some_and(|scheme| Scheme::ALL.iter().any(|one| one.text() == scheme))
    }

    /// Whether `connect` must be given a password. OpenSSH asks for it itself.
    pub fn needs_password(&self) -> bool {
        match self.scheme {
            Scheme::Sftp | Scheme::Phone => false,
            Scheme::Ftp | Scheme::Ftps => self.user != NOBODY,
            Scheme::Https | Scheme::Http | Scheme::S3 => true,
        }
    }

    /// The OpenSSH program asks for passwords and unknown servers through `ask`, which is a
    /// program that gets the question as its argument and prints the answer. `password` is for
    /// all others.
    pub fn connect(&self, ask: &Path, password: &str) -> Result<Client> {
        let (user, host, port) = (&self.user[..], &self.host[..], self.port);
        let password = match self.needs_password() {
            true => password,
            // What such servers expect. It says nothing about the user.
            false => "guest@",
        };
        match self.scheme {
            Scheme::Sftp => self.connect_with_ssh(ask),
            Scheme::Ftp | Scheme::Ftps => {
                let secure = self.scheme == Scheme::Ftps;
                Ftp::connect(host, port, user, password, secure).map(Client::new)
            }
            Scheme::Https | Scheme::Http => {
                let http = Http::new(host, port, self.scheme == Scheme::Https)?;
                let origin = match port == self.scheme.port() {
                    true => format!("{}://{host}", self.scheme.text()),
                    false => format!("{}://{host}:{port}", self.scheme.text()),
                };
                Ok(Client::new(Dav::new(http, origin, user, password)))
            }
            Scheme::S3 => {
                // Without encryption only for a server on this PC.
                let secure = !matches!(host, "localhost" | "127.0.0.1");
                let http = Http::new(host, port, secure)?;
                let storage = S3::new(http, host.to_owned(), port, user, password);
                Ok(Client::new(storage))
            }
            Scheme::Phone => wpd::open(host).map(Client::new),
        }
    }

    fn connect_with_ssh(&self, ask: &Path) -> Result<Client> {
        const CREATE_NO_WINDOW: u32 = 0x0800_0000;
        let windows = std::env::var_os("SystemRoot").unwrap_or_else(|| r"C:\Windows".into());
        let program = PathBuf::from(windows).join(r"System32\OpenSSH\ssh.exe");
        if !program.is_file() {
            let text = "the OpenSSH client of Windows is not installed (Settings > System > \
                        Optional features)";
            return Err(Error::Local(text.to_owned()));
        }
        let mut command = Command::new(program);
        command
            .args(self.arguments())
            .env("SSH_ASKPASS", ask)
            .env("SSH_ASKPASS_REQUIRE", "force")
            .env("BCM_ASKPASS", format!("{}@{}", self.user, self.host))
            .stderr(Stdio::piped())
            .creation_flags(CREATE_NO_WINDOW);
        Client::start(command)
    }

    fn arguments(&self) -> Vec<String> {
        let options = [
            // The server gets nothing but the files.
            "ForwardAgent=no",
            "ForwardX11=no",
            "ClearAllForwardings=yes",
            "PermitLocalCommand=no",
            "ConnectTimeout=20",
            "NumberOfPasswordPrompts=2",
            // The welcome text of a server is not an error.
            "LogLevel=ERROR",
            // Notices within a minute that a server is gone.
            "ServerAliveInterval=15",
            "ServerAliveCountMax=3",
        ];
        let mut arguments: Vec<String> = options.iter().map(|o| format!("-o{o}")).collect();
        arguments.extend(["-p".into(), self.port.to_string()]);
        arguments.extend(["-l".into(), self.user.clone()]);
        arguments.extend(["-s".into(), self.host.clone(), "sftp".into()]);
        arguments
    }
}

/// A name of a server that can also be a name on Windows.
pub(crate) fn is_usable(name: &str) -> bool {
    !name.contains(['/', '\\']) && bcm_ops::items::check_name(OsStr::new(name)).is_ok()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn addresses_are_read_and_dangerous_ones_refused() {
        let (server, folder) = Server::parse(" sftp://me@Example.com:2222/home/me ").unwrap();
        assert_eq!((server.host.as_str(), server.port), ("example.com", 2222));
        assert_eq!((server.user.as_str(), folder.as_str()), ("me", "/home/me"));
        assert_eq!(Server::parse("me@10.0.0.1").unwrap().0.port, 22);
        for bad in [
            "",
            "host",
            "@host",
            "me@",
            "-oProxyCommand=x@host",
            "me@-oProxyCommand=calc",
            "me@host:0",
            "me@host:x",
            "me@a b",
            r"me@a\b",
            "me@host;x",
            "me@[::1]",
            "gopher://me",
            "https://host/a",
            "s3://a b",
            "phone://",
            "phone://a:b",
        ] {
            assert_eq!(Server::parse(bad), None, "{bad}");
        }
    }

    #[test]
    fn paths_go_both_ways() {
        for (text, path) in [
            ("me@host", r"\\sftp:\me@host\"),
            ("me@host:2222/a b/c", r"\\sftp:\me@host,2222\a b\c"),
            ("ftp://host/a%20b", r"\\ftp:\anonymous@host\a%20b"),
            (
                "ftps://me@x.com@host:2121/a",
                r"\\ftps:\me@x.com@host,2121\a",
            ),
            ("https://me@host/dav/50%25 a", r"\\https:\me@host\dav\50% a"),
            (
                "s3://KEY@s3.eu-west-1.amazonaws.com/b",
                r"\\s3:\KEY@s3.eu-west-1.amazonaws.com\b",
            ),
            ("phone://My Phone, 2/DCIM", r"\\phone:\My Phone, 2\DCIM"),
        ] {
            let (server, folder) = Server::parse(text).unwrap();
            assert_eq!(server.path(&folder), Path::new(path));
            let place = Server::locate(Path::new(path)).unwrap();
            assert_eq!(place.0, server);
            let address = Server::parse(&server.address(&place.1)).unwrap();
            assert_eq!(address, place);
            assert_eq!(place.1, if folder.is_empty() { "/" } else { &folder });
            assert!(Server::is_remote(Path::new(path)));
            let inside = Path::new(path).join("x");
            assert_eq!(inside.parent(), Some(Path::new(path)));
        }
        for other in [
            r"\\server\share\x",
            r"\\http:x\a\b",
            r"C:\sftp",
            r"\\sftp\me@host\x",
        ] {
            assert_eq!(Server::locate(Path::new(other)), None);
            assert!(!Server::is_remote(Path::new(other)));
        }
        assert_eq!(Server::locate(Path::new(r"\\sftp:\-x@host\")), None);
    }

    #[test]
    fn the_host_is_never_an_option() {
        let (server, _) = Server::parse("me@host:23").unwrap();
        let arguments = server.arguments();
        let end = ["-p", "23", "-l", "me", "-s", "host", "sftp"];
        assert!(arguments.ends_with(&end.map(str::to_owned)));
        assert!(arguments.contains(&"-oForwardAgent=no".to_owned()));
    }
}
