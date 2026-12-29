// Copyright (c) 2026 Buddhimal Chamod Madagedara. All rights reserved.

//! Pictures of files from Windows: videos, documents and every type that an installed
//! program knows. Such programs can crash, which ends only this process.

use std::os::windows::fs::MetadataExt;
use std::path::Path;

use bcm_shell_host::wire::Picture;
use windows::Win32::Foundation::{E_FAIL, SIZE};
use windows::Win32::Graphics::Gdi::{
    BI_RGB, BITMAP, BITMAPINFO, BITMAPINFOHEADER, CreateCompatibleDC, DIB_RGB_COLORS, DeleteDC,
    DeleteObject, GetDIBits, GetObjectW, HBITMAP,
};
use windows::Win32::Storage::FileSystem::{
    FILE_ATTRIBUTE_OFFLINE, FILE_ATTRIBUTE_RECALL_ON_DATA_ACCESS,
};
use windows::Win32::System::Com::{CLSCTX_INPROC_SERVER, CoCreateInstance};
use windows::Win32::UI::Shell::{
    BHID_ThumbnailHandler, ISharedBitmap, IShellItem, IShellItemImageFactory, IThumbnailCache,
    IThumbnailProvider, LocalThumbnailCache, SHCreateItemFromParsingName, SIIGBF,
    SIIGBF_BIGGERSIZEOK, SIIGBF_ICONONLY, SIIGBF_THUMBNAILONLY, WTS_ALPHATYPE, WTS_INCACHEONLY,
};
use windows::Win32::UI::WindowsAndMessaging::{DestroyIcon, GetIconInfo, HICON, ICONINFO};
use windows::core::{HSTRING, Result};

/// Whether reading this file now would download it. Looks only at the attributes. The app has
/// them from a listing, and the file can have changed since then.
pub fn is_online_only(path: &Path) -> bool {
    let online = FILE_ATTRIBUTE_RECALL_ON_DATA_ACCESS.0 | FILE_ATTRIBUTE_OFFLINE.0;
    // Names such as "shell:AppsFolder\..." are no files.
    std::fs::metadata(path).is_ok_and(|file| file.file_attributes() & online != 0)
}

/// The picture that Windows has stored for this file. `WTS_INCACHEONLY` never extracts one, so
/// the file is not read. Fails if there is none.
pub fn stored(path: &Path, size: u32) -> Result<Picture> {
    /// The most that Windows accepts.
    const LARGEST: u32 = 1024;
    /// Windows can have only a smaller one than wanted.
    const SMALLER: [u32; 2] = [256, 96];
    let size = size.min(LARGEST);
    // SAFETY: the name is null-terminated and lives through the call. COM is initialized on
    // this thread.
    let (item, cache): (IShellItem, IThumbnailCache) = unsafe {
        (
            SHCreateItemFromParsingName(&HSTRING::from(path), None)?,
            CoCreateInstance(&LocalThumbnailCache, None, CLSCTX_INPROC_SERVER)?,
        )
    };
    let look = |size: u32| -> Result<Picture> {
        let mut found: Option<ISharedBitmap> = None;
        // SAFETY: both objects are alive, and `found` lives through the call. The bitmap
        // belongs to `found`, which releases it after its last use here.
        unsafe {
            cache.GetThumbnail(&item, size, WTS_INCACHEONLY, Some(&mut found), None, None)?;
            let found = found.ok_or(E_FAIL)?;
            pixels(found.GetSharedBitmap()?).map(straight)
        }
    };
    let smaller = SMALLER.into_iter().filter(|smaller| *smaller < size);
    smaller.fold(look(size), |found, size| found.or_else(|_| look(size)))
}

/// Fails if there is no picture. The caller must not ask for files that are only online,
/// because reading them would download them.
pub fn read(path: &Path, size: u32) -> Result<Picture> {
    if std::env::var_os(NOT_STORED).is_some() {
        return without_store(path, size);
    }
    draw(path, size, SIIGBF_THUMBNAILONLY | SIIGBF_BIGGERSIZEOK)
}

/// For tests: Windows keeps nothing of the picture then. Slower, and not for all types.
const NOT_STORED: &str = "BCM_PICTURES_NOT_STORED";

fn without_store(path: &Path, size: u32) -> Result<Picture> {
    let mut bitmap = HBITMAP::default();
    // SAFETY: as in `draw`. Both places live through the call, and the bitmap is deleted once.
    unsafe {
        let item: IShellItem = SHCreateItemFromParsingName(&HSTRING::from(path), None)?;
        let provider: IThumbnailProvider = item.BindToHandler(None, &BHID_ThumbnailHandler)?;
        provider.GetThumbnail(size, &mut bitmap, &mut WTS_ALPHATYPE::default())?;
        let picture = pixels(bitmap);
        let _ = DeleteObject(bitmap.into());
        picture.map(straight)
    }
}

/// The icon of this very file, such as a program or a shortcut. The same rule applies.
pub fn icon(path: &Path, size: u32) -> Result<Picture> {
    draw(path, size, SIIGBF_ICONONLY)
}

/// Releases the icon.
///
/// # Safety
/// The icon must be valid, and nothing else may use or release it.
pub unsafe fn from_icon(icon: HICON) -> Result<Picture> {
    // SAFETY: the caller gives the icon away. Its two bitmaps are ours, and each is released
    // once.
    unsafe {
        let mut parts = ICONINFO::default();
        let known = GetIconInfo(icon, &mut parts);
        let picture = known.and_then(|()| pixels(parts.hbmColor));
        let _ = DeleteObject(parts.hbmColor.into());
        let _ = DeleteObject(parts.hbmMask.into());
        let _ = DestroyIcon(icon);
        picture
    }
}

/// Windows stores colors already mixed with the opacity. The app wants them as they are.
pub fn straight(mut picture: Picture) -> Picture {
    for point in picture.bytes.as_chunks_mut::<4>().0 {
        let alpha = u32::from(point[3]);
        if alpha != 0 && alpha != 255 {
            for color in &mut point[..3] {
                *color = (u32::from(*color) * 255 / alpha).min(255) as u8;
            }
        }
    }
    picture
}

fn draw(path: &Path, size: u32, flags: SIIGBF) -> Result<Picture> {
    let size = i32::try_from(size.min(1024)).unwrap_or(256);
    // SAFETY: the name is null-terminated and lives through the call. COM is initialized on
    // this thread.
    let bitmap = unsafe {
        let item: IShellItemImageFactory = SHCreateItemFromParsingName(&HSTRING::from(path), None)?;
        item.GetImage(SIZE { cx: size, cy: size }, flags)?
    };
    let picture = pixels(bitmap);
    // SAFETY: the bitmap is ours, and is deleted once.
    let _ = unsafe { DeleteObject(bitmap.into()) };
    picture.map(straight)
}

pub fn pixels(bitmap: HBITMAP) -> Result<Picture> {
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
    fn colors_are_separated_from_the_opacity() {
        let picture = Picture {
            width: 3,
            height: 1,
            bytes: vec![64, 0, 128, 128, 7, 8, 9, 255, 0, 0, 0, 0],
        };
        let expected = [127, 0, 255, 128, 7, 8, 9, 255, 0, 0, 0, 0];
        assert_eq!(straight(picture).bytes, expected);
    }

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
