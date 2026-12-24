// Copyright (c) 2026 Buddhimal Chamod Madagedara. All rights reserved.

//! Checksums of files.

use std::fs::File;
use std::io::{self, Read};
use std::path::Path;

use sha2::Digest as _;

use crate::Control;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Algorithm {
    Sha256,
    Sha512,
    Blake3,
}

impl Algorithm {
    pub const ALL: [Self; 3] = [Self::Sha256, Self::Sha512, Self::Blake3];

    pub fn name(self) -> &'static str {
        match self {
            Self::Sha256 => "SHA-256",
            Self::Sha512 => "SHA-512",
            Self::Blake3 => "BLAKE3",
        }
    }
}

fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|byte| format!("{byte:02x}")).collect()
}

/// Reads until the end. `None` if it was cancelled.
pub(crate) fn feed(
    from: &mut impl Read,
    control: &Control,
    mut to: impl FnMut(&[u8]) -> io::Result<()>,
) -> io::Result<Option<()>> {
    let mut buffer = vec![0; 1 << 20];
    loop {
        let read = match from.read(&mut buffer) {
            Err(error) if error.kind() == io::ErrorKind::Interrupted => continue,
            read => read?,
        };
        if read == 0 {
            return Ok(Some(()));
        }
        to(&buffer[..read])?;
        if !control.advance(read as u64) {
            return Ok(None);
        }
    }
}

/// The checksum as lower-case hex digits. `None` if it was cancelled.
pub fn hash(path: &Path, algorithm: Algorithm, control: &Control) -> io::Result<Option<String>> {
    let mut file = File::open(path)?;
    let mut run = |to: &mut dyn FnMut(&[u8])| {
        feed(&mut file, control, |bytes| {
            to(bytes);
            Ok(())
        })
    };
    Ok(match algorithm {
        Algorithm::Sha256 => {
            let mut hasher = sha2::Sha256::new();
            run(&mut |bytes| hasher.update(bytes))?.map(|()| hex(&hasher.finalize()))
        }
        Algorithm::Sha512 => {
            let mut hasher = sha2::Sha512::new();
            run(&mut |bytes| hasher.update(bytes))?.map(|()| hex(&hasher.finalize()))
        }
        Algorithm::Blake3 => {
            let mut hasher = blake3::Hasher::new();
            run(&mut |bytes| {
                hasher.update(bytes);
            })?
            .map(|()| hasher.finalize().to_hex().to_string())
        }
    })
}

/// True if `text` holds this checksum, in any case, also with a file name beside it.
pub fn matches(text: &str, hash: &str) -> bool {
    text.split(|c: char| !c.is_ascii_hexdigit())
        .any(|word| word.eq_ignore_ascii_case(hash))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn known_checksums_are_found() {
        let folder = tempfile::tempdir().unwrap();
        let file = folder.path().join("abc");
        std::fs::write(&file, "abc").unwrap();
        let hash = |algorithm| {
            hash(&file, algorithm, &Control::default())
                .unwrap()
                .unwrap()
        };
        let sha256 = hash(Algorithm::Sha256);
        assert_eq!(
            sha256,
            "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad"
        );
        assert!(hash(Algorithm::Sha512).starts_with("ddaf35a193617abacc417349ae204131"));
        assert!(hash(Algorithm::Blake3).starts_with("6437b3ac38465133ffb63b75273a8db5"));
        assert!(matches(&format!("{} *abc", sha256.to_uppercase()), &sha256));
        assert!(!matches(&sha256[1..], &sha256));
        let control = Control::default();
        control.cancel();
        assert_eq!(
            super::hash(&file, Algorithm::Blake3, &control).unwrap(),
            None
        );
    }
}
