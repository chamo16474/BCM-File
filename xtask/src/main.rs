// Copyright (c) 2026 Buddhimal Chamod Madagedara. All rights reserved.

mod fingerprint;
mod opening;
mod package;
mod signature;
mod update_key;

use std::process::ExitCode;

const USAGE: &str = "Usage: cargo xtask <command>

  fingerprint                   Print the ownership fingerprint for a secret phrase
  measure-opening [options]     Compare how fast folders open with File Explorer.
                                --help shows the options
  package [--arm64 | --all]     Build the portable ZIP and the setup program, for this kind of
                                computer, for ARM64, or for x64 and ARM64 together
  update-key                    Make the key that signs updates
  verify-signature [--release]  Check the author signature; --release also checks
                                the built executables and the real fingerprint";

fn main() -> ExitCode {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let args: Vec<&str> = args.iter().map(String::as_str).collect();
    let result = match args[..] {
        ["fingerprint"] => fingerprint::run(),
        ["measure-opening", ..] => opening::run(&args[1..]),
        ["package"] => package::run(&[package::HERE]),
        ["package", "--arm64"] => package::run(&[package::ARM64]),
        ["package", "--all"] => package::run(&[package::X64, package::ARM64]),
        ["update-key"] => update_key::run(),
        ["verify-signature"] => signature::run(false),
        ["verify-signature", "--release"] => signature::run(true),
        _ => Err(USAGE.to_owned()),
    };
    match result {
        Ok(()) => ExitCode::SUCCESS,
        Err(message) => {
            eprintln!("{message}");
            ExitCode::FAILURE
        }
    }
}
