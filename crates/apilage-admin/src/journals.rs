// Copyright (c) 2026 Buddhimal Chamod Madagedara. MIT License.

//! Where the helper keeps its journals. Every user may put things into the temporary folder of
//! Windows, and a false journal could make the helper rename or delete anything. So only
//! administrators may touch our folders, and nothing else is ever believed.

use std::fs::{File, OpenOptions};
use std::os::windows::fs::{MetadataExt, OpenOptionsExt};
use std::os::windows::io::AsRawHandle;
use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

use apilage_core::old_name;
use windows::Win32::Foundation::{HANDLE, HLOCAL, LocalFree};
use windows::Win32::Security::Authorization::{
    ConvertSecurityDescriptorToStringSecurityDescriptorW,
    ConvertStringSecurityDescriptorToSecurityDescriptorW, GetSecurityInfo, SDDL_REVISION_1,
    SE_FILE_OBJECT,
};
use windows::Win32::Security::{
    DACL_SECURITY_INFORMATION, OWNER_SECURITY_INFORMATION, PSECURITY_DESCRIPTOR,
    SECURITY_ATTRIBUTES,
};
use windows::Win32::Storage::FileSystem::{
    CreateDirectoryW, FILE_ATTRIBUTE_REPARSE_POINT, FILE_FLAG_BACKUP_SEMANTICS,
    FILE_FLAG_OPEN_REPARSE_POINT, FILE_SHARE_READ, FILE_SHARE_WRITE,
};
use windows::core::{HSTRING, PWSTR, Result};

/// Belongs to the administrators. Only they and Windows may do anything, also with what is in
/// it, and nothing comes from the folder above.
pub const PROTECTED: &str = "O:BAD:P(A;OICI;FA;;;BA)(A;OICI;FA;;;SY)";
const START: &str = "apilagefile-";

/// Memory that Windows allocated for us.
struct Local(HLOCAL);

impl Drop for Local {
    fn drop(&mut self) {
        // SAFETY: Windows allocated it with LocalAlloc, and it is freed only here.
        let _ = unsafe { LocalFree(Some(self.0)) };
    }
}

pub fn new_name(base: &Path) -> Option<PathBuf> {
    let time = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .ok()?
        .as_nanos();
    Some(base.join(format!("{START}{:x}-{time:x}", std::process::id())))
}

/// Creates a folder with these permissions. Fails if the name exists.
pub fn create(path: &Path, protection: &str) -> Result<()> {
    let (path, protection) = (HSTRING::from(path), HSTRING::from(protection));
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
    unsafe { CreateDirectoryW(&path, Some(&attributes)) }
}

/// While the result is open, nobody can put another folder in the place of this one. A link is
/// opened itself, not what it leads to.
fn hold(path: &Path) -> std::io::Result<File> {
    OpenOptions::new()
        .read(true)
        .share_mode(FILE_SHARE_READ.0 | FILE_SHARE_WRITE.0)
        .custom_flags(FILE_FLAG_BACKUP_SEMANTICS.0 | FILE_FLAG_OPEN_REPARSE_POINT.0)
        .open(path)
}

/// The owner and the permissions, in the form of `PROTECTED`.
fn protection(folder: &File) -> Option<String> {
    let wanted = OWNER_SECURITY_INFORMATION | DACL_SECURITY_INFORMATION;
    let mut descriptor = PSECURITY_DESCRIPTOR::default();
    // SAFETY: the handle is open, and the result is freed below.
    unsafe {
        GetSecurityInfo(
            HANDLE(folder.as_raw_handle()),
            SE_FILE_OBJECT,
            wanted,
            None,
            None,
            None,
            None,
            Some(&mut descriptor),
        )
    }
    .ok()
    .ok()?;
    let _memory = Local(HLOCAL(descriptor.0));
    let mut text = PWSTR::null();
    // SAFETY: the descriptor is valid, and the text is freed below.
    unsafe {
        ConvertSecurityDescriptorToStringSecurityDescriptorW(
            descriptor,
            SDDL_REVISION_1,
            wanted,
            &mut text,
            None,
        )
    }
    .ok()?;
    let _text = Local(HLOCAL(text.0.cast()));
    // SAFETY: Windows returned a null-terminated text.
    let text = unsafe { text.to_string() }.ok()?;
    // Windows may note that it has looked for permissions to inherit.
    Some(text.replace("D:PAI(", "D:P("))
}

fn is_ours(folder: &File, expected: &str) -> bool {
    let plain = folder.metadata().is_ok_and(|details| {
        details.is_dir() && details.file_attributes() & FILE_ATTRIBUTE_REPARSE_POINT.0 == 0
    });
    plain && protection(folder).as_deref() == Some(expected)
}

/// Finishes or takes back what an earlier helper could not, because it was ended or the power
/// failed.
pub fn clean_up(base: &Path, expected: &str) {
    let Ok(entries) = std::fs::read_dir(base) else {
        return;
    };
    for entry in entries.flatten() {
        let name = entry.file_name().to_string_lossy().into_owned();
        if !name.starts_with(START) && !name.starts_with(old_name::HELPER) {
            continue;
        }
        let path = entry.path();
        let Ok(folder) = hold(&path) else {
            continue;
        };
        if !is_ours(&folder, expected) {
            continue;
        }
        // An empty one may belong to a helper that starts at this moment.
        let is_used = std::fs::read_dir(&path).is_ok_and(|mut files| files.next().is_some());
        if is_used && apilage_ops::journal::recover(&path).is_ok() {
            drop(folder);
            // Stays if something is in it, for the next time.
            let _ = std::fs::remove_dir(&path);
        }
    }
}

#[cfg(test)]
mod tests {
    use std::panic::{AssertUnwindSafe, catch_unwind};

    use apilage_ops::{Choice, Control, Kind, Operation, Options, Step, run};

    use super::*;

    /// Everything for the owner, because tests are no administrators.
    const OWNER_ONLY: &str = "D:P(A;OICI;FA;;;OW)";

    /// Replaces "to/x.txt", and breaks off after the old file has got its other name.
    fn break_off(root: &Path, journals: &Path) {
        std::fs::create_dir_all(root.join("to")).unwrap();
        std::fs::write(root.join("x.txt"), "new").unwrap();
        std::fs::write(root.join("to/x.txt"), "old").unwrap();
        let operation = Operation::new(Kind::Copy, vec![root.join("x.txt")], root.join("to"));
        let stop = |step| assert_ne!(step, Step::BackedUp, "expected by this test");
        let options = Options {
            on_step: Some(&stop),
            ..Default::default()
        };
        let work = || {
            let mut ask = |_: &apilage_ops::Conflict| Choice::Replace;
            run(
                &operation,
                journals,
                &Control::default(),
                &mut ask,
                &options,
            )
        };
        assert!(catch_unwind(AssertUnwindSafe(work)).is_err());
        assert!(!root.join("to/x.txt").exists());
    }

    #[test]
    fn interrupted_work_is_taken_back_only_from_our_own_folders() {
        let root = tempfile::tempdir().unwrap();
        let root = root.path();
        let base = root.join("temp");
        std::fs::create_dir(&base).unwrap();
        let ours = new_name(&base).unwrap();
        create(&ours, OWNER_ONLY).unwrap();
        let expected = protection(&hold(&ours).unwrap()).unwrap();
        assert!(expected.ends_with(OWNER_ONLY), "{expected}");

        // Anyone could have made this one.
        let (theirs, files) = (base.join("apilagefile-1-1"), root.join("theirs"));
        std::fs::create_dir(&theirs).unwrap();
        break_off(&files, &theirs);
        clean_up(&base, &expected);
        assert!(!files.join("to/x.txt").exists());
        assert_eq!(std::fs::read_dir(&theirs).unwrap().count(), 1);
        // Ours is empty, so it may be in use.
        assert!(ours.exists());

        let files = root.join("ours");
        break_off(&files, &ours);
        clean_up(&base, &expected);
        assert_eq!(
            std::fs::read_to_string(files.join("to/x.txt")).unwrap(),
            "old"
        );
        assert_eq!(std::fs::read_dir(files.join("to")).unwrap().count(), 1);
        assert!(!ours.exists());
    }

    #[test]
    #[ignore = "needs administrator rights, so it runs only in CI"]
    fn the_protection_is_read_back_as_it_was_set() {
        assert!(std::env::var_os("GITHUB_ACTIONS").is_some());
        let base = tempfile::tempdir().unwrap();
        let folder = new_name(base.path()).unwrap();
        create(&folder, PROTECTED).unwrap();
        assert!(is_ours(&hold(&folder).unwrap(), PROTECTED));
    }
}
