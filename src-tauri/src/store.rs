//! Remembers the last login. Server and username go in a small JSON file in the
//! app's config folder; the password goes in the OS keychain (macOS Keychain,
//! Windows Credential Manager), never on disk in plain text.

use serde::{Deserialize, Serialize};
use std::path::PathBuf;

const SERVICE: &str = "tuner-iptv";

#[derive(Clone, Serialize, Deserialize)]
pub struct Saved {
    pub server: String,
    pub username: String,
}

fn file(dir: &PathBuf) -> PathBuf {
    dir.join("account.json")
}

fn entry(s: &Saved) -> keyring::Result<keyring::Entry> {
    keyring::Entry::new(SERVICE, &format!("{}@{}", s.username, s.server))
}

pub fn save(dir: &PathBuf, s: &Saved, password: &str) -> Result<(), String> {
    std::fs::create_dir_all(dir).map_err(|e| e.to_string())?;
    let json = serde_json::to_string(s).map_err(|e| e.to_string())?;
    std::fs::write(file(dir), json).map_err(|e| e.to_string())?;
    entry(s)
        .and_then(|e| e.set_password(password))
        .map_err(|e| format!("couldn't save password to keychain: {e}"))
}

pub fn load(dir: &PathBuf) -> Option<(Saved, String)> {
    let raw = std::fs::read_to_string(file(dir)).ok()?;
    let s: Saved = serde_json::from_str(&raw).ok()?;
    let pw = entry(&s).ok()?.get_password().ok()?;
    Some((s, pw))
}

pub fn clear(dir: &PathBuf) {
    if let Ok(raw) = std::fs::read_to_string(file(dir)) {
        if let Ok(s) = serde_json::from_str::<Saved>(&raw) {
            if let Ok(e) = entry(&s) {
                let _ = e.delete_credential();
            }
        }
    }
    let _ = std::fs::remove_file(file(dir));
}
