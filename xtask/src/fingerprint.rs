// Copyright (c) 2026 Buddhimal Chamod Madagedara. All rights reserved.

use bcm_core::provenance::{AUTHOR, AUTHOR_MARK};
use sha2::{Digest, Sha256};

/// The fingerprint is published, so a short phrase could be found by guessing.
const MIN_PHRASE_CHARS: usize = 16;

pub fn run() -> Result<(), String> {
    let read = |prompt| rpassword::prompt_password(prompt).map_err(|e| e.to_string());
    let phrase = read("Secret phrase (hidden): ")?;
    if phrase.chars().count() < MIN_PHRASE_CHARS {
        return Err(format!("Use at least {MIN_PHRASE_CHARS} characters."));
    }
    if read("Repeat the phrase: ")? != phrase {
        return Err("The phrases do not match.".to_owned());
    }
    println!("{}", compute(&phrase));
    Ok(())
}

fn compute(phrase: &str) -> String {
    let (year, month, day) = (
        AUTHOR_MARK / 10_000,
        AUTHOR_MARK / 100 % 100,
        AUTHOR_MARK % 100,
    );
    let input = format!("{AUTHOR}|{year:04}-{month:02}-{day:02}|{phrase}");
    Sha256::digest(input.as_bytes())
        .iter()
        .map(|byte| format!("{byte:02x}"))
        .collect()
}

#[cfg(test)]
mod tests {
    #[test]
    fn matches_an_independent_sha256() {
        // printf '%s' 'Buddhimal Chamod Madagedara|2000-11-02|test phrase' | sha256sum
        assert_eq!(
            super::compute("test phrase"),
            "a0446f3c4a42bf449e75ac451c79fd8c7dedbe38c79c4d9ec35246908d0354c0"
        );
    }
}
