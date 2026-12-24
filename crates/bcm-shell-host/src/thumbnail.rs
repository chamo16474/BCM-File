// Copyright (c) 2026 Buddhimal Chamod Madagedara. All rights reserved.

//! Pictures of files from Windows: videos, documents and every type that an installed
//! program knows. Such programs can crash, which ends only this process.

use std::path::Path;

use bcm_shell_host::wire::Picture;
use windows::Win32::Foundation::{E_FAIL, SIZE};
use windows::Win32::Graphics::Gdi::{
    BI_RGB, BITMAP, BITMAPINFO, BITMAPINFOHEADER, CreateCompatibleDC, DIB_RGB_COLORS, DeleteDC,
    DeleteObject, GetDIBits, GetObjectW, HBITMAP,
};
use windows::Win32::UI::Shell::{
    IShellItemImageFactory, SHCreateItemFromParsingName, SIIGBF_BIGGERSIZEOK, SIIGBF_ICONONLY,
    SIIGBF_THUMBNAILONLY,
};
use windows::core::{HSTRING, Result};

/// Fails if there is no picture. An icon counts only for programs, which have their own. The caller must not ask for files
/// that are only online, because reading them would download them.
pub fn read(path: &Path, size: u32) -> Result<Picture> {
    let size = i32::try_from(size.min(1024)).unwrap_or(256);
    // SAFETY: the name is null-terminated and lives through the call. COM is initialized on
    // this thread.
    let bitmap = unsafe {
        let item: IShellItemImageFactory = SHCreateItemFromParsingName(&HSTRING::from(path), None)?;
        let program = path
            .extension()
            .is_some_and(|e| e.eq_ignore_ascii_case("exe"));
        let flags = match program {
            true => SIIGBF_ICONONLY,
            false => SIIGBF_THUMBNAILONLY | SIIGBF_BIGGERSIZEOK,
        };
        item.GetImage(SIZE { cx: size, cy: size }, flags)?
    };
    let picture = pixels(bitmap);
    // SAFETY: the bitmap is ours, and is deleted once.
    let _ = unsafe { DeleteObject(bitmap.into()) };
    picture
}

fn pixels(bitmap: HBITMAP) -> Result<Picture> {
    const LARGEST: i32 = 4096;
    let mut details = BITMAP::default();
    // SAFETY: the pointer and size describe `details`.
    let read = unsafe {
        GetObjectW(
            bitmap.into(),
            size_of::<BITMAP>() as i32,
            Some((&raw mut details).cast()),
        )
    };
    let (width, height) = (details.bmWidth, details.bmHeight.abs());
    if read == 0 || !(1..=LARGEST).contains(&width) || !(1..=LARGEST).contains(&height) {
        return Err(E_FAIL.into());
    }
    let mut info = BITMAPINFO {
        bmiHeader: BITMAPINFOHEADER {
            biSize: size_of::<BITMAPINFOHEADER>() as u32,
            biWidth: width,
            // Negative: the first row is at the top.
            biHeight: -height,
            biPlanes: 1,
            biBitCount: 32,
            biCompression: BI_RGB.0,
            ..Default::default()
        },
        ..Default::default()
    };
    let mut bytes = vec![0u8; width as usize * height as usize * 4];
    // SAFETY: the buffer holds all rows in the format that `info` describes.
    let rows = unsafe {
        let device = CreateCompatibleDC(None);
        let rows = GetDIBits(
            device,
            bitmap,
            0,
            height as u32,
            Some(bytes.as_mut_ptr().cast()),
            &mut info,
            DIB_RGB_COLORS,
        );
        let _ = DeleteDC(device);
        rows
    };
    if rows != height {
        return Err(E_FAIL.into());
    }
    // Pictures without transparency leave the last byte of every pixel empty.
    if bytes.iter().skip(3).step_by(4).all(|alpha| *alpha == 0) {
        bytes
            .iter_mut()
            .skip(3)
            .step_by(4)
            .for_each(|alpha| *alpha = 255);
    }
    Ok(Picture {
        width: width as u32,
        height: height as u32,
        bytes,
    })
}

#[cfg(test)]
mod tests {
    use windows::Win32::Graphics::Gdi::CreateBitmap;

    use super::*;

    #[test]
    fn pixels_are_read_in_order_and_made_opaque() {
        let source = [0x00_11_22_33u32, 0x00_44_55_66];
        // SAFETY: the pointer has two pixels of 32 bits. The bitmap is deleted once.
        let picture = unsafe {
            let bitmap = CreateBitmap(1, 2, 1, 32, Some(source.as_ptr().cast()));
            let picture = pixels(bitmap).unwrap();
            let _ = DeleteObject(bitmap.into());
            picture
        };
        assert_eq!((picture.width, picture.height), (1, 2));
        assert_eq!(
            picture.bytes,
            [0x33, 0x22, 0x11, 255, 0x66, 0x55, 0x44, 255]
        );
    }
}
