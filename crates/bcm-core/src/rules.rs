// Copyright (c) 2026 Buddhimal Chamod Madagedara. All rights reserved.

//! Rules that tidy up a folder, as they are kept in the settings. They only say what should
//! happen: `bcm-ops` makes a plan from them, and nothing starts before the user agrees.

use std::path::PathBuf;

use serde::{Deserialize, Serialize};

/// What happens to a file that fits. There is no way to delete for good, on purpose.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum Action {
    /// Into this folder. A path without a drive is below the folder that is tidied up.
    Move(PathBuf),
    /// A new name, with the same words as renaming many items: `{name}`, `{n}` and `{date}`.
    Rename(String),
    Recycle,
}

impl Default for Action {
    fn default() -> Self {
        Self::Move(PathBuf::new())
    }
}

/// All conditions that are given have to fit.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default, rename_all = "kebab-case")]
pub struct Rule {
    /// A rule that is off stays in the list, but does nothing.
    pub on: bool,
    /// `*` is any text and `?` one character. Several are separated by `;`. Empty fits all.
    pub names: String,
    /// Endings without a dot, separated by spaces, commas or `;`. Empty fits all.
    pub endings: String,
    /// Days since the last change.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub older_than_days: Option<u32>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub larger_than_mb: Option<u32>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub smaller_than_mb: Option<u32>,
    pub action: Action,
}

impl Default for Rule {
    fn default() -> Self {
        Self {
            on: true,
            names: String::new(),
            endings: String::new(),
            older_than_days: None,
            larger_than_mb: None,
            smaller_than_mb: None,
            action: Action::default(),
        }
    }
}

impl Rule {
    /// The endings in lower case, without dots.
    pub fn ending_list(&self) -> Vec<String> {
        self.endings
            .split([' ', ',', ';'])
            .map(|ending| ending.trim_start_matches(['*', '.']).to_lowercase())
            .filter(|ending| !ending.is_empty())
            .collect()
    }

    /// Without any condition, a rule would take every file. That is hardly ever meant.
    pub fn has_condition(&self) -> bool {
        !self.names.trim().is_empty()
            || !self.ending_list().is_empty()
            || self.older_than_days.is_some()
            || self.larger_than_mb.is_some()
            || self.smaller_than_mb.is_some()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::settings::Settings;

    #[test]
    fn rules_survive_the_settings_file() {
        let rules = vec![
            Rule {
                endings: "zip, .7Z;*.rar".into(),
                older_than_days: Some(30),
                action: Action::Move("Archives".into()),
                ..Default::default()
            },
            Rule {
                on: false,
                names: "IMG_*;ඡායාරූප?".into(),
                action: Action::Rename("{date} {name}".into()),
                ..Default::default()
            },
            Rule {
                larger_than_mb: Some(5),
                action: Action::Recycle,
                ..Default::default()
            },
        ];
        assert_eq!(rules[0].ending_list(), ["zip", "7z", "rar"]);
        assert!(rules.iter().all(Rule::has_condition) && !Rule::default().has_condition());
        let settings = Settings {
            rules,
            ..Default::default()
        };
        let text = settings.to_text().unwrap();
        assert_eq!(toml::from_str::<Settings>(&text).unwrap(), settings);
        // An old file has none, and an unknown action is an error instead of a guess.
        assert!(toml::from_str::<Settings>("").unwrap().rules.is_empty());
        assert!(toml::from_str::<Settings>("[[rules]]\naction = \"delete\"").is_err());
    }

    #[test]
    fn a_profile_brings_no_rules() {
        let of = |action| Settings {
            rules: vec![Rule {
                action,
                ..Default::default()
            }],
            ..Default::default()
        };
        let mut mine = of(Action::Move("Mine".into()));
        assert!(mine.as_profile().rules.is_empty());
        mine.use_profile(of(Action::Recycle));
        assert_eq!(mine.rules[0].action, Action::Move("Mine".into()));
    }
}
