// Copyright (c) 2026 Buddhimal Chamod Madagedara. MIT License.

//! Makes the files that users download: a portable ZIP, and a setup program, which is
//! `apilage-setup.exe` with the same files as a ZIP at its end.

use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::fs::{self, File};
use std::io::{Cursor, Seek, Write};
use std::path::{Path, PathBuf};
use std::process::Command;

use serde_json::Value;
use sha2::{Digest, Sha256};
use zip::ZipWriter;
use zip::write::SimpleFileOptions;

const PROGRAMS: [&str; 4] = [
    "apilagefile",
    "apilage-shell-host",
    "apilage-admin",
    "apilage-setup",
];
const CRATES: [&str; 4] = [
    "apilage-app",
    "apilage-shell-host",
    "apilage-admin",
    "apilage-setup",
];
const LICENSES: &str = "Third-party licenses.txt";
const DATA: &str = "APILAGEFile data/About this folder.txt";
const ABOUT_DATA: &str = "This folder makes APILAGEFile portable: its settings, index and journals stay \
in here. Without this folder, they are kept in the profile of the Windows user.\r\n";

fn text(error: impl std::fmt::Display) -> String {
    error.to_string()
}

fn cargo(root: &Path, arguments: &[&str]) -> Result<Vec<u8>, String> {
    let cargo = std::env::var_os("CARGO").unwrap_or_else(|| "cargo".into());
    let mut command = Command::new(cargo);
    command.current_dir(root).args(arguments);
    let output = command
        .stderr(std::process::Stdio::inherit())
        .output()
        .map_err(text)?;
    match output.status.success() {
        true => Ok(output.stdout),
        false => Err(format!("cargo {} failed", arguments.join(" "))),
    }
}

/// A kind of computer that the programs are made for.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Target {
    pub triple: &'static str,
    /// In the names of the files. The updates in the app look for the same names.
    mark: &'static str,
}

pub const X64: Target = Target {
    triple: "x86_64-pc-windows-msvc",
    mark: "",
};
pub const ARM64: Target = Target {
    triple: "aarch64-pc-windows-msvc",
    mark: "-arm64",
};
pub const HERE: Target = match cfg!(target_arch = "aarch64") {
    true => ARM64,
    false => X64,
};

impl Target {
    /// Where cargo puts the finished programs, below the folder of the project.
    pub fn folder(self) -> String {
        match self == HERE {
            true => "target/release".to_owned(),
            false => format!("target/{}/release", self.triple),
        }
    }
}

pub fn run(targets: &[Target]) -> Result<(), String> {
    let root = Path::new(env!("CARGO_MANIFEST_DIR"))
        .parent()
        .ok_or("xtask has no parent folder")?;
    let folder = root.join("target/package");
    fs::create_dir_all(&folder).map_err(text)?;
    // One list for all files, because a release has only one.
    let mut sums = String::new();
    for target in targets {
        sums += &make(root, &folder, *target)?;
    }
    // Made again below, so that no old signature stays beside new files.
    let signature = folder.join("SHA256SUMS.sig");
    if signature.exists() {
        fs::remove_file(&signature).map_err(text)?;
    }
    if let Some(signed) = crate::update_key::sign(&sums)? {
        fs::write(&signature, signed).map_err(text)?;
        println!("SHA256SUMS.sig: signed for updates");
    }
    fs::write(folder.join("SHA256SUMS.txt"), sums).map_err(text)?;
    println!("Written to {}", folder.display());
    Ok(())
}

/// Builds and packs everything for one kind of computer. Gives the checksums.
fn make(root: &Path, folder: &Path, target: Target) -> Result<String, String> {
    let mut build = vec!["build", "--release", "--locked"];
    build.extend(CRATES.iter().flat_map(|name| ["-p", name]));
    if target != HERE {
        build.extend(["--target", target.triple]);
    }
    cargo(root, &build)?;
    let licenses = licenses(root, target)?;

    let programs = root.join(target.folder());
    let mut files: Vec<(String, Vec<u8>)> = Vec::new();
    for name in PROGRAMS {
        let name = format!("{name}.exe");
        sign(&programs.join(&name))?;
        let content = fs::read(programs.join(&name)).map_err(|e| format!("{name}: {e}"))?;
        files.push((name, content));
    }
    let license = fs::read(root.join("LICENSE")).map_err(text)?;
    files.push(("License.txt".to_owned(), license));
    files.push((LICENSES.to_owned(), licenses.into_bytes()));

    let version = env!("CARGO_PKG_VERSION");
    let mark = target.mark;
    let mut portable = files.clone();
    // Setup is only for the installed version.
    portable.retain(|(name, _)| name != "apilage-setup.exe");
    portable.push((DATA.to_owned(), ABOUT_DATA.into()));
    let portable = package(&portable)?;
    let zip = package(&files)?;
    let setup = [files.swap_remove(3).1, zip].concat();
    let made = [
        (
            format!("APILAGEFile-{version}{mark}-portable.zip"),
            portable,
        ),
        (format!("APILAGEFile-{version}{mark}-setup.exe"), setup),
    ];
    let mut sums = String::new();
    for (name, content) in made {
        let path = folder.join(&name);
        fs::write(&path, &content).map_err(text)?;
        if name.ends_with(".exe") {
            sign(&path)?;
        }
        let content = fs::read(path).map_err(text)?;
        let sum = Sha256::digest(&content);
        let sum: String = sum.iter().map(|byte| format!("{byte:02x}")).collect();
        println!("{name}: {:.1} MB", content.len() as f64 / 1e6);
        sums += &format!("{sum}  {name}\n");
    }
    Ok(sums)
}

/// Runs the program that `APILAGE_SIGN` names, if it is set, with the file as its argument. The
/// certificate and its password stay outside of this project.
fn sign(file: &Path) -> Result<(), String> {
    let Some(program) = std::env::var_os("APILAGE_SIGN").filter(|program| !program.is_empty())
    else {
        return Ok(());
    };
    let status = Command::new(program).arg(file).status().map_err(text)?;
    match status.success() {
        true => Ok(()),
        false => Err(format!("{} was not signed", file.display())),
    }
}

/// Files in the same order and without a date, so that the same input gives the same package.
fn package(files: &[(String, Vec<u8>)]) -> Result<Vec<u8>, String> {
    let mut writer = ZipWriter::new(Cursor::new(Vec::new()));
    for (name, content) in files {
        let options = SimpleFileOptions::default().last_modified_time(zip::DateTime::default());
        writer.start_file(name.as_str(), options).map_err(text)?;
        writer.write_all(content).map_err(text)?;
    }
    let mut done = writer.finish().map_err(text)?;
    done.rewind().map_err(text)?;
    Ok(done.into_inner())
}

/// The names of our crates, and what they use. Not what only builds or tests them.
fn shipped<'a>(metadata: &'a Value) -> BTreeSet<&'a str> {
    let list = |value: &'a Value| value.as_array().map(Vec::as_slice).unwrap_or_default();
    let nodes: HashMap<&str, &Value> = list(&metadata["resolve"]["nodes"])
        .iter()
        .filter_map(|node| Some((node["id"].as_str()?, node)))
        .collect();
    let ours = list(&metadata["packages"])
        .iter()
        .filter(|package| CRATES.iter().any(|name| package["name"] == *name));
    let mut open: Vec<&str> = ours.filter_map(|package| package["id"].as_str()).collect();
    let mut found = BTreeSet::new();
    while let Some(id) = open.pop() {
        if !found.insert(id) {
            continue;
        }
        let Some(node) = nodes.get(id) else { continue };
        for dependency in list(&node["deps"]) {
            let normal = list(&dependency["dep_kinds"])
                .iter()
                .any(|kind| kind["kind"].is_null());
            if normal {
                open.extend(dependency["pkg"].as_str());
            }
        }
    }
    found
}

fn is_license(name: &str) -> bool {
    let name = name.to_lowercase();
    [
        "license",
        "licence",
        "copying",
        "notice",
        "unlicense",
        "copyright",
    ]
    .iter()
    .any(|start| name.starts_with(start))
}

fn license_files(folder: &Path) -> Vec<PathBuf> {
    let entries = fs::read_dir(folder).into_iter().flatten().flatten();
    let mut files: Vec<PathBuf> = entries.map(|entry| entry.path()).collect();
    files.retain(|path| {
        path.file_name()
            .is_some_and(|n| is_license(&n.to_string_lossy()))
    });
    // Some have a folder with one file per license.
    let folders: Vec<PathBuf> = files.iter().filter(|path| path.is_dir()).cloned().collect();
    for folder in folders {
        let inside = fs::read_dir(folder).into_iter().flatten().flatten();
        files.extend(inside.map(|entry| entry.path()));
    }
    files.retain(|path| path.is_file());
    files.sort();
    files
}

/// Every license text once, with the crates that use it.
fn licenses(root: &Path, target: Target) -> Result<String, String> {
    let platform = format!("--filter-platform={}", target.triple);
    let arguments = [
        "metadata",
        "--format-version=1",
        "--locked",
        platform.as_str(),
    ];
    let metadata: Value = serde_json::from_slice(&cargo(root, &arguments)?).map_err(text)?;
    let shipped = shipped(&metadata);
    let mut texts: BTreeMap<String, Vec<String>> = BTreeMap::new();
    let mut without = Vec::new();
    let packages = metadata["packages"].as_array().ok_or("no packages")?;
    let mut count = 0;
    for package in packages {
        let word = |key: &str| package[key].as_str().unwrap_or_default();
        if !shipped.contains(word("id")) || package["source"].is_null() {
            continue;
        }
        count += 1;
        let title = format!("{} {} ({})", word("name"), word("version"), word("license"));
        let folder = Path::new(word("manifest_path")).parent();
        let files = folder.map(license_files).unwrap_or_default();
        if files.is_empty() {
            let authors = package["authors"].as_array().into_iter().flatten();
            let authors: Vec<&str> = authors.filter_map(Value::as_str).collect();
            without.push(format!(
                "{title}\n  {}\n  {}",
                authors.join(", "),
                word("repository")
            ));
        }
        for file in files {
            let bytes = fs::read(&file).map_err(text)?;
            let content = String::from_utf8_lossy(&bytes).replace('\r', "");
            let users = texts.entry(content.trim().to_owned()).or_default();
            if !users.contains(&title) {
                users.push(title.clone());
            }
        }
    }
    if count < 100 {
        return Err(format!(
            "only {count} crates were found, so something is wrong"
        ));
    }
    let mut out = format!(
        "APILAGEFile uses {count} open source crates. They belong to their authors.\n\
         These are their licenses. Thank you!\n"
    );
    for (content, users) in texts {
        out += &format!("\n{}\n{}\n\n{content}\n", "=".repeat(80), users.join("\n"));
    }
    if !without.is_empty() {
        out += &format!(
            "\n{}\nThese have no file with their license. The texts of MIT, Apache-2.0 and BSD are above.\n\n{}\n",
            "=".repeat(80),
            without.join("\n")
        );
    }
    println!(
        "Licenses of {count} crates, {} without a text",
        without.len()
    );
    let mut copy = File::create(root.join("target/third-party-licenses.txt")).map_err(text)?;
    copy.write_all(out.as_bytes()).map_err(text)?;
    Ok(out.replace('\n', "\r\n"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn each_kind_of_computer_has_its_own_folder_and_names() {
        assert_ne!(X64.mark, ARM64.mark);
        assert_eq!(HERE.folder(), "target/release");
        let other = if HERE == X64 { ARM64 } else { X64 };
        assert_eq!(other.folder(), format!("target/{}/release", other.triple));
        // Without this, the programs for this computer need a runtime that may be missing.
        let config = include_str!("../../.cargo/config.toml");
        for target in [X64, ARM64] {
            assert!(config.contains(&format!("[target.{}]", target.triple)));
        }
    }

    #[test]
    fn only_shipped_crates_are_listed() {
        let metadata = serde_json::json!({
            "packages": [
                {"id": "app", "name": "apilage-app"}, {"id": "used", "name": "used"},
                {"id": "test", "name": "test"}, {"id": "other", "name": "other"},
            ],
            "resolve": {"nodes": [
                {"id": "app", "deps": [
                    {"pkg": "used", "dep_kinds": [{"kind": null}]},
                    {"pkg": "test", "dep_kinds": [{"kind": "dev"}]},
                ]},
                {"id": "used", "deps": [{"pkg": "app", "dep_kinds": [{"kind": "build"}]}]},
            ]},
        });
        assert_eq!(shipped(&metadata), BTreeSet::from(["app", "used"]));
        assert!(is_license("LICENSE-MIT") && is_license("copying") && !is_license("lib.rs"));
    }
}
