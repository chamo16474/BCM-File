// Copyright (c) 2026 Buddhimal Chamod Madagedara. All rights reserved.

//! Signatures of releases: ECDSA with the curve P-256 and SHA-256, as Windows itself does it.
//! The owner has the private key. The program knows only the public one, and accepts an update
//! only if it is signed.

use sha2::{Digest, Sha256};
use windows::Win32::Foundation::NTSTATUS;
use windows::Win32::Security::Cryptography::{
    BCRYPT_ECCPRIVATE_BLOB, BCRYPT_ECCPUBLIC_BLOB, BCRYPT_ECDSA_P256_ALG_HANDLE,
    BCRYPT_ECDSA_PRIVATE_P256_MAGIC, BCRYPT_ECDSA_PUBLIC_P256_MAGIC, BCRYPT_FLAGS,
    BCRYPT_KEY_HANDLE, BCryptDestroyKey, BCryptExportKey, BCryptFinalizeKeyPair,
    BCryptGenerateKeyPair, BCryptImportKeyPair, BCryptSignHash, BCryptVerifySignature,
};
use windows::core::PCWSTR;

/// Bytes of one number of this curve.
const SIZE: usize = 32;
/// Before the numbers come the kind of key and their size, with 32 bits each.
const HEADER: usize = 8;

struct Key(BCRYPT_KEY_HANDLE);

impl Drop for Key {
    fn drop(&mut self) {
        // SAFETY: made by us, and destroyed once.
        let _ = unsafe { BCryptDestroyKey(self.0) };
    }
}

fn check(status: NTSTATUS) -> Result<(), String> {
    status.ok().map_err(|error| error.message())
}

/// Two lowercase digits for every byte.
pub fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|byte| format!("{byte:02x}")).collect()
}

fn bytes(hex: &str) -> Option<Vec<u8>> {
    let hex = hex.trim();
    if hex.len() % 2 != 0 || !hex.bytes().all(|byte| byte.is_ascii_hexdigit()) {
        return None;
    }
    let pairs = (0..hex.len()).step_by(2).map(|at| &hex[at..at + 2]);
    pairs
        .map(|pair| u8::from_str_radix(pair, 16).ok())
        .collect()
}

fn import(kind: PCWSTR, magic: u32, numbers: &[u8]) -> Result<Key, String> {
    let mut blob = magic.to_le_bytes().to_vec();
    blob.extend((SIZE as u32).to_le_bytes());
    blob.extend(numbers);
    let mut key = BCRYPT_KEY_HANDLE::default();
    // SAFETY: the blob has the form for its kind, and Windows checks the numbers in it.
    check(unsafe {
        BCryptImportKeyPair(BCRYPT_ECDSA_P256_ALG_HANDLE, None, kind, &mut key, &blob, 0)
    })?;
    Ok(Key(key))
}

fn export(key: &Key, kind: PCWSTR, numbers: usize) -> Result<Vec<u8>, String> {
    let mut blob = vec![0; HEADER + numbers * SIZE];
    let mut size = 0;
    // SAFETY: the buffer has the size that is given.
    check(unsafe { BCryptExportKey(key.0, None, kind, Some(&mut blob), &mut size, 0) })?;
    match size as usize == blob.len() {
        true => Ok(blob.split_off(HEADER)),
        false => Err("Windows gave a key of another size".to_owned()),
    }
}

/// A new private key, and the public one that belongs to it.
pub fn new_key() -> Result<(String, String), String> {
    let mut handle = BCRYPT_KEY_HANDLE::default();
    // SAFETY: the pointer is to a local, and 256 is the only size of this curve.
    let made = unsafe { BCryptGenerateKeyPair(BCRYPT_ECDSA_P256_ALG_HANDLE, &mut handle, 256, 0) };
    check(made)?;
    let key = Key(handle);
    // SAFETY: the key was made above.
    check(unsafe { BCryptFinalizeKeyPair(key.0, 0) })?;
    let private = export(&key, BCRYPT_ECCPRIVATE_BLOB, 3)?;
    Ok((hex(&private), hex(&private[..2 * SIZE])))
}

pub fn sign(private: &str, data: &[u8]) -> Result<String, String> {
    let numbers = bytes(private).filter(|numbers| numbers.len() == 3 * SIZE);
    let numbers = numbers.ok_or("this is not a key for updates")?;
    let kind = BCRYPT_ECCPRIVATE_BLOB;
    let key = import(kind, BCRYPT_ECDSA_PRIVATE_P256_MAGIC, &numbers)?;
    let (mut signature, mut size) = ([0; 2 * SIZE], 0);
    let hash = Sha256::digest(data);
    let place = Some(&mut signature[..]);
    // SAFETY: the buffer has room for both numbers of a signature.
    check(unsafe { BCryptSignHash(key.0, None, &hash, place, &mut size, BCRYPT_FLAGS(0)) })?;
    Ok(hex(&signature))
}

/// False for everything that is not exactly right.
pub fn is_signed(public: &str, data: &[u8], signature: &str) -> bool {
    let numbers = |text: &str| bytes(text).filter(|numbers| numbers.len() == 2 * SIZE);
    let (Some(public), Some(signature)) = (numbers(public), numbers(signature)) else {
        return false;
    };
    let kind = BCRYPT_ECCPUBLIC_BLOB;
    let Ok(key) = import(kind, BCRYPT_ECDSA_PUBLIC_P256_MAGIC, &public) else {
        return false;
    };
    let hash = Sha256::digest(data);
    // SAFETY: the key is open, and all buffers have their own sizes.
    unsafe { BCryptVerifySignature(key.0, None, &hash, &signature, BCRYPT_FLAGS(0)) }.is_ok()
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The example for P-256 and SHA-256 in RFC 6979, A.2.5.
    #[test]
    fn a_published_signature_is_accepted() {
        let public = "60fed4ba255a9d31c961eb74c6356d68c049b8923b61fa6ce669622e60f29fb6\
                      7903fe1008b8bc99a41ae9e95628bc64f2f1b20c2d7e9f5177a3c294d4462299";
        let signature = "efd48b2aacb6a8fd1140dd9cd45e81d69d2c877b56aaf991c34d0ea84eaf3716\
                         f7cb1c942d657c41d436c7a1b6e29f65f3e900dbb9aff4064dc4ab2f843acda8";
        assert!(is_signed(public, b"sample", signature));
        assert!(!is_signed(public, b"Sample", signature));
    }

    #[test]
    fn only_the_right_key_and_content_are_accepted() {
        let (private, public) = new_key().unwrap();
        let signature = sign(&private, b"content").unwrap();
        assert!(is_signed(&public, b"content", &format!(" {signature}\r\n")));
        assert!(!is_signed(&public, b"other", &signature));
        let (_, other) = new_key().unwrap();
        assert!(!is_signed(&other, b"content", &signature));
        for bad in ["", "00", "x", &"0".repeat(128), &signature[2..]] {
            assert!(!is_signed(&public, b"content", bad));
            assert!(!is_signed(bad, b"content", &signature));
            assert!(sign(bad, b"content").is_err());
        }
    }
}
