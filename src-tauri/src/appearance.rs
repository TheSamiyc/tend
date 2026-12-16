//! How tend looks: the person's appearance (`appearance.json`) and their theme
//! files (`themes/*.json`), both in the app's data folder.
//!
//! This side only stores text. The frontend (`src/theme-file.ts`) reads and
//! checks it, so a damaged or hand-edited file can never stop tend from
//! starting: anything it can't use falls back to the defaults. What this side
//! does make sure of is that the text is JSON, isn't huge, and lands only in
//! the themes folder under a plain file name.

use std::fs;
use std::io::Write;
use std::path::{Path, PathBuf};

use serde::Serialize;

/// Largest appearance or theme file tend reads or writes.
pub const MAX_BYTES: usize = 512 * 1024;
/// Most theme files listed.
const MAX_THEMES: usize = 200;

#[derive(Debug, Serialize, PartialEq)]
pub struct ThemeFile {
    /// The file name without `.json`, e.g. `my-theme`.
    pub id: String,
    pub text: String,
}

fn appearance_path(dir: &Path) -> PathBuf {
    dir.join("appearance.json")
}

pub fn themes_dir(dir: &Path) -> PathBuf {
    dir.join("themes")
}

/// The saved appearance, or "" when there is none yet.
pub fn load(dir: &Path) -> String {
    match fs::read_to_string(appearance_path(dir)) {
        Ok(text) if text.len() <= MAX_BYTES => text,
        _ => String::new(),
    }
}

/// Save the appearance. It must be a JSON object.
pub fn save(dir: &Path, text: &str) -> Result<(), String> {
    check_json(text)?;
    write_atomic(&appearance_path(dir), text)
}

/// Every theme file in the themes folder, by name. Files that are too big
/// are left out; the frontend reports any it can't read.
pub fn list(dir: &Path) -> Vec<ThemeFile> {
    let Ok(entries) = fs::read_dir(themes_dir(dir)) else { return Vec::new() };
    let mut out: Vec<ThemeFile> = entries
        .flatten()
        .filter_map(|e| {
            let name = e.file_name().into_string().ok()?;
            let id = name.strip_suffix(".json")?;
            if !valid_id(id) || e.metadata().ok()?.len() as usize > MAX_BYTES {
                return None;
            }
            Some(ThemeFile { id: id.to_string(), text: fs::read_to_string(e.path()).ok()? })
        })
        .collect();
    out.sort_by(|a, b| a.id.cmp(&b.id));
    out.truncate(MAX_THEMES);
    out
}

/// Write `themes/<id>.json`.
pub fn write(dir: &Path, id: &str, text: &str) -> Result<(), String> {
    if !valid_id(id) {
        return Err(format!("\"{id}\" can't be a theme's file name"));
    }
    check_json(text)?;
    let folder = themes_dir(dir);
    fs::create_dir_all(&folder).map_err(|e| e.to_string())?;
    write_atomic(&folder.join(format!("{id}.json")), text)
}

/// Remove `themes/<id>.json`. A missing file is fine.
pub fn delete(dir: &Path, id: &str) -> Result<(), String> {
    if !valid_id(id) {
        return Err(format!("\"{id}\" can't be a theme's file name"));
    }
    match fs::remove_file(themes_dir(dir).join(format!("{id}.json"))) {
        Err(e) if e.kind() != std::io::ErrorKind::NotFound => Err(e.to_string()),
        _ => Ok(()),
    }
}

fn layouts_dir(dir: &Path) -> PathBuf {
    dir.join("layouts")
}

/// A profile's layouts (the Dashboard, and later Today and navigation), or ""
/// when there are none yet. Kept in `layouts/<profile id>.json`.
pub fn load_layout(dir: &Path, profile: &str) -> String {
    if !valid_profile(profile) {
        return String::new();
    }
    match fs::read_to_string(layouts_dir(dir).join(format!("{profile}.json"))) {
        Ok(text) if text.len() <= MAX_BYTES => text,
        _ => String::new(),
    }
}

/// Save a profile's layouts. They must be a JSON object.
pub fn save_layout(dir: &Path, profile: &str, text: &str) -> Result<(), String> {
    if !valid_profile(profile) {
        return Err("That profile can't have a layout file.".into());
    }
    check_json(text)?;
    let folder = layouts_dir(dir);
    fs::create_dir_all(&folder).map_err(|e| e.to_string())?;
    write_atomic(&folder.join(format!("{profile}.json")), text)
}

/// Profile ids are generated, but check anyway that one makes a plain file name.
fn valid_profile(id: &str) -> bool {
    !id.is_empty() && id.len() <= 64 && id.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_')
}

/// A theme file's name: lowercase letters, digits and dashes, so it can't
/// reach outside the themes folder or collide with another file's case.
pub fn valid_id(id: &str) -> bool {
    !id.is_empty()
        && id.len() <= 64
        && !id.starts_with('-')
        && id.bytes().all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-')
}

fn check_json(text: &str) -> Result<(), String> {
    if text.len() > MAX_BYTES {
        return Err(format!("A theme can be at most {} KB.", MAX_BYTES / 1024));
    }
    match serde_json::from_str::<serde_json::Value>(text) {
        Ok(serde_json::Value::Object(_)) => Ok(()),
        Ok(_) => Err("A theme must be a JSON object.".into()),
        Err(e) => Err(format!("That isn't valid JSON: {e}")),
    }
}

/// Written to a temporary file first and then swapped in, so a crash
/// mid-write can't leave half a file.
fn write_atomic(path: &Path, text: &str) -> Result<(), String> {
    let tmp = path.with_extension("json.tmp");
    let mut f = fs::File::create(&tmp).map_err(|e| e.to_string())?;
    f.write_all(text.as_bytes()).map_err(|e| e.to_string())?;
    f.sync_all().map_err(|e| e.to_string())?;
    drop(f);
    fs::rename(&tmp, path).map_err(|e| e.to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn appearance_round_trip() {
        let dir = tempfile::tempdir().unwrap();
        assert_eq!(load(dir.path()), "");
        save(dir.path(), r#"{"version":1}"#).unwrap();
        assert_eq!(load(dir.path()), r#"{"version":1}"#);
        assert!(save(dir.path(), "[1]").is_err());
        assert!(save(dir.path(), "{ nope").is_err());
        // A refused save leaves the old one.
        assert_eq!(load(dir.path()), r#"{"version":1}"#);
    }

    #[test]
    fn layouts_are_per_profile() {
        let dir = tempfile::tempdir().unwrap();
        assert_eq!(load_layout(dir.path(), "a1"), "");
        save_layout(dir.path(), "a1", r#"{"tend_layout":1}"#).unwrap();
        save_layout(dir.path(), "b-2", "{}").unwrap();
        assert_eq!(load_layout(dir.path(), "a1"), r#"{"tend_layout":1}"#);
        assert_eq!(load_layout(dir.path(), "b-2"), "{}");
        for bad in ["", "../a1", "a/b", "a.b"] {
            assert!(save_layout(dir.path(), bad, "{}").is_err(), "{bad:?} should be refused");
            assert_eq!(load_layout(dir.path(), bad), "");
        }
        assert!(save_layout(dir.path(), "a1", "[]").is_err());
        assert_eq!(load_layout(dir.path(), "a1"), r#"{"tend_layout":1}"#);
    }

    #[test]
    fn themes_stay_in_their_folder() {
        let dir = tempfile::tempdir().unwrap();
        for bad in ["", "../x", "a/b", "Caps", "-x", "a.b", "x\\y", &"a".repeat(65)] {
            assert!(write(dir.path(), bad, "{}").is_err(), "{bad:?} should be refused");
        }
        write(dir.path(), "my-theme-2", r#"{"tend_theme":1}"#).unwrap();
        write(dir.path(), "another", "{}").unwrap();
        // Not a theme: wrong extension, bad name, too big.
        fs::write(themes_dir(dir.path()).join("notes.txt"), "{}").unwrap();
        fs::write(themes_dir(dir.path()).join("Bad Name.json"), "{}").unwrap();
        fs::write(themes_dir(dir.path()).join("huge.json"), "x".repeat(MAX_BYTES + 1)).unwrap();
        let ids: Vec<_> = list(dir.path()).into_iter().map(|t| t.id).collect();
        assert_eq!(ids, ["another", "my-theme-2"]);
        delete(dir.path(), "another").unwrap();
        delete(dir.path(), "another").unwrap();
        assert_eq!(list(dir.path()).len(), 1);
        assert!(write(dir.path(), "big", &format!("{{\"x\":\"{}\"}}", "y".repeat(MAX_BYTES))).is_err());
    }
}
