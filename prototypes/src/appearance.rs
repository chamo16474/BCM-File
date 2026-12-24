// Copyright (c) 2026 Buddhimal Chamod Madagedara. All rights reserved.

//! Decides whether Mica may be used. Reads settings only, never writes them.

use windows::Win32::Foundation::ERROR_SUCCESS;
use windows::Win32::System::Registry::{
    HKEY, HKEY_CURRENT_USER, HKEY_LOCAL_MACHINE, REG_VALUE_TYPE, RRF_RT_REG_DWORD, RRF_RT_REG_SZ,
    RegGetValueW,
};
use windows::core::{PCWSTR, w};

/// First Windows 11 build. `DWMWA_SYSTEMBACKDROP_TYPE` itself needs 22621.
const MICA_MIN_BUILD: u32 = 22_621;

pub fn mica_allowed() -> bool {
    let build = read_string(
        HKEY_LOCAL_MACHINE,
        w!(r"SOFTWARE\Microsoft\Windows NT\CurrentVersion"),
        w!("CurrentBuildNumber"),
    )
    .and_then(|text| text.parse().ok())
    .unwrap_or(0);
    build >= MICA_MIN_BUILD && transparency_enabled()
}

pub fn transparency_enabled() -> bool {
    let mut value = 0u32;
    let mut size = size_of::<u32>() as u32;
    // SAFETY: the buffer is a u32 and `size` states its length. The flag allows only DWORDs.
    let status = unsafe {
        RegGetValueW(
            HKEY_CURRENT_USER,
            w!(r"Software\Microsoft\Windows\CurrentVersion\Themes\Personalize"),
            w!("EnableTransparency"),
            RRF_RT_REG_DWORD,
            None,
            Some((&raw mut value).cast()),
            Some(&mut size),
        )
    };
    status == ERROR_SUCCESS && value != 0
}

fn read_string(root: HKEY, key: PCWSTR, name: PCWSTR) -> Option<String> {
    let mut buffer = [0u16; 64];
    let mut size = size_of_val(&buffer) as u32;
    let mut kind = REG_VALUE_TYPE::default();
    // SAFETY: `size` is the byte length of `buffer`, and the strings are static.
    let status = unsafe {
        RegGetValueW(
            root,
            key,
            name,
            RRF_RT_REG_SZ,
            Some(&mut kind),
            Some(buffer.as_mut_ptr().cast()),
            Some(&mut size),
        )
    };
    let text = buffer.split(|unit| *unit == 0).next()?;
    (status == ERROR_SUCCESS).then(|| String::from_utf16_lossy(text))
}
