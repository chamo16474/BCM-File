// Copyright (c) 2026 Buddhimal Chamod Madagedara. All rights reserved.

//! Translates the text form of a plugin: `cargo run -p bcm-plugin --example build -- a.wat a.wasm`

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let mut arguments = std::env::args_os().skip(1);
    let (Some(from), Some(to)) = (arguments.next(), arguments.next()) else {
        return Err("two files are needed: the text, and the plugin to write".into());
    };
    std::fs::write(to, wat::parse_file(from)?)?;
    Ok(())
}
