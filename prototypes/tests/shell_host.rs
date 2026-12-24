// Copyright (c) 2026 Buddhimal Chamod Madagedara. All rights reserved.

use std::path::PathBuf;
use std::time::{Duration, Instant};

use bcm_prototypes::shell_client::{HostError, ShellClient};
use bcm_prototypes::wire::Request;

fn client(timeout: Duration) -> ShellClient {
    ShellClient::new(
        PathBuf::from(env!("CARGO_BIN_EXE_proto-shell-host")),
        timeout,
    )
}

#[test]
fn lists_the_real_menu_and_survives_hangs_and_crashes() {
    let dir = tempfile::tempdir().unwrap();
    let file = dir.path().join("සිංහල தமிழ் 😀.txt");
    std::fs::write(&file, "test").unwrap();

    // Shell extensions can be slow on first load, so this deadline is generous.
    let mut host = client(Duration::from_secs(30));
    let items = host.query(&file).unwrap();
    assert!(
        items.iter().filter(|item| item.id.is_some()).count() > 3,
        "{items:?}"
    );
    let first = host.host_id().unwrap();

    assert_eq!(host.call(&Request::Crash), Err(HostError::Crashed));
    assert_eq!(host.host_id(), None);
    assert!(!host.query(&file).unwrap().is_empty());
    assert_ne!(host.host_id().unwrap(), first);

    let missing = host.query(&dir.path().join("missing.txt"));
    assert!(matches!(missing, Err(HostError::Shell(_))), "{missing:?}");
    assert!(
        host.host_id().is_some(),
        "a shell error must not restart the host"
    );
}

#[test]
fn a_hung_host_is_killed_at_the_deadline() {
    let mut host = client(Duration::from_millis(500));
    let start = Instant::now();
    assert_eq!(host.call(&Request::Hang), Err(HostError::TimedOut));
    assert!(start.elapsed() < Duration::from_secs(3));
    assert_eq!(host.host_id(), None);
}
