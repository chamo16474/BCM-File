// Copyright (c) 2026 Buddhimal Chamod Madagedara. All rights reserved.

//! Asks what the OpenSSH program wants to know: passwords, and whether an unknown server may
//! be trusted. OpenSSH starts this program for every question and reads the answer from its
//! output. Nothing is stored or logged.

use std::io::Write;

use windows::Win32::Foundation::NO_ERROR;
use windows::Win32::Security::Credentials::{
    CREDUI_FLAGS_ALWAYS_SHOW_UI, CREDUI_FLAGS_DO_NOT_PERSIST, CREDUI_FLAGS_EXCLUDE_CERTIFICATES,
    CREDUI_FLAGS_GENERIC_CREDENTIALS, CREDUI_FLAGS_KEEP_USERNAME, CREDUI_INFOW,
    CREDUI_MAX_USERNAME_LENGTH, CredUIPromptForCredentialsW,
};
use windows::Win32::UI::WindowsAndMessaging::{
    IDYES, MB_DEFBUTTON2, MB_ICONWARNING, MB_SETFOREGROUND, MB_YESNO, MessageBoxW,
};
use windows::core::{HSTRING, PCWSTR};

/// Set by the app to `user@server`, only for the OpenSSH program.
pub const VARIABLE: &str = "BCM_ASKPASS";
/// Windows accepts longer texts, but nobody reads them.
const LONGEST: usize = 900;
const LONGEST_SECRET: usize = 256;

/// Returns false if the user does not answer.
pub fn run(server: &str, question: &str) -> bool {
    let question: String = question
        .chars()
        .filter(|c| !c.is_control() || *c == '\n')
        .take(LONGEST)
        .collect();
    let answer = match is_about_trust(&question) {
        true => ask_trust(server, &question).then(|| "yes".to_owned()),
        false => ask_secret(server, &question),
    };
    let Some(answer) = answer else {
        return false;
    };
    let mut out = std::io::stdout().lock();
    writeln!(out, "{answer}").and_then(|()| out.flush()).is_ok()
}

/// The server can choose the text of other questions, but it gains nothing with this one.
fn is_about_trust(question: &str) -> bool {
    question.contains("(yes/no")
}

fn ask_trust(server: &str, question: &str) -> bool {
    let question = question
        .replace("(yes/no/[fingerprint])?", "")
        .replace("(yes/no)?", "");
    let text = format!(
        "{}\n\nCompare the fingerprint with the one from the owner of the server. Only answer Yes \
         if they are the same.",
        question.trim()
    );
    let (text, title) = (HSTRING::from(text), HSTRING::from(title(server)));
    let style = MB_YESNO | MB_DEFBUTTON2 | MB_ICONWARNING | MB_SETFOREGROUND;
    // SAFETY: both texts outlive the call.
    unsafe { MessageBoxW(None, &text, &title, style) == IDYES }
}

fn ask_secret(server: &str, question: &str) -> Option<String> {
    let (text, title) = (HSTRING::from(question), HSTRING::from(title(server)));
    let info = CREDUI_INFOW {
        cbSize: size_of::<CREDUI_INFOW>() as u32,
        pszMessageText: PCWSTR(text.as_ptr()),
        pszCaptionText: PCWSTR(title.as_ptr()),
        ..Default::default()
    };
    let target = HSTRING::from(format!("BCM Files: {server}"));
    let mut user = [0; CREDUI_MAX_USERNAME_LENGTH as usize + 1];
    // Shown, but it cannot be changed.
    for (place, unit) in user.iter_mut().zip(server.encode_utf16().take(256)) {
        *place = unit;
    }
    let mut secret = [0; LONGEST_SECRET + 1];
    let flags = CREDUI_FLAGS_GENERIC_CREDENTIALS
        | CREDUI_FLAGS_ALWAYS_SHOW_UI
        | CREDUI_FLAGS_DO_NOT_PERSIST
        | CREDUI_FLAGS_EXCLUDE_CERTIFICATES
        | CREDUI_FLAGS_KEEP_USERNAME;
    // SAFETY: all texts outlive the call, and the buffers have the lengths that it is told.
    let result = unsafe {
        CredUIPromptForCredentialsW(
            Some(&info),
            &target,
            None,
            NO_ERROR.0,
            &mut user,
            &mut secret,
            None,
            flags,
        )
    };
    let length = secret.iter().position(|unit| *unit == 0).unwrap_or(0);
    let answer = String::from_utf16(&secret[..length]).ok();
    secret.fill(0);
    // Keeps the line above from being optimized away.
    std::hint::black_box(&secret);
    answer.filter(|_| result == NO_ERROR)
}

fn title(server: &str) -> String {
    format!(
        "BCM Files - {}",
        server.chars().take(100).collect::<String>()
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn questions_about_trust_are_recognized() {
        let question = "The authenticity of host 'x (10.0.0.1)' can't be established.\nED25519 \
                        key fingerprint is SHA256:abc.\nAre you sure you want to continue \
                        connecting (yes/no/[fingerprint])? ";
        assert!(is_about_trust(question));
        for other in [
            "me@x's password: ",
            "Enter passphrase for key 'C:\\k': ",
            "",
        ] {
            assert!(!is_about_trust(other));
        }
    }
}
