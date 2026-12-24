// Copyright (c) 2026 Buddhimal Chamod Madagedara. All rights reserved.

use std::process::ExitCode;

use bcm_core::provenance::AUTHOR;

fn main() -> ExitCode {
    if std::env::args_os()
        .nth(1)
        .is_some_and(|arg| arg == "--about")
    {
        println!("{}", about());
        return ExitCode::SUCCESS;
    }
    eprintln!("BCM Files has no window yet (Phase 0). Available option: --about");
    ExitCode::from(2)
}

fn about() -> String {
    format!(
        "BCM Files {}\nCopyright (c) 2026 {AUTHOR}. All rights reserved.",
        env!("CARGO_PKG_VERSION")
    )
}

#[cfg(test)]
mod tests {
    #[test]
    fn about_names_the_author_but_not_the_birthday() {
        let text = super::about();
        assert!(text.contains("Buddhimal Chamod Madagedara"));
        assert!(!text.contains("2000"));
    }
}
