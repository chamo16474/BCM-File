// Copyright (c) 2026 Buddhimal Chamod Madagedara. MIT License.

//! Turns files into something to look at. Runs on background threads only.
//!
//! Common picture formats are decoded here, by decoders written in safe Rust. Everything that
//! needs Windows or an installed program goes to the shell host, which may crash.

use std::ffi::OsString;
use std::fs::File;
use std::io::{BufRead, BufReader, Cursor, Error, ErrorKind, Read as _, Seek};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Condvar, Mutex};
use std::time::Duration;

use apilage_core::category::Category;
use apilage_fs::entry::Entry;
use apilage_fs::listing::Cancel;
use apilage_fs::path::{open_without_download, verbatim};
use apilage_search::content::{read_text, text_in};
use apilage_shell_host::{Picture, Request, Response};
use gpui::{RenderImage, SharedString};
use image::{DynamicImage, Frame, ImageDecoder, ImageReader, Limits, RgbaImage};
use smallvec::smallvec;

use crate::browser::lock;
use crate::context::menu_client;
use crate::history::Shell;
use crate::media;
use crate::office::{self, is_office};
use crate::signal::Signal;

/// A damaged or hostile picture can claim any size. Decoders may need this much for their work.
const MOST_MEMORY: u64 = 256 << 20;
/// For the picture itself. Enough for the 200 million points of the largest phone cameras.
const MOST_POINTS: u64 = 640 << 20;
const MOST_TEXT: u64 = 2 << 20;
const MOST_LINES: usize = 50_000;
const MOST_LETTERS: usize = 2_000;

/// Which way leads to a picture of the file.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Way {
    Decode,
    Pages,
    /// Windows, or a program that knows the type.
    Windows,
    /// Programs and shortcuts have an icon of their own.
    Icon,
    /// The icon of the program that opens files of this type.
    Program,
    /// The picture that Windows has stored, for files that are only online. Reads nothing.
    Stored,
    Markdown,
    Text,
    /// The text of an office document. Its thumbnail comes from Windows.
    Office,
    /// Title, length and so on, with the cover.
    Music,
    /// Text if it looks like it.
    Unknown,
}

/// The only place that chooses. All ways except `Stored` and `Program` read the file, so a file
/// that is only online never gets another one.
pub fn way(entry: &Entry) -> Way {
    if entry.is_online_only() {
        return Way::Stored;
    }
    let extension = entry.extension().and_then(|e| e.to_str()).unwrap_or("");
    way_of(&extension.to_ascii_lowercase())
}

/// The way for a file name ending in small letters.
fn way_of(extension: &str) -> Way {
    match extension {
        "bmp" | "gif" | "ico" | "jfif" | "jpeg" | "jpg" | "png" | "tga" | "tif" | "tiff"
        | "webp" => Way::Decode,
        "pdf" => Way::Pages,
        "md" | "markdown" => Way::Markdown,
        // Drawing it could load other files, so its text is shown.
        "svg" => Way::Text,
        "csv" | "log" | "txt" => Way::Text,
        office if is_office(office) => Way::Office,
        "appref-ms" | "exe" | "lnk" | "msi" | "scr" | "url" => Way::Icon,
        "otf" | "ttc" | "ttf" => Way::Windows,
        other => match Category::of(other) {
            Category::Code => Way::Text,
            Category::Audio => Way::Music,
            Category::Other | Category::Folder => Way::Unknown,
            _ => Way::Windows,
        },
    }
}

#[derive(Clone)]
pub enum Content {
    /// Nothing is selected, or it is still being read.
    Empty,
    Picture {
        image: Arc<RenderImage>,
        /// Width and height of the original, if known.
        size: Option<(u32, u32)>,
        /// The number of pages, for documents.
        pages: Option<u32>,
    },
    Text(Arc<Vec<SharedString>>),
    Markdown(SharedString),
    /// What is known about music, and its cover.
    Facts(Option<Arc<RenderImage>>, Vec<(&'static str, SharedString)>),
    Note(String),
}

pub fn render_image(width: u32, height: u32, bytes: Vec<u8>) -> Option<Arc<RenderImage>> {
    let picture = RgbaImage::from_raw(width, height, bytes)?;
    let frames: smallvec::SmallVec<[Frame; 1]> = smallvec![Frame::new(picture)];
    Some(Arc::new(RenderImage::new(frames)))
}

/// Not larger than `largest` in both directions. Also returns the original size.
pub fn decode(path: &Path, largest: u32) -> Result<(Picture, (u32, u32)), Error> {
    decode_from(BufReader::new(open_without_download(path)?), largest)
}

/// Reads the picture if it needs at most this much memory. The limits of a decoder are only for its
/// own work. Without this, a small file could ask for more than there is, which ends the program.
pub fn read_limited(decoder: impl ImageDecoder, most: u64) -> image::ImageResult<DynamicImage> {
    let mut limits = Limits::no_limits();
    limits.max_alloc = Some(most);
    limits.reserve(decoder.total_bytes())?;
    DynamicImage::from_decoder(decoder)
}

fn decode_from(from: impl BufRead + Seek, largest: u32) -> Result<(Picture, (u32, u32)), Error> {
    let bad = |error: image::ImageError| Error::new(ErrorKind::InvalidData, error.to_string());
    let mut reader = ImageReader::new(from).with_guessed_format()?;
    let mut limits = Limits::default();
    limits.max_alloc = Some(MOST_MEMORY);
    reader.limits(limits);
    let mut decoder = reader.into_decoder().map_err(bad)?;
    let orientation = decoder.orientation().map_err(bad)?;
    let mut picture = read_limited(decoder, MOST_POINTS).map_err(bad)?;
    picture.apply_orientation(orientation);
    let original = (picture.width(), picture.height());
    if original.0 > largest || original.1 > largest {
        picture = picture.thumbnail(largest, largest);
    }
    let mut pixels = picture.into_rgba8();
    // GPUI wants blue first.
    pixels.pixels_mut().for_each(|pixel| pixel.0.swap(0, 2));
    let (width, height) = pixels.dimensions();
    let bytes = pixels.into_raw();
    Ok((
        Picture {
            width,
            height,
            bytes,
        },
        original,
    ))
}

/// Asks the shell host. Returns the picture and the number of pages.
fn ask(shell: &Shell, request: &Request) -> Result<(Picture, Option<u32>), String> {
    let (mut picture, mut pages, mut problem) = (None, None, None);
    let result = lock(shell).call(request, |answer| match answer {
        Response::Picture(answer) => picture = Some(answer),
        Response::Pages(count) => pages = Some(count),
        Response::Failed(message) => problem = Some(message),
        _ => {}
    });
    if let Err(error) = result {
        return Err(error.to_string());
    }
    let picture = picture.ok_or_else(|| problem.unwrap_or_else(|| "no picture".to_owned()))?;
    Ok((picture, pages))
}

fn drawn(picture: Picture, size: Option<(u32, u32)>, pages: Option<u32>) -> Content {
    match render_image(picture.width, picture.height, picture.bytes) {
        Some(image) => Content::Picture { image, size, pages },
        None => Content::Note("This picture is damaged.".to_owned()),
    }
}

fn music(path: &Path, largest: u32) -> Content {
    match media::facts(path) {
        Ok((facts, cover)) => {
            let cover = cover.and_then(|bytes| decode_from(Cursor::new(bytes), largest).ok());
            let cover = cover.and_then(|(p, _)| render_image(p.width, p.height, p.bytes));
            let facts = facts.into_iter().map(|(name, text)| (name, text.into()));
            Content::Facts(cover, facts.collect())
        }
        Err(error) => Content::Note(format!("This music cannot be read: {error}")),
    }
}

fn lines(text: &str) -> Content {
    let lines = text.lines().take(MOST_LINES).map(|line| {
        let end = line.char_indices().nth(MOST_LETTERS);
        let line = end.map_or(line, |(at, _)| &line[..at]);
        // The font has no width for tabs.
        SharedString::from(line.replace('\t', "    "))
    });
    Content::Text(Arc::new(lines.collect()))
}

/// Reads a file from start to end, so that Windows downloads it. Only for a file that the user
/// wants to have. Returns false if it was stopped.
pub fn download(path: &Path, cancel: &Cancel, done: &AtomicU64) -> Result<bool, Error> {
    let long = verbatim(path).ok_or(ErrorKind::InvalidInput)?;
    let mut file = File::open(OsString::from(&long))?;
    let mut part = vec![0; 256 << 10];
    loop {
        if cancel.is_cancelled() {
            return Ok(false);
        }
        match file.read(&mut part) {
            Ok(0) => return Ok(true),
            Ok(count) => done.fetch_add(count as u64, Ordering::Relaxed),
            Err(error) if error.kind() == ErrorKind::Interrupted => continue,
            Err(error) => return Err(error),
        };
    }
}

/// Everything for the preview pane. Of a file that is only online, this is at most the picture
/// that Windows has stored.
pub fn preview(path: &Path, entry: &Entry, page: u32, largest: u32, shell: &Shell) -> Content {
    let text = |markdown: bool| match read_text(path, MOST_TEXT) {
        Ok(Some(text)) if text.is_empty() => Content::Note("This file is empty.".to_owned()),
        Ok(Some(text)) if markdown => Content::Markdown(text.into()),
        Ok(Some(text)) => lines(&text),
        Ok(None) => Content::Note("There is no preview for this type.".to_owned()),
        Err(error) => Content::Note(error.to_string()),
    };
    match way(entry) {
        Way::Office => {
            let extension = path.extension().unwrap_or_default().to_string_lossy();
            match office::read(path, &extension.to_lowercase()) {
                Ok(text) if text.is_empty() => Content::Note("There is no text in it.".to_owned()),
                Ok(text) => lines(&text),
                Err(_) => Content::Note(
                    "This document cannot be shown. It may be damaged or have a password."
                        .to_owned(),
                ),
            }
        }
        Way::Music => music(path, largest),
        Way::Decode => match decode(path, largest) {
            Ok((picture, size)) => drawn(picture, Some(size), None),
            Err(error) => Content::Note(format!("This picture cannot be shown: {error}")),
        },
        Way::Pages => {
            let request = Request::Page(path.to_owned(), page, largest);
            match ask(shell, &request) {
                Ok((picture, pages)) => drawn(picture, None, pages),
                Err(error) => Content::Note(format!("This document cannot be shown: {error}")),
            }
        }
        Way::Windows => match ask(shell, &Request::Thumbnail(path.to_owned(), largest)) {
            Ok((picture, _)) => drawn(picture, None, None),
            Err(_) => Content::Note("There is no preview for this type.".to_owned()),
        },
        Way::Icon | Way::Program => match ask(shell, &Request::Icon(path.to_owned(), 256)) {
            Ok((picture, _)) => drawn(picture, None, None),
            Err(_) => Content::Note("There is no preview for this type.".to_owned()),
        },
        Way::Stored => match ask(shell, &Request::StoredThumbnail(path.to_owned(), largest)) {
            Ok((picture, _)) => drawn(picture, None, None),
            // The icon of the type stands there then.
            Err(_) => Content::Empty,
        },
        Way::Markdown => text(true),
        Way::Text | Way::Unknown => text(false),
    }
}

/// Can be larger than a text, because a part of a picture is no picture.
const MOST_IN_MEMORY: u64 = 64 << 20;

pub fn is_picture(name: &Path) -> bool {
    let extension = name.extension().unwrap_or_default().to_string_lossy();
    way_of(&extension.to_lowercase()) == Way::Decode
}

/// How much of a file `from_memory` can use.
pub fn needed_in_memory(name: &Path) -> u64 {
    match is_picture(name) {
        true => MOST_IN_MEMORY,
        false => MOST_TEXT,
    }
}

/// Shows a file that exists only in memory. No other program sees it.
pub fn from_memory(name: &Path, mut bytes: Vec<u8>, largest: u32) -> Content {
    if is_picture(name) {
        return match decode_from(Cursor::new(bytes), largest) {
            Ok((picture, size)) => drawn(picture, Some(size), None),
            Err(error) => Content::Note(format!("This picture cannot be shown: {error}")),
        };
    }
    bytes.truncate(MOST_TEXT as usize);
    match text_in(bytes) {
        Some(text) if text.is_empty() => Content::Note("This file is empty.".to_owned()),
        Some(text) => lines(&text),
        None => Content::Note("Take this file out to open it.".to_owned()),
    }
}

/// A white page would not be seen on a white window.
fn outlined(mut picture: Picture) -> Picture {
    let (width, height) = (picture.width as usize, picture.height as usize);
    for (at, point) in picture.bytes.as_chunks_mut::<4>().0.iter_mut().enumerate() {
        let (x, y) = (at % width, at / width);
        if x == 0 || y == 0 || x + 1 == width || y + 1 == height {
            *point = [170, 170, 170, 255];
        }
    }
    picture
}

/// `None` if the file has no picture.
fn thumbnail(want: &Want, largest: u32, shell: &Shell) -> Option<Arc<RenderImage>> {
    let path = &want.key.path;
    let from_windows = || ask(shell, &Request::Thumbnail(path.clone(), largest));
    let picture = match want.way {
        // Windows reads only as much of a large photo as it needs, and remembers the result.
        Way::Decode if want.windows_first => match from_windows() {
            Ok((picture, _)) => picture,
            Err(_) => decode(path, largest).ok()?.0,
        },
        Way::Decode => decode(path, largest).ok()?.0,
        Way::Pages => {
            let page = ask(shell, &Request::Page(path.clone(), 0, largest));
            outlined(page.ok()?.0)
        }
        Way::Windows | Way::Office | Way::Music => from_windows().ok()?.0,
        Way::Icon => ask(shell, &Request::Icon(path.clone(), largest)).ok()?.0,
        Way::Stored => {
            let request = Request::StoredThumbnail(path.clone(), largest);
            ask(shell, &request).ok()?.0
        }
        Way::Program => {
            let ending = path.to_string_lossy().trim_start_matches('*').to_owned();
            ask(shell, &Request::AppIcon(ending, largest)).ok()?.0
        }
        Way::Markdown | Way::Text | Way::Unknown => return None,
    };
    render_image(picture.width, picture.height, picture.bytes)
}

/// Names one version of a file, so that a changed file gets a new picture. The same file can
/// have pictures in more than one size.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub struct Key {
    pub path: PathBuf,
    pub modified: i64,
    pub size: u64,
    /// The longer side of the picture.
    pub pixels: u32,
    /// Only online. After a download there can be a better picture.
    pub online: bool,
}

impl Key {
    pub fn new(folder: &Path, entry: &Entry) -> Self {
        Self {
            path: folder.join(&entry.name),
            modified: entry.modified,
            size: entry.size,
            pixels: THUMBNAIL_SIZE,
            online: entry.is_online_only(),
        }
    }

    pub fn sized(self, pixels: u32) -> Self {
        Self { pixels, ..self }
    }

    pub fn after_download(self) -> Self {
        Self {
            online: false,
            ..self
        }
    }

    pub fn is_type(&self) -> bool {
        self.path.as_os_str().as_encoded_bytes().starts_with(b"*")
    }

    /// Stands for all files with this ending. No path begins with a star.
    pub fn of_type(ending: &str) -> Self {
        Self {
            path: format!("*{}", ending.to_lowercase()).into(),
            modified: 0,
            size: 0,
            pixels: THUMBNAIL_SIZE,
            online: false,
        }
    }
}

pub struct Want {
    pub key: Key,
    pub way: Way,
    /// Saves time for large pictures on local drives.
    pub windows_first: bool,
    /// The number of the frame that asked for it.
    pub frame: u64,
}

/// A thumbnail that was made, or `None` if the file has no picture.
pub type Made = (Key, Option<Arc<RenderImage>>);

impl Line {
    /// From the top of the screen to the bottom.
    fn next(&mut self) -> Option<Want> {
        let newest = self.waiting.last()?.frame;
        let first = self.waiting.partition_point(|want| want.frame < newest);
        Some(self.waiting.remove(first))
    }
}

#[derive(Default)]
struct Line {
    /// Those of the newest frame are made first, because the user looks at them now.
    waiting: Vec<Want>,
    done: Vec<Made>,
    /// Given up, because too much newer work came.
    dropped: Vec<Key>,
    closed: bool,
}

/// Makes thumbnails on its own threads. They end when it is dropped.
pub struct Studio {
    line: Arc<(Mutex<Line>, Condvar)>,
    /// Rings when a thumbnail is finished.
    ready: Signal,
    threads: usize,
    started: bool,
}

/// More than any window shows at once.
const MOST_WAITING: usize = 400;
const REST: Duration = Duration::from_secs(60);
pub const THUMBNAIL_SIZE: u32 = 192;

impl Studio {
    pub fn new(threads: usize, ready: Signal) -> Self {
        Self {
            line: Arc::default(),
            ready,
            threads,
            started: false,
        }
    }

    pub fn order(&mut self, want: Want) {
        if !std::mem::replace(&mut self.started, true) {
            for _ in 0..self.threads {
                let (line, ready) = (self.line.clone(), self.ready.clone());
                std::thread::spawn(move || work(&line, &ready));
            }
        }
        let mut line = lock(&self.line.0);
        line.waiting.push(want);
        if line.waiting.len() > MOST_WAITING {
            let old = line.waiting.remove(0);
            line.dropped.push(old.key);
            self.ready.ring();
        }
        self.line.1.notify_one();
    }

    /// What was finished since the last call, and what was given up.
    pub fn collect(&self) -> (Vec<Made>, Vec<Key>) {
        let mut line = lock(&self.line.0);
        (
            std::mem::take(&mut line.done),
            std::mem::take(&mut line.dropped),
        )
    }
}

impl Drop for Studio {
    fn drop(&mut self) {
        lock(&self.line.0).closed = true;
        self.line.1.notify_all();
    }
}

fn work(line: &(Mutex<Line>, Condvar), ready: &Signal) {
    // Its own process, so that one slow file holds up only this thread. It starts when it is
    // needed first.
    let shell: Shell = Arc::new(Mutex::new(menu_client()));
    loop {
        let want = {
            let idle = |line: &mut Line| line.waiting.is_empty() && !line.closed;
            let waited = line.1.wait_timeout_while(lock(&line.0), REST, idle);
            let (mut line_now, _) = waited.unwrap_or_else(std::sync::PoisonError::into_inner);
            if line_now.closed {
                return;
            }
            line_now.next()
        };
        let Some(want) = want else {
            // Gives the memory back until there is work again.
            lock(&shell).rest();
            continue;
        };
        // A decoder that panics must not end this thread.
        let make = std::panic::AssertUnwindSafe(|| thumbnail(&want, want.key.pixels, &shell));
        let picture = std::panic::catch_unwind(make).unwrap_or_default();
        lock(&line.0).done.push((want.key, picture));
        ready.ring();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn entry(name: &str) -> Entry {
        Entry {
            name: name.into(),
            attributes: 0,
            reparse_tag: 0,
            size: 1,
            modified: 0,
            created: 0,
        }
    }

    #[test]
    fn every_type_has_a_way() {
        assert_eq!(way(&entry("a.JPG")), Way::Decode);
        assert_eq!(way(&entry("a.pdf")), Way::Pages);
        assert_eq!(way(&entry("a.mp4")), Way::Windows);
        assert_eq!(way(&entry("a.mp3")), Way::Music);
        assert_eq!(way(&entry("a.DOCX")), Way::Office);
        assert_eq!(way(&entry("a.ttf")), Way::Windows);
        assert_eq!(way(&entry("Word.lnk")), Way::Icon);
        assert_eq!(way(&entry("README.md")), Way::Markdown);
        assert_eq!(way(&entry("a.rs")), Way::Text);
        assert_eq!(way(&entry("LICENSE")), Way::Unknown);
    }

    #[test]
    fn files_that_are_only_online_are_never_read() {
        const OFFLINE: u32 = 0x1000;
        const PINNED: u32 = 0x8_0000;
        const UNPINNED: u32 = 0x10_0000;
        const RECALL_ON_OPEN: u32 = 0x4_0000;
        const RECALL_ON_DATA_ACCESS: u32 = 0x40_0000;
        const REPARSE_POINT: u32 = 0x400;
        let names = [
            "a.jpg", "a.pdf", "a.mp4", "a.mp3", "a.docx", "a.md", "a.txt", "a.exe", "a.lnk",
            "a.ico", "a.ttf", "a.svg", "a",
        ];
        for name in names {
            // As in the cloud: a placeholder has a reparse point, which is no link.
            let mut cloud = entry(name);
            cloud.attributes = REPARSE_POINT;
            cloud.reparse_tag = 0x9000_601a;
            assert!(!cloud.is_link());
            let local = way(&cloud);
            assert_ne!(local, Way::Stored, "{name}");
            for online in [OFFLINE, RECALL_ON_OPEN, RECALL_ON_DATA_ACCESS] {
                for wish in [0, PINNED, UNPINNED] {
                    let attributes = REPARSE_POINT | online | wish;
                    let online = Entry {
                        attributes,
                        ..cloud.clone()
                    };
                    assert_eq!(way(&online), Way::Stored, "{name} {attributes:x}");
                    // After a download, the picture is made anew.
                    let folder = Path::new(r"C:\x");
                    assert_ne!(Key::new(folder, &online), Key::new(folder, &cloud));
                }
            }
            for wish in [PINNED, UNPINNED] {
                let attributes = REPARSE_POINT | wish;
                let kept = Entry {
                    attributes,
                    ..cloud.clone()
                };
                assert_eq!(way(&kept), local, "{name} {attributes:x}");
            }
        }
    }

    #[test]
    fn a_download_reads_everything_and_can_be_stopped() {
        let folder = tempfile::tempdir().unwrap();
        let path = folder.path().join("a.bin");
        std::fs::write(&path, vec![7; 600_000]).unwrap();
        let (cancel, done) = (Cancel::default(), AtomicU64::new(0));
        assert!(download(&path, &cancel, &done).unwrap());
        assert_eq!(done.load(Ordering::Relaxed), 600_000);
        cancel.cancel();
        assert!(!download(&path, &cancel, &done).unwrap());
        assert_eq!(done.load(Ordering::Relaxed), 600_000);
        assert!(download(&folder.path().join("gone"), &Cancel::default(), &done).is_err());
    }

    #[test]
    fn the_newest_frame_is_made_first_from_top_to_bottom() {
        let mut line = Line::default();
        for (name, frame) in [("a", 1), ("b", 1), ("c", 2), ("d", 2)] {
            line.waiting.push(Want {
                key: Key::of_type(name),
                way: Way::Program,
                windows_first: false,
                frame,
            });
        }
        let order = std::iter::from_fn(|| line.next()).map(|want| want.key);
        let order: Vec<Key> = order.collect();
        assert_eq!(order, ["c", "d", "a", "b"].map(Key::of_type));
    }

    #[test]
    fn pictures_are_scaled_and_have_blue_first() {
        let folder = tempfile::tempdir().unwrap();
        let path = folder.path().join("a.png");
        let red = image::Rgb([200u8, 10, 5]);
        image::RgbImage::from_pixel(400, 100, red)
            .save(&path)
            .unwrap();
        let (picture, original) = decode(&path, 100).unwrap();
        assert_eq!(original, (400, 100));
        assert_eq!((picture.width, picture.height), (100, 25));
        assert_eq!(picture.bytes[..4], [5, 10, 200, 255]);

        // The content decides, not the name.
        std::fs::write(&path, "not a picture").unwrap();
        assert!(decode(&path, 100).is_err());
    }

    #[test]
    fn a_picture_that_claims_a_huge_size_is_refused() {
        let folder = tempfile::tempdir().unwrap();
        let path = folder.path().join("a.bmp");
        let mut bytes = Vec::new();
        bytes.extend(b"BM");
        bytes.extend(54u32.to_le_bytes());
        bytes.extend([0; 4]);
        bytes.extend(54u32.to_le_bytes());
        bytes.extend(40u32.to_le_bytes());
        bytes.extend(60_000i32.to_le_bytes());
        bytes.extend(60_000i32.to_le_bytes());
        bytes.extend([1, 0, 24, 0]);
        bytes.extend([0; 24]);
        std::fs::write(&path, bytes).unwrap();
        // Refused before any memory is asked for, and not because there is not enough of it.
        let error = decode(&path, 100).err().unwrap().to_string();
        assert!(error.contains("Memory limit exceeded"), "{error}");
    }
}
