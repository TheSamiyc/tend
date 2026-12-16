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
use serde_json::{Map, Value};
use std::sync::Mutex;

/// One writer at a time for the appearance and layout files: the window and a sync.
static FILES: Mutex<()> = Mutex::new(());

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
    let _one = FILES.lock().unwrap_or_else(|e| e.into_inner());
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
    let _one = FILES.lock().unwrap_or_else(|e| e.into_inner());
    let folder = layouts_dir(dir);
    fs::create_dir_all(&folder).map_err(|e| e.to_string())?;
    write_atomic(&folder.join(format!("{profile}.json")), text)
}

/// Profile ids are generated, but check anyway that one makes a plain file name.
fn valid_profile(id: &str) -> bool {
    !id.is_empty() && id.len() <= 64 && id.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_')
}

// ---- following the person to their other devices ----
//
// A synced profile's sync folder carries, next to its encrypted snapshots, two
// more kinds of file per device (sealed with the same key, like shared AI keys):
// `layouts/<device>.tend`, the profile's layout file, and `look/<device>.tend`,
// the app-wide appearance (with its theme file, if it uses one). Each part of
// a layout file has its own time stamp (`stamps`), so changes to different
// parts on two devices both survive; for the same part the newest wins.

/// Side file kinds (see `tend_core::sync::SIDE_KINDS`).
pub const LAYOUTS: &str = "layouts";
pub const LOOK: &str = "look";

/// The value of a part: "look" at the top, or "desktop.dashboard" one level down.
fn part_of<'a>(doc: &'a Value, part: &str) -> Option<&'a Value> {
    match part.split_once('.') {
        Some((dev, key)) => doc.get(dev)?.get(key),
        None => doc.get(part),
    }
}

fn set_part(doc: &mut Map<String, Value>, part: &str, value: Option<Value>) {
    match part.split_once('.') {
        Some((dev, key)) => {
            let entry = doc.entry(dev.to_string()).or_insert_with(|| Value::Object(Map::new()));
            if !entry.is_object() {
                *entry = Value::Object(Map::new());
            }
            let obj = entry.as_object_mut().unwrap();
            match value {
                Some(v) => obj.insert(key.to_string(), v),
                None => obj.remove(key),
            };
        }
        None => {
            match value {
                Some(v) => doc.insert(part.to_string(), v),
                None => doc.remove(part),
            };
        }
    }
}

/// A part's name is "look" or "<device>.<part>", in plain lowercase words.
fn valid_part(part: &str) -> bool {
    let ok = |w: &str| !w.is_empty() && w.len() <= 24 && w.bytes().all(|b| b.is_ascii_lowercase());
    match part.split_once('.') {
        Some((a, b)) => ok(a) && ok(b),
        None => ok(part),
    }
}

/// `local` with each part that another device changed later taken from it.
/// Returns the merged file and whether it differs from `local`.
pub fn merge_layouts(local: &Value, others: &[Value]) -> (Value, bool) {
    let mut out = local.as_object().cloned().unwrap_or_default();
    let mut stamps = local.get("stamps").and_then(Value::as_object).cloned().unwrap_or_default();
    let mut changed = false;
    for other in others {
        let Some(their) = other.get("stamps").and_then(Value::as_object) else { continue };
        for (part, at) in their {
            let Some(at) = at.as_str() else { continue };
            if !valid_part(part) || at.len() > 40 {
                continue;
            }
            let mine = stamps.get(part).and_then(Value::as_str).unwrap_or("");
            if at > mine {
                set_part(&mut out, part, part_of(other, part).cloned());
                stamps.insert(part.clone(), Value::String(at.to_string()));
                changed = true;
            }
        }
    }
    if out.get("tend_layout").is_none() {
        out.insert("tend_layout".into(), Value::from(1));
    }
    out.insert("stamps".into(), Value::Object(stamps));
    (Value::Object(out), changed)
}

/// The newest appearance among this device's and the others' (`{ appearance, theme? }`),
/// if it is another device's.
pub fn newest_look<'a>(local: &Value, others: &'a [Value]) -> Option<&'a Value> {
    let at = |a: &Value| a.get("updated").and_then(Value::as_str).unwrap_or("").to_string();
    let mut best = at(local);
    let mut found = None;
    for o in others {
        let Some(a) = o.get("appearance") else { continue };
        if !a.is_object() {
            continue;
        }
        let t = at(a);
        if t > best {
            best = t;
            found = Some(o);
        }
    }
    found
}

/// What a sync did with the look and layouts.
#[derive(Default, Debug)]
pub struct Followed {
    /// Side files written (to push, on Android).
    pub written: Vec<&'static str>,
    pub layouts_changed: bool,
    pub look_changed: bool,
    pub problems: Vec<String>,
}

/// Bring this profile's layouts and the app's look up to date from the
/// profile's sync folder, then leave this device's copies there.
pub fn follow(dir: &Path, job: &tend_core::SyncJob) -> Result<Followed, String> {
    let _one = FILES.lock().unwrap_or_else(|e| e.into_inner());
    let mut done = Followed::default();

    // The profile's layouts.
    let (files, problems) = job.read_side(LAYOUTS).map_err(|e| e.to_string())?;
    done.problems.extend(problems);
    let path = layouts_dir(dir).join(format!("{}.json", job.profile_id));
    let local: Value =
        fs::read_to_string(&path).ok().and_then(|t| serde_json::from_str(&t).ok()).unwrap_or(Value::Null);
    let others: Vec<Value> = files.into_iter().map(|(_, v)| v).filter(Value::is_object).collect();
    let (merged, changed) = merge_layouts(&local, &others);
    if changed && valid_profile(&job.profile_id) {
        fs::create_dir_all(layouts_dir(dir)).map_err(|e| e.to_string())?;
        write_atomic(&path, &serde_json::to_string_pretty(&merged).map_err(|e| e.to_string())?)?;
        done.layouts_changed = true;
    }
    if merged.get("stamps").and_then(Value::as_object).is_some_and(|s| !s.is_empty())
        && job.write_side(LAYOUTS, &merged).map_err(|e| e.to_string())?
    {
        done.written.push(LAYOUTS);
    }

    // The app's look, and the theme file it uses.
    let (files, problems) = job.read_side(LOOK).map_err(|e| e.to_string())?;
    done.problems.extend(problems);
    let others: Vec<Value> = files.into_iter().map(|(_, v)| v).collect();
    let local: Value = serde_json::from_str(&load(dir)).unwrap_or(Value::Null);
    if let Some(newer) = newest_look(&local, &others) {
        let mut appearance = newer.get("appearance").cloned().unwrap_or(Value::Null);
        if let Some(Value::Object(theme)) = newer.get("theme") {
            if let (Some(id), Some(text)) =
                (theme.get("id").and_then(Value::as_str), theme.get("text").and_then(Value::as_str))
            {
                // A theme of the same name that differs here is kept: the copy gets its own name.
                let original = id;
                let id = if list(dir).iter().any(|t| t.id == id && t.text != text) {
                    format!("{id}-synced")
                } else {
                    id.to_string()
                };
                if valid_id(&id) && check_json(text).is_ok() {
                    fs::create_dir_all(themes_dir(dir)).map_err(|e| e.to_string())?;
                    write_atomic(&themes_dir(dir).join(format!("{id}.json")), text)?;
                    // The look must use the copy it came with, not the different theme here.
                    if let Some(a) = appearance.as_object_mut() {
                        if a.get("base").and_then(Value::as_str) == Some(&format!("file:{original}")) {
                            a.insert("base".into(), Value::String(format!("file:{id}")));
                        }
                    }
                }
            }
        }
        let text = serde_json::to_string_pretty(&appearance).map_err(|e| e.to_string())?;
        if check_json(&text).is_ok() {
            write_atomic(&appearance_path(dir), &text)?;
            done.look_changed = true;
        }
    }
    let local: Value = serde_json::from_str(&load(dir)).unwrap_or(Value::Null);
    if local.get("updated").is_some() {
        let base = local.get("base").and_then(Value::as_str).unwrap_or("");
        let theme = base
            .strip_prefix("file:")
            .and_then(|id| list(dir).into_iter().find(|t| t.id == id))
            .map(|t| serde_json::json!({ "id": t.id, "text": t.text }));
        let own = serde_json::json!({ "appearance": local, "theme": theme });
        if job.write_side(LOOK, &own).map_err(|e| e.to_string())? {
            done.written.push(LOOK);
        }
    }
    Ok(done)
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
    fn layouts_merge_part_by_part_and_the_newest_wins() {
        let here = serde_json::json!({
            "tend_layout": 1,
            "desktop": { "dashboard": ["here"], "nav": { "order": ["notes"] } },
            "stamps": { "desktop.dashboard": "2026-12-16T10:00:00Z", "desktop.nav": "2026-12-16T12:00:00Z" }
        });
        let there = serde_json::json!({
            "tend_layout": 1,
            "desktop": { "dashboard": ["there"], "nav": { "order": ["habits"] }, "bottom": ["today"] },
            "phone": { "today": ["phone"] },
            "look": { "base": "paper" },
            "stamps": {
                "desktop.dashboard": "2026-12-16T11:00:00Z", "desktop.nav": "2026-12-16T09:00:00Z",
                "phone.today": "2026-12-16T08:00:00Z", "look": "2026-12-16T08:00:00Z",
                "../evil": "2099-01-01T00:00:00Z", "desktop.bottom": "2026-12-16T08:00:00Z"
            }
        });
        let (m, changed) = merge_layouts(&here, std::slice::from_ref(&there));
        assert!(changed);
        // Newer there: taken. Newer here: kept. Only there: taken.
        assert_eq!(m["desktop"]["dashboard"], serde_json::json!(["there"]));
        assert_eq!(m["desktop"]["nav"]["order"], serde_json::json!(["notes"]));
        assert_eq!(m["phone"]["today"], serde_json::json!(["phone"]));
        assert_eq!(m["look"]["base"], "paper");
        assert_eq!(m["desktop"]["bottom"], serde_json::json!(["today"]));
        assert!(m["stamps"].get("../evil").is_none());
        // A part removed later (Reset) is removed here too.
        let reset = serde_json::json!({ "desktop": {}, "stamps": { "desktop.dashboard": "2026-12-16T13:00:00Z" } });
        let (m2, _) = merge_layouts(&m, &[reset]);
        assert!(m2["desktop"].get("dashboard").is_none());
        // Nothing newer: unchanged.
        let (_, again) = merge_layouts(&m2, std::slice::from_ref(&there));
        assert!(!again);
    }

    #[test]
    fn the_newest_look_wins() {
        let here = serde_json::json!({ "base": "minimal", "updated": "2026-12-16T10:00:00Z" });
        let older = serde_json::json!({ "appearance": { "base": "slate", "updated": "2026-12-16T09:00:00Z" } });
        let newer = serde_json::json!({ "appearance": { "base": "paper", "updated": "2026-12-16T11:00:00Z" } });
        let junk = serde_json::json!({ "appearance": "nope" });
        assert!(newest_look(&here, std::slice::from_ref(&older)).is_none());
        let others = [older, newer.clone(), junk];
        assert_eq!(newest_look(&here, &others), Some(&newer));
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
