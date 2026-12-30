// Copyright (c) 2026 Buddhimal Chamod Madagedara. MIT License.

//! Shared by the build script of every executable through `#[path]`.

#[allow(dead_code)]
#[path = "../crates/apilage-core/src/provenance.rs"]
mod provenance;

pub fn embed(description: &str) {
    println!("cargo::rerun-if-changed=build.rs");
    if std::env::var("CARGO_CFG_WINDOWS").is_err() {
        return;
    }
    let copyright = format!("Copyright (c) 2026 {}. MIT License.", provenance::AUTHOR);
    // From the folder of every crate that has an executable.
    let icon = ["../../assets/icon.ico", "../assets/icon.ico"]
        .into_iter()
        .find(|path| std::path::Path::new(path).exists())
        .expect("assets/icon.ico is missing");
    println!("cargo::rerun-if-changed={icon}");
    winresource::WindowsResource::new()
        .set_icon(icon)
        .set("CompanyName", provenance::AUTHOR)
        .set("LegalCopyright", &copyright)
        .set("ProductName", "APILAGEFile")
        .set("FileDescription", description)
        .compile()
        .expect("could not embed the Windows version information");
}
