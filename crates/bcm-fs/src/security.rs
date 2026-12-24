// Copyright (c) 2026 Buddhimal Chamod Madagedara. All rights reserved.

//! Who may do what with a file, read from its security descriptor. Nothing is changed here.

use std::path::Path;

use windows::Win32::Foundation::{HLOCAL, LocalFree};
use windows::Win32::Security::Authorization::{
    ConvertSidToStringSidW, GetNamedSecurityInfoW, SE_FILE_OBJECT,
};
use windows::Win32::Security::{
    ACCESS_ALLOWED_ACE, ACE_HEADER, ACL, DACL_SECURITY_INFORMATION, GetAce, INHERITED_ACE,
    LookupAccountSidW, OWNER_SECURITY_INFORMATION, PSECURITY_DESCRIPTOR, PSID, SID_NAME_USE,
};
use windows::Win32::System::SystemServices::{ACCESS_ALLOWED_ACE_TYPE, ACCESS_DENIED_ACE_TYPE};
use windows::core::{PWSTR, Result};

use crate::path::verbatim;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Rule {
    pub who: String,
    pub allowed: bool,
    /// For example "Read" or "Full control".
    pub what: String,
    /// It comes from the folder above.
    pub inherited: bool,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Permissions {
    pub owner: String,
    /// `None` means that there is no list, and everyone may do everything.
    pub rules: Option<Vec<Rule>>,
}

/// Memory that Windows allocated for us.
struct Local(HLOCAL);

impl Drop for Local {
    fn drop(&mut self) {
        // SAFETY: Windows allocated it with LocalAlloc, and it is freed only here.
        let _ = unsafe { LocalFree(Some(self.0)) };
    }
}

pub fn permissions(path: &Path) -> Result<Permissions> {
    let invalid = windows::Win32::Foundation::ERROR_INVALID_NAME;
    let name = verbatim(path).ok_or_else(|| windows::core::Error::from(invalid))?;
    let (mut owner, mut list) = (PSID::default(), std::ptr::null_mut::<ACL>());
    let mut descriptor = PSECURITY_DESCRIPTOR::default();
    // SAFETY: the name and all results live through the call.
    unsafe {
        GetNamedSecurityInfoW(
            &name,
            SE_FILE_OBJECT,
            OWNER_SECURITY_INFORMATION | DACL_SECURITY_INFORMATION,
            Some(&mut owner),
            None,
            Some(&mut list),
            None,
            &mut descriptor,
        )
    }
    .ok()?;
    // The owner and the list point into it, so it stays until the end.
    let _descriptor = Local(HLOCAL(descriptor.0));
    let owner = account(owner);
    if list.is_null() {
        return Ok(Permissions { owner, rules: None });
    }
    // SAFETY: Windows returned a valid list.
    let count = unsafe { (*list).AceCount };
    let mut rules: Vec<Rule> = Vec::new();
    for index in 0..u32::from(count) {
        let mut entry = std::ptr::null_mut();
        // SAFETY: the list is valid, and the index is below its count.
        unsafe { GetAce(list, index, &mut entry) }?;
        // SAFETY: every entry starts with this header.
        let header = unsafe { *entry.cast::<ACE_HEADER>() };
        let kind = u32::from(header.AceType);
        // Others, such as conditional ones, do not appear on normal files.
        if kind != ACCESS_ALLOWED_ACE_TYPE && kind != ACCESS_DENIED_ACE_TYPE {
            continue;
        }
        // SAFETY: both kinds have the same layout: header, mask, and the account at the end.
        let (mask, who) = unsafe {
            let entry = entry.cast::<ACCESS_ALLOWED_ACE>();
            let start = &raw mut (*entry).SidStart;
            ((*entry).Mask, account(PSID(start.cast())))
        };
        let rule = Rule {
            who,
            allowed: kind == ACCESS_ALLOWED_ACE_TYPE,
            what: rights(mask),
            inherited: u32::from(header.AceFlags) & INHERITED_ACE.0 != 0,
        };
        // Folders have the same rule twice, for themselves and for what is in them.
        if !rules.contains(&rule) {
            rules.push(rule);
        }
    }
    Ok(Permissions {
        owner,
        rules: Some(rules),
    })
}

/// The names that the Windows dialog uses.
fn rights(mask: u32) -> String {
    const KNOWN: [(u32, &str); 5] = [
        (0x001f_01ff, "Full control"),
        (0x0013_01bf, "Modify"),
        (0x0012_00a9, "Read and run"),
        (0x0012_0089, "Read"),
        (0x0012_0116, "Write"),
    ];
    // Generic rights, as programs sometimes set them.
    let mask = match mask {
        0x1000_0000 => 0x001f_01ff,
        0xa000_0000 => 0x0012_00a9,
        0xe001_0000 => 0x0013_01bf,
        mask => mask,
    };
    // "Synchronize" and "read permissions" are a part of most of them, and say nothing alone.
    const SHARED: u32 = 0x0012_0000;
    let mut names = Vec::new();
    let mut left = mask & !SHARED;
    for (bits, name) in KNOWN {
        let needed = bits & !SHARED;
        if mask & needed == needed && left & needed != 0 {
            names.push(name);
            left &= !bits;
        }
    }
    if left != 0 || names.is_empty() {
        names.push("Special");
    }
    names.join(", ")
}

fn account(sid: PSID) -> String {
    if sid.is_invalid() {
        return "Unknown".to_owned();
    }
    let (mut name, mut domain) = ([0u16; 256], [0u16; 256]);
    let (mut name_length, mut domain_length) = (256, 256);
    let mut kind = SID_NAME_USE::default();
    // SAFETY: the account is valid, and the lengths describe the buffers.
    let found = unsafe {
        LookupAccountSidW(
            None,
            sid,
            Some(PWSTR(name.as_mut_ptr())),
            &mut name_length,
            Some(PWSTR(domain.as_mut_ptr())),
            &mut domain_length,
            &mut kind,
        )
    };
    let text = |units: &[u16], length: u32| String::from_utf16_lossy(&units[..length as usize]);
    if found.is_ok() {
        let (name, domain) = (text(&name, name_length), text(&domain, domain_length));
        return match domain.is_empty() {
            true => name,
            false => format!("{domain}\\{name}"),
        };
    }
    // A deleted account, or one of another computer.
    let mut number = PWSTR::null();
    // SAFETY: the account is valid. The text is freed below.
    if unsafe { ConvertSidToStringSidW(sid, &mut number) }.is_err() {
        return "Unknown".to_owned();
    }
    let _memory = Local(HLOCAL(number.0.cast()));
    // SAFETY: Windows returned a null-terminated text.
    unsafe { number.to_string() }.unwrap_or_default()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rights_have_the_names_of_the_windows_dialog() {
        assert_eq!(rights(0x001f_01ff), "Full control");
        assert_eq!(rights(0x0013_01bf), "Modify");
        assert_eq!(rights(0x0012_00a9), "Read and run");
        assert_eq!(rights(0x0012_019f), "Read, Write");
        assert_eq!(rights(0x0010_0000), "Special");
    }

    #[test]
    fn a_denied_group_is_listed() {
        let folder = tempfile::tempdir().unwrap();
        let file = folder.path().join("a.txt");
        std::fs::write(&file, "x").unwrap();
        let before = permissions(&file).unwrap();
        assert!(!before.owner.is_empty());
        assert!(before.rules.unwrap().iter().all(|rule| rule.allowed));
        // S-1-5-32-546 are the guests, in every language.
        let done = std::process::Command::new("icacls")
            .arg(&file)
            .args(["/deny", "*S-1-5-32-546:(W)"])
            .output()
            .unwrap();
        assert!(done.status.success());
        let rules = permissions(&file).unwrap().rules.unwrap();
        let denied: Vec<_> = rules.iter().filter(|rule| !rule.allowed).collect();
        assert_eq!(denied.len(), 1);
        assert_eq!(
            (denied[0].what.as_str(), denied[0].inherited),
            ("Write", false)
        );
        assert!(permissions(&folder.path().join("missing")).is_err());
    }
}
