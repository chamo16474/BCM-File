// Copyright (c) 2026 Buddhimal Chamod Madagedara. All rights reserved.

//! Names the programs that use a file, with the Restart Manager of Windows. It only asks. No
//! program is ever closed.
//! <https://learn.microsoft.com/windows/win32/rstmgr/about-restart-manager>

use std::path::Path;

use windows::Win32::Foundation::{ERROR_MORE_DATA, ERROR_SUCCESS};
use windows::Win32::System::RestartManager::{
    CCH_RM_SESSION_KEY, RM_PROCESS_INFO, RmEndSession, RmGetList, RmRegisterResources,
    RmStartSession,
};
use windows::core::{HSTRING, PCWSTR, PWSTR};

/// Empty if nobody uses the file, or if Windows cannot tell, for example on a server.
pub fn programs_using(file: &Path) -> Vec<String> {
    let mut session = 0;
    let mut key = [0u16; CCH_RM_SESSION_KEY as usize + 1];
    // SAFETY: both are valid out pointers, and `key` has the documented size.
    let started = unsafe { RmStartSession(&mut session, None, PWSTR(key.as_mut_ptr())) };
    if started != ERROR_SUCCESS {
        return Vec::new();
    }
    let names = ask(session, file);
    // SAFETY: started above and ended once.
    let _ = unsafe { RmEndSession(session) };
    names
}

fn ask(session: u32, file: &Path) -> Vec<String> {
    let name = HSTRING::from(file);
    let files = [PCWSTR(name.as_ptr())];
    // SAFETY: the name is null-terminated and lives through the call.
    if unsafe { RmRegisterResources(session, Some(&files), None, None) } != ERROR_SUCCESS {
        return Vec::new();
    }
    let mut programs: Vec<RM_PROCESS_INFO> = Vec::new();
    // The number of programs can grow between two calls.
    for _ in 0..4 {
        let (mut needed, mut count, mut reasons) = (0, programs.len() as u32, 0);
        let buffer = (count > 0).then_some(programs.as_mut_ptr());
        // SAFETY: `count` is the number of elements in the buffer.
        let result = unsafe { RmGetList(session, &mut needed, &mut count, buffer, &mut reasons) };
        match result {
            ERROR_SUCCESS => {
                programs.truncate(count as usize);
                let mut names: Vec<String> = programs.iter().map(name_of).collect();
                names.sort();
                names.dedup();
                return names;
            }
            ERROR_MORE_DATA => programs = vec![RM_PROCESS_INFO::default(); needed as usize],
            _ => break,
        }
    }
    Vec::new()
}

fn name_of(program: &RM_PROCESS_INFO) -> String {
    let units = &program.strAppName;
    let length = units.iter().position(|u| *u == 0).unwrap_or(units.len());
    let name = String::from_utf16_lossy(&units[..length]);
    format!("{name} (process {})", program.Process.dwProcessId)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    #[ignore = "Windows keeps the question in its registry for a moment, so it runs only in CI"]
    fn this_program_is_found() {
        let folder = tempfile::tempdir().unwrap();
        let path = folder.path().join("used.txt");
        std::fs::write(&path, "x").unwrap();
        assert_eq!(programs_using(&path), [""; 0]);
        let _open = std::fs::File::open(&path).unwrap();
        let names = programs_using(&path);
        let id = format!("(process {})", std::process::id());
        assert!(names.len() == 1 && names[0].contains(&id), "{names:?}");
    }
}
