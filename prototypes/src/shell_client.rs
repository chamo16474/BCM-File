// Copyright (c) 2026 Buddhimal Chamod Madagedara. All rights reserved.

//! App side of the shell host. Every call has a deadline. A host that hangs or crashes is
//! killed, and the next call starts a new one. Call from a background thread only.

use std::io::{BufRead, BufReader, Write};
use std::path::{Path, PathBuf};
use std::process::{Child, ChildStdin, Command, Stdio};
use std::sync::mpsc::{Receiver, RecvTimeoutError, channel};
use std::time::{Duration, Instant};

use crate::wire::{MenuItem, Request, Response};

#[derive(Debug, PartialEq, Eq)]
pub enum HostError {
    TimedOut,
    Crashed,
    /// The host answered, but the shell reported an error.
    Shell(String),
    CannotStart(String),
}

pub struct ShellClient {
    exe: PathBuf,
    timeout: Duration,
    host: Option<Host>,
}

struct Host {
    child: Child,
    stdin: ChildStdin,
    responses: Receiver<Response>,
}

impl Drop for Host {
    fn drop(&mut self) {
        // Both fail only when the process has already ended.
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

impl ShellClient {
    pub fn new(exe: PathBuf, timeout: Duration) -> Self {
        Self {
            exe,
            timeout,
            host: None,
        }
    }

    pub fn query(&mut self, path: &Path) -> Result<Vec<MenuItem>, HostError> {
        self.call(&Request::Query(path.to_owned()))
    }

    pub fn invoke(&mut self, path: &Path, id: u32) -> Result<(), HostError> {
        self.call(&Request::Invoke {
            path: path.to_owned(),
            id,
        })
        .map(drop)
    }

    pub fn host_id(&self) -> Option<u32> {
        self.host.as_ref().map(|host| host.child.id())
    }

    pub fn call(&mut self, request: &Request) -> Result<Vec<MenuItem>, HostError> {
        let mut host = match self.host.take() {
            Some(host) => host,
            None => Host::start(&self.exe).map_err(|e| HostError::CannotStart(e.to_string()))?,
        };
        // On any early return `host` is dropped, which kills the process.
        writeln!(host.stdin, "{}", request.encode()).map_err(|_| HostError::Crashed)?;
        let deadline = Instant::now() + self.timeout;
        let mut items = Vec::new();
        let result = loop {
            let left = deadline.saturating_duration_since(Instant::now());
            match host.responses.recv_timeout(left) {
                Ok(Response::Item(item)) => items.push(item),
                Ok(Response::Done) => break Ok(items),
                Ok(Response::Failed(message)) => break Err(HostError::Shell(message)),
                Err(RecvTimeoutError::Timeout) => return Err(HostError::TimedOut),
                Err(RecvTimeoutError::Disconnected) => return Err(HostError::Crashed),
            }
        };
        self.host = Some(host);
        result
    }
}

impl Host {
    fn start(exe: &Path) -> std::io::Result<Self> {
        let mut child = Command::new(exe)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .spawn()?;
        let (Some(stdin), Some(stdout)) = (child.stdin.take(), child.stdout.take()) else {
            unreachable!("both pipes were requested above");
        };
        let (sender, responses) = channel();
        std::thread::spawn(move || {
            // Ends when the host exits or sends something that is not our protocol.
            for line in BufReader::new(stdout).lines().map_while(Result::ok) {
                let Some(response) = Response::decode(&line) else {
                    break;
                };
                if sender.send(response).is_err() {
                    break;
                }
            }
        });
        Ok(Self {
            child,
            stdin,
            responses,
        })
    }
}
