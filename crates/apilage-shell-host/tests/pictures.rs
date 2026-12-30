// Copyright (c) 2026 Buddhimal Chamod Madagedara. MIT License.

//! Pictures that Windows itself makes. It keeps them in a store of the user, so this runs
//! only in CI.

use std::path::Path;
use std::time::Duration;

use apilage_shell_host::wire::Picture;
use apilage_shell_host::{Request, Response, ShellClient};

fn picture(path: &Path) -> Picture {
    assert!(std::env::var_os("GITHUB_ACTIONS").is_some());
    let exe = env!("CARGO_BIN_EXE_apilage-shell-host").into();
    let mut client = ShellClient::new(exe, Duration::from_secs(60));
    let mut picture = None;
    let result = client.call(&Request::Thumbnail(path.to_owned(), 256), |answer| {
        if let Response::Picture(found) = answer {
            picture = Some(found);
        }
    });
    assert_eq!(result, Ok(()), "{path:?}");
    picture.expect("a picture")
}

#[test]
#[ignore = "fills the picture store of Windows, so it runs only in CI"]
fn a_font_has_a_picture() {
    // The folder of the fonts itself shows families, not files.
    let folder = tempfile::tempdir().unwrap();
    let file = folder.path().join("sample.ttf");
    std::fs::copy(r"C:\Windows\Fonts\arial.ttf", &file).unwrap();
    let picture = picture(&file);
    assert!(picture.width >= 32 && picture.height >= 32);
    let first = &picture.bytes[..4];
    assert!(picture.bytes.chunks(4).any(|pixel| pixel != first));
}

/// Ten red pictures of 64 x 48 without compression, in the AVI format.
fn video() -> Vec<u8> {
    const FRAMES: u32 = 10;
    const FRAME: u32 = 64 * 48 * 3;
    fn part(name: &[u8; 4], content: &[u8]) -> Vec<u8> {
        let mut part = name.to_vec();
        part.extend((content.len() as u32).to_le_bytes());
        part.extend(content);
        part
    }
    fn list(name: &[u8; 4], content: Vec<Vec<u8>>) -> Vec<u8> {
        part(b"LIST", &[name.to_vec(), content.concat()].concat())
    }
    let numbers = |numbers: &[u32]| -> Vec<u8> {
        let bytes = numbers.iter().flat_map(|number| number.to_le_bytes());
        bytes.collect()
    };
    // Time of a frame, bytes per second, padding, has an index, frames, first, streams,
    // buffer, width, height.
    let main = numbers(&[
        100_000,
        FRAME * 10,
        0,
        0x10,
        FRAMES,
        0,
        1,
        FRAME,
        64,
        48,
        0,
        0,
        0,
        0,
    ]);
    let stream = [
        b"vidsDIB ".to_vec(),
        // Flags, priority, first, scale, rate, start, length, buffer, quality, sample size.
        numbers(&[0, 0, 0, 1, 10, 0, FRAMES, FRAME, u32::MAX, 0]),
        numbers(&[0, 64 | 48 << 16]),
    ]
    .concat();
    // One plane, 24 bits.
    let format = numbers(&[40, 64, 48, 1 | 24 << 16, 0, FRAME, 0, 0, 0, 0]);
    let red: Vec<u8> = [0, 0, 255].repeat(64 * 48);
    let frames = (0..FRAMES).map(|_| part(b"00db", &red)).collect();
    let places = (0..FRAMES).flat_map(|frame| {
        let mut entry = b"00db".to_vec();
        entry.extend(numbers(&[0x10, 4 + frame * (FRAME + 8), FRAME]));
        entry
    });
    let content = [
        b"AVI ".to_vec(),
        list(
            b"hdrl",
            vec![
                part(b"avih", &main),
                list(
                    b"strl",
                    vec![part(b"strh", &stream), part(b"strf", &format)],
                ),
            ],
        ),
        list(b"movi", frames),
        part(b"idx1", &places.collect::<Vec<u8>>()),
    ]
    .concat();
    part(b"RIFF", &content)
}

#[test]
#[ignore = "fills the picture store of Windows, so it runs only in CI"]
fn a_video_has_a_picture() {
    let folder = tempfile::tempdir().unwrap();
    let file = folder.path().join("red.avi");
    std::fs::write(&file, video()).unwrap();
    let picture = picture(&file);
    let middle = (picture.height / 2 * picture.width + picture.width / 2) as usize * 4;
    let [blue, green, red, _] = picture.bytes[middle..middle + 4] else {
        unreachable!();
    };
    assert!(red > 200 && green < 60 && blue < 60, "{red} {green} {blue}");
}
