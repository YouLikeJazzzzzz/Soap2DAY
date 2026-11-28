//! Remembers signed-in sources. Server/username/name/id for each source go in a
//! small JSON file in the app's config folder; each password goes in the OS
//! keychain (macOS Keychain / Windows Credential Manager), never in plain text.

use serde::{Deserialize, Serialize};
use std::path::PathBuf;

const SERVICE: &str = "tuner-iptv";

#[derive(Clone, Serialize, Deserialize)]
pub struct SavedSource {
    pub id: String,
    pub name: String,
    pub server: String,
    pub username: String,
}

fn file(dir: &PathBuf) -> PathBuf {
    dir.join("sources.json")
}

fn entry(id: &str) -> keyring::Result<keyring::Entry> {
    keyring::Entry::new(SERVICE, id)
}

/// Replaces the whole saved set with `sources` (each paired with its password).
pub fn save(dir: &PathBuf, sources: &[(SavedSource, String)]) -> Result<(), String> {
    std::fs::create_dir_all(dir).map_err(|e| e.to_string())?;
    let list: Vec<&SavedSource> = sources.iter().map(|(s, _)| s).collect();
    let json = serde_json::to_string(&list).map_err(|e| e.to_string())?;
    std::fs::write(file(dir), json).map_err(|e| e.to_string())?;
    for (s, pw) in sources {
        if let Ok(e) = entry(&s.id) {
            let _ = e.set_password(pw);
        }
    }
    Ok(())
}

pub fn load(dir: &PathBuf) -> Vec<(SavedSource, String)> {
    let Ok(raw) = std::fs::read_to_string(file(dir)) else {
        return vec![];
    };
    let Ok(list) = serde_json::from_str::<Vec<SavedSource>>(&raw) else {
        return vec![];
    };
    list.into_iter()
        .filter_map(|s| {
            let pw = entry(&s.id).ok()?.get_password().ok()?;
            Some((s, pw))
        })
        .collect()
}

pub fn clear(dir: &PathBuf) {
    if let Ok(raw) = std::fs::read_to_string(file(dir)) {
        if let Ok(list) = serde_json::from_str::<Vec<SavedSource>>(&raw) {
            for s in list {
                if let Ok(e) = entry(&s.id) {
                    let _ = e.delete_credential();
                }
            }
        }
    }
    let _ = std::fs::remove_file(file(dir));
}
