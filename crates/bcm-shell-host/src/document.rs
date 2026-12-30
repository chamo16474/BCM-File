// Copyright (c) 2026 Buddhimal Chamod Madagedara. All rights reserved.

//! Pages of PDF files, drawn by Windows.
//! <https://learn.microsoft.com/uwp/api/windows.data.pdf.pdfdocument>

use std::path::Path;

use bcm_shell_host::wire::Picture;
use windows::Data::Pdf::{PdfDocument, PdfPageRenderOptions};
use windows::Graphics::Imaging::{
    BitmapAlphaMode, BitmapDecoder, BitmapPixelFormat, BitmapTransform, ColorManagementMode,
    ExifOrientationMode,
};
use windows::Storage::StorageFile;
use windows::Storage::Streams::InMemoryRandomAccessStream;
use windows::Win32::Foundation::E_INVALIDARG;
use windows::core::{HSTRING, Result};

/// The number of pages, and one of them, counted from zero. Its longer side is `size` long.
/// Must run on a thread without a message loop, because it waits.
pub fn page(path: &Path, index: u32, size: u32) -> Result<(u32, Picture)> {
    let file = StorageFile::GetFileFromPathAsync(&HSTRING::from(path))?.join()?;
    let document = PdfDocument::LoadFromFileAsync(&file)?.join()?;
    let pages = document.PageCount()?;
    if index >= pages {
        return Err(E_INVALIDARG.into());
    }
    let page = document.GetPage(index)?;
    let shape = page.Size()?;
    let scale = size.clamp(16, 4096) as f32 / shape.Width.max(shape.Height).max(1.);
    let options = PdfPageRenderOptions::new()?;
    options.SetDestinationWidth((shape.Width * scale).max(1.) as u32)?;
    options.SetDestinationHeight((shape.Height * scale).max(1.) as u32)?;
    let stream = InMemoryRandomAccessStream::new()?;
    page.RenderWithOptionsToStreamAsync(&stream, &options)?
        .join()?;
    let decoder = BitmapDecoder::CreateAsync(&stream)?.join()?;
    let pixels = decoder
        .GetPixelDataTransformedAsync(
            BitmapPixelFormat::Bgra8,
            BitmapAlphaMode::Straight,
            &BitmapTransform::new()?,
            ExifOrientationMode::IgnoreExifOrientation,
            ColorManagementMode::DoNotColorManage,
        )?
        .join()?
        .DetachPixelData()?;
    let picture = Picture {
        width: decoder.PixelWidth()?,
        height: decoder.PixelHeight()?,
        bytes: pixels.to_vec(),
    };
    Ok((pages, picture))
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Two empty pages, twice as wide as high. Windows repairs the missing table of objects.
    const TWO_PAGES: &str = "%PDF-1.4
1 0 obj<</Type/Catalog/Pages 2 0 R>>endobj
2 0 obj<</Type/Pages/Kids[3 0 R 4 0 R]/Count 2>>endobj
3 0 obj<</Type/Page/Parent 2 0 R/MediaBox[0 0 200 100]>>endobj
4 0 obj<</Type/Page/Parent 2 0 R/MediaBox[0 0 200 100]>>endobj
trailer<</Root 1 0 R/Size 5>>
%%EOF";

    #[test]
    fn a_page_becomes_a_picture() {
        let folder = tempfile::tempdir().unwrap();
        let path = folder.path().join("a.pdf");
        std::fs::write(&path, TWO_PAGES).unwrap();
        let (pages, picture) = page(&path, 1, 300).unwrap();
        assert_eq!(pages, 2);
        assert_eq!((picture.width, picture.height), (300, 150));
        assert_eq!(picture.bytes.len(), 300 * 150 * 4);
        assert_eq!(picture.bytes[..4], [255; 4], "the paper is white");
        assert!(page(&path, 2, 300).is_err());

        // Another file, because Windows can keep the first one open for a moment.
        let path = folder.path().join("b.pdf");
        std::fs::write(&path, "not a document").unwrap();
        assert!(page(&path, 0, 300).is_err());
    }
}
