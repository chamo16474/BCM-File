// Copyright (c) 2026 Buddhimal Chamod Madagedara. All rights reserved.

//! Shared by the tests inside `src` and those beside this folder.

use windows::Win32::Foundation::HANDLE;
use windows::Win32::Security::{
    AdjustTokenPrivileges, ImpersonateSelf, RevertToSelf, SecurityImpersonation,
    TOKEN_ADJUST_PRIVILEGES,
};
use windows::Win32::System::Threading::{GetCurrentThread, OpenThreadToken};
use windows::core::Owned;

/// Runs `work` with the permissions of the user, but without privileges. An administrator can
/// have one that deletes files whatever their permissions say. The build server does, because
/// Git Bash switches it on. Only this thread changes, so other tests notice nothing.
pub fn without_privileges<T>(work: impl FnOnce() -> T) -> T {
    struct Back;
    impl Drop for Back {
        fn drop(&mut self) {
            // SAFETY: no arguments. Ends what `ImpersonateSelf` began on this thread.
            unsafe { RevertToSelf() }.unwrap();
        }
    }
    // SAFETY: gives this thread its own copy of the token. `Back` takes it away again.
    unsafe { ImpersonateSelf(SecurityImpersonation) }.unwrap();
    let _back = Back;
    let mut token = HANDLE::default();
    // SAFETY: the handle of the current thread is always valid, and `token` outlives the call.
    unsafe {
        OpenThreadToken(
            GetCurrentThread(),
            TOKEN_ADJUST_PRIVILEGES,
            true,
            &mut token,
        )
    }
    .unwrap();
    // SAFETY: just opened, and nobody else closes it.
    let token = unsafe { Owned::new(token) };
    // SAFETY: the token allows this. When all are disabled, the other arguments are not used.
    unsafe { AdjustTokenPrivileges(*token, true, None, 0, None, None) }.unwrap();
    work()
}
