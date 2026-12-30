// Copyright (c) 2026 Buddhimal Chamod Madagedara. All rights reserved.

//! What a path is stored on, and how much room is left there. Everything here can wait for a
//! slow drive or server.

use std::path::{Component, Path, Prefix};

use windows::Win32::Storage::FileSystem::{
    BusType1394, BusTypeNvme, BusTypeUsb, CreateFileW, FILE_FLAGS_AND_ATTRIBUTES, FILE_SHARE_READ,
    FILE_SHARE_WRITE, GetDiskFreeSpaceExW, GetDriveTypeW, OPEN_EXISTING,
};
use windows::Win32::System::IO::DeviceIoControl;
use windows::Win32::System::Ioctl::{
    DEVICE_SEEK_PENALTY_DESCRIPTOR, IOCTL_STORAGE_QUERY_PROPERTY, PropertyStandardQuery,
    STORAGE_DEVICE_DESCRIPTOR, STORAGE_PROPERTY_ID, STORAGE_PROPERTY_QUERY, StorageDeviceProperty,
    StorageDeviceSeekPenaltyProperty,
};
use windows::core::{HSTRING, Owned};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Disk {
    /// Spinning disks, with a head that has to move.
    Hard,
    Ssd,
    /// An SSD that takes very many requests at the same time.
    Nvme,
    /// USB sticks and memory cards.
    Flash,
    Network,
    /// Windows does not say. Often a disk in a USB case.
    Unknown,
}

impl Disk {
    /// Finds out what a path is stored on. Works without administrator rights.
    pub fn of(path: &Path) -> Self {
        let Some(Component::Prefix(prefix)) = path.components().next() else {
            return Self::Unknown;
        };
        let letter = match prefix.kind() {
            Prefix::Disk(letter) | Prefix::VerbatimDisk(letter) => letter as char,
            Prefix::UNC(..) | Prefix::VerbatimUNC(..) => return Self::Network,
            _ => return Self::Unknown,
        };
        // The numbers are documented at GetDriveTypeW.
        // SAFETY: the name lives through the call.
        match unsafe { GetDriveTypeW(&HSTRING::from(format!(r"{letter}:\"))) } {
            2 => return Self::Flash,
            4 => return Self::Network,
            3 => {}
            _ => return Self::Unknown,
        }
        let Some(volume) = open_volume(letter) else {
            return Self::Unknown;
        };
        let seek: Option<DEVICE_SEEK_PENALTY_DESCRIPTOR> =
            query(&volume, StorageDeviceSeekPenaltyProperty);
        match seek.map(|answer| answer.IncursSeekPenalty) {
            Some(true) => Self::Hard,
            None => Self::Unknown,
            Some(false) => {
                let device: Option<STORAGE_DEVICE_DESCRIPTOR> =
                    query(&volume, StorageDeviceProperty);
                match device.is_some_and(|device| device.BusType == BusTypeNvme) {
                    true => Self::Nvme,
                    false => Self::Ssd,
                }
            }
        }
    }
}

/// Whether a drive letter belongs to a disk that is connected with a cable, and not built in.
pub fn is_external(letter: char) -> bool {
    let device = open_volume(letter)
        .and_then(|volume| query::<STORAGE_DEVICE_DESCRIPTOR>(&volume, StorageDeviceProperty));
    device.is_some_and(|device| [BusTypeUsb, BusType1394].contains(&device.BusType))
}

type Volume = Owned<windows::Win32::Foundation::HANDLE>;

fn open_volume(letter: char) -> Option<Volume> {
    let name = HSTRING::from(format!(r"\\.\{letter}:"));
    // No access rights are asked for, so this works without administrator rights.
    // SAFETY: the name lives through the call. The handle is new, and nobody else closes it.
    unsafe {
        let handle = CreateFileW(
            &name,
            0,
            FILE_SHARE_READ | FILE_SHARE_WRITE,
            None,
            OPEN_EXISTING,
            FILE_FLAGS_AND_ATTRIBUTES(0),
            None,
        );
        Some(Owned::new(handle.ok()?))
    }
}

/// Only for the plain structures that the documentation of `property` names.
fn query<T: Default>(volume: &Volume, property: STORAGE_PROPERTY_ID) -> Option<T> {
    let question = STORAGE_PROPERTY_QUERY {
        PropertyId: property,
        QueryType: PropertyStandardQuery,
        AdditionalParameters: [0],
    };
    let mut answer = T::default();
    let mut length = 0;
    // SAFETY: the pointers and sizes describe `question` and `answer`, and the handle is open.
    // Longer answers are cut off at the size of `answer`.
    unsafe {
        DeviceIoControl(
            **volume,
            IOCTL_STORAGE_QUERY_PROPERTY,
            Some((&raw const question).cast()),
            size_of_val(&question) as u32,
            Some((&raw mut answer).cast()),
            size_of::<T>() as u32,
            Some(&mut length),
            None,
        )
    }
    .ok()?;
    (length as usize >= size_of::<T>()).then_some(answer)
}

/// Free bytes for this user at an existing folder. `None` if Windows cannot tell.
pub fn free_space(folder: &Path) -> Option<u64> {
    let mut free = 0;
    // SAFETY: `free` is valid for the duration of the call.
    unsafe { GetDiskFreeSpaceExW(&HSTRING::from(folder), Some(&mut free), None, None) }.ok()?;
    Some(free)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn servers_are_known_without_asking_them() {
        for path in [r"\\server\share\x", r"\\?\UNC\server\share"] {
            assert_eq!(Disk::of(Path::new(path)), Disk::Network);
        }
        for path in ["", "x", r"\x", r"\\.\pipe\x"] {
            assert_eq!(Disk::of(Path::new(path)), Disk::Unknown);
        }
    }

    #[test]
    fn the_disk_of_this_computer_has_a_kind_and_room() {
        let folder = tempfile::tempdir().unwrap();
        // Which kind it is differs from computer to computer.
        assert_ne!(Disk::of(folder.path()), Disk::Network);
        assert!(free_space(folder.path()).unwrap() > 0);
        assert_eq!(free_space(&folder.path().join("missing")), None);
    }
}
