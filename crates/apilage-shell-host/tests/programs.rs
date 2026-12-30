// Copyright (c) 2026 Buddhimal Chamod Madagedara. MIT License.

//! The icons of programs that open files. Only reads what Windows knows.

use std::time::Duration;

use apilage_shell_host::{HostError, Request, ShellClient};

#[test]
fn types_without_a_program_have_no_icon() {
    let exe = env!("CARGO_BIN_EXE_apilage-shell-host").into();
    let mut client = ShellClient::new(exe, Duration::from_secs(60));
    // The second one is a program itself, which nothing else opens.
    for ending in ["apilage-unknown-type", "exe", ""] {
        let request = Request::AppIcon(ending.to_owned(), 32);
        let result = client.call(&request, |_| panic!("an icon for {ending}"));
        // A refusal, and not a crash.
        assert!(matches!(result, Err(HostError::Shell(_))), "{result:?}");
    }
}
