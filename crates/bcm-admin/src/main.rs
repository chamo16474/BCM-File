// Copyright (c) 2026 Buddhimal Chamod Madagedara. All rights reserved.

//! Runs one file operation with administrator rights, and ends. The app starts it after a
//! question, so the app itself never needs these rights. Everything it does is on its command
//! line, which no other program can change, and which Windows shows in its own question.

#![windows_subsystem = "windows"]

mod journals;

use std::path::PathBuf;
use std::process::ExitCode;

use bcm_ops::admin::{Order, Result};
use windows::Win32::Foundation::{CloseHandle, HANDLE};
use windows::Win32::Security::{GetTokenInformation, TOKEN_ELEVATION, TOKEN_QUERY, TokenElevation};
use windows::Win32::System::Threading::{GetCurrentProcess, OpenProcessToken};

fn main() -> ExitCode {
    let result = match (Order::parse(std::env::args_os().skip(1)), new_journals()) {
        (Some(order), Some(journals)) => {
            let result = order.run(&journals);
            // Stays if something is in it, which a crash would leave.
            let _ = std::fs::remove_dir(&journals);
            result
        }
        _ => Result::NotUnderstood,
    };
    ExitCode::from(result as u8)
}

/// A new folder. Other programs of the user cannot prepare it or guess its name in time. What
/// an earlier helper has left is dealt with first.
fn new_journals() -> Option<PathBuf> {
    if !is_elevated() {
        let folder = journals::new_name(&std::env::temp_dir())?;
        std::fs::create_dir(&folder).ok()?;
        return Some(folder);
    }
    let base = PathBuf::from(std::env::var_os("SystemRoot")?).join("Temp");
    journals::clean_up(&base, journals::PROTECTED);
    let folder = journals::new_name(&base)?;
    journals::create(&folder, journals::PROTECTED).ok()?;
    Some(folder)
}

fn is_elevated() -> bool {
    let mut token = HANDLE::default();
    let mut elevation = TOKEN_ELEVATION::default();
    let mut length = 0;
    // SAFETY: the token is opened, used and closed here. The size is that of `elevation`.
    unsafe {
        if OpenProcessToken(GetCurrentProcess(), TOKEN_QUERY, &mut token).is_err() {
            return false;
        }
        let read = GetTokenInformation(
            token,
            TokenElevation,
            Some((&raw mut elevation).cast()),
            size_of::<TOKEN_ELEVATION>() as u32,
            &mut length,
        );
        let _ = CloseHandle(token);
        read.is_ok() && elevation.TokenIsElevated != 0
    }
}
