// Copyright (c) 2026 Buddhimal Chamod Madagedara. All rights reserved.

//! Requests over HTTPS through WinHTTP, which is a part of Windows. The encryption, the check of
//! the certificate and the proxy are its work. It never follows to another address, and never
//! logs in with the account of Windows, so nothing secret goes anywhere else.

use std::ffi::c_void;
use std::sync::Arc;

use windows::Win32::Networking::WinHttp::*;
use windows::core::{HSTRING, PCWSTR};

use crate::storage::{Give, Take, changed};
use crate::{Error, Result};

const PART: usize = 256 * 1024;
const LARGEST_TEXT: usize = 64 << 20;

struct Handle(*mut c_void);

// SAFETY: WinHTTP allows the use of its handles from every thread.
unsafe impl Send for Handle {}
// SAFETY: as above.
unsafe impl Sync for Handle {}

impl Handle {
    fn new(handle: *mut c_void) -> Result<Self> {
        match handle.is_null() {
            true => Err(problem(windows::core::Error::from_thread())),
            false => Ok(Self(handle)),
        }
    }

    fn set(&self, option: u32, value: u32) -> Result<()> {
        // SAFETY: the handle is open, and these options are numbers of 32 bits.
        unsafe { WinHttpSetOption(Some(self.0), option, Some(&value.to_ne_bytes())) }
            .map_err(problem)
    }
}

impl Drop for Handle {
    fn drop(&mut self) {
        // SAFETY: opened by us, and closed once.
        let _ = unsafe { WinHttpCloseHandle(self.0) };
    }
}

fn problem(error: windows::core::Error) -> Error {
    let code = error.code().0 as u32 & 0xffff;
    let text = match code {
        ERROR_WINHTTP_NAME_NOT_RESOLVED => "there is no server with this name",
        ERROR_WINHTTP_CANNOT_CONNECT => "the server does not answer",
        ERROR_WINHTTP_TIMEOUT => "the server took too long to answer",
        ERROR_WINHTTP_SECURE_FAILURE => {
            "the certificate of the server is not valid for Windows, so nothing was sent"
        }
        _ => return Error::Ended(format!("(WinHTTP {code})")),
    };
    Error::Ended(text.to_owned())
}

/// One server. Connections are kept open and used again by WinHTTP.
#[derive(Clone)]
pub struct Http {
    server: Arc<Handle>,
    /// Must be closed after the one above.
    _session: Arc<Handle>,
    secure: bool,
}

pub enum Body<'a> {
    Empty,
    Text(&'a str),
    /// With its exact size.
    File(u64, Give<'a>),
}

pub struct Answer {
    request: Handle,
    pub status: u32,
}

impl Http {
    pub fn new(host: &str, port: u16, secure: bool) -> Result<Self> {
        let agent = HSTRING::from("BCM Files");
        // SAFETY: the name outlives the call.
        let session = Handle::new(unsafe {
            WinHttpOpen(
                &agent,
                WINHTTP_ACCESS_TYPE_AUTOMATIC_PROXY,
                PCWSTR::null(),
                PCWSTR::null(),
                0,
            )
        })?;
        // SAFETY: the session is open.
        unsafe { WinHttpSetTimeouts(session.0, 15_000, 15_000, 60_000, 60_000) }
            .map_err(problem)?;
        // SAFETY: the session is open, and the name outlives the call.
        let server = unsafe { WinHttpConnect(session.0, &HSTRING::from(host), port, 0) };
        Ok(Self {
            server: Arc::new(Handle::new(server)?),
            _session: Arc::new(session),
            secure,
        })
    }

    /// `path` is already encoded. Headers must have no line breaks in them.
    pub fn send(
        &self,
        method: &str,
        path: &str,
        headers: &[(&str, String)],
        mut body: Body,
    ) -> Result<Answer> {
        // The server creates the file as soon as it hears of it, so a copy that is stopped, or
        // a file that cannot be read, must be known before.
        let mut buffer = Vec::new();
        let mut ready = 0;
        if let Body::File(size @ 1.., give) = &mut body {
            buffer = vec![0; PART];
            ready = next(&mut buffer, *size, give)?;
        }
        let mut flags = WINHTTP_FLAG_ESCAPE_DISABLE | WINHTTP_FLAG_ESCAPE_DISABLE_QUERY;
        if self.secure {
            flags |= WINHTTP_FLAG_SECURE;
        }
        let (verb, target) = (HSTRING::from(method), HSTRING::from(path));
        // SAFETY: the connection is open, and all texts outlive the call.
        let request = Handle::new(unsafe {
            WinHttpOpenRequest(
                self.server.0,
                &verb,
                &target,
                PCWSTR::null(),
                PCWSTR::null(),
                std::ptr::null(),
                flags,
            )
        })?;
        request.set(
            WINHTTP_OPTION_REDIRECT_POLICY,
            WINHTTP_OPTION_REDIRECT_POLICY_NEVER,
        )?;
        request.set(
            WINHTTP_OPTION_AUTOLOGON_POLICY,
            WINHTTP_AUTOLOGON_SECURITY_LEVEL_HIGH,
        )?;
        request.set(WINHTTP_OPTION_DISABLE_FEATURE, WINHTTP_DISABLE_COOKIES)?;
        let size = match &body {
            Body::Empty => 0,
            Body::Text(text) => text.len() as u64,
            Body::File(size, _) => *size,
        };
        let mut lines = String::new();
        for (name, value) in headers {
            if value.contains(['\r', '\n']) {
                return Err(Error::Local("this name cannot be sent".to_owned()));
            }
            lines.push_str(&format!("{name}: {value}\r\n"));
        }
        if !matches!(body, Body::Empty) || matches!(method, "PUT" | "POST") {
            lines.push_str(&format!("Content-Length: {size}\r\n"));
        }
        let lines: Vec<u16> = lines.encode_utf16().collect();
        let lines = (!lines.is_empty()).then_some(&lines[..]);
        // The header above has the size, which can be more than 32 bits.
        let total = WINHTTP_IGNORE_REQUEST_TOTAL_LENGTH;
        // SAFETY: the request is open, and the headers are copied by the call.
        unsafe { WinHttpSendRequest(request.0, lines, None, 0, total, 0) }.map_err(problem)?;
        let sent = match body {
            Body::Empty => Ok(()),
            Body::Text(text) => write(&request, text.as_bytes()),
            Body::File(size, give) => send_file(&request, buffer, ready, size, give),
        };
        match sent {
            // It may have refused before it had everything. Then the reason is there.
            Err(Error::Ended(text)) => match receive(request) {
                Ok(answer) if answer.status >= 300 => Ok(answer),
                _ => Err(Error::Ended(text)),
            },
            Err(error) => Err(error),
            Ok(()) => receive(request),
        }
    }
}

fn receive(request: Handle) -> Result<Answer> {
    // SAFETY: the request was sent.
    unsafe { WinHttpReceiveResponse(request.0, std::ptr::null_mut()) }.map_err(problem)?;
    let (mut status, mut size) = (0u32, 4u32);
    let what = WINHTTP_QUERY_STATUS_CODE | WINHTTP_QUERY_FLAG_NUMBER;
    // SAFETY: the buffer is a number of 32 bits, as asked for.
    unsafe {
        WinHttpQueryHeaders(
            request.0,
            what,
            PCWSTR::null(),
            Some((&raw mut status).cast()),
            &mut size,
            std::ptr::null_mut(),
        )
    }
    .map_err(problem)?;
    Ok(Answer { request, status })
}

fn write(request: &Handle, mut data: &[u8]) -> Result<()> {
    while !data.is_empty() {
        let mut written = 0;
        let count = data.len().min(PART) as u32;
        // SAFETY: the buffer has at least that many bytes.
        unsafe { WinHttpWriteData(request.0, Some(data.as_ptr().cast()), count, &mut written) }
            .map_err(problem)?;
        if written == 0 {
            return Err(Error::Ended(String::new()));
        }
        data = &data[written as usize..];
    }
    Ok(())
}

/// Reads the next part of a file of which `left` bytes are missing.
fn next(buffer: &mut [u8], left: u64, give: Give) -> Result<usize> {
    let most = left.min(buffer.len() as u64) as usize;
    let count = give(&mut buffer[..most])?;
    // Asked before the last part, because the server keeps the file after it.
    if count == 0 || count as u64 == left && give(&mut [0])? != 0 {
        return Err(changed());
    }
    Ok(count)
}

/// The first part is `ready` in the buffer.
fn send_file(
    request: &Handle,
    mut buffer: Vec<u8>,
    mut ready: usize,
    size: u64,
    give: Give,
) -> Result<()> {
    let mut left = size;
    while left > 0 {
        write(request, &buffer[..ready])?;
        left -= ready as u64;
        if left > 0 {
            ready = next(&mut buffer, left, give)?;
        }
    }
    Ok(())
}

impl Answer {
    pub fn header(&self, name: &str) -> Option<String> {
        let name = HSTRING::from(name);
        let mut text = [0u16; 2048];
        let mut size = size_of_val(&text) as u32;
        // SAFETY: the buffer has the size that is given.
        unsafe {
            WinHttpQueryHeaders(
                self.request.0,
                WINHTTP_QUERY_CUSTOM,
                &name,
                Some(text.as_mut_ptr().cast()),
                &mut size,
                std::ptr::null_mut(),
            )
        }
        .ok()?;
        String::from_utf16(&text[..size as usize / 2]).ok()
    }

    pub fn read(&self, take: Take) -> Result<()> {
        let expected = self
            .header("Content-Length")
            .and_then(|n| n.parse::<u64>().ok());
        let mut buffer = vec![0u8; PART];
        let mut total = 0u64;
        loop {
            let mut count = 0;
            // SAFETY: the buffer has that many bytes.
            unsafe {
                WinHttpReadData(
                    self.request.0,
                    buffer.as_mut_ptr().cast(),
                    PART as u32,
                    &mut count,
                )
            }
            .map_err(problem)?;
            if count == 0 {
                break;
            }
            total += u64::from(count);
            take(&buffer[..count as usize])?;
        }
        match expected {
            Some(expected) if expected != total => {
                Err(Error::Ended("the file did not come completely".to_owned()))
            }
            _ => Ok(()),
        }
    }

    /// For answers that are short.
    pub fn text(&self) -> Result<String> {
        let mut text = Vec::new();
        self.read(&mut |data| {
            text.extend_from_slice(data);
            match text.len() > LARGEST_TEXT {
                true => Err(Error::NotUnderstood),
                false => Ok(()),
            }
        })?;
        String::from_utf8(text).map_err(|_| Error::NotUnderstood)
    }
}

/// Everything but letters, digits and `-._~` becomes `%XX`. `/` stays if it is a separator.
pub fn encode(text: &str, slash: bool) -> String {
    let mut encoded = String::with_capacity(text.len());
    for byte in text.bytes() {
        match byte {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'.' | b'_' | b'~' => {
                encoded.push(byte.into());
            }
            b'/' if slash => encoded.push('/'),
            _ => encoded.push_str(&format!("%{byte:02X}")),
        }
    }
    encoded
}

/// `None` if the result is not text.
pub fn decode(text: &str) -> Option<String> {
    let mut bytes = Vec::with_capacity(text.len());
    let mut rest = text.as_bytes();
    while let Some((first, others)) = rest.split_first() {
        rest = others;
        let hex = others.get(..2).filter(|_| *first == b'%');
        let hex = hex.and_then(|hex| u8::from_str_radix(std::str::from_utf8(hex).ok()?, 16).ok());
        match hex {
            Some(byte) => {
                bytes.push(byte);
                rest = &others[2..];
            }
            None => bytes.push(*first),
        }
    }
    String::from_utf8(bytes).ok()
}

pub fn base64(data: &[u8]) -> String {
    const LETTERS: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut text = String::new();
    for three in data.chunks(3) {
        let at = |index: usize| u32::from(three.get(index).copied().unwrap_or(0));
        let bits = at(0) << 16 | at(1) << 8 | at(2);
        for index in 0..4 {
            text.push(match index <= three.len() {
                true => LETTERS[(bits >> (18 - 6 * index) & 63) as usize].into(),
                false => '=',
            });
        }
    }
    text
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn names_are_encoded_and_decoded() {
        assert_eq!(
            encode("/a b/සි+%.txt", true),
            "/a%20b/%E0%B7%83%E0%B7%92%2B%25.txt"
        );
        assert_eq!(encode("a/b", false), "a%2Fb");
        let name = "/a b/සි+%41.txt";
        assert_eq!(decode(&encode(name, true)).unwrap(), name);
        assert_eq!(decode("100%").unwrap(), "100%");
        assert_eq!(decode("%zz%4").unwrap(), "%zz%4");
        assert_eq!(decode("%ff"), None);
    }

    #[test]
    fn base64_is_the_standard_one() {
        for (data, text) in [
            ("", ""),
            ("f", "Zg=="),
            ("fo", "Zm8="),
            ("foobar", "Zm9vYmFy"),
        ] {
            assert_eq!(base64(data.as_bytes()), text);
        }
        assert_eq!(base64(&[0xfb, 0xff]), "+/8=");
    }
}
