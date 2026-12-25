// Copyright (c) 2026 Buddhimal Chamod Madagedara. All rights reserved.

//! Glass that the program makes itself: the desktop picture, blurred, behind the window. It
//! works on computers where Windows does not blur. Other windows do not shine through.

use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::SystemTime;

use bcm_core::settings::Backdrop;
use gpui::{
    AnyElement, Context, ImageSource, ObjectFit, RenderImage, Window, div, img, prelude::*, px,
};
use gpui_component::ActiveTheme;
use image::RgbaImage;
use image::imageops::{self, FilterType};

use crate::browser::Browser;
use crate::picture::{decode, render_image};

/// The blur is made in a tiny picture, which is fast and very soft.
const TINY: u32 = 40;
const LARGE: u32 = 640;
/// As the acrylic of Windows, a little more colorful than the picture.
const COLOR: f32 = 1.3;

#[derive(Default)]
pub struct Wallpaper {
    /// When the shown picture was made. `None` if there is none, such as with a plain desktop.
    changed: Option<SystemTime>,
    image: Option<Arc<RenderImage>>,
    reading: bool,
}

/// The copy that Windows keeps of the desktop picture. It is always on this computer.
fn place() -> Option<PathBuf> {
    let data = std::env::var_os("APPDATA")?;
    Some(PathBuf::from(data).join(r"Microsoft\Windows\Themes\TranscodedWallpaper"))
}

fn blurred(path: &Path) -> Option<Arc<RenderImage>> {
    let (picture, _) = decode(path, 480).ok()?;
    let picture = RgbaImage::from_raw(picture.width, picture.height, picture.bytes)?;
    let (width, height) = picture.dimensions();
    let longest = width.max(height).max(1);
    let scaled = |size: u32| {
        let side = |length: u32| (length * size / longest).max(1);
        (side(width), side(height))
    };
    let (w, h) = scaled(TINY);
    let tiny = imageops::resize(&picture, w, h, FilterType::Triangle);
    let mut tiny = imageops::blur(&tiny, 1.6);
    for pixel in tiny.pixels_mut() {
        let [a, b, c, _] = pixel.0.map(f32::from);
        let gray = (a + b + c) / 3.;
        let vivid = |color: f32| (gray + (color - gray) * COLOR).clamp(0., 255.) as u8;
        pixel.0 = [vivid(a), vivid(b), vivid(c), 255];
    }
    let (w, h) = scaled(LARGE);
    let soft = imageops::resize(&tiny, w, h, FilterType::CatmullRom);
    render_image(w, h, soft.into_raw())
}

impl Browser {
    pub fn on_wallpaper(&self) -> bool {
        self.shown_backdrop() == Some(Backdrop::Wallpaper)
    }

    /// Reads the desktop picture if it is new.
    pub fn follow_wallpaper(&mut self, cx: &mut Context<Self>) {
        if !self.on_wallpaper() || std::mem::replace(&mut self.wallpaper.reading, true) {
            return;
        }
        let known = self.wallpaper.changed;
        cx.spawn(async move |this, cx| {
            let read = cx.background_executor().spawn(async move {
                let path = place();
                let changed = path.as_ref().and_then(|path| {
                    let about = std::fs::metadata(path).ok()?;
                    about.modified().ok()
                });
                let is_new = changed != known;
                let image = path.filter(|_| is_new).and_then(|path| blurred(&path));
                (is_new, changed, image)
            });
            let (is_new, changed, image) = read.await;
            let _ = this.update(cx, |this, cx| {
                this.wallpaper.reading = false;
                if is_new {
                    this.wallpaper.changed = changed;
                    let old = std::mem::replace(&mut this.wallpaper.image, image);
                    this.unused_images.extend(old);
                    cx.notify();
                }
            });
        })
        .detach();
    }

    /// The part of the desktop picture that is behind the window, below the window's own color.
    pub fn render_wallpaper(&self, window: &Window, cx: &mut Context<Self>) -> Option<AnyElement> {
        if !self.on_wallpaper() {
            return None;
        }
        let place = window.bounds().origin;
        let screen = window.display(cx).map(|display| display.bounds())?;
        let image = self.wallpaper.image.clone().map(|image| {
            img(ImageSource::Render(image))
                .absolute()
                .left(screen.left() - place.x)
                .top(screen.top() - place.y)
                .w(screen.size.width)
                .h(screen.size.height)
                .object_fit(ObjectFit::Cover)
        });
        Some(
            div()
                .absolute()
                .inset_0()
                .overflow_hidden()
                .rounded(px(0.))
                // For a desktop without a picture.
                .bg(cx.theme().primary)
                .children(image)
                .child(div().absolute().inset_0().bg(self.window_color(cx)))
                .into_any_element(),
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sharp_edges_become_soft_and_the_shape_stays() {
        let folder = tempfile::tempdir().unwrap();
        let path = folder.path().join("TranscodedWallpaper");
        let picture = image::RgbImage::from_fn(1600, 900, |x, _| match x < 800 {
            true => image::Rgb([0, 0, 0]),
            false => image::Rgb([255, 255, 255]),
        });
        // Windows gives the file no ending.
        picture
            .save_with_format(&path, image::ImageFormat::Png)
            .unwrap();
        let soft = blurred(&path).unwrap();
        let size = soft.size(0);
        assert_eq!((size.width.0, size.height.0), (640, 360));
        let row = &soft.as_bytes(0).unwrap()[..640 * 4];
        let light: Vec<u8> = row.chunks(4).map(|pixel| pixel[0]).collect();
        assert!(light[0] < 10 && light[639] > 245);
        let steepest = light.windows(2).map(|two| two[0].abs_diff(two[1])).max();
        assert!(steepest.unwrap() < 20, "{steepest:?}");
        assert!(blurred(&folder.path().join("none")).is_none());
    }
}
