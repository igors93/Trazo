//! The person's two-letter shortcuts (T-21), kept between sessions next to
//! the other preferences. A missing or damaged file gives the defaults.

use std::{fs, path::PathBuf};

fn keymap_path() -> PathBuf {
    super::data_dir().join("keymap.json")
}

/// The saved codes, or `defaults` when there are none.
pub fn load(defaults: &[(&str, &str)]) -> Vec<(String, String)> {
    let fallback = || {
        defaults
            .iter()
            .map(|(code, command)| ((*code).to_owned(), (*command).to_owned()))
            .collect()
    };
    fs::read_to_string(keymap_path())
        .ok()
        .and_then(|text| serde_json::from_str::<Vec<(String, String)>>(&text).ok())
        .filter(|list| !list.is_empty())
        .unwrap_or_else(fallback)
}

/// Saves the codes through a temporary file and a rename.
pub fn save(keymap: &[(String, String)]) -> Result<(), String> {
    let path = keymap_path();
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent).map_err(|error| error.to_string())?;
    }
    let text = serde_json::to_string_pretty(keymap).map_err(|error| error.to_string())?;
    super::publish::atomic_write(&path, text.as_bytes())
}
