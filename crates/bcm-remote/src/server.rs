// Copyright (c) 2026 Buddhimal Chamod Madagedara. All rights reserved.

//! Where a server is, and how the OpenSSH program is started for it.

use std::ffi::OsStr;
use std::os::windows::process::CommandExt;
use std::path::{Component, Path, PathBuf};
use std::process::{Command, Stdio};

use crate::{Client, Error, Result};

/// Looks like a share, so that all paths work as usual. No real server can have this name,
/// because of the colon, so such a path never reaches the network by accident.
const ROOT: &str = r"\\sftp:";

#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub struct Server {
    pub user: String,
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
    /// Reads `user@host`, `user@host:port` or `sftp://user@host:port/folder`. The folder is
    /// empty if there is none.
    pub fn parse(text: &str) -> Option<(Self, String)> {
        let text = text.trim();
        let text = text.strip_prefix("sftp://").unwrap_or(text);
        let (address, folder) = match text.find('/') {
            Some(at) => (&text[..at], &text[at..]),
            None => (text, ""),
        };
        let (user, place) = address.rsplit_once('@')?;
        let (host, port) = match place.rsplit_once(':') {
            Some((host, port)) => (host, port.parse().ok().filter(|port| *port != 0)?),
            None => (place, 22),
        };
        let good = is_word(user, "._-") && is_word(host, ".-");
        good.then(|| {
            let server = Self {
                user: user.to_owned(),
                host: host.to_lowercase(),
                port,
            };
            (server, folder.to_owned())
        })
    }

    /// The path of a folder on this server, as the rest of the program sees it.
    pub fn path(&self, folder: &str) -> PathBuf {
        let folder = folder.replace('/', r"\");
        let port = match self.port {
            22 => String::new(),
            port => format!(",{port}"),
        };
        format!(
            r"{ROOT}\{}@{}{port}\{}",
            self.user,
            self.host,
            folder.trim_matches('\\')
        )
        .into()
    }

    /// The usual way to write it. `parse` reads it.
    pub fn address(&self, folder: &str) -> String {
        let port = match self.port {
            22 => String::new(),
            port => format!(":{port}"),
        };
        format!("sftp://{}@{}{port}{folder}", self.user, self.host)
    }

    /// The server and its folder, which begins with `/`. `None` for every other path.
    pub fn locate(path: &Path) -> Option<(Self, String)> {
        let mut parts = path.components();
        let Component::Prefix(prefix) = parts.next()? else {
            return None;
        };
        let address = prefix.as_os_str().to_str()?.strip_prefix(ROOT)?;
        let address = address.strip_prefix('\\')?.replace(',', ":");
        let (server, _) = Self::parse(&address)?;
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

    /// Whether the path belongs to a server, without looking closer.
    pub fn is_remote(path: &Path) -> bool {
        let start = path.as_os_str().to_string_lossy();
        start.get(..ROOT.len()) == Some(ROOT)
    }

    /// Starts the OpenSSH program. It asks for passwords and unknown servers through `ask`,
    /// which is a program that gets the question as its argument and prints the answer.
    pub fn connect(&self, ask: &Path) -> Result<Client> {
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
        ] {
            assert_eq!(Server::parse(bad), None, "{bad}");
        }
    }

    #[test]
    fn paths_go_both_ways() {
        for (text, path) in [
            ("me@host", r"\\sftp:\me@host\"),
            ("me@host:2222/a b/c", r"\\sftp:\me@host,2222\a b\c"),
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
        for other in [r"\\server\share\x", r"C:\sftp", r"\\sftp\me@host\x"] {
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
