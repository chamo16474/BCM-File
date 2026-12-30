// Copyright (c) 2026 Buddhimal Chamod Madagedara. MIT License.

//! The key that signs the list of files of a release, so that the app accepts it as an update.

use apilage_core::provenance::UPDATE_KEY;
use apilage_core::signed;

/// Only the owner and the build server know what is in it.
const VARIABLE: &str = "APILAGE_UPDATE_KEY";

/// Prints both keys once. Nothing is saved.
pub fn run() -> Result<(), String> {
    let (private, public) = signed::new_key()?;
    println!(
        "PUBLIC key. Put it between the quotes of UPDATE_KEY in \
         crates/apilage-core/src/provenance.rs:\n\n{public}\n\n\
         SECRET key. Never put it into a file of this project. Keep it in a password manager, and \
         add it on GitHub under Settings > Secrets and variables > Actions, with the name \
         {VARIABLE}:\n\n{private}\n\n\
         Whoever has the secret key can send updates to all users."
    );
    Ok(())
}

/// `None` if there is no key.
pub fn sign(list: &str) -> Result<Option<String>, String> {
    match std::env::var(VARIABLE) {
        Ok(key) if !key.trim().is_empty() => sign_with(&key, UPDATE_KEY, list).map(Some),
        _ => Ok(None),
    }
}

fn sign_with(key: &str, public: &str, list: &str) -> Result<String, String> {
    let signature = signed::sign(key, list.as_bytes())?;
    // Otherwise every app would refuse the update.
    match signed::is_signed(public, list.as_bytes(), &signature) {
        true => Ok(signature),
        false => Err(format!(
            "{VARIABLE} does not belong to UPDATE_KEY in provenance.rs"
        )),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_key_that_does_not_belong_to_the_app_is_refused() {
        let (private, public) = signed::new_key().unwrap();
        let (other, _) = signed::new_key().unwrap();
        assert!(sign_with(&private, &public, "list").is_ok());
        assert!(sign_with(&other, &public, "list").is_err());
        assert!(sign_with(&private, "", "list").is_err());
    }
}
