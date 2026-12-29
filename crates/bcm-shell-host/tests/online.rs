// Copyright (c) 2026 Buddhimal Chamod Madagedara. All rights reserved.

//! Files that are only online are never read. The mark "offline" stands in for the cloud,
//! because only a driver can set the one that OneDrive uses.

use std::path::Path;
use std::process::Command;
use std::time::Duration;

use bcm_shell_host::{HostError, Request, Response, ShellClient};

fn client() -> ShellClient {
    let exe = env!("CARGO_BIN_EXE_bcm-shell-host").into();
    ShellClient::new(exe, Duration::from_secs(60))
}

fn mark(file: &Path, mark: &str) {
    let done = Command::new("attrib").arg(mark).arg(file).status().unwrap();
    assert!(done.success());
}

/// The answers, or the reason of a refusal.
fn ask(client: &mut ShellClient, request: &Request) -> Result<Vec<Response>, String> {
    let mut answers = Vec::new();
    match client.call(request, |answer| answers.push(answer)) {
        Ok(()) => Ok(answers),
        Err(HostError::Shell(reason)) => Err(reason),
        Err(error) => panic!("{error}"),
    }
}

#[test]
fn requests_that_would_read_the_file_are_refused() {
    let folder = tempfile::tempdir().unwrap();
    let file = folder.path().join("letter.txt");
    std::fs::write(&file, "text").unwrap();
    let mut client = client();
    let requests = [
        Request::Thumbnail(file.clone(), 256),
        Request::Icon(file.clone(), 64),
        Request::Facts(file.clone()),
        Request::Page(file.clone(), 0, 900),
    ];
    mark(&file, "+o");
    for request in &requests {
        let refused = ask(&mut client, request).unwrap_err();
        assert_eq!(refused, "the file is only online", "{request:?}");
    }
    mark(&file, "-o");
    assert!(!ask(&mut client, &requests[2]).unwrap().is_empty());
}

#[test]
fn only_stored_pictures_are_looked_up() {
    let folder = tempfile::tempdir().unwrap();
    // Windows has never seen it, and could make a picture of it.
    let file = folder.path().join("new.bmp");
    let mut bytes = b"BM".to_vec();
    for number in [58u32, 0, 54, 40, 1, 1, 1 | 24 << 16, 0, 4, 0, 0, 0, 0] {
        bytes.extend(number.to_le_bytes());
    }
    bytes.extend([0, 0, 255, 0]);
    std::fs::write(&file, bytes).unwrap();
    let mut client = client();
    let request = Request::StoredThumbnail(file.clone(), 256);
    for sign in ["-o", "+o"] {
        mark(&file, sign);
        let refused = ask(&mut client, &request).unwrap_err();
        assert_ne!(refused, "the file is only online");
    }
    // Asking did not make one either.
    assert!(ask(&mut client, &request).is_err());
}
