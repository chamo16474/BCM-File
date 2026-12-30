// Copyright (c) 2026 Buddhimal Chamod Madagedara. All rights reserved.

#[path = "../../build-support/version_info.rs"]
mod version_info;

fn main() {
    // GPUI brings the manifest. It asks for the current controls of Windows, which the wizard
    // needs, and says that no administrator is needed, which Windows would otherwise guess from
    // the word "setup".
    version_info::embed("BCM Files setup");
}
