// Copyright (c) 2026 Buddhimal Chamod Madagedara. All rights reserved.

//! The few Windows calls that archives need.

use std::path::Path;
use std::time::{Duration, SystemTime};

use windows::Win32::Foundation::FILETIME;
use windows::Win32::Storage::FileSystem::{
    FileTimeToLocalFileTime, GetDiskFreeSpaceExW, LocalFileTimeToFileTime, REPLACE_FILE_FLAGS,
    ReplaceFileW,
};
use windows::Win32::System::WindowsProgramming::{DosDateTimeToFileTime, FileTimeToDosDateTime};
use windows::core::HSTRING;

/// Seconds between 1601 and 1970.
const EPOCH: u64 = 11_644_473_600;

pub(crate) fn to_filetime(time: SystemTime) -> Option<u64> {
    let since = time.duration_since(SystemTime::UNIX_EPOCH).ok()?;
    u64::try_from(since.as_nanos() / 100)
        .ok()?
        .checked_add(EPOCH * 10_000_000)
}

fn from_filetime(ticks: u64) -> Option<SystemTime> {
    let ticks = ticks.checked_sub(EPOCH * 10_000_000)?;
    SystemTime::UNIX_EPOCH.checked_add(Duration::from_nanos(ticks.checked_mul(100)?))
}

fn split(ticks: u64) -> FILETIME {
    FILETIME {
        dwLowDateTime: ticks as u32,
        dwHighDateTime: (ticks >> 32) as u32,
    }
}

fn join(time: FILETIME) -> u64 {
    u64::from(time.dwHighDateTime) << 32 | u64::from(time.dwLowDateTime)
}

/// ZIP files store local time in the MS-DOS format, as (date, time).
pub(crate) fn from_dos(date: u16, time: u16) -> Option<SystemTime> {
    let (mut local, mut utc) = (FILETIME::default(), FILETIME::default());
    // SAFETY: both pointers are valid for the duration of the calls.
    unsafe {
        DosDateTimeToFileTime(date, time, &mut local).ok()?;
        LocalFileTimeToFileTime(&local, &mut utc).ok()?;
    }
    from_filetime(join(utc))
}

pub(crate) fn to_dos(time: SystemTime) -> Option<(u16, u16)> {
    let utc = split(to_filetime(time)?);
    let (mut local, mut date, mut clock) = (FILETIME::default(), 0, 0);
    // SAFETY: all pointers are valid for the duration of the calls.
    unsafe {
        FileTimeToLocalFileTime(&utc, &mut local).ok()?;
        FileTimeToDosDateTime(&local, &mut date, &mut clock).ok()?;
    }
    Some((date, clock))
}

/// Free bytes for this user. `None` if Windows cannot tell.
pub(crate) fn free_space(folder: &Path) -> Option<u64> {
    let mut free = 0;
    // SAFETY: `free` is valid for the duration of the call.
    unsafe { GetDiskFreeSpaceExW(&HSTRING::from(folder), Some(&mut free), None, None) }.ok()?;
    Some(free)
}

/// Puts `new` in the place of `old`, which keeps its permissions and other attributes.
pub(crate) fn replace(old: &Path, new: &Path) -> std::io::Result<()> {
    let (old, new) = (HSTRING::from(old), HSTRING::from(new));
    // SAFETY: both strings live for the duration of the call.
    unsafe { ReplaceFileW(&old, &new, None, REPLACE_FILE_FLAGS(0), None, None) }?;
    Ok(())
}
