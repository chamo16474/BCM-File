// Copyright (c) 2026 Buddhimal Chamod Madagedara. All rights reserved.

//! Ejects a virtual disk that is made here. Windows treats it like a drive on USB.

use std::path::Path;
use std::process::Command;
use std::time::{Duration, Instant};

use bcm_shell_host::{Request, ShellClient};

fn diskpart(folder: &Path, script: &str) -> String {
    let file = folder.join("script.txt");
    std::fs::write(&file, script).unwrap();
    let run = Command::new("diskpart").arg("/s").arg(&file).output();
    String::from_utf8_lossy(&run.unwrap().stdout).into_owned()
}

#[test]
#[ignore = "makes a virtual disk, which needs an administrator, so it runs only in CI"]
fn a_drive_is_ejected() {
    assert!(std::env::var_os("GITHUB_ACTIONS").is_some());
    let folder = tempfile::tempdir().unwrap();
    let disk = folder.path().join("disk.vhd");
    let (drive, disk) = (Path::new(r"V:\"), disk.display());
    assert!(!drive.exists());
    let output = diskpart(
        folder.path(),
        &format!(
            "create vdisk file=\"{disk}\" maximum=64\nattach vdisk\ncreate partition primary\n\
             format fs=ntfs quick\nassign letter=V\n"
        ),
    );
    assert!(drive.exists(), "{output}");
    let exe = env!("CARGO_BIN_EXE_bcm-shell-host").into();
    let mut client = ShellClient::new(exe, Duration::from_secs(30));
    client.call(&Request::Eject(drive.into()), |_| {}).unwrap();
    let started = Instant::now();
    while drive.exists() && started.elapsed() < Duration::from_secs(40) {
        std::thread::sleep(Duration::from_millis(200));
    }
    let gone = !drive.exists();
    diskpart(
        folder.path(),
        &format!("select vdisk file=\"{disk}\"\ndetach vdisk\n"),
    );
    assert!(gone, "the drive is still there");
}
