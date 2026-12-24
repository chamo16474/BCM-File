// Copyright (c) 2026 Buddhimal Chamod Madagedara. All rights reserved.

//! Compares a copy with its original by checksum. The copy is read from the drive itself, not
//! from the memory of Windows, which would hide an error of the drive.

use std::fs::OpenOptions;
use std::io::{self, Read};
use std::os::windows::fs::OpenOptionsExt;
use std::path::Path;

use bcm_fs::path::verbatim;
use windows::Win32::Storage::FileSystem::{FILE_FLAG_NO_BUFFERING, FILE_FLAG_SEQUENTIAL_SCAN};

use crate::control::Control;

/// Large enough for the sectors of every drive, which reading without buffering requires.
const ALIGNMENT: usize = 4096;
const BLOCK: usize = 1 << 20;

/// `None` if the operation was cancelled.
pub fn same_content(source: &Path, copy: &Path, control: &Control) -> io::Result<Option<bool>> {
    let Some(before) = hash(source, false, control)? else {
        return Ok(None);
    };
    let after = match hash(copy, true, control) {
        // Not every network drive can be read this way.
        Err(_) => hash(copy, false, control)?,
        Ok(after) => after,
    };
    Ok(after.map(|after| after == before))
}

fn hash(path: &Path, from_drive: bool, control: &Control) -> io::Result<Option<blake3::Hash>> {
    let path = verbatim(path).ok_or(io::ErrorKind::InvalidInput)?;
    let flag = if from_drive {
        FILE_FLAG_NO_BUFFERING
    } else {
        FILE_FLAG_SEQUENTIAL_SCAN
    };
    let mut file = OpenOptions::new()
        .read(true)
        .custom_flags(flag.0)
        .open(std::ffi::OsString::from(&path))?;
    let mut memory = vec![0; BLOCK + ALIGNMENT];
    let start = memory.as_ptr().align_offset(ALIGNMENT);
    let block = &mut memory[start..start + BLOCK];
    let mut hasher = blake3::Hasher::new();
    loop {
        // Zero bytes: only waits while paused.
        if !control.advance(0) {
            return Ok(None);
        }
        let length = file.read(block)?;
        hasher.update(&block[..length]);
        // Only the end of the file gives less than asked for. Another read after that would
        // not start at a sector.
        if length == 0 || length % ALIGNMENT != 0 {
            return Ok(Some(hasher.finalize()));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn one_changed_byte_is_found_at_every_size() {
        let folder = tempfile::tempdir().unwrap();
        let (a, b) = (folder.path().join("a"), folder.path().join("b"));
        let control = Control::default();
        for size in [0, 1, 4095, 4096, 4097, BLOCK, BLOCK + 1, 3 * BLOCK + 77] {
            let mut data: Vec<u8> = (0..size).map(|i| (i * 31 % 251) as u8).collect();
            std::fs::write(&a, &data).unwrap();
            std::fs::write(&b, &data).unwrap();
            assert_eq!(hash(&b, true, &control).unwrap(), Some(blake3::hash(&data)));
            assert_eq!(same_content(&a, &b, &control).unwrap(), Some(true));
            if let Some(last) = data.last_mut() {
                *last ^= 1;
                std::fs::write(&b, &data).unwrap();
                assert_eq!(same_content(&a, &b, &control).unwrap(), Some(false));
            }
        }
        control.cancel();
        assert_eq!(same_content(&a, &b, &control).unwrap(), None);
    }
}
