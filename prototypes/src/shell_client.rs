// Copyright (c) 2026 Buddhimal Chamod Madagedara. All rights reserved.

//! App side of the shell host. Every call has a deadline. A host that hangs or crashes is
//! killed, and the next call starts a new one. Call from a background thread only.

use std::io::{BufRead, BufReader, Write};
use std::os::windows::io::AsRawHandle;
use std::path::{Path, PathBuf};
use std::process::{Child, ChildStdin, Command, Stdio};
use std::sync::mpsc::{Receiver, RecvTimeoutError, channel};
use std::time::{Duration, Instant};

use windows::Win32::Foundation::{CloseHandle, HANDLE};
use windows::Win32::System::JobObjects::{
    AssignProcessToJobObject, CreateJobObjectW, JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE,
    JOB_OBJECT_LIMIT_SILENT_BREAKAWAY_OK, JOBOBJECT_EXTENDED_LIMIT_INFORMATION,
    JobObjectExtendedLimitInformation, SetInformationJobObject,
};
use windows::core::PCWSTR;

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
    /// Ends the host if the app itself is killed, even when the host is hung.
    _job: Job,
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
        let job = Job::holding(&child).inspect_err(|_| {
            // Without the job the host could outlive the app, so do not use it.
            let _ = child.kill();
        })?;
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
            _job: job,
        })
    }
}

/// A Windows job that ends its process when the last handle closes.
struct Job(HANDLE);

// SAFETY: a job handle may be used and closed from any thread.
unsafe impl Send for Job {}

impl Job {
    fn holding(child: &Child) -> std::io::Result<Self> {
        let mut limits = JOBOBJECT_EXTENDED_LIMIT_INFORMATION::default();
        // Breakaway matters: programs opened from the menu must stay open, with any unsaved
        // work, when the host is restarted or the app closes.
        limits.BasicLimitInformation.LimitFlags =
            JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE | JOB_OBJECT_LIMIT_SILENT_BREAKAWAY_OK;
        // SAFETY: the handles are open, and the pointer and size describe `limits`.
        unsafe {
            let job = Self(CreateJobObjectW(None, PCWSTR::null())?);
            SetInformationJobObject(
                job.0,
                JobObjectExtendedLimitInformation,
                (&raw const limits).cast(),
                size_of_val(&limits) as u32,
            )?;
            AssignProcessToJobObject(job.0, HANDLE(child.as_raw_handle()))?;
            Ok(job)
        }
    }
}

impl Drop for Job {
    fn drop(&mut self) {
        // SAFETY: this is the only handle to the job, closed once.
        let _ = unsafe { CloseHandle(self.0) };
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// `cmd` stands in for the host and `ping` for a program opened from the menu.
    #[test]
    fn closing_the_job_ends_the_host_but_not_programs_it_opened() {
        let mut host = Command::new("cmd")
            .args(["/q", "/k"])
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .spawn()
            .unwrap();
        let job = Job::holding(&host).unwrap();
        let mut stdin = host.stdin.take().unwrap();
        writeln!(stdin, "ping -n 4 127.0.0.1").unwrap();
        let mut output = BufReader::new(host.stdout.take().unwrap()).lines();
        let mut next_reply = || output.any(|line| line.is_ok_and(|l| l.contains("127.0.0.1:")));
        assert!(next_reply(), "ping did not start");

        drop(job);
        assert!(!host.wait().unwrap().success() || host.try_wait().unwrap().is_some());
        // `stdin` is still open, so only the job can have ended `cmd`.
        assert!(next_reply(), "the opened program was ended with the host");
        drop(stdin);
    }
}
