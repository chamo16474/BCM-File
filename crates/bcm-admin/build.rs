// Copyright (c) 2026 Buddhimal Chamod Madagedara. All rights reserved.

#[path = "../../build-support/version_info.rs"]
mod version_info;

fn main() {
    version_info::embed("BCM Files administrator helper");
}
