// Copyright (c) 2026 Buddhimal Chamod Madagedara. MIT License.

//! Runs the real helper, without administrator rights, in temporary folders.

use std::fs;
use std::process::Command;

use apilage_ops::Kind;
use apilage_ops::admin::{Order, Result};

fn run(order: &Order) -> Result {
    let mut helper = Command::new(env!("CARGO_BIN_EXE_apilage-admin"));
    let code = helper.args(order.arguments()).status().unwrap().code();
    Result::from_code(code.unwrap() as u32)
}

#[test]
fn orders_are_carried_out() {
    let folder = tempfile::tempdir().unwrap();
    let path = |name: &str| folder.path().join(name);
    let order = |kind, source: &str, to: &str| Order::Files {
        kind,
        sources: vec![path(source)],
        destination: path(to),
    };
    fs::create_dir(path("to")).unwrap();
    fs::write(path("a b.txt"), "සිංහල").unwrap();
    assert_eq!(run(&order(Kind::Copy, "a b.txt", "to")), Result::Done);
    assert_eq!(fs::read_to_string(path("to/a b.txt")).unwrap(), "සිංහල");
    // Never replaces anything.
    fs::write(path("a b.txt"), "new").unwrap();
    assert_eq!(run(&order(Kind::Move, "a b.txt", "to")), Result::Skipped);
    assert_eq!(fs::read_to_string(path("to/a b.txt")).unwrap(), "සිංහල");
    assert!(path("a b.txt").exists());
    assert_eq!(
        run(&Order::Rename(path("a b.txt"), "c.txt".into())),
        Result::Done
    );
    assert_eq!(run(&order(Kind::Move, "c.txt", "to")), Result::Done);
    assert!(path("to/c.txt").exists() && !path("c.txt").exists());
    assert_eq!(
        run(&Order::NewFolder(path("to"), "new".into())),
        Result::Done
    );
    assert!(path("to/new").is_dir());
    assert_eq!(run(&order(Kind::DeletePermanently, "to", "")), Result::Done);
    assert!(!path("to").exists());
    assert_eq!(
        run(&order(Kind::DeletePermanently, "to", "")),
        Result::Failed
    );
    let nonsense = Command::new(env!("CARGO_BIN_EXE_apilage-admin"))
        .arg("x")
        .status();
    let code = nonsense.unwrap().code().unwrap() as u32;
    assert_eq!(Result::from_code(code), Result::NotUnderstood);
}
