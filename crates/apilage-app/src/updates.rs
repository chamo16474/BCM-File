// Copyright (c) 2026 Buddhimal Chamod Madagedara. MIT License.

//! Asks GitHub for the newest version, only when the user wants that. Nothing about the user
//! or the computer is sent. After a question it can install the new version, but only if the
//! list of its files is signed with the key of the owner.

use std::ffi::c_void;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::ptr::null_mut;

use apilage_core::provenance::UPDATE_KEY;
use apilage_core::signed::is_signed;
use apilage_ops::Control;
use apilage_ops::hash::hex;
use sha2::{Digest, Sha256};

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

/// Gets a text over HTTPS. `None` if there is no such page.
fn get(host: &str, path: &str) -> Result<Option<String>, String> {
    let content = get_bytes(host, path, 1 << 20, &Control::default())?;
    let text = content.map(String::from_utf8).transpose();
    text.map_err(|error| error.to_string())
}

/// Windows checks the certificate, and never goes on to an address without encryption.
fn get_bytes(
    host: &str,
    path: &str,
    largest: usize,
    control: &Control,
) -> Result<Option<Vec<u8>>, String> {
    const WAIT: i32 = 10_000;
    let text = |error: Error| error.message();
    // SAFETY: all texts are null-terminated and live through their calls. The handles are
    // closed in reverse order. The buffers have the sizes that are given.
    unsafe {
        let agent = w!("APILAGEFile");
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
            if content.len() > largest {
                return Err("the answer is too long".to_owned());
            }
            if !control.advance(read.into()) {
                return Err("stopped".to_owned());
            }
        }
        Ok(Some(content))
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

/// The names that `cargo xtask package` gives. A program for x64 that runs on ARM64 stays one.
fn setup_name(version: &str) -> String {
    let mark = if cfg!(target_arch = "aarch64") {
        "-arm64"
    } else {
        ""
    };
    format!("APILAGEFile-{version}{mark}-setup.exe")
}

/// The checksum that the setup program must have. Nothing is believed without the signature.
fn expected(sums: &str, signature: &str, key: &str, version: &str) -> Result<String, String> {
    if !is_signed(key, sums.as_bytes(), signature) {
        return Err("the signature of the owner is missing or wrong".to_owned());
    }
    let name = setup_name(version);
    // The name has the version, so an older signed list cannot be passed off as a new one.
    let mut lines = sums.lines().filter_map(|line| line.split_once("  "));
    let sum = lines.find(|(_, file)| *file == name).map(|(sum, _)| sum);
    sum.map(str::to_owned)
        .ok_or_else(|| "the signed list is for another version".to_owned())
}

fn has_sum(content: &[u8], expected: &str) -> bool {
    hex(&Sha256::digest(content)) == expected
}

/// The folder of the installed program. `None` for the portable version and for builds.
fn installed_in() -> Option<PathBuf> {
    let program = std::env::current_exe().ok()?;
    let folder = program.parent()?;
    let installed = folder.join("apilage-setup.exe").is_file()
        && !folder.join(crate::PORTABLE).exists()
        && !folder.join(".cargo-lock").exists();
    installed.then(|| folder.to_owned())
}

/// Downloads, checks and runs the setup program. It can replace a running version.
fn install(version: &str, folder: &Path, data: &Path, control: &Control) -> Result<(), String> {
    let base = format!("/chamo16474/BCM-File/releases/download/v{version}");
    let file = |name: &str, largest: usize| {
        get_bytes("github.com", &format!("{base}/{name}"), largest, control)?
            .ok_or_else(|| format!("{name} is not there"))
    };
    let text = |name: &str| {
        String::from_utf8(file(name, 1 << 16)?).map_err(|_| format!("{name} is damaged"))
    };
    let (sums, signature) = (text("SHA256SUMS.txt")?, text("SHA256SUMS.sig")?);
    let sum = expected(&sums, &signature, UPDATE_KEY, version)?;
    let setup = file(&setup_name(version), 300 << 20)?;
    if !has_sum(&setup, &sum) {
        return Err("the download is damaged, so it was not used".to_owned());
    }
    // A new folder with a name that nobody knows before, so that nothing waits in it.
    let problem = |error: std::io::Error| error.to_string();
    let place = data.join(format!("Update {}-{:x}", std::process::id(), rand_name()));
    std::fs::create_dir(&place).map_err(problem)?;
    let program = place.join(setup_name(version));
    let run = || {
        std::fs::write(&program, &setup).map_err(problem)?;
        let mut command = Command::new(&program);
        let status = command.args(["/silent", "/folder"]).arg(folder).status();
        match status.map_err(problem)?.success() {
            true => Ok(()),
            false => Err("the setup program could not finish".to_owned()),
        }
    };
    let result = run();
    // Made above, so both are ours.
    let _ = std::fs::remove_file(&program);
    let _ = std::fs::remove_dir(&place);
    result
}

/// Different every time. It only has to be free, and is no secret.
fn rand_name() -> u64 {
    use std::hash::{BuildHasher, Hasher};
    std::hash::RandomState::new().build_hasher().finish()
}

impl Browser {
    fn install_update(
        &mut self,
        version: String,
        folder: PathBuf,
        window: &Window,
        cx: &mut Context<Self>,
    ) {
        let data = self.data_folder.clone();
        let name = version.clone();
        self.run_task(
            format!("Installing version {version}"),
            None,
            window,
            cx,
            move |control| install(&version, &folder, &data, control),
            move |this, result, _, _| {
                this.message = Some(match result {
                    Ok(()) => {
                        format!("Version {name} is installed. It starts the next time.").into()
                    }
                    Err(error) => format!("Not updated: {error}").into(),
                });
            },
        );
    }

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
                        let folder = installed_in().filter(|_| !UPDATE_KEY.is_empty());
                        if let Some(folder) = folder {
                            let lines = vec![
                                format!("You have version {OWN}."),
                                "It is downloaded from GitHub, and used only if it is signed by \
                                 the owner of APILAGEFile."
                                    .to_owned(),
                                "Your settings and files stay as they are.".to_owned(),
                            ];
                            this.confirm(
                                title,
                                lines,
                                "Install",
                                window,
                                cx,
                                |this, window, cx| {
                                    this.install_update(new, folder, window, cx);
                                },
                            );
                            return;
                        }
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
    fn only_a_signed_list_for_this_version_is_believed() {
        use apilage_core::signed::{new_key, sign};
        let (private, public) = new_key().unwrap();
        let sum = "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad";
        // The file for the other kind of computer is not taken by mistake.
        let mut sums = String::from("00  APILAGEFile-1.2.0-portable.zip\n");
        for mark in ["", "-arm64"] {
            let name = format!("APILAGEFile-1.2.0{mark}-setup.exe");
            let sum = if name == setup_name("1.2.0") {
                sum
            } else {
                "11"
            };
            sums += &format!("{sum}  {name}\n");
        }
        let signature = sign(&private, sums.as_bytes()).unwrap();
        let good = expected(&sums, &signature, &public, "1.2.0").unwrap();
        assert!(has_sum(b"abc", &good) && !has_sum(b"abd", &good));
        // An old list for a new version, a changed list, another key, and no key.
        assert!(expected(&sums, &signature, &public, "1.3.0").is_err());
        assert!(expected(&sums.replace("00", "11"), &signature, &public, "1.2.0").is_err());
        assert!(expected(&sums, &signature, &new_key().unwrap().1, "1.2.0").is_err());
        assert!(expected(&sums, &signature, "", "1.2.0").is_err());
        assert!(expected(&sums, "", &public, "1.2.0").is_err());
        // A build is never replaced by an update.
        assert_eq!(installed_in(), None);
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
