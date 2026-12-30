// Copyright (c) 2026 Buddhimal Chamod Madagedara. MIT License.

//! The header that starts every file format owned by APILAGEFile.
//!
//! Layout, little-endian: `APLF`, then `AUTHOR_MARK`, then the format version.

use crate::old_name;
use crate::provenance::AUTHOR_MARK;

pub const MAGIC: [u8; 4] = *b"APLF";
pub const LEN: usize = 12;

pub fn encode(format_version: u32) -> [u8; LEN] {
    let mut out = [0; LEN];
    out[..4].copy_from_slice(&MAGIC);
    out[4..8].copy_from_slice(&AUTHOR_MARK.to_le_bytes());
    out[8..].copy_from_slice(&format_version.to_le_bytes());
    out
}

/// Returns the format version, or `None` if this is not one of our files.
pub fn decode(bytes: &[u8]) -> Option<u32> {
    let header: &[u8; LEN] = bytes.first_chunk()?;
    let ours = header[..4] == MAGIC || header[..4] == old_name::MAGIC;
    if !ours || header[4..8] != AUTHOR_MARK.to_le_bytes() {
        return None;
    }
    header.last_chunk().map(|v| u32::from_le_bytes(*v))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn round_trips_with_trailing_data() {
        let mut file = encode(7).to_vec();
        file.extend_from_slice(b"payload");
        assert_eq!(decode(&file), Some(7));
    }

    #[test]
    fn files_of_the_old_version_are_still_ours() {
        let mut file = encode(3);
        file[..4].copy_from_slice(&old_name::MAGIC);
        assert_eq!(decode(&file), Some(3));
    }

    #[test]
    fn rejects_foreign_and_truncated_files() {
        let mut wrong_mark = encode(1);
        wrong_mark[4] ^= 1;
        assert_eq!(decode(&wrong_mark), None);
        assert_eq!(decode(&encode(1)[..LEN - 1]), None);
        assert_eq!(decode(b"not one of our files"), None);
    }
}
