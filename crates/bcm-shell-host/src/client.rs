// Copyright (c) 2026 Buddhimal Chamod Madagedara. All rights reserved.

//! App side of the shell host. A host that stays silent too long or crashes is ended, and
//! the next call starts a new one. Call from a background thread only.

use std::io::{BufRead, BufReader, Write};
use std::os::windows::io::AsRawHandle;
use std::os::windows::process::CommandExt;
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
use windows::Win32::UI::WindowsAndMessaging::AllowSetForegroundWindow;
use windows::core::PCWSTR;

use crate::wire::{Request, Response};

#[derive(Debug, PartialEq, Eq, thiserror::Error)]
pub enum HostError {
    #[error("the Windows shell did not answer in time")]
    TimedOut,
    #[error("the Windows shell stopped unexpectedly")]
    Crashed,
    #[error("stopped")]
    Stopped,
    #[error("{0}")]
    Shell(String),
    #[error("the shell host cannot be started: {0}")]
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
    /// `timeout` is the longest silence between two answers.
    pub fn new(exe: PathBuf, timeout: Duration) -> Self {
        Self {
            exe,
            timeout,
            host: None,
        }
    }

    /// Ends the host. The next call starts a new one.
    pub fn rest(&mut self) {
        self.host = None;
    }

    /// Passes every answer to `on_answer`. After an error, items without an answer are in an
    /// unknown state.
    pub fn call(
        &mut self,
        request: &Request,
        on_answer: impl FnMut(Response),
    ) -> Result<(), HostError> {
        self.call_until(request, on_answer, || false)
    }

    /// Like `call`, but stops when `stop` says so. Some requests can end by themselves then, so
    /// that it is known what was done. For the others, the host is ended.
    pub fn call_until(
        &mut self,
        request: &Request,
        mut on_answer: impl FnMut(Response),
        stop: impl Fn() -> bool,
    ) -> Result<(), HostError> {
        const LOOK: Duration = Duration::from_millis(200);
        let mut host = match self.host.take() {
            Some(host) => host,
            None => Host::start(&self.exe).map_err(|e| HostError::CannotStart(e.to_string()))?,
        };
        // Dialogs of the host may then come to the front. Fails harmlessly otherwise.
        // SAFETY: takes only the process ID.
        let _ = unsafe { AllowSetForegroundWindow(host.child.id()) };
        // On any early return `host` is dropped, which ends the process.
        writeln!(host.stdin, "{}", request.encode()).map_err(|_| HostError::Crashed)?;
        let mut failure = None;
        let mut heard = Instant::now();
        let mut told = false;
        loop {
            let left = self.timeout.saturating_sub(heard.elapsed());
            let answer = host.responses.recv_timeout(left.min(LOOK));
            if !told && stop() {
                if !request.can_stop() {
                    return Err(HostError::Stopped);
                }
                let line = Request::Stop.encode();
                writeln!(host.stdin, "{line}").map_err(|_| HostError::Crashed)?;
                told = true;
            }
            if answer.is_ok() {
                heard = Instant::now();
            }
            match answer {
                Ok(Response::Done) => break,
                Ok(Response::Failed(message)) => failure = Some(HostError::Shell(message)),
                Ok(response) => on_answer(response),
                Err(RecvTimeoutError::Timeout) if left > LOOK => {}
                Err(RecvTimeoutError::Timeout) => return Err(HostError::TimedOut),
                Err(RecvTimeoutError::Disconnected) => return Err(HostError::Crashed),
            }
        }
        self.host = Some(host);
        failure.map_or(Ok(()), Err)
    }
}

impl Host {
    fn start(exe: &Path) -> std::io::Result<Self> {
        const CREATE_NO_WINDOW: u32 = 0x0800_0000;
        let mut child = Command::new(exe)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .creation_flags(CREATE_NO_WINDOW)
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

    /// A script stands in for the host. It answers for one item, and for the second one only
    /// after it was told to stop.
    #[test]
    fn recycling_is_stopped_between_two_items() {
        let folder = tempfile::tempdir().unwrap();
        let program = folder.path().join("host.cmd");
        let (a, b) = (PathBuf::from("a"), PathBuf::from("b"));
        let answer = |path: &PathBuf| Response::Restored(path.clone()).encode();
        let script = format!(
            "@set /p first=\r\n@echo {}\r\n@set /p second=\r\n@if \"%second%\"==\"stop\" echo \
             {}\r\n@echo done\r\n@set /p third=\r\n",
            answer(&a),
            answer(&b)
        );
        std::fs::write(&program, script).unwrap();
        let mut client = ShellClient::new(program, Duration::from_secs(20));
        let seen = std::cell::RefCell::new(Vec::new());
        let result = client.call_until(
            &Request::Recycle(Vec::new()),
            |answer| seen.borrow_mut().push(answer),
            || !seen.borrow().is_empty(),
        );
        assert_eq!(result, Ok(()));
        assert_eq!(seen.take(), [Response::Restored(a), Response::Restored(b)]);
        assert!(client.host.is_some());
    }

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
