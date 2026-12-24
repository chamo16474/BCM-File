// Copyright (c) 2026 Buddhimal Chamod Madagedara. All rights reserved.

//! Reads the real context menu, but runs nothing from it.

use std::time::Duration;

use bcm_shell_host::{HostError, Request, Response, ShellClient};

#[test]
fn the_windows_menu_is_read_without_the_commands_we_have() {
    let folder = tempfile::tempdir().unwrap();
    let folder = std::fs::canonicalize(folder.path()).unwrap();
    let folder = std::path::PathBuf::from(folder.to_str().unwrap().trim_start_matches(r"\\?\"));
    let files = [folder.join("a.txt"), folder.join("b සිංහල.txt")];
    for file in &files {
        std::fs::write(file, "x").unwrap();
    }
    let exe = env!("CARGO_BIN_EXE_bcm-shell-host").into();
    let mut client = ShellClient::new(exe, Duration::from_secs(60));
    for paths in [vec![files[0].clone()], files.to_vec(), vec![folder.clone()]] {
        let mut items = Vec::new();
        let request = Request::Menu(paths);
        let result = client.call(&request, |answer| {
            if let Response::Item(item) = answer {
                items.push(item);
            }
        });
        assert_eq!(result, Ok(()));
        assert!(items.iter().any(|item| item.id.is_some()), "{items:?}");
        for own in ["Cut", "Copy", "Delete", "Rename", "Properties"] {
            assert!(
                !items.iter().any(|item| item.text == own),
                "{own}: {items:?}"
            );
        }
    }
    let missing = Request::Menu(vec![folder.join("missing")]);
    let result = client.call(&missing, |_| {});
    assert!(matches!(result, Err(HostError::Shell(_))));
}
