// Copyright (c) 2026 Buddhimal Chamod Madagedara. All rights reserved.

//! One window for everything. If the program already runs with the same settings, a second start
//! tells it what to open, and ends. So a folder that is opened from another program becomes a
//! tab in the window that is already there.
//!
//! They talk through a named pipe. Its name has the settings file and the session in it, so a
//! portable version and other users have their own. Only the user who created the pipe may use
//! it, and a second start first makes sure that the pipe belongs to the same user. The running
//! window only opens folders and searches, which it would also do from the command line.
//! <https://learn.microsoft.com/windows/win32/ipc/named-pipe-security-and-access-rights>

use std::collections::VecDeque;
use std::ffi::OsString;
use std::fs::{File, OpenOptions};
use std::io::{Read, Write};
use std::os::windows::ffi::{OsStrExt, OsStringExt};
use std::os::windows::fs::OpenOptionsExt;
use std::os::windows::io::{AsRawHandle, FromRawHandle};
use std::path::Path;
use std::sync::mpsc::channel;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use sha2::{Digest, Sha256};
use windows::Win32::Foundation::{
    ERROR_FILE_NOT_FOUND, ERROR_PIPE_BUSY, HANDLE, HLOCAL, LocalFree,
};
use windows::Win32::Security::Authorization::{
    ConvertSidToStringSidW, ConvertStringSecurityDescriptorToSecurityDescriptorW, GetSecurityInfo,
    SDDL_REVISION_1, SE_KERNEL_OBJECT,
};
use windows::Win32::Security::{
    EqualSid, GetTokenInformation, OWNER_SECURITY_INFORMATION, PSECURITY_DESCRIPTOR, PSID,
    SECURITY_ATTRIBUTES, TOKEN_QUERY, TOKEN_USER, TokenUser,
};
use windows::Win32::Storage::FileSystem::{
    FILE_FLAG_FIRST_PIPE_INSTANCE, PIPE_ACCESS_DUPLEX, SECURITY_IDENTIFICATION,
};
use windows::Win32::System::Pipes::{
    ConnectNamedPipe, CreateNamedPipeW, DisconnectNamedPipe, GetNamedPipeServerProcessId,
    PIPE_READMODE_BYTE, PIPE_REJECT_REMOTE_CLIENTS, PIPE_TYPE_BYTE, PIPE_WAIT, WaitNamedPipeW,
};
use windows::Win32::System::RemoteDesktop::ProcessIdToSessionId;
use windows::Win32::System::Threading::{GetCurrentProcess, OpenProcessToken};
use windows::Win32::UI::WindowsAndMessaging::AllowSetForegroundWindow;
use windows::core::{Free, HSTRING, Owned, PWSTR};

use crate::browser::{Start, lock};
use crate::signal::Signal;

/// Everything for the user who owns it, and nothing for others.
const OWNER_ONLY: &str = "D:P(A;;FA;;;OW)";
/// Many paths. More would be a mistake.
const LARGEST: usize = 1 << 20;
/// A program that does not answer in this time hangs, so we open our own window.
const PATIENCE: Duration = Duration::from_secs(3);
const HEARD: u8 = 1;

/// What other starts have asked for.
#[derive(Clone, Default)]
pub struct Calls {
    waiting: Arc<Mutex<VecDeque<Start>>>,
    pub signal: Signal,
}

impl Calls {
    pub fn call(&self, start: Start) {
        lock(&self.waiting).push_back(start);
        self.signal.ring();
    }

    pub fn next(&self) -> Option<Start> {
        lock(&self.waiting).pop_front()
    }
}

pub enum Claim {
    /// The running window does it.
    HandedOver,
    /// This is the one that others will call.
    First(Calls),
    /// Neither: the other one does not answer.
    Beside,
}

/// The name of the pipe for these settings.
pub fn name(settings: &Path) -> String {
    let mut session = 0;
    // SAFETY: writes one number. Without it, all sessions of the user would share a window.
    let _ = unsafe { ProcessIdToSessionId(std::process::id(), &mut session) };
    let path = settings.to_string_lossy().to_lowercase();
    let digest = Sha256::digest(format!("{session}|{path}"));
    let digest: String = digest[..12]
        .iter()
        .map(|byte| format!("{byte:02x}"))
        .collect();
    format!(r"\\.\pipe\BCM Files {digest}")
}

pub fn claim(name: &str, start: &Start) -> Claim {
    if hand_over(name, start) {
        return Claim::HandedOver;
    }
    match listen(name) {
        Ok(calls) => Claim::First(calls),
        // Another one started at the same moment.
        Err(_) if hand_over(name, start) => Claim::HandedOver,
        Err(error) => {
            tracing::warn!("cannot be called by other starts: {error}");
            Claim::Beside
        }
    }
}

/// Tells a running program to end as soon as it has no window, and waits a moment for that.
/// Returns whether no program is running now.
pub fn end_background(name: &str) -> bool {
    let start = Start {
        ends: true,
        ..Default::default()
    };
    if hand_over(name, &start) {
        let until = Instant::now() + PATIENCE;
        while is_there(name) && Instant::now() < until {
            std::thread::sleep(Duration::from_millis(50));
        }
    }
    !is_there(name)
}

/// Looks for the pipe without opening it. If there is none, Windows says so at once.
/// <https://learn.microsoft.com/windows/win32/api/namedpipeapi/nf-namedpipeapi-waitnamedpipew>
fn is_there(name: &str) -> bool {
    // SAFETY: the name is null-terminated and lives through the call.
    let found = unsafe { WaitNamedPipeW(&HSTRING::from(name), 1) };
    found.as_bool()
        || windows::core::Error::from_thread().code() != ERROR_FILE_NOT_FOUND.to_hresult()
}

// ---- What is said ----

/// Every part begins with its kind and ends with a zero, which no path can have.
fn encode(start: &Start) -> Vec<u8> {
    let mut units: Vec<u16> = Vec::new();
    let mut add = |kind: char, text: &std::ffi::OsStr| {
        units.push(kind as u16);
        units.extend(text.encode_wide().filter(|unit| *unit != 0));
        units.push(0);
    };
    for folder in &start.folders {
        add('f', folder.as_os_str());
    }
    if let Some(path) = &start.select {
        add('s', path.as_os_str());
    }
    if let Some(text) = &start.search {
        add('q', text.as_ref());
    }
    if start.ends {
        add('e', "".as_ref());
    }
    units.iter().flat_map(|unit| unit.to_le_bytes()).collect()
}

fn decode(bytes: &[u8]) -> Option<Start> {
    let (pairs, []) = bytes.as_chunks::<2>() else {
        return None;
    };
    let units: Vec<u16> = pairs.iter().map(|pair| u16::from_le_bytes(*pair)).collect();
    let mut start = Start::default();
    if units.is_empty() {
        return Some(start);
    }
    for part in units.strip_suffix(&[0])?.split(|unit| *unit == 0) {
        let (kind, text) = part.split_first()?;
        let text = OsString::from_wide(text);
        match char::from_u32(u32::from(*kind))? {
            'f' => start.folders.push(text.into()),
            's' => start.select = Some(text.into()),
            'q' => start.search = Some(text.into_string().ok()?),
            'e' => start.ends = true,
            _ => return None,
        }
    }
    // Relative paths would mean something else here.
    let paths = start.folders.iter().chain(&start.select);
    paths
        .into_iter()
        .all(|path| path.is_absolute())
        .then_some(start)
}

fn send(pipe: &mut File, bytes: &[u8]) -> std::io::Result<bool> {
    let length = u32::try_from(bytes.len()).unwrap_or(u32::MAX);
    pipe.write_all(&[&length.to_le_bytes(), bytes].concat())?;
    let mut answer = [0];
    pipe.read_exact(&mut answer)?;
    Ok(answer[0] == HEARD)
}

fn receive(pipe: &mut File) -> std::io::Result<Option<Start>> {
    let mut length = [0; 4];
    pipe.read_exact(&mut length)?;
    let length = u32::from_le_bytes(length) as usize;
    if length > LARGEST {
        return Ok(None);
    }
    let mut bytes = vec![0; length];
    pipe.read_exact(&mut bytes)?;
    let start = decode(&bytes);
    pipe.write_all(&[u8::from(start.is_some())])?;
    Ok(start)
}

// ---- The second start ----

/// Returns true if the running window has heard it.
fn hand_over(name: &str, start: &Start) -> bool {
    let (name, bytes) = (name.to_owned(), encode(start));
    if bytes.len() > LARGEST {
        return false;
    }
    let (done, heard) = channel();
    // The other program can hang, so nothing here waits for it without end.
    std::thread::spawn(move || {
        let _ = done.send(call(&name, &bytes));
    });
    heard.recv_timeout(PATIENCE).unwrap_or(false)
}

fn call(name: &str, bytes: &[u8]) -> bool {
    let until = Instant::now() + PATIENCE;
    let mut pipe = loop {
        // It may see who we are, but not act for us.
        let opened = OpenOptions::new()
            .read(true)
            .write(true)
            .security_qos_flags(SECURITY_IDENTIFICATION.0)
            .open(name);
        match opened {
            Ok(pipe) => break pipe,
            Err(error) if is_busy(&error) && Instant::now() < until => {
                std::thread::sleep(Duration::from_millis(10));
            }
            Err(_) => return false,
        }
    };
    if !is_from_this_user(&pipe) {
        return false;
    }
    let mut process = 0;
    // SAFETY: the handle is open, and one number is written.
    if unsafe { GetNamedPipeServerProcessId(HANDLE(pipe.as_raw_handle()), &mut process) }.is_ok() {
        // SAFETY: takes only a number. Windows allows it to the program that was just started.
        let _ = unsafe { AllowSetForegroundWindow(process) };
    }
    send(&mut pipe, bytes).unwrap_or(false)
}

fn is_busy(error: &std::io::Error) -> bool {
    error.raw_os_error() == Some(ERROR_PIPE_BUSY.0 as i32)
}

/// Another user could have created a pipe with our name.
fn is_from_this_user(pipe: &File) -> bool {
    let mut owner = PSID::default();
    let mut descriptor = PSECURITY_DESCRIPTOR::default();
    // SAFETY: the handle is open. The owner points into the descriptor, which is freed below.
    let read = unsafe {
        GetSecurityInfo(
            HANDLE(pipe.as_raw_handle()),
            SE_KERNEL_OBJECT,
            OWNER_SECURITY_INFORMATION,
            Some(&mut owner),
            None,
            None,
            None,
            Some(&mut descriptor),
        )
    };
    if read.is_err() {
        return false;
    }
    let _memory = Local(HLOCAL(descriptor.0));
    let same = with_own_sid(|own| {
        // SAFETY: both are valid until this returns.
        unsafe { EqualSid(own, owner) }.is_ok()
    });
    same.unwrap_or(false)
}

fn with_own_sid<T>(then: impl FnOnce(PSID) -> T) -> windows::core::Result<T> {
    // Aligned for the structure at the beginning. A user has at most 68 bytes.
    let mut buffer = [0_u64; 32];
    let mut token = Owned::<HANDLE>::default();
    let mut length = 0;
    // SAFETY: the buffer is as large as said, and the token is closed when it is dropped.
    unsafe {
        OpenProcessToken(GetCurrentProcess(), TOKEN_QUERY, &mut *token)?;
        GetTokenInformation(
            *token,
            TokenUser,
            Some(buffer.as_mut_ptr().cast()),
            size_of_val(&buffer) as u32,
            &mut length,
        )?;
        let user = &*buffer.as_ptr().cast::<TOKEN_USER>();
        Ok(then(user.User.Sid))
    }
}

/// Who may use the pipe. The owner has to be named: for an administrator, Windows can make the
/// whole group the owner of everything new. Then nobody would recognize the pipe as ours, and
/// every start would be a program of its own that knows nothing about the others.
/// <https://learn.microsoft.com/windows/win32/secauthz/owner-of-a-new-object>
fn protection() -> windows::core::Result<HSTRING> {
    let own = with_own_sid(|own| {
        let mut text = PWSTR::null();
        // SAFETY: the user is valid until this returns. The text is freed below.
        unsafe {
            ConvertSidToStringSidW(own, &mut text)?;
            let _memory = Local(HLOCAL(text.0.cast()));
            Ok::<_, windows::core::Error>(text.to_hstring())
        }
    })??;
    Ok(format!("O:{own}{OWNER_ONLY}").into())
}

/// Memory that Windows allocated for us.
struct Local(HLOCAL);

impl Drop for Local {
    fn drop(&mut self) {
        // SAFETY: Windows allocated it with LocalAlloc, and it is freed only here.
        let _ = unsafe { LocalFree(Some(self.0)) };
    }
}

// ---- The first start ----

/// Fails if somebody else has this name already.
fn listen(name: &str) -> windows::core::Result<Calls> {
    let mut pipe = create(name)?;
    let calls = Calls::default();
    let heard = calls.clone();
    std::thread::spawn(move || {
        loop {
            // SAFETY: the handle is open. An error can mean that somebody is already there,
            // and reading fails if nobody is.
            let _ = unsafe { ConnectNamedPipe(HANDLE(pipe.as_raw_handle()), None) };
            match receive(&mut pipe) {
                Ok(Some(start)) => heard.call(start),
                Ok(None) => tracing::warn!("another start has sent something unknown"),
                Err(error) => {
                    tracing::warn!("another start: {error}");
                    // Never busy for nothing, whatever is wrong.
                    std::thread::sleep(Duration::from_millis(50));
                }
            }
            // Until the answer is read.
            let _ = pipe.sync_all();
            // SAFETY: the handle is open.
            let _ = unsafe { DisconnectNamedPipe(HANDLE(pipe.as_raw_handle())) };
        }
    });
    Ok(calls)
}

fn create(name: &str) -> windows::core::Result<File> {
    const BUFFER: u32 = 4096;
    let (name, protection) = (HSTRING::from(name), protection()?);
    let mut descriptor = PSECURITY_DESCRIPTOR::default();
    // SAFETY: the text is null-terminated, and the result is freed below.
    unsafe {
        ConvertStringSecurityDescriptorToSecurityDescriptorW(
            &protection,
            SDDL_REVISION_1,
            &mut descriptor,
            None,
        )
    }?;
    let _memory = Local(HLOCAL(descriptor.0));
    let attributes = SECURITY_ATTRIBUTES {
        nLength: size_of::<SECURITY_ATTRIBUTES>() as u32,
        lpSecurityDescriptor: descriptor.0,
        bInheritHandle: false.into(),
    };
    // SAFETY: the name and the attributes live through the call.
    let mut pipe = unsafe {
        CreateNamedPipeW(
            &name,
            PIPE_ACCESS_DUPLEX | FILE_FLAG_FIRST_PIPE_INSTANCE,
            PIPE_TYPE_BYTE | PIPE_READMODE_BYTE | PIPE_WAIT | PIPE_REJECT_REMOTE_CLIENTS,
            1,
            BUFFER,
            BUFFER,
            0,
            Some(&attributes),
        )
    };
    if pipe.is_invalid() {
        let error = windows::core::Error::from_thread();
        // SAFETY: does nothing for a handle that is not valid.
        unsafe { pipe.free() };
        return Err(error);
    }
    // SAFETY: the handle is new and belongs only to this file.
    Ok(unsafe { File::from_raw_handle(pipe.0) })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn start() -> Start {
        Start {
            folders: vec![r"C:\සිංහල folder".into(), r"\\server\share".into()],
            select: Some(r"C:\a\b.txt".into()),
            search: Some("ext:pdf".into()),
            ends: false,
        }
    }

    #[test]
    fn what_is_said_is_understood() {
        // Half of a pair, as Windows allows it in names.
        let mut odd = start();
        odd.folders
            .push(OsString::from_wide(&[67, 58, 92, 0xd800]).into());
        let ends = Start {
            ends: true,
            ..Default::default()
        };
        for start in [Start::default(), start(), odd, ends] {
            assert_eq!(decode(&encode(&start)), Some(start));
        }
        for wrong in [
            &b"f"[..],
            b"f\0",
            b"x\0C\0:\0\\\0\0\0",
            b"f\0a\0\0\0",
            b"\0\0",
        ] {
            assert_eq!(decode(wrong), None, "{wrong:?}");
        }
    }

    #[test]
    fn a_program_in_the_background_is_told_to_end() {
        let folder = tempfile::tempdir().unwrap();
        let name = name(&folder.path().join("settings.toml"));
        // Nobody is running.
        assert!(end_background(&name));
        let Claim::First(calls) = claim(&name, &Start::default()) else {
            panic!("nobody else has this name");
        };
        // It hears that, but the pipe of this test stays, as with a program that has a window.
        assert!(!end_background(&name));
        assert!(calls.next().unwrap().ends);
    }

    /// Makes the group of administrators the owner of everything new, until it is dropped.
    struct GroupOwns(Owned<HANDLE>, Vec<u64>);

    impl GroupOwns {
        fn new() -> Self {
            use windows::Win32::Security::*;
            let mut token = Owned::<HANDLE>::default();
            let mut before = vec![0_u64; 32];
            let mut group = [0_u64; 16];
            let (mut length, mut size) = (0, size_of_val(&group) as u32);
            // SAFETY: the buffers are as large as said, and live through the calls.
            unsafe {
                let access = TOKEN_QUERY | TOKEN_ADJUST_DEFAULT;
                OpenProcessToken(GetCurrentProcess(), access, &mut *token).unwrap();
                let place = before.as_mut_ptr().cast();
                GetTokenInformation(*token, TokenOwner, Some(place), 256, &mut length).unwrap();
                let sid = PSID(group.as_mut_ptr().cast());
                CreateWellKnownSid(WinBuiltinAdministratorsSid, None, Some(sid), &mut size)
                    .unwrap();
                set_owner(*token, &TOKEN_OWNER { Owner: sid });
            }
            Self(token, before)
        }
    }

    fn set_owner(token: HANDLE, owner: &windows::Win32::Security::TOKEN_OWNER) {
        use windows::Win32::Security::{SetTokenInformation, TokenOwner};
        let place = std::ptr::from_ref(owner).cast();
        let size = size_of_val(owner) as u32;
        // SAFETY: the structure belongs to this kind of information, and its user is valid.
        unsafe { SetTokenInformation(token, TokenOwner, place, size) }.unwrap();
    }

    impl Drop for GroupOwns {
        fn drop(&mut self) {
            // SAFETY: Windows has written this structure at the beginning.
            set_owner(*self.0, unsafe { &*self.1.as_ptr().cast() });
        }
    }

    #[test]
    #[ignore = "only an administrator can do this, so it runs only in CI"]
    fn a_second_start_calls_the_first_of_an_administrator() {
        assert!(std::env::var_os("GITHUB_ACTIONS").is_some());
        let _group = GroupOwns::new();
        let folder = tempfile::tempdir().unwrap();
        let name = name(&folder.path().join("settings.toml"));
        let Claim::First(calls) = claim(&name, &Start::default()) else {
            panic!("nobody else has this name");
        };
        assert!(matches!(claim(&name, &start()), Claim::HandedOver));
        assert_eq!(calls.next(), Some(start()));
    }

    #[test]
    fn a_second_start_calls_the_first() {
        let folder = tempfile::tempdir().unwrap();
        let name = name(&folder.path().join("settings.toml"));
        assert_ne!(name, super::name(&folder.path().join("other.toml")));
        let Claim::First(calls) = claim(&name, &Start::default()) else {
            panic!("nobody else has this name");
        };
        for _ in 0..3 {
            assert!(matches!(claim(&name, &start()), Claim::HandedOver));
        }
        // Several at the same time wait for each other.
        std::thread::scope(|scope| {
            for _ in 0..8 {
                scope.spawn(|| assert!(matches!(claim(&name, &start()), Claim::HandedOver)));
            }
        });
        for _ in 0..11 {
            assert_eq!(calls.next(), Some(start()));
        }
        assert!(calls.next().is_none());
        // Something else than our program is not believed, and does not end the listening.
        let mut pipe = OpenOptions::new()
            .read(true)
            .write(true)
            .open(&name)
            .unwrap();
        assert!(!send(&mut pipe, b"nonsense").unwrap());
        drop(pipe);
        assert!(matches!(claim(&name, &start()), Claim::HandedOver));
    }
}
