// Copyright (c) 2026 Buddhimal Chamod Madagedara. MIT License.

//! Answers the questions of the OpenSSH program in the test on the build server, where the
//! app would show a dialog.

fn main() {
    let question = std::env::args().nth(1).unwrap_or_default();
    match question.contains("(yes/no") {
        true => println!("yes"),
        false => println!(
            "{}",
            std::env::var("APILAGE_TEST_PASSWORD").unwrap_or_default()
        ),
    }
}
