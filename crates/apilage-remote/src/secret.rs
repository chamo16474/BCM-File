// Copyright (c) 2026 Buddhimal Chamod Madagedara. MIT License.

//! Passwords of servers, kept only in the Credential Manager of Windows, and only if the user
//! wants it.

use apilage_core::old_name;
use windows::Win32::Security::Credentials::{
    CRED_PERSIST_LOCAL_MACHINE, CRED_TYPE_GENERIC, CREDENTIALW, CredDeleteW, CredFree, CredReadW,
    CredWriteW,
};
use windows::core::{HSTRING, PWSTR};

use crate::{Error, Result, Server};

fn target(server: &Server) -> HSTRING {
    format!("APILAGEFile: {}", server.address("")).into()
}

/// The name that it had until 2026-12-31.
fn old_target(server: &Server) -> HSTRING {
    format!("{}: {}", old_name::NAME, server.address("")).into()
}

pub fn load(server: &Server) -> Option<String> {
    read(&target(server)).or_else(|| {
        let password = read(&old_target(server))?;
        // Also takes away the old one, but only if this has worked.
        let _ = save(server, &password);
        Some(password)
    })
}

fn read(target: &HSTRING) -> Option<String> {
    let mut found: *mut CREDENTIALW = std::ptr::null_mut();
    // SAFETY: the name outlives the call. The answer is freed once, after it was copied.
    unsafe {
        CredReadW(target, CRED_TYPE_GENERIC, None, &mut found).ok()?;
        let credential = &*found;
        let size = credential.CredentialBlobSize as usize;
        let bytes = match credential.CredentialBlob.is_null() {
            true => Vec::new(),
            false => std::slice::from_raw_parts(credential.CredentialBlob, size).to_vec(),
        };
        CredFree(found.cast());
        String::from_utf8(bytes).ok()
    }
}

pub fn save(server: &Server, password: &str) -> Result<()> {
    let target = target(server);
    let user = HSTRING::from(&server.user);
    let mut bytes = password.as_bytes().to_vec();
    let credential = CREDENTIALW {
        Type: CRED_TYPE_GENERIC,
        TargetName: PWSTR(target.as_ptr().cast_mut()),
        UserName: PWSTR(user.as_ptr().cast_mut()),
        CredentialBlobSize: bytes.len() as u32,
        CredentialBlob: bytes.as_mut_ptr(),
        // On this PC only, not on others with the same account.
        Persist: CRED_PERSIST_LOCAL_MACHINE,
        ..Default::default()
    };
    // SAFETY: Windows only reads the texts, and they outlive the call.
    let saved = unsafe { CredWriteW(&credential, 0) };
    saved.map_err(|error| Error::Local(error.message()))?;
    delete(&old_target(server));
    Ok(())
}

pub fn forget(server: &Server) {
    delete(&target(server));
    delete(&old_target(server));
}

fn delete(target: &HSTRING) {
    // SAFETY: the name outlives the call. It fails if there is none, which is fine.
    let _ = unsafe { CredDeleteW(target, CRED_TYPE_GENERIC, None) };
}
