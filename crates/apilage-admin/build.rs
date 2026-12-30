// Copyright (c) 2026 Buddhimal Chamod Madagedara. MIT License.

#[path = "../../build-support/version_info.rs"]
mod version_info;

fn main() {
    version_info::embed("APILAGEFile administrator helper");
}
