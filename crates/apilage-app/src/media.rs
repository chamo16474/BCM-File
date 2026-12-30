// Copyright (c) 2026 Buddhimal Chamod Madagedara. MIT License.

//! Reads and changes the details that photos (EXIF) and music (ID3 and similar) carry inside.
//! A changed file replaces the old one only after its picture or length was compared.

use std::fs::{self, File};
use std::io::{Error, ErrorKind, Result, Write as _};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU32, Ordering};

use apilage_fs::path::open_without_download;
use apilage_ops::win;
use little_exif::exif_tag::ExifTag;
use little_exif::filetype::FileExtension;
use little_exif::ifd::ExifTagGroup;
use little_exif::metadata::Metadata;
use lofty::config::WriteOptions;
use lofty::file::{AudioFile as _, TaggedFileExt as _};
use lofty::tag::{ItemKey, Tag};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Media {
    Photo,
    Music,
}

const MUSIC: [(&str, ItemKey); 7] = [
    ("Title", ItemKey::TrackTitle),
    ("Artist", ItemKey::TrackArtist),
    ("Album", ItemKey::AlbumTitle),
    ("Year", ItemKey::RecordingDate),
    ("Track number", ItemKey::TrackNumber),
    ("Genre", ItemKey::Genre),
    ("Comment", ItemKey::Comment),
];
const PHOTO: [&str; 4] = [
    "Description",
    "Photographer",
    "Copyright",
    "Date taken, as 2026-12-25 18:30:00",
];
/// The position of the date in `PHOTO`.
const TAKEN: usize = 3;

impl Media {
    pub fn of(path: &Path) -> Option<Self> {
        let ending = path.extension()?.to_str()?.to_lowercase();
        match ending.as_str() {
            "jpg" | "jpeg" | "png" | "tif" | "tiff" => Some(Self::Photo),
            "mp3" | "flac" | "m4a" | "ogg" | "opus" | "wav" | "aiff" | "aif" => Some(Self::Music),
            _ => None,
        }
    }

    pub fn labels(self) -> Vec<&'static str> {
        match self {
            Self::Photo => PHOTO.to_vec(),
            Self::Music => MUSIC.iter().map(|(label, _)| *label).collect(),
        }
    }
}

fn other(error: impl std::fmt::Display) -> Error {
    Error::new(ErrorKind::InvalidData, error.to_string())
}

/// A damaged file must not end the program, even if it surprises one of the libraries.
fn contained<T>(work: impl FnOnce() -> Result<T>) -> Result<T> {
    let work = || crate::crash::expected(work);
    std::panic::catch_unwind(std::panic::AssertUnwindSafe(work))
        .unwrap_or_else(|_| Err(other("the file is damaged")))
}

/// The fields in the order of `Media::labels`, and whether a photo says where it was taken.
pub fn read(path: &Path, media: Media) -> Result<(Vec<String>, bool)> {
    contained(|| read_fields(path, media))
}

fn read_fields(path: &Path, media: Media) -> Result<(Vec<String>, bool)> {
    match media {
        Media::Music => {
            let file = lofty::read_from_path(path).map_err(other)?;
            let tag = file.primary_tag().or_else(|| file.first_tag());
            let field = |key: ItemKey| tag.and_then(|tag| tag.get_string(key));
            let fields = MUSIC
                .iter()
                .map(|(_, key)| field(*key).unwrap_or("").to_owned());
            Ok((fields.collect(), false))
        }
        Media::Photo => {
            let (bytes, kind) = photo(path)?;
            Ok(photo_fields(&bytes, kind))
        }
    }
}

/// Title, length and so on of music, as far as they are known, and the bytes of the cover.
pub type Facts = (Vec<(&'static str, String)>, Option<Vec<u8>>);

pub fn facts(path: &Path) -> Result<Facts> {
    contained(|| {
        let mut file = open_without_download(path)?;
        let probe = lofty::probe::Probe::new(std::io::BufReader::new(&mut file));
        let file = probe.guess_file_type()?.read().map_err(other)?;
        let tag = file.primary_tag().or_else(|| file.first_tag());
        let texts = MUSIC.iter().filter_map(|(label, key)| {
            let text = tag?.get_string(*key)?.trim();
            (!text.is_empty()).then(|| (*label, text.to_owned()))
        });
        let mut facts: Vec<_> = texts.collect();
        let sound = file.properties();
        let seconds = sound.duration().as_secs();
        facts.push((
            "Length",
            match seconds / 3600 {
                0 => format!("{}:{:02}", seconds / 60, seconds % 60),
                hours => format!("{hours}:{:02}:{:02}", seconds / 60 % 60, seconds % 60),
            },
        ));
        if let Some(rate) = sound.audio_bitrate().filter(|rate| *rate > 0) {
            facts.push(("Bit rate", format!("{rate} kbit/s")));
        }
        if let Some(rate) = sound.sample_rate() {
            facts.push(("Sample rate", format!("{:.1} kHz", f64::from(rate) / 1000.)));
        }
        if let Some(channels) = sound.channels() {
            facts.push((
                "Sound",
                match channels {
                    1 => "Mono".to_owned(),
                    2 => "Stereo".to_owned(),
                    channels => format!("{channels} channels"),
                },
            ));
        }
        let cover = tag.and_then(|tag| tag.pictures().first());
        Ok((facts, cover.map(|cover| cover.data().to_vec())))
    })
}

fn photo(path: &Path) -> Result<(Vec<u8>, FileExtension)> {
    let bytes = fs::read(path)?;
    // The content decides, not the ending of the name.
    let kind = match image::guess_format(&bytes).map_err(other)? {
        image::ImageFormat::Jpeg => FileExtension::JPEG,
        image::ImageFormat::Png => FileExtension::PNG {
            as_zTXt_chunk: false,
        },
        // Not WebP: `little_exif` 0.6 writes a wrong size into these files.
        image::ImageFormat::Tiff => FileExtension::TIFF,
        _ => return Err(other("details of this format cannot be changed")),
    };
    Ok((bytes, kind))
}

fn photo_fields(bytes: &Vec<u8>, kind: FileExtension) -> (Vec<String>, bool) {
    let mut fields = vec![String::new(); PHOTO.len()];
    // A photo without details is reported as an error.
    let Ok(details) = Metadata::new_from_vec(bytes, kind) else {
        return (fields, false);
    };
    let empty = String::new;
    let wanted = [
        ExifTag::ImageDescription(empty()),
        ExifTag::Artist(empty()),
        ExifTag::Copyright(empty()),
        ExifTag::DateTimeOriginal(empty()),
    ];
    for (field, tag) in fields.iter_mut().zip(&wanted) {
        let text = match details.get_tag(tag).next() {
            Some(
                ExifTag::ImageDescription(text)
                | ExifTag::Artist(text)
                | ExifTag::Copyright(text)
                | ExifTag::DateTimeOriginal(text),
            ) => text.trim_end_matches('\0').trim(),
            _ => "",
        };
        text.clone_into(field);
    }
    // Stored with colons everywhere: 2026:12:25 18:30:00
    if let Some((date, time)) = fields[TAKEN].split_once(' ') {
        fields[TAKEN] = format!("{} {time}", date.replace(':', "-"));
    }
    let place = details.get_ifd(ExifTagGroup::GPS, 0);
    (
        fields,
        place.is_some_and(|place| !place.get_tags().is_empty()),
    )
}

/// Checks "2026-12-25 18:30:00" and gives it the form of EXIF.
fn taken(text: &str) -> Option<String> {
    let digits: Vec<&str> = text.split([' ', '-', ':']).collect();
    let numbers: Vec<u32> = digits.iter().filter_map(|part| part.parse().ok()).collect();
    let &[year, month, day, hour, minute, second] = &numbers[..] else {
        return None;
    };
    let good = digits.len() == 6
        && (1800..=9999).contains(&year)
        && (1..=12).contains(&month)
        && (1..=31).contains(&day)
        && hour < 24
        && minute < 60
        && second < 60;
    good.then(|| format!("{year:04}:{month:02}:{day:02} {hour:02}:{minute:02}:{second:02}"))
}

struct Part(PathBuf);

impl Part {
    /// Keeps the ending, because it helps to recognize music formats.
    fn new(path: &Path) -> Self {
        static NUMBER: AtomicU32 = AtomicU32::new(0);
        let number = NUMBER.fetch_add(1, Ordering::Relaxed);
        let mut name = std::ffi::OsString::from(format!(
            ".apilage-m{:x}{number:x}.part.",
            std::process::id()
        ));
        name.push(path.extension().unwrap_or_default());
        Self(path.with_file_name(name))
    }
}

impl Drop for Part {
    fn drop(&mut self) {
        let _ = fs::remove_file(&self.0);
    }
}

/// Changes the fields that are `Some`. An empty text removes a field.
pub fn write(path: &Path, media: Media, fields: &[Option<String>], no_place: bool) -> Result<()> {
    if let (Media::Photo, Some(Some(date))) = (media, fields.get(TAKEN))
        && !date.is_empty()
        && taken(date).is_none()
    {
        return Err(other("the date has another form than 2026-12-25 18:30:00"));
    }
    let before = win::Item::look(path)?.identity;
    let part = Part::new(path);
    contained(|| match media {
        Media::Photo => write_photo(path, &part.0, fields, no_place),
        Media::Music => write_music(path, &part.0, fields),
    })?;
    let (now, place) = read(&part.0, media)?;
    let wrong = fields.iter().zip(&now).any(|(wanted, now)| {
        // Years and numbers can come back in a shorter form.
        wanted.as_ref().is_some_and(|wanted| {
            !now.starts_with(wanted.trim()) || wanted.is_empty() != now.is_empty()
        })
    });
    if wrong || (no_place && place) {
        return Err(other("this file cannot store these details"));
    }
    if win::Item::look(path)?.identity != before {
        return Err(other("another program changed the file"));
    }
    Ok(win::replace(path, &part.0)?)
}

/// `little_exif` reads the XMP text of a PNG with a version of `quick-xml` that needs very long
/// for a tag with very many attributes (RUSTSEC-2026-0194). A usual text is a few kilobytes.
fn has_huge_xmp(png: &[u8]) -> bool {
    const NAME: &[u8] = b"XML:com.adobe.xmp\0";
    const MOST: usize = 64 * 1024;
    let mut rest = png.get(8..).unwrap_or_default();
    while let Some((head, after)) = rest.split_first_chunk::<8>() {
        let [a, b, c, d, kind @ ..] = *head;
        let length = u32::from_be_bytes([a, b, c, d]) as usize;
        let data = &after[..length.min(after.len())];
        if matches!(&kind, b"iTXt" | b"tEXt" | b"zTXt")
            && let Some(text) = data.strip_prefix(NAME)
        {
            // A packed text could be of any size.
            let packed = &kind == b"zTXt" || (&kind == b"iTXt" && text.first() != Some(&0));
            if packed || length > MOST {
                return true;
            }
        }
        // The data is followed by a checksum.
        rest = after.get(length.saturating_add(4)..).unwrap_or_default();
    }
    false
}

fn write_photo(from: &Path, to: &Path, fields: &[Option<String>], no_place: bool) -> Result<()> {
    let (mut bytes, kind) = photo(from)?;
    if matches!(kind, FileExtension::PNG { .. }) && has_huge_xmp(&bytes) {
        return Err(other("its XMP data is too large to be read safely"));
    }
    let before = image::load_from_memory(&bytes).map_err(other)?;
    let mut details = Metadata::new_from_vec(&bytes, kind).unwrap_or_else(|_| Metadata::new());
    for (at, field) in fields.iter().enumerate() {
        let Some(text) = field else {
            continue;
        };
        let text = text.trim();
        let tag = |text: String| match at {
            0 => ExifTag::ImageDescription(text),
            1 => ExifTag::Artist(text),
            2 => ExifTag::Copyright(text),
            _ => ExifTag::DateTimeOriginal(text),
        };
        if text.is_empty() {
            details.remove_tag(tag(String::new()));
        } else if at == TAKEN {
            details.set_tag(tag(taken(text).unwrap_or_default()));
        } else {
            details.set_tag(tag(text.to_owned()));
        }
    }
    if no_place {
        let tags: Vec<u16> = details
            .get_ifd(ExifTagGroup::GPS, 0)
            .map(|place| place.get_tags().iter().map(ExifTag::as_u16).collect())
            .unwrap_or_default();
        for tag in tags {
            details.remove_tag_by_hex_group(tag, ExifTagGroup::GPS);
        }
    }
    details.write_to_vec(&mut bytes, kind)?;
    let after = image::load_from_memory(&bytes).map_err(other)?;
    if before != after {
        return Err(other("the picture would change"));
    }
    let mut file = File::create_new(to)?;
    file.write_all(&bytes)?;
    file.sync_all()
}

fn write_music(from: &Path, to: &Path, fields: &[Option<String>]) -> Result<()> {
    fs::copy(from, to)?;
    let mut file = lofty::read_from_path(to).map_err(other)?;
    let length = file.properties().duration();
    let kind = file.primary_tag_type();
    if file.primary_tag().is_none() {
        // What an older kind of tag says is taken over.
        let mut tag = file.first_tag().cloned().unwrap_or_else(|| Tag::new(kind));
        tag.re_map(kind);
        file.insert_tag(tag);
    }
    let Some(tag) = file.primary_tag_mut() else {
        return Err(other("this file cannot store details"));
    };
    for ((_, key), field) in MUSIC.iter().zip(fields) {
        match field.as_deref().map(str::trim) {
            None => {}
            Some("") => tag.remove_key(*key),
            Some(text) => {
                tag.insert_text(*key, text.to_owned());
            }
        }
    }
    file.save_to_path(to, WriteOptions::default())
        .map_err(other)?;
    let after = lofty::read_from_path(to).map_err(other)?;
    let difference = after.properties().duration().abs_diff(length);
    if difference > std::time::Duration::from_millis(100) {
        return Err(other("the music would change"));
    }
    File::options().write(true).open(to)?.sync_all()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn some(texts: &[&str]) -> Vec<Option<String>> {
        texts.iter().map(|text| Some((*text).to_owned())).collect()
    }

    #[test]
    fn photo_details_change_but_the_picture_does_not() {
        let folder = tempfile::tempdir().unwrap();
        let picture =
            image::RgbImage::from_fn(64, 40, |x, y| image::Rgb([x as u8 * 4, y as u8, 9]));
        for name in ["a.jpg", "a.png", "a.tiff"] {
            let path = folder.path().join(name);
            picture.save(&path).unwrap();
            let before = image::open(&path).unwrap();
            assert_eq!(
                read(&path, Media::Photo).unwrap(),
                (vec![String::new(); 4], false)
            );
            let fields = ["මල්", "Buddhi", "All rights", "2026-12-25 18:30:00"];
            write(&path, Media::Photo, &some(&fields), false).unwrap();
            assert_eq!(read(&path, Media::Photo).unwrap().0, fields, "{name}");
            // One field alone, and one removed.
            let change = [None, Some("Chamod".to_owned()), Some(String::new()), None];
            write(&path, Media::Photo, &change, true).unwrap();
            let now = read(&path, Media::Photo).unwrap().0;
            assert_eq!(now, ["මල්", "Chamod", "", "2026-12-25 18:30:00"], "{name}");
            assert_eq!(image::open(&path).unwrap(), before);
            let wrong = [None, None, None, Some("yesterday".to_owned())];
            assert!(write(&path, Media::Photo, &wrong, false).is_err());
        }
        assert_eq!(fs::read_dir(folder.path()).unwrap().count(), 3);
    }

    #[test]
    fn a_png_with_harmful_xmp_is_refused() {
        let folder = tempfile::tempdir().unwrap();
        let path = folder.path().join("a.png");
        image::RgbImage::new(8, 8).save(&path).unwrap();
        let plain = fs::read(&path).unwrap();
        // Puts a text chunk before the last one, which has 12 bytes.
        let chunk = |kind: &[u8; 4], packed: u8, text: &str| {
            let mut data = b"XML:com.adobe.xmp\0".to_vec();
            data.extend([packed, 0, 0, 0]);
            data.extend(text.bytes());
            let mut body = kind.to_vec();
            body.extend(&data);
            let mut sum = flate2::Crc::new();
            sum.update(&body);
            let mut bytes = plain[..plain.len() - 12].to_vec();
            bytes.extend((data.len() as u32).to_be_bytes());
            bytes.extend(body);
            bytes.extend(sum.sum().to_be_bytes());
            bytes.extend(&plain[plain.len() - 12..]);
            bytes
        };
        let with = |kind, packed, attributes: usize| {
            let list = (0..attributes).map(|at| format!(" a{at}=\"\""));
            chunk(kind, packed, &format!("<x{}/>", list.collect::<String>()))
        };
        let fields = some(&["Flower"]);
        fs::write(&path, with(b"iTXt", 0, 20)).unwrap();
        write(&path, Media::Photo, &fields, false).unwrap();
        assert_eq!(read(&path, Media::Photo).unwrap().0[0], "Flower");
        // The library panics when such an element is not closed.
        fs::write(&path, chunk(b"iTXt", 0, "<exif:a>")).unwrap();
        assert!(write(&path, Media::Photo, &fields, false).is_err());
        for bad in [
            with(b"iTXt", 0, 20_000),
            with(b"iTXt", 1, 1),
            with(b"zTXt", 0, 1),
        ] {
            fs::write(&path, &bad).unwrap();
            let error = write(&path, Media::Photo, &fields, false).unwrap_err();
            assert!(error.to_string().contains("XMP"), "{error}");
            assert_eq!(fs::read(&path).unwrap(), bad);
        }
    }

    #[test]
    fn the_place_can_be_removed() {
        let folder = tempfile::tempdir().unwrap();
        let path = folder.path().join("a.jpg");
        image::RgbImage::new(8, 8).save(&path).unwrap();
        let mut details = Metadata::new();
        details.set_tag(ExifTag::GPSLatitudeRef("N".into()));
        details.set_tag(ExifTag::ImageDescription("Home".into()));
        details.write_to_file(&path).unwrap();
        assert!(read(&path, Media::Photo).unwrap().1);
        write(&path, Media::Photo, &[None, None, None, None], true).unwrap();
        let (fields, place) = read(&path, Media::Photo).unwrap();
        assert_eq!((fields[0].as_str(), place), ("Home", false));
    }

    /// Silence, as uncompressed WAV and as MP3 frames.
    fn music(folder: &Path) -> [PathBuf; 2] {
        let wav = folder.join("a.wav");
        let samples = vec![0u8; 88_200];
        let mut bytes = b"RIFF".to_vec();
        bytes.extend((36 + samples.len() as u32).to_le_bytes());
        bytes.extend(b"WAVEfmt \x10\0\0\0\x01\0\x01\0");
        bytes.extend(44_100u32.to_le_bytes());
        bytes.extend(88_200u32.to_le_bytes());
        bytes.extend([2, 0, 16, 0]);
        bytes.extend(b"data");
        bytes.extend((samples.len() as u32).to_le_bytes());
        bytes.extend(samples);
        fs::write(&wav, bytes).unwrap();
        let mp3 = folder.join("a.mp3");
        let mut frame = vec![0u8; 417];
        frame[..4].copy_from_slice(&[0xff, 0xfb, 0x90, 0x00]);
        fs::write(&mp3, frame.repeat(100)).unwrap();
        [wav, mp3]
    }

    #[test]
    fn music_details_change_but_the_length_does_not() {
        let folder = tempfile::tempdir().unwrap();
        for path in music(folder.path()) {
            let fields = ["ගීතය", "Singer", "Album", "2026", "7", "Pop", "Good"];
            write(&path, Media::Music, &some(&fields), false).unwrap();
            assert_eq!(read(&path, Media::Music).unwrap().0, fields, "{path:?}");
            let mut change = vec![None; 7];
            change[1] = Some("Other".to_owned());
            change[5] = Some(String::new());
            write(&path, Media::Music, &change, false).unwrap();
            let (facts, cover) = facts(&path).unwrap();
            assert!(facts.contains(&("Artist", "Other".to_owned())));
            assert!(facts.iter().any(|(name, _)| *name == "Length") && cover.is_none());
            let now = read(&path, Media::Music).unwrap().0;
            assert_eq!(now, ["ගීතය", "Other", "Album", "2026", "7", "", "Good"]);
        }
        fs::write(folder.path().join("bad.mp3"), "no music").unwrap();
        let bad = folder.path().join("bad.mp3");
        assert!(write(&bad, Media::Music, &some(&["x"]), false).is_err());
        assert_eq!(fs::read_to_string(bad).unwrap(), "no music");
    }
}
