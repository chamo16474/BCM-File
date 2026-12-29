// Copyright (c) 2026 Buddhimal Chamod Madagedara. All rights reserved.

use std::ffi::{OsStr, OsString};
use std::os::windows::fs::MetadataExt;
use std::path::Path;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use windows::Win32::Foundation::{FILETIME, SYSTEMTIME};
use windows::Win32::Storage::FileSystem::{
    FILE_ATTRIBUTE_COMPRESSED, FILE_ATTRIBUTE_DIRECTORY, FILE_ATTRIBUTE_ENCRYPTED,
    FILE_ATTRIBUTE_HIDDEN, FILE_ATTRIBUTE_OFFLINE, FILE_ATTRIBUTE_PINNED, FILE_ATTRIBUTE_READONLY,
    FILE_ATTRIBUTE_RECALL_ON_DATA_ACCESS, FILE_ATTRIBUTE_RECALL_ON_OPEN,
    FILE_ATTRIBUTE_REPARSE_POINT, FILE_ATTRIBUTE_SYSTEM,
};

use windows::Win32::System::SystemInformation::GetSystemTimeAsFileTime;
use windows::Win32::System::Time::{FileTimeToSystemTime, SystemTimeToTzSpecificLocalTime};

use crate::path::verbatim;

const TAG_MOUNT_POINT: u32 = 0xa000_0003;
const TAG_SYMLINK: u32 = 0xa000_000c;
/// Each of them says that the content is somewhere else.
const ONLINE: u32 = FILE_ATTRIBUTE_RECALL_ON_DATA_ACCESS.0
    | FILE_ATTRIBUTE_RECALL_ON_OPEN.0
    | FILE_ATTRIBUTE_OFFLINE.0;

/// One item, exactly as the folder listing reported it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Entry {
    pub name: OsString,
    pub attributes: u32,
    /// Zero unless the item is a reparse point.
    pub reparse_tag: u32,
    pub size: u64,
    /// Windows file times: 100 ns steps since 1601.
    pub modified: i64,
    pub created: i64,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CloudState {
    /// Contents are online. Reading them would start a download.
    OnlineOnly,
    /// "Always keep on this device".
    AlwaysKept,
    OnThisDevice,
}

impl Entry {
    /// A folder of which only the name is known.
    pub fn folder(name: OsString) -> Self {
        Self {
            name,
            attributes: FILE_ATTRIBUTE_DIRECTORY.0,
            reparse_tag: 0,
            size: 0,
            modified: 0,
            created: 0,
        }
    }

    /// Asks for the times and attributes of a folder itself, which its own listing leaves
    /// out. Follows a link, as opening the folder does.
    pub fn of_folder(path: &Path) -> std::io::Result<Self> {
        let long = verbatim(path).ok_or(std::io::ErrorKind::InvalidInput)?;
        let about = std::fs::metadata(OsString::from(&long))?;
        let name = path.file_name().unwrap_or(path.as_os_str());
        Ok(Self {
            attributes: about.file_attributes(),
            modified: about.last_write_time() as i64,
            created: about.creation_time() as i64,
            ..Self::folder(name.to_owned())
        })
    }

    fn has(&self, flags: u32) -> bool {
        self.attributes & flags != 0
    }

    pub fn is_dir(&self) -> bool {
        self.has(FILE_ATTRIBUTE_DIRECTORY.0)
    }

    pub fn is_hidden(&self) -> bool {
        self.has(FILE_ATTRIBUTE_HIDDEN.0 | FILE_ATTRIBUTE_SYSTEM.0)
    }

    pub fn is_link(&self) -> bool {
        self.has(FILE_ATTRIBUTE_REPARSE_POINT.0)
            && matches!(self.reparse_tag, TAG_MOUNT_POINT | TAG_SYMLINK)
    }

    /// True if reading the contents would download them. Check before any read.
    pub fn is_online_only(&self) -> bool {
        self.has(ONLINE)
    }

    /// The same file after its content was downloaded because the user asked for it. The next
    /// listing says so, too, except on drives where `list` sets the mark itself.
    pub fn after_download(mut self) -> Self {
        self.attributes &= !ONLINE;
        self
    }

    /// Only those that tell the user something.
    pub fn attribute_names(&self) -> Vec<&'static str> {
        [
            (FILE_ATTRIBUTE_READONLY, "Read-only"),
            (FILE_ATTRIBUTE_HIDDEN, "Hidden"),
            (FILE_ATTRIBUTE_SYSTEM, "System"),
            (FILE_ATTRIBUTE_COMPRESSED, "Compressed"),
            (FILE_ATTRIBUTE_ENCRYPTED, "Encrypted"),
        ]
        .into_iter()
        .filter(|(flag, _)| self.has(flag.0))
        .map(|(_, name)| name)
        .collect()
    }

    /// Meaningful only inside a cloud sync folder.
    pub fn cloud_state(&self) -> CloudState {
        if self.is_online_only() {
            CloudState::OnlineOnly
        } else if self.has(FILE_ATTRIBUTE_PINNED.0) {
            CloudState::AlwaysKept
        } else {
            CloudState::OnThisDevice
        }
    }

    pub fn extension(&self) -> Option<&OsStr> {
        if self.is_dir() {
            return None;
        }
        Path::new(&self.name).extension()
    }
}

/// `None` for the zero time that some servers report.
pub fn system_time(file_time: i64) -> Option<SystemTime> {
    const UNIX_EPOCH_AS_FILE_TIME: i64 = 116_444_736_000_000_000;
    const PER_SECOND: u64 = 10_000_000;
    if file_time <= 0 {
        return None;
    }
    let steps = file_time - UNIX_EPOCH_AS_FILE_TIME;
    let size = steps.unsigned_abs();
    let distance = Duration::new(size / PER_SECOND, (size % PER_SECOND) as u32 * 100);
    if steps >= 0 {
        UNIX_EPOCH.checked_add(distance)
    } else {
        UNIX_EPOCH.checked_sub(distance)
    }
}

/// The current time and the last midnight of the user, as Windows file times.
pub fn now_and_midnight() -> (i64, i64) {
    const MINUTE: i64 = 60 * 10_000_000;
    // SAFETY: takes no arguments.
    let time = unsafe { GetSystemTimeAsFileTime() };
    let now = (i64::from(time.dwHighDateTime) << 32) | i64::from(time.dwLowDateTime);
    let [_, _, _, hour, minute] = local_time(now).unwrap_or_default();
    let today = (i64::from(hour) * 60 + i64::from(minute)) * MINUTE;
    (now, now - now.rem_euclid(MINUTE) - today)
}

/// The Windows file time of a point in time. Zero for times before 1601.
pub fn filetime(time: SystemTime) -> i64 {
    const EPOCH: Duration = Duration::from_secs(11_644_473_600);
    let ticks = match time.duration_since(UNIX_EPOCH) {
        Ok(after) => Some(after + EPOCH),
        Err(before) => EPOCH.checked_sub(before.duration()),
    };
    ticks.map_or(0, |ticks| (ticks.as_nanos() / 100) as i64)
}

/// Year, month, day, hour and minute in the user's time zone.
pub fn local_time(file_time: i64) -> Option<[u16; 5]> {
    let time = FILETIME {
        dwLowDateTime: file_time as u32,
        dwHighDateTime: (file_time >> 32) as u32,
    };
    let (mut utc, mut local) = (SYSTEMTIME::default(), SYSTEMTIME::default());
    if file_time <= 0 {
        return None;
    }
    // SAFETY: all pointers are valid for the duration of the calls.
    unsafe {
        FileTimeToSystemTime(&time, &mut utc).ok()?;
        SystemTimeToTzSpecificLocalTime(None, &utc, &mut local).ok()?;
    }
    Some([
        local.wYear,
        local.wMonth,
        local.wDay,
        local.wHour,
        local.wMinute,
    ])
}
