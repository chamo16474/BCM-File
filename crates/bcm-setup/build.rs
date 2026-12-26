// Copyright (c) 2026 Buddhimal Chamod Madagedara. All rights reserved.

#[path = "../../build-support/version_info.rs"]
mod version_info;

fn main() {
    version_info::embed("BCM Files setup");
    // The wizard needs the current controls of Windows. This also says that no administrator is
    // needed, because Windows would otherwise guess from the word "setup".
    println!("cargo::rustc-link-arg=/MANIFEST:EMBED");
    println!(
        "cargo::rustc-link-arg=/MANIFESTDEPENDENCY:type='win32' \
         name='Microsoft.Windows.Common-Controls' version='6.0.0.0' processorArchitecture='*' \
         publicKeyToken='6595b64144ccf1df' language='*'"
    );
}
