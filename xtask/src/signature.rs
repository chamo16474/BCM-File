// Copyright (c) 2026 Buddhimal Chamod Madagedara. MIT License.

use std::fs;
use std::path::{Path, PathBuf};

use apilage_core::provenance::{
    AUTHOR, AUTHOR_INITIALS, AUTHOR_MARK, DEVELOPER, FILE_COPYRIGHT, FINGERPRINT,
};

use crate::package::{ARM64, X64};

const COPYRIGHT: &str = "Copyright (c) 2026 Buddhimal Chamod Madagedara. MIT License.";
const SIGNATURE: &str = "APILAGEFile | Buddhimal Chamod Madagedara | 20001102";
const SOURCE_DIRS: [&str; 3] = ["crates", "xtask", "build-support"];

pub fn run(release: bool) -> Result<(), String> {
    let root = Path::new(env!("CARGO_MANIFEST_DIR"))
        .parent()
        .ok_or("xtask has no parent folder")?;
    let mut problems = Vec::new();

    if (AUTHOR, AUTHOR_INITIALS, AUTHOR_MARK) != ("Buddhimal Chamod Madagedara", "BCM", 20_001_102)
    {
        problems.push("provenance.rs: author constants were changed".to_owned());
    }
    for (file, text) in [
        ("crates/apilage-core/src/provenance.rs", SIGNATURE),
        ("Cargo.toml", "authors = [\"Buddhimal Chamod Madagedara\"]"),
        ("AUTHORS.md", AUTHOR),
        ("LICENSE", "MIT License"),
        ("LICENSE", "Copyright (c) 2026 Buddhimal Chamod Madagedara"),
        ("Cargo.toml", "license = \"MIT\""),
    ] {
        if !read(&root.join(file))?.contains(text) {
            problems.push(format!("{file}: missing \"{text}\""));
        }
    }

    let mut sources = Vec::new();
    for dir in SOURCE_DIRS.map(|dir| root.join(dir)) {
        if dir.exists() {
            find(&dir, "rs", &mut sources)?;
        }
    }
    if sources.is_empty() {
        problems.push("no source files were found".to_owned());
    }
    for path in &sources {
        if !has_copyright(&read(path)?) {
            problems.push(format!("{}: no copyright line", path.display()));
        }
    }

    if release {
        check_release(root, &mut problems)?;
    }
    if problems.is_empty() {
        println!("Signature verified in {} source files.", sources.len());
        Ok(())
    } else {
        Err(format!(
            "Signature check failed:\n  {}",
            problems.join("\n  ")
        ))
    }
}

fn check_release(root: &Path, problems: &mut Vec<String>) -> Result<(), String> {
    if !is_fingerprint(FINGERPRINT) {
        problems.push("FINGERPRINT is still the placeholder".to_owned());
    }
    let dir = root.join("target/release");
    let mut entries = list(&dir)?;
    // Only there if the programs for the other kind of computer were made as well.
    for target in [X64, ARM64] {
        let other = root.join(target.folder());
        if other != dir && other.is_dir() {
            entries.extend(list(&other)?);
        }
    }
    let mut found = 0;
    for path in entries {
        if path.extension().is_none_or(|ext| ext != "exe") {
            continue;
        }
        found += 1;
        let bytes = fs::read(&path).map_err(|e| format!("{}: {e}", path.display()))?;
        for (what, needle) in [
            ("signature", SIGNATURE.as_bytes().to_vec()),
            ("CompanyName", version_entry("CompanyName", DEVELOPER)),
            (
                "LegalCopyright",
                version_entry("LegalCopyright", FILE_COPYRIGHT),
            ),
        ] {
            if !contains(&bytes, &needle) {
                problems.push(format!("{}: {what} is missing", path.display()));
            }
        }
    }
    if found == 0 {
        problems.push(format!("no executables in {}", dir.display()));
    }
    Ok(())
}

fn list(dir: &Path) -> Result<Vec<PathBuf>, String> {
    let text = |error: std::io::Error| format!("{}: {error}", dir.display());
    let entries = fs::read_dir(dir).map_err(text)?;
    entries
        .map(|entry| entry.map(|entry| entry.path()).map_err(text))
        .collect()
}

fn read(path: &Path) -> Result<String, String> {
    fs::read_to_string(path).map_err(|e| format!("{}: {e}", path.display()))
}

fn find(dir: &Path, extension: &str, out: &mut Vec<PathBuf>) -> Result<(), String> {
    for entry in fs::read_dir(dir).map_err(|e| format!("{}: {e}", dir.display()))? {
        let entry = entry.map_err(|e| e.to_string())?;
        let path = entry.path();
        if entry.file_type().map_err(|e| e.to_string())?.is_dir() {
            find(&path, extension, out)?;
        } else if path.extension().is_some_and(|ext| ext == extension) {
            out.push(path);
        }
    }
    Ok(())
}

fn has_copyright(source: &str) -> bool {
    source
        .lines()
        .next()
        .and_then(|line| line.strip_prefix("// "))
        == Some(COPYRIGHT)
}

fn is_fingerprint(text: &str) -> bool {
    text.len() == 64 && text.bytes().all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f'))
}

/// A version resource string: UTF-16 key, terminator, padding to 4 bytes, UTF-16 value.
/// The key starts 6 bytes into a 4-byte aligned block.
fn version_entry(key: &str, value: &str) -> Vec<u8> {
    let mut units: Vec<u16> = key.encode_utf16().chain([0]).collect();
    if (3 + units.len()) % 2 != 0 {
        units.push(0);
    }
    units.extend(value.encode_utf16());
    units.into_iter().flat_map(u16::to_le_bytes).collect()
}

fn contains(haystack: &[u8], needle: &[u8]) -> bool {
    haystack
        .windows(needle.len())
        .any(|window| window == needle)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn copyright_must_be_the_first_line() {
        assert!(has_copyright(&format!("// {COPYRIGHT}\n\nfn main() {{}}")));
        assert!(!has_copyright(&format!("\n// {COPYRIGHT}")));
        assert!(!has_copyright("fn main() {}"));
    }

    #[test]
    fn placeholder_is_not_a_fingerprint() {
        assert!(!is_fingerprint("REPLACE_WITH_FINGERPRINT"));
        assert!(is_fingerprint(&"0a".repeat(32)));
    }
}
