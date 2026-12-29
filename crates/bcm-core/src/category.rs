// Copyright (c) 2026 Buddhimal Chamod Madagedara. All rights reserved.

//! Groups file types, for filters, icons and previews.

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Category {
    Folder,
    Image,
    Video,
    Audio,
    Document,
    Code,
    Archive,
    Program,
    Other,
}

const TYPES: &[(Category, &[&str])] = &[
    (
        Category::Image,
        &[
            "avif", "bmp", "cr2", "dng", "gif", "heic", "heif", "ico", "jfif", "jpeg", "jpg",
            "nef", "png", "psd", "raw", "svg", "tga", "tif", "tiff", "webp",
        ],
    ),
    (
        Category::Video,
        &[
            "3gp", "avi", "flv", "m2ts", "m4v", "mkv", "mov", "mp4", "mpeg", "mpg", "webm", "wmv",
        ],
    ),
    (
        Category::Audio,
        &[
            "aac", "aiff", "flac", "m4a", "mid", "midi", "mp3", "oga", "ogg", "opus", "wav", "wma",
        ],
    ),
    (
        Category::Document,
        &[
            "csv", "doc", "docx", "epub", "log", "md", "odp", "ods", "odt", "pdf", "ppt", "pptx",
            "rtf", "txt", "xls", "xlsx",
        ],
    ),
    (
        Category::Code,
        &[
            "asm", "bat", "c", "cc", "cmd", "conf", "cpp", "cs", "css", "cxx", "dart", "diff",
            "go", "h", "hpp", "htm", "html", "ini", "java", "js", "json", "jsx", "kt", "lua", "m",
            "patch", "php", "pl", "ps1", "py", "r", "rb", "rs", "scss", "sh", "sql", "svelte",
            "swift", "toml", "ts", "tsx", "vb", "vue", "xml", "yaml", "yml", "zig",
        ],
    ),
    (
        Category::Archive,
        &[
            "7z", "bz2", "cab", "gz", "iso", "lz", "lzma", "rar", "tar", "tgz", "xz", "zip", "zst",
        ],
    ),
    (
        Category::Program,
        &["appx", "com", "dll", "exe", "msi", "msix", "scr", "sys"],
    ),
];

impl Category {
    pub const FILTERS: &[(&str, Self)] = &[
        ("folder", Self::Folder),
        ("image", Self::Image),
        ("video", Self::Video),
        ("audio", Self::Audio),
        ("document", Self::Document),
        ("code", Self::Code),
        ("archive", Self::Archive),
        ("program", Self::Program),
    ];

    /// By the extension without its dot, in any case.
    pub fn of(extension: &str) -> Self {
        // Without a copy in lowercase, because a search asks this for every name.
        let is_same = |other: &&str| other.eq_ignore_ascii_case(extension);
        TYPES
            .iter()
            .find(|(_, extensions)| extensions.iter().any(is_same))
            .map_or(Self::Other, |(category, _)| *category)
    }

    pub fn from_name(name: &str) -> Option<Self> {
        let name = name.trim_end_matches('s');
        Self::FILTERS
            .iter()
            .find(|(filter, _)| *filter == name)
            .map(|(_, category)| *category)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn extensions_belong_to_one_category() {
        let all: Vec<_> = TYPES.iter().flat_map(|(_, types)| *types).collect();
        let unique: std::collections::HashSet<_> = all.iter().collect();
        assert_eq!(unique.len(), all.len());
        assert_eq!(Category::of("JPG"), Category::Image);
        assert_eq!(Category::of("unknown"), Category::Other);
        assert_eq!(Category::from_name("images"), Some(Category::Image));
        assert_eq!(Category::from_name("nothing"), None);
    }
}
