// Copyright (c) 2026 Buddhimal Chamod Madagedara. All rights reserved.

//! Asks GitHub for the newest version, only when the user wants that. Nothing about the user
//! or the computer is sent, and nothing is installed by itself.

use std::ffi::c_void;
use std::ptr::null_mut;

use gpui::{Context, Window};
use windows::Win32::Networking::WinHttp::{
    WINHTTP_ACCESS_TYPE_AUTOMATIC_PROXY, WINHTTP_FLAG_SECURE, WINHTTP_QUERY_FLAG_NUMBER,
    WINHTTP_QUERY_STATUS_CODE, WinHttpCloseHandle, WinHttpConnect, WinHttpOpen, WinHttpOpenRequest,
    WinHttpQueryHeaders, WinHttpReadData, WinHttpReceiveResponse, WinHttpSendRequest,
    WinHttpSetTimeouts,
};
use windows::core::{Error, HSTRING, PCWSTR, w};

use crate::browser::{Browser, Overlay};
use crate::launch;

const HOST: &str = "api.github.com";
const PATH: &str = "/repos/chamo16474/BCM-File/releases/latest";
/// Always this page, whatever the answer says.
const PAGE: &str = "https://github.com/chamo16474/BCM-File/releases/latest";
const OWN: &str = env!("CARGO_PKG_VERSION");

struct Handle(*mut c_void);

impl Handle {
    fn new(handle: *mut c_void) -> Result<Self, String> {
        match handle.is_null() {
            true => Err(Error::from_thread().message()),
            false => Ok(Self(handle)),
        }
    }
}

impl Drop for Handle {
    fn drop(&mut self) {
        // SAFETY: the handle is open and closed only here.
        let _ = unsafe { WinHttpCloseHandle(self.0) };
    }
}

/// Gets a text over HTTPS. Windows checks the certificate. `None` if there is no such page.
fn get(host: &str, path: &str) -> Result<Option<String>, String> {
    const LARGEST: usize = 1 << 20;
    const WAIT: i32 = 10_000;
    let text = |error: Error| error.message();
    // SAFETY: all texts are null-terminated and live through their calls. The handles are
    // closed in reverse order. The buffers have the sizes that are given.
    unsafe {
        let agent = w!("BCM-Files");
        let kind = WINHTTP_ACCESS_TYPE_AUTOMATIC_PROXY;
        let session = Handle::new(WinHttpOpen(agent, kind, None, None, 0))?;
        WinHttpSetTimeouts(session.0, WAIT, WAIT, WAIT, WAIT).map_err(text)?;
        let host = HSTRING::from(host);
        let server = Handle::new(WinHttpConnect(session.0, &host, 443, 0))?;
        let request = Handle::new(WinHttpOpenRequest(
            server.0,
            w!("GET"),
            &HSTRING::from(path),
            None,
            None,
            std::ptr::null(),
            WINHTTP_FLAG_SECURE,
        ))?;
        WinHttpSendRequest(request.0, None, None, 0, 0, 0).map_err(text)?;
        WinHttpReceiveResponse(request.0, null_mut()).map_err(text)?;
        let (mut status, mut size) = (0u32, size_of::<u32>() as u32);
        WinHttpQueryHeaders(
            request.0,
            WINHTTP_QUERY_STATUS_CODE | WINHTTP_QUERY_FLAG_NUMBER,
            PCWSTR::null(),
            Some((&raw mut status).cast()),
            &mut size,
            null_mut(),
        )
        .map_err(text)?;
        match status {
            200 => {}
            404 => return Ok(None),
            status => return Err(format!("the server answered with {status}")),
        }
        let mut content = Vec::new();
        let mut part = vec![0u8; 16 * 1024];
        loop {
            let mut read = 0;
            let size = part.len() as u32;
            WinHttpReadData(request.0, part.as_mut_ptr().cast(), size, &mut read).map_err(text)?;
            if read == 0 {
                break;
            }
            content.extend_from_slice(&part[..read as usize]);
            if content.len() > LARGEST {
                return Err("the answer is too long".to_owned());
            }
        }
        String::from_utf8(content)
            .map(Some)
            .map_err(|error| error.to_string())
    }
}

/// Three numbers, such as "v1.2.3".
fn version(text: &str) -> Option<[u32; 3]> {
    let mut parts = text.strip_prefix('v').unwrap_or(text).split('.');
    let mut next = || parts.next()?.parse().ok();
    let version = [next()?, next()?, next()?];
    parts.next().is_none().then_some(version)
}

/// The version in the answer, if it is newer than this one.
fn newer(answer: &str, own: &str) -> Result<Option<String>, String> {
    let wrong = || "the answer was not understood".to_owned();
    let answer: serde_json::Value = serde_json::from_str(answer).map_err(|_| wrong())?;
    let latest = answer["tag_name"].as_str().and_then(version);
    let (latest, own) = (latest.ok_or_else(wrong)?, version(own).ok_or_else(wrong)?);
    let [major, minor, patch] = latest;
    Ok((latest > own).then(|| format!("{major}.{minor}.{patch}")))
}

impl Browser {
    /// `asked` means that the user waits for an answer, also if there is nothing new.
    pub fn check_for_updates(&mut self, asked: bool, window: &Window, cx: &mut Context<Self>) {
        if asked {
            self.message = Some("Looking for a new version...".into());
        }
        cx.spawn_in(window, async move |this, cx| {
            let work = async {
                match get(HOST, PATH)? {
                    Some(answer) => newer(&answer, OWN),
                    None => Ok(None),
                }
            };
            let result = cx.background_executor().spawn(work).await;
            let _ = this.update_in(cx, |this, window, cx| {
                match result {
                    Ok(Some(new)) if this.overlay == Overlay::None => {
                        let title = format!("Version {new} is available");
                        let lines = vec![
                            format!("You have version {OWN}."),
                            "The page with the download opens in your browser.".to_owned(),
                        ];
                        this.confirm(title, lines, "Open the page", window, cx, |this, _, cx| {
                            this.start("Cannot open the browser", cx, || launch::web_page(PAGE));
                        });
                    }
                    Ok(Some(new)) => {
                        this.message = Some(format!("Version {new} is available").into());
                    }
                    Ok(None) if asked => {
                        this.message = Some("There is no newer version.".into());
                    }
                    Err(error) if asked => {
                        this.message = Some(format!("Not checked: {error}").into());
                    }
                    // Without a connection there is nothing to say.
                    Ok(None) | Err(_) => {}
                }
                cx.notify();
            });
        })
        .detach();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_a_higher_version_is_new() {
        let answer = |tag: &str| format!("{{\"tag_name\": \"{tag}\", \"html_url\": \"x\"}}");
        let new = |tag: &str| newer(&answer(tag), "0.9.10");
        assert_eq!(new("v0.10.0"), Ok(Some("0.10.0".into())));
        assert_eq!(new("1.0.0"), Ok(Some("1.0.0".into())));
        for old in ["v0.9.10", "v0.9.9", "v0.1.99"] {
            assert_eq!(new(old), Ok(None), "{old}");
        }
        for bad in ["", "v1", "v1.2.3.4", "v1.2.x", "latest"] {
            assert!(new(bad).is_err(), "{bad}");
        }
        assert!(newer("<html>", "1.0.0").is_err() && newer("{}", "1.0.0").is_err());
        assert!(version(OWN).is_some());
    }

    #[test]
    #[ignore = "uses the internet, so it runs only in CI"]
    fn github_answers_over_a_safe_connection() {
        assert!(std::env::var_os("GITHUB_ACTIONS").is_some());
        let zen = get(HOST, "/zen").unwrap();
        assert!(zen.is_some_and(|text| !text.is_empty()));
        assert_eq!(get(HOST, "/repos/chamo16474/no-such-repository"), Ok(None));
        // A certificate for another name.
        assert!(get("wrong.host.badssl.com", "/").is_err());
    }
}
