// Copyright (c) 2026 Buddhimal Chamod Madagedara. MIT License.

//! The colored pictures of files, folders and places. All of them are drawn here, as text in
//! the SVG format, so they are sharp in every size and no icon set of somebody else is needed.
//!
//! A page has the color of its kind, a darker folded corner, and a sign. Large pages show the
//! ending of the file instead of the sign.

use std::fmt::Write;
use std::path::Path;

use apilage_core::old_name;
use apilage_fs::entry::Entry;
use apilage_fs::places::Known;
use gpui::{ImageSource, Img, Resource, SharedString, Styled, img, px};

const FOLDER_NAME: &str = "symbols/";
/// From this size on, letters on a page can be read.
const LETTERS: u32 = 40;

/// The colors of a page: top, bottom, folded corner, and what is written on it.
struct Tint(&'static str, &'static str, &'static str, &'static str);

const SKY: Tint = Tint("#7be6ff", "#38c6f4", "#1b74d0", "#0a4478");
const INDIGO: Tint = Tint("#a9c1ff", "#7597f7", "#2f49c9", "#162677");
const GREEN: Tint = Tint("#5fe3b2", "#25bd8c", "#0b7547", "#053f25");
const ROSE: Tint = Tint("#ffc0d2", "#ff93b3", "#df2440", "#7a081b");
const GOLD: Tint = Tint("#ffe35c", "#ffc51c", "#e57300", "#593600");
const VIOLET: Tint = Tint("#e0a2fa", "#bd6dec", "#701aab", "#3c0660");
const SLATE: Tint = Tint("#d8e0ea", "#a6b3c5", "#5c6b83", "#29364a");

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Sign {
    None,
    Lines,
    Table,
    Chart,
    Picture,
    Play,
    Note,
    Code,
    Zip,
    Gear,
    Terminal,
    Window,
    Letter,
    Database,
    Key,
    Lock,
    Arrow,
    Link,
    Disc,
}

impl Sign {
    /// `S` stands for a line, and `F` for a filled shape. Around the point 24, 29.
    const fn shape(self) -> &'static str {
        match self {
            Self::None => "",
            Self::Lines => r#"<path S d="M15 22h12M15 28.5h18M15 35h18"/>"#,
            Self::Table => {
                r#"<rect S x="14.5" y="21" width="19" height="16" rx="2"/><path S d="M14.5 28.5h19M22.5 21v16"/>"#
            }
            Self::Chart => {
                r#"<path F d="M22.2 21.6a8.2 8.2 0 1 0 8.2 8.2h-8.2z"/><path F d="M25.6 18.4a8 8 0 0 1 8 8h-8z"/>"#
            }
            Self::Picture => {
                r#"<circle F cx="30" cy="22" r="2.7"/><path F d="M12.8 37.5l7.6-11 5.2 6.4 2.9-3.4 6.7 8z"/>"#
            }
            Self::Play => {
                r#"<path F d="M18.5 20.6v16.8a1.3 1.3 0 0 0 2 1.1l13.2-8.4a1.3 1.3 0 0 0 0-2.2l-13.2-8.4a1.3 1.3 0 0 0-2 1.1z"/>"#
            }
            Self::Note => {
                r#"<path S d="M21 35V21.6l10.6-2.6v13"/><circle F cx="18.4" cy="35" r="3.3"/><circle F cx="29" cy="32" r="3.3"/>"#
            }
            Self::Code => r#"<path S d="M19.5 22.5L13 29l6.5 6.5M28.5 22.5L35 29l-6.5 6.5"/>"#,
            Self::Zip => {
                r#"<path S stroke-linecap="butt" stroke-width="5" stroke-dasharray="2.6 2.6" d="M24 5.6v17"/><path F fill-rule="evenodd" d="M22.6 23.6h2.8a2 2 0 0 1 2 1.7l1 8.300a4 4 0 0 1-4 4.400h-.8a4 4 0 0 1-4-4.400l1-8.300a2 2 0 0 1 2-1.700zM24 30.400a1.900 1.900 0 1 0 0 3.800 1.900 1.900 0 0 0 0-3.800z"/>"#
            }
            Self::Gear => {
                r#"<circle S cx="24" cy="29" r="5.200" stroke-width="3.600"/><circle S cx="24" cy="29" r="8.400" stroke-linecap="butt" stroke-width="3.200" stroke-dasharray="3.300 3.297"/>"#
            }
            Self::Terminal => r#"<path S d="M14.5 22.5L21 29l-6.500 6.500M25 36h9"/>"#,
            Self::Window => {
                r#"<rect S x="13.500" y="20.500" width="21" height="17" rx="2.500"/><path S d="M13.500 26.500h21"/>"#
            }
            Self::Letter => r#"<path S d="M16 37.500l8-18 8 18M19 31.500h10"/>"#,
            Self::Database => {
                r#"<ellipse F cx="24" cy="21.500" rx="9" ry="3.600"/><path S d="M16.300 22v13.500c0 1.800 3.400 3 7.700 3s7.700-1.200 7.700-3V22M16.300 29c0 1.800 3.400 3 7.700 3s7.700-1.200 7.700-3"/>"#
            }
            Self::Key => {
                r#"<circle S cx="18.500" cy="29" r="4.500"/><path S d="M23 29h12v4.500M29.500 29v3.500"/>"#
            }
            Self::Lock => {
                r#"<rect F x="15.500" y="27" width="17" height="11.500" rx="2.500"/><path S d="M19.300 27v-3a4.700 4.700 0 0 1 9.400 0v3"/>"#
            }
            Self::Arrow => {
                r#"<path S d="M24 18.500v13M17.800 26l6.200 6.200 6.200-6.200M15.500 38h17"/>"#
            }
            Self::Link => r#"<path S d="M16.500 36.500L30 23M19.500 21.500h12v12"/>"#,
            Self::Disc => {
                r#"<circle S cx="24" cy="29" r="8.500"/><circle F cx="24" cy="29" r="2.800"/>"#
            }
        }
    }

    fn draw(self, ink: &str) -> String {
        let line = format!(
            r#"fill="none" stroke="{ink}" stroke-width="3" stroke-linecap="round" stroke-linejoin="round""#
        );
        let shape = self.shape();
        // An attribute may stand only once, so special lines replace the usual ones.
        let mut drawn = String::new();
        for part in shape.split_inclusive('>') {
            let mut line = line.clone();
            for name in ["stroke-width", "stroke-linecap"] {
                if part.contains(name)
                    && let Some(at) = line.find(name)
                {
                    let end = line[at..].match_indices('"').nth(1);
                    line.replace_range(at..at + end.map_or(0, |(end, _)| end + 1), "");
                }
            }
            drawn += &part
                .replace(" S ", &format!(" {line} "))
                .replace(" F ", &format!(r#" fill="{ink}" "#));
        }
        drawn
    }
}

/// The endings that have a page of their own.
#[rustfmt::skip]
const TYPES: &[(&Tint, Sign, &[&str])] = &[
    (&ROSE, Sign::Lines, &["pdf", "xps", "oxps"]),
    (&INDIGO, Sign::Lines, &["doc", "docm", "docx", "dotx", "odt", "rtf"]),
    (&GREEN, Sign::Table, &["csv", "ods", "tsv", "xls", "xlsb", "xlsm", "xlsx", "xltx"]),
    (&ROSE, Sign::Chart, &["odp", "pps", "ppsx", "ppt", "pptm", "pptx"]),
    (&VIOLET, Sign::Lines, &["epub", "log", "md", "mobi", "nfo", "tex", "txt"]),
    (&SKY, Sign::Lines, &["eml", "ics", "msg", "one", "pub", "vcf", "vsdx"]),
    (&SKY, Sign::Picture, &[
        "ai", "avif", "bmp", "cr2", "dng", "eps", "fig", "gif", "heic", "heif", "ico", "jfif",
        "jpeg", "jpg", "nef", "png", "psd", "raw", "svg", "tga", "tif", "tiff", "webp", "xcf",
    ]),
    (&ROSE, Sign::Play, &[
        "3gp", "avi", "flv", "m2ts", "m4v", "mkv", "mov", "mp4", "mpeg", "mpg", "srt", "webm",
        "wmv",
    ]),
    (&GOLD, Sign::Note, &[
        "aac", "aiff", "flac", "m4a", "mid", "midi", "mp3", "oga", "ogg", "opus", "wav", "wma",
    ]),
    (&GOLD, Sign::Zip, &[
        "7z", "br", "bz2", "cab", "gz", "jar", "lz", "lzma", "rar", "tar", "tgz", "xz", "zip",
        "zst",
    ]),
    (&INDIGO, Sign::Code, &[
        "asm", "c", "cc", "cpp", "cs", "cxx", "dart", "diff", "go", "h", "hpp", "js", "json",
        "jsx", "kt", "lua", "m", "patch", "php", "pl", "py", "r", "rb", "rs", "swift", "ts",
        "tsx", "vb", "zig",
    ]),
    (&GREEN, Sign::Code, &[
        "css", "htm", "html", "ipynb", "java", "less", "scss", "vue", "xaml", "xml", "xsl",
    ]),
    (&GREEN, Sign::Gear, &[
        "cfg", "conf", "config", "env", "inf", "ini", "reg", "toml", "yaml", "yml",
    ]),
    (&SLATE, Sign::Terminal, &["bash", "bat", "cmd", "com", "ps1", "psm1", "sh", "vbs"]),
    (&SKY, Sign::Window, &["apk", "appx", "exe", "msi", "msix", "scr"]),
    (&SLATE, Sign::Gear, &["bin", "dat", "dll", "drv", "lib", "ocx", "pdb", "sys"]),
    (&VIOLET, Sign::Letter, &["otf", "ttc", "ttf", "woff", "woff2"]),
    (&GREEN, Sign::Database, &["accdb", "bak", "db", "mdb", "mdf", "sql", "sqlite"]),
    (&GOLD, Sign::Key, &["asc", "cer", "crt", "gpg", "key", "p12", "pem", "pfx", "ppk"]),
    (&SLATE, Sign::Lock, &["age", "kdbx"]),
    (&VIOLET, Sign::Lock, &["apilagelock", old_name::LOCKED]),
    (&SKY, Sign::Arrow, &["crdownload", "download", "part", "partial", "torrent"]),
    (&SKY, Sign::Link, &["lnk", "url", "webloc"]),
    (&SLATE, Sign::Disc, &["dmg", "img", "iso", "vdi", "vhd", "vhdx", "vmdk"]),
];

fn page(tint: &Tint, sign: Sign, letters: Option<&str>) -> String {
    let Tint(top, bottom, fold, ink) = tint;
    let mut drawing = format!(
        r##"<defs><linearGradient id="p" x1="0" y1="0" x2="0" y2="1"><stop offset="0" stop-color="{top}"/><stop offset="1" stop-color="{bottom}"/></linearGradient></defs><path fill="url(#p)" d="M11.5 3H28l12 12v26.500a3.500 3.500 0 0 1-3.500 3.500h-25A3.500 3.500 0 0 1 8 41.500v-35A3.500 3.500 0 0 1 11.500 3z"/><path fill="#fff" fill-opacity=".35" d="M11.500 3H28v1H11.500A2.500 2.500 0 0 0 9 6.500v35H8v-35A3.500 3.500 0 0 1 11.500 3z"/><path fill="{fold}" d="M28 3l12 12h-9.500a2.500 2.500 0 0 1-2.500-2.500z"/>"##
    );
    match letters {
        Some(letters) => {
            let size = match letters.len() {
                ..=3 => 11.4,
                4 => 9.8,
                5 => 8.2,
                count => 46. / count as f32,
            };
            // The letters stand in the middle of what is below the corner.
            let y = 30. + size * 0.36;
            let _ = write!(
                drawing,
                r#"<text x="24" y="{y}" text-anchor="middle" font-family="Segoe UI" font-weight="700" font-size="{size}" fill="{ink}">{letters}</text>"#
            );
        }
        None => drawing += &sign.draw(ink),
    }
    drawing
}

/// The back with its tab, the front from top to bottom.
fn folder(back: &str, top: &str, bottom: &str, sign: Sign, ink: &str) -> String {
    let sign = sign.draw(ink);
    format!(
        r##"<defs><linearGradient id="f" x1="0" y1="0" x2="0.300" y2="1"><stop offset="0" stop-color="{top}"/><stop offset="1" stop-color="{bottom}"/></linearGradient></defs><path fill="{back}" d="M2 10.500A3.500 3.500 0 0 1 5.500 7h10.600a3.500 3.500 0 0 1 2.500 1L22 11.500h20.500A3.500 3.500 0 0 1 46 15v20H2z"/><path fill="url(#f)" d="M2 19.500A3.500 3.500 0 0 1 5.500 16h11.600a3.500 3.500 0 0 0 2.300-.900l1-.900a3.500 3.500 0 0 1 2.300-.900h19.800A3.500 3.500 0 0 1 46 16.800v21.700a3.500 3.500 0 0 1-3.500 3.500h-37A3.500 3.500 0 0 1 2 38.500z"/><path fill="none" stroke="#fff" stroke-opacity=".45" d="M2.500 19.500a3 3 0 0 1 3-3h11.600a4 4 0 0 0 2.600-1l1-.900a3 3 0 0 1 2-.800h19.800a3 3 0 0 1 3 3"/><g transform="translate(3.400 5.800) scale(.86 .8)">{sign}</g>"##
    )
}

fn place(name: &str) -> Option<String> {
    let blue = r##"<defs><linearGradient id="b" x1="0" y1="0" x2="1" y2="1"><stop offset="0" stop-color="#5cc9ff"/><stop offset="1" stop-color="#1668d6"/></linearGradient><linearGradient id="g" x1="0" y1="0" x2="0" y2="1"><stop offset="0" stop-color="#e6ebf2"/><stop offset="1" stop-color="#98a5b8"/></linearGradient></defs>"##;
    let disk = r##"<path fill="#6f7e95" d="M4 28h40v7.500a4.500 4.500 0 0 1-4.500 4.500h-31A4.500 4.500 0 0 1 4 35.500z"/><path fill="url(#g)" d="M11.500 11h25a4 4 0 0 1 3.800 2.700L44 27a3.500 3.500 0 0 1-3.500 4.500h-33A3.500 3.500 0 0 1 4 27l3.700-13.300A4 4 0 0 1 11.500 11z"/><circle cx="37" cy="35.700" r="2" fill="#4be38f"/>"##;
    let drawing = match name {
        "folder" => folder("#d99300", "#ffdf74", "#ffbf2b", Sign::None, "#fff"),
        "desktop" => folder("#1059b8", "#62ccff", "#1d7fe6", Sign::Window, "#fff"),
        "downloads" => folder("#08704f", "#3fd8a4", "#0f9a78", Sign::Arrow, "#fff"),
        "documents" => folder("#4a5a75", "#a9bad2", "#6d82a3", Sign::Lines, "#fff"),
        "pictures" => folder("#0b6f93", "#5fe0f5", "#189cc9", Sign::Picture, "#fff"),
        "music" => folder("#b04a16", "#ffa45e", "#e2527e", Sign::Note, "#fff"),
        "videos" => folder("#5a1c9c", "#c88bfb", "#8443da", Sign::Play, "#fff"),
        "home" => format!(
            r##"{blue}<path fill="url(#g)" d="M9 21h30v18.500a3.500 3.500 0 0 1-3.500 3.500h-23A3.500 3.500 0 0 1 9 39.500z"/><path fill="#1668d6" d="M19.500 30a2 2 0 0 1 2-2h5a2 2 0 0 1 2 2v13h-9z"/><path fill="none" stroke="url(#b)" stroke-width="6" stroke-linecap="round" stroke-linejoin="round" d="M6 24.500L24 8l18 16.500"/>"##
        ),
        "recycle-bin" => format!(
            r##"{blue}<path fill="url(#g)" d="M8 13h32l-3.600 28.500a4 4 0 0 1-4 3.500H15.600a4 4 0 0 1-4-3.500z"/><path fill="#5c6b83" d="M8 8.500h10.500a2 2 0 0 1 2-2.500h7a2 2 0 0 1 2 2.500H40a2.500 2.500 0 0 1 2.500 2.500v3h-37v-3A2.500 2.500 0 0 1 8 8.500z"/><path fill="none" stroke="url(#b)" stroke-width="3.600" stroke-linecap="round" stroke-linejoin="round" d="M17 31a7.500 7.500 0 0 1 13-6.500M31 19.500v5.500h-5.500M31 30a7.500 7.500 0 0 1-13 6.500M17 41.500V36h5.500"/>"##
        ),
        "star" => r##"<defs><linearGradient id="s" x1="0" y1="0" x2="0" y2="1"><stop offset="0" stop-color="#ffe35c"/><stop offset="1" stop-color="#ff9f1a"/></linearGradient></defs><path fill="url(#s)" stroke="url(#s)" stroke-width="3" stroke-linejoin="round" d="M24 5.500l5.700 11.600 12.800 1.900-9.300 9 2.200 12.800L24 34.800l-11.400 6L14.800 28l-9.300-9 12.800-1.900z"/>"##.to_owned(),
        "clock" => format!(
            r##"{blue}<circle cx="24" cy="24" r="20" fill="url(#b)"/><path fill="none" stroke="#fff" stroke-width="4" stroke-linecap="round" stroke-linejoin="round" d="M24 12v12.500l8 5"/>"##
        ),
        "drive" => format!("{blue}{disk}"),
        "network-drive" => format!(
            r##"{blue}<g transform="translate(0 -5)">{disk}</g><path fill="none" stroke="#1668d6" stroke-width="4" stroke-linecap="round" d="M5 43h38"/><circle cx="24" cy="42" r="5.500" fill="url(#b)"/>"##
        ),
        "shared-folder" => format!(
            r##"<g transform="translate(4.800 -3.600) scale(.8)">{}</g><path fill="none" stroke="#1668d6" stroke-width="4" stroke-linecap="round" d="M5 42h38M24 34v6"/><circle cx="24" cy="42" r="5.500" fill="#2f8fe8"/>"##,
            folder("#d99300", "#ffdf74", "#ffbf2b", Sign::None, "#fff")
        ),
        "server" => format!(
            r##"{blue}<rect x="9" y="3" width="30" height="14" rx="3" fill="url(#g)"/><rect x="9" y="19" width="30" height="14" rx="3" fill="url(#g)"/><path stroke="#5c6b83" stroke-width="2.600" stroke-linecap="round" d="M24 10h9M24 26h9"/><circle cx="16" cy="10" r="2.400" fill="#25bd8c"/><circle cx="16" cy="26" r="2.400" fill="#25bd8c"/><path fill="none" stroke="#1668d6" stroke-width="4" stroke-linecap="round" d="M5 42h38M24 34v6"/><circle cx="24" cy="42" r="5.500" fill="url(#b)"/>"##
        ),
        "phone-storage" => format!(
            r##"{blue}<g transform="translate(0 -3)">{disk}</g><rect x="28.500" y="19" width="17" height="28" rx="4" fill="#fff"/><rect x="30" y="20.500" width="14" height="25" rx="3" fill="#33415a"/><rect x="32" y="24" width="10" height="16" rx="1" fill="url(#b)"/>"##
        ),
        "removable-drive" => format!(
            r##"{blue}<path fill="url(#g)" d="M16 4h16a2 2 0 0 1 2 2v12H14V6a2 2 0 0 1 2-2z"/><path fill="#5c6b83" d="M18.500 9h4v4h-4zM25.500 9h4v4h-4z"/><rect x="10" y="16" width="28" height="29" rx="4.500" fill="url(#b)"/><circle cx="24" cy="36.500" r="2.600" fill="#fff"/>"##
        ),
        "optical-drive" => format!(
            r##"{blue}<circle cx="24" cy="24" r="20" fill="url(#g)"/><path fill="#5cc9ff" fill-opacity=".8" d="M24 24L9.900 9.900A20 20 0 0 1 24 4z"/><path fill="#c88bfb" fill-opacity=".8" d="M24 24l14.100 14.100A20 20 0 0 1 24 44z"/><circle cx="24" cy="24" r="6.500" fill="#fff"/><circle cx="24" cy="24" r="2.800" fill="#5c6b83"/>"##
        ),
        "cloud" => format!(
            r##"{blue}<path fill="url(#b)" d="M13 39a10 10 0 0 1-1.600-19.900A14 14 0 0 1 38 21.300 9 9 0 0 1 37 39z"/><path fill="#fff" fill-opacity=".28" d="M11.400 19.100A14 14 0 0 1 38 21.300c-8-1.300-14 2.700-17 9.200-1.500-6-5-10-9.600-11.400z"/>"##
        ),
        "linux" => format!(
            r##"<rect x="3" y="7" width="42" height="34" rx="5" fill="#33415a"/><path fill="#5c6b83" d="M8 7h32a5 5 0 0 1 5 5v3H3v-3a5 5 0 0 1 5-5z"/>{}"##,
            Sign::Terminal.draw("#4be38f")
        ),
        "phone" => format!(
            r##"{blue}<rect x="11" y="3" width="26" height="42" rx="5" fill="#33415a"/><rect x="14" y="8" width="20" height="30" rx="1.500" fill="url(#b)"/><path stroke="#fff" stroke-width="2" stroke-linecap="round" d="M21.500 41.600h5"/>"##
        ),
        _ => return None,
    };
    Some(drawing)
}

fn page_of(ending: &str) -> Option<(&'static str, &'static Tint, Sign)> {
    TYPES.iter().find_map(|(tint, sign, endings)| {
        let ending = endings.iter().find(|known| **known == ending)?;
        Some((*ending, *tint, *sign))
    })
}

/// The picture behind a path such as "symbols/folder-20", for the asset source.
pub fn load(path: &str) -> Option<String> {
    let (name, size) = path.strip_prefix(FOLDER_NAME)?.rsplit_once('-')?;
    let size: u32 = size.parse().ok()?;
    let drawing = match name.strip_prefix("file.") {
        Some("") => page(&SLATE, Sign::None, None),
        Some(ending) => {
            let (ending, tint, sign) = page_of(ending)?;
            let letters = ending.to_uppercase();
            // Longer ones would be too small to read.
            let readable = size >= LETTERS && letters.len() <= 6;
            page(tint, sign, readable.then_some(&letters))
        }
        None => place(name)?,
    };
    Some(format!(
        r#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 48 48" width="{size}" height="{size}">{drawing}</svg>"#
    ))
}

/// GPUI keeps every size that was ever drawn, so there are only some.
fn drawn_size(size: f32) -> u32 {
    let size = size.ceil().max(1.) as u32;
    match size {
        ..=48 => size.next_multiple_of(4),
        49..=128 => size.next_multiple_of(32),
        _ => 256,
    }
}

fn path(name: &str, size: f32) -> SharedString {
    format!("{FOLDER_NAME}{name}-{}", drawn_size(size)).into()
}

/// One of the pictures of `place`, or what `name_of` returns.
pub fn symbol(name: &str, size: f32) -> Img {
    img(ImageSource::Resource(Resource::Embedded(path(name, size))))
        .flex_none()
        .size(px(size))
}

/// How much is free below the drawing of a folder or a page, as a part of its size.
pub fn edge_below(entry: &Entry) -> f32 {
    if entry.is_dir() { 6. / 48. } else { 3. / 48. }
}

pub fn name_of(entry: &Entry) -> String {
    match entry.is_dir() {
        true => "folder".to_owned(),
        false => name_of_file(Path::new(&entry.name)),
    }
}

pub fn name_of_file(file: &Path) -> String {
    // Files such as ".env" have only an ending in the eyes of the user.
    let ending = match file.extension() {
        Some(ending) => ending.to_string_lossy().to_lowercase(),
        None => {
            let name = file.file_name().unwrap_or_default().to_string_lossy();
            let ending = name.strip_prefix('.').unwrap_or_default();
            ending.to_lowercase()
        }
    };
    format!("file.{}", page_of(&ending).map_or("", |(known, ..)| known))
}

pub const fn of_known(kind: Known) -> &'static str {
    match kind {
        Known::Desktop => "desktop",
        Known::Downloads => "downloads",
        Known::Documents => "documents",
        Known::Pictures => "pictures",
        Known::Music => "music",
        Known::Videos => "videos",
    }
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;

    use gpui::{RenderImage, SvgRenderer};

    use super::*;

    const PLACES: [&str; 21] = [
        "folder",
        "desktop",
        "downloads",
        "documents",
        "pictures",
        "music",
        "videos",
        "home",
        "recycle-bin",
        "star",
        "clock",
        "drive",
        "network-drive",
        "shared-folder",
        "server",
        "removable-drive",
        "optical-drive",
        "cloud",
        "linux",
        "phone",
        "phone-storage",
    ];

    fn names() -> Vec<String> {
        let endings = TYPES.iter().flat_map(|(_, _, endings)| *endings);
        let files = endings.map(|ending| format!("file.{ending}"));
        let places = PLACES.iter().map(|name| (*name).to_owned());
        places.chain(["file.".to_owned()]).chain(files).collect()
    }

    fn render(renderer: &SvgRenderer, name: &str, size: f32) -> Arc<RenderImage> {
        let picture = load(&path(name, size)).unwrap_or_else(|| panic!("{name}"));
        let drawn = renderer.render_single_frame(picture.as_bytes(), 1.);
        drawn.unwrap_or_else(|error| panic!("{name}: {error}"))
    }

    #[test]
    fn every_picture_can_be_drawn_small_and_large() {
        let renderer = SvgRenderer::new(Arc::new(()));
        for name in names() {
            for size in [20., 96.] {
                let image = render(&renderer, &name, size);
                let points = image.as_bytes(0).unwrap().chunks(4);
                let (all, seen) = (points.len(), points.filter(|point| point[3] > 200).count());
                assert!(seen * 4 > all && seen < all, "{name} {size}: {seen}/{all}");
            }
        }
        assert!(load("symbols/file.nothing-20").is_none());
        assert!(load("icons/window-close.svg").is_none());
    }

    #[test]
    fn every_ending_has_one_page() {
        let names = names();
        let unique: std::collections::HashSet<_> = names.iter().collect();
        assert_eq!(unique.len(), names.len());
    }

    #[test]
    fn letters_can_be_read_on_every_page() {
        let light = |color: &str| {
            let part = |at| f64::from(u8::from_str_radix(&color[at..at + 2], 16).unwrap()) / 255.;
            let [r, g, b] = [part(1), part(3), part(5)].map(|c| match c <= 0.040_45 {
                true => c / 12.92,
                false => ((c + 0.055) / 1.055).powf(2.4),
            });
            0.2126 * r + 0.7152 * g + 0.0722 * b + 0.05
        };
        for Tint(top, bottom, _, ink) in [&SKY, &INDIGO, &GREEN, &ROSE, &GOLD, &VIOLET, &SLATE] {
            for page in [top, bottom] {
                assert!(light(page) / light(ink) >= 4.5, "{ink} on {page}");
            }
        }
    }

    #[test]
    fn files_find_their_page() {
        let of = |name: &str, attributes| {
            name_of(&Entry {
                name: name.into(),
                attributes,
                reparse_tag: 0,
                size: 1,
                modified: 0,
                created: 0,
            })
        };
        assert_eq!(of("a.PDF", 0), "file.pdf");
        assert_eq!(of(".env", 0), "file.env");
        assert_eq!(of("env", 0), "file.");
        assert_eq!(of("a.unknown", 0), "file.");
        assert_eq!(of("a.pdf", 0x10), "folder");
    }

    /// Writes all pictures into one file, to look at them:
    /// `APILAGE_SHEET=sheet.png cargo test -p apilage-app sheet -- --ignored`
    #[test]
    #[ignore = "makes a picture for people"]
    fn sheet() {
        let Some(file) = std::env::var_os("APILAGE_SHEET") else {
            return;
        };
        let renderer = SvgRenderer::new(Arc::new(()));
        let names = names();
        let (columns, cell) = (16, 100);
        let rows = names.len().div_ceil(columns) as u32;
        let gray = image::Rgba([24, 24, 24, 255]);
        let mut sheet = image::RgbaImage::from_pixel(columns as u32 * cell, rows * cell, gray);
        for (at, name) in names.iter().enumerate() {
            let (x, y) = ((at % columns) as u32 * cell, (at / columns) as u32 * cell);
            for (size, left, top) in [(64., 4, 18), (20., 74, 62)] {
                let image = render(&renderer, name, size);
                let sides = image.size(0);
                let (width, height) = (sides.width.0 as u32, sides.height.0 as u32);
                let mut bytes = image.as_bytes(0).unwrap().to_vec();
                bytes.chunks_mut(4).for_each(|point| point.swap(0, 2));
                let picture = image::RgbaImage::from_raw(width, height, bytes).unwrap();
                let filter = image::imageops::FilterType::Triangle;
                let small = image::imageops::resize(&picture, size as u32, size as u32, filter);
                let (x, y) = (i64::from(x + left), i64::from(y + top));
                image::imageops::overlay(&mut sheet, &small, x, y);
            }
        }
        sheet.save(file).unwrap();
    }
}
