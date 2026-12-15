//! Addons: folders with a `manifest.json`, installed into `<data>/addons/<id>/`.
//!
//! An addon can bring a theme (`styles`, a CSS file) and/or a script (`main`)
//! that runs in a sandbox and talks to tend only through a small API. What
//! the script may do is limited by the permissions it lists, and each
//! profile decides separately whether an addon is on and which of those
//! permissions it grants.

use std::collections::BTreeMap;
use std::fs;
use std::path::{Component, Path, PathBuf};

use serde::{Deserialize, Serialize};

use crate::{Error, Result};

/// Everything an addon script can ask for.
pub const PERMISSIONS: &[(&str, &str)] = &[
    ("tasks:read", "See your tasks and lists"),
    ("tasks:write", "Add, change and complete tasks"),
    ("events:read", "See your calendar"),
    ("events:write", "Add and change calendar events"),
    ("notifications", "Show notifications"),
    ("network", "Connect to the internet"),
];

const MAX_ADDON_BYTES: u64 = 5 * 1024 * 1024;

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct Manifest {
    /// Lowercase letters, digits and dashes; also the folder name.
    pub id: String,
    pub name: String,
    pub version: String,
    #[serde(default)]
    pub description: String,
    #[serde(default)]
    pub author: String,
    /// Script to run, relative to the addon folder.
    #[serde(default)]
    pub main: Option<String>,
    /// CSS to apply to tend, relative to the addon folder.
    #[serde(default)]
    pub styles: Option<String>,
    #[serde(default)]
    pub permissions: Vec<String>,
}

/// One profile's settings for one addon.
#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq)]
pub struct AddonGrant {
    pub enabled: bool,
    /// Permissions this profile allowed. Always a subset of the manifest's.
    pub permissions: Vec<String>,
}

pub type AddonGrants = BTreeMap<String, AddonGrant>;

fn safe_relative(p: &str) -> bool {
    let path = Path::new(p);
    !p.is_empty() && path.components().all(|c| matches!(c, Component::Normal(_)))
}

impl Manifest {
    pub fn validate(&self) -> Result<()> {
        let bad = |m: String| Err(Error::Invalid(format!("addon manifest: {m}")));
        if self.id.is_empty()
            || self.id.len() > 64
            || !self.id.chars().all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '-')
        {
            return bad(format!("id \"{}\" must be 1-64 lowercase letters, digits or dashes", self.id));
        }
        if self.name.trim().is_empty() {
            return bad("name is empty".into());
        }
        for (field, v) in [("main", &self.main), ("styles", &self.styles)] {
            if let Some(v) = v {
                if !safe_relative(v) {
                    return bad(format!("{field} must be a path inside the addon folder"));
                }
            }
        }
        if self.main.is_none() && self.styles.is_none() {
            return bad("needs a main script, styles, or both".into());
        }
        for p in &self.permissions {
            if !PERMISSIONS.iter().any(|(k, _)| k == p) {
                return bad(format!("unknown permission \"{p}\""));
            }
        }
        Ok(())
    }
}

fn read_manifest(folder: &Path) -> Result<Manifest> {
    let path = folder.join("manifest.json");
    if !path.exists() {
        return Err(Error::Invalid("this folder has no manifest.json, so it isn't a tend addon".into()));
    }
    let m: Manifest =
        serde_json::from_str(&fs::read_to_string(path)?).map_err(|e| Error::Invalid(format!("addon manifest: {e}")))?;
    m.validate()?;
    Ok(m)
}

fn dir_size(dir: &Path) -> Result<u64> {
    let mut total = 0;
    for e in fs::read_dir(dir)? {
        let e = e?;
        let ft = e.file_type()?;
        total += if ft.is_dir() {
            dir_size(&e.path())?
        } else if ft.is_file() {
            e.metadata()?.len()
        } else {
            0
        };
    }
    Ok(total)
}

fn copy_dir(from: &Path, to: &Path) -> Result<()> {
    fs::create_dir_all(to)?;
    for e in fs::read_dir(from)? {
        let e = e?;
        let ft = e.file_type()?;
        let name = e.file_name();
        // Skip links and hidden files such as .git.
        if name.to_string_lossy().starts_with('.') || ft.is_symlink() {
            continue;
        }
        if ft.is_dir() {
            copy_dir(&e.path(), &to.join(&name))?;
        } else if ft.is_file() {
            fs::copy(e.path(), to.join(&name))?;
        }
    }
    Ok(())
}

/// The installed addons, shared by every profile.
pub struct Addons {
    dir: PathBuf,
}

impl Addons {
    pub fn new(data_dir: &Path) -> Self {
        Self { dir: data_dir.join("addons") }
    }

    pub fn list(&self) -> Result<Vec<Manifest>> {
        let mut out = Vec::new();
        if !self.dir.exists() {
            return Ok(out);
        }
        for e in fs::read_dir(&self.dir)? {
            let path = e?.path();
            if path.is_dir() {
                match read_manifest(&path) {
                    Ok(m) => out.push(m),
                    Err(e) => eprintln!("addons: skipping {}: {e}", path.display()),
                }
            }
        }
        out.sort_by(|a, b| a.name.to_lowercase().cmp(&b.name.to_lowercase()));
        Ok(out)
    }

    pub fn get(&self, id: &str) -> Result<Manifest> {
        if !safe_relative(id) {
            return Err(Error::NotFound(format!("addon {id}")));
        }
        read_manifest(&self.dir.join(id)).map_err(|_| Error::NotFound(format!("addon {id}")))
    }

    /// Copy an addon folder in. Installing the same id again updates it.
    pub fn install(&self, folder: &Path) -> Result<Manifest> {
        let m = read_manifest(folder)?;
        if dir_size(folder)? > MAX_ADDON_BYTES {
            return Err(Error::Invalid("addon folder is larger than 5 MB".into()));
        }
        for f in [&m.main, &m.styles].into_iter().flatten() {
            if !folder.join(f).is_file() {
                return Err(Error::Invalid(format!("addon file not found: {f}")));
            }
        }
        let dest = self.dir.join(&m.id);
        let tmp = self.dir.join(format!(".{}.installing", m.id));
        if tmp.exists() {
            fs::remove_dir_all(&tmp)?;
        }
        copy_dir(folder, &tmp)?;
        if dest.exists() {
            fs::remove_dir_all(&dest)?;
        }
        fs::rename(tmp, dest)?;
        Ok(m)
    }

    pub fn remove(&self, id: &str) -> Result<()> {
        self.get(id)?;
        fs::remove_dir_all(self.dir.join(id))?;
        Ok(())
    }

    /// Read one of an addon's text files (its script or styles).
    pub fn read_file(&self, id: &str, rel: &str) -> Result<String> {
        self.get(id)?;
        if !safe_relative(rel) {
            return Err(Error::Invalid("bad addon file path".into()));
        }
        Ok(fs::read_to_string(self.dir.join(id).join(rel))?)
    }
}

/// Keep only permissions the addon asks for.
pub fn clamp(manifest: &Manifest, wanted: &[String]) -> Vec<String> {
    let mut v: Vec<String> = wanted.iter().filter(|p| manifest.permissions.contains(p)).cloned().collect();
    v.sort();
    v.dedup();
    v
}

#[cfg(test)]
mod tests {
    use super::*;

    fn write_addon(dir: &Path, manifest: &str, files: &[(&str, &str)]) {
        fs::create_dir_all(dir).unwrap();
        fs::write(dir.join("manifest.json"), manifest).unwrap();
        for (name, body) in files {
            fs::write(dir.join(name), body).unwrap();
        }
    }

    #[test]
    fn install_list_update_remove() {
        let src = tempfile::tempdir().unwrap();
        let data = tempfile::tempdir().unwrap();
        let a = src.path().join("hello");
        write_addon(
            &a,
            r#"{"id":"hello","name":"Hello","version":"1.0","main":"main.js","permissions":["tasks:read"]}"#,
            &[("main.js", "1")],
        );
        fs::create_dir_all(a.join(".git")).unwrap();
        let addons = Addons::new(data.path());
        assert_eq!(addons.install(&a).unwrap().id, "hello");
        assert!(!data.path().join("addons/hello/.git").exists());
        assert_eq!(addons.read_file("hello", "main.js").unwrap(), "1");
        assert!(addons.read_file("hello", "../hello/manifest.json").is_err());
        fs::write(a.join("main.js"), "2").unwrap();
        addons.install(&a).unwrap();
        assert_eq!(addons.read_file("hello", "main.js").unwrap(), "2");
        assert_eq!(addons.list().unwrap().len(), 1);
        addons.remove("hello").unwrap();
        assert!(addons.list().unwrap().is_empty());
    }

    #[test]
    fn bad_manifests_are_refused() {
        let src = tempfile::tempdir().unwrap();
        let addons = Addons::new(src.path());
        for (i, m) in [
            r#"{"id":"Bad Id","name":"x","version":"1","styles":"a.css"}"#,
            r#"{"id":"x","name":"x","version":"1","styles":"../a.css"}"#,
            r#"{"id":"x","name":"x","version":"1"}"#,
            r#"{"id":"x","name":"x","version":"1","main":"a.js","permissions":["root"]}"#,
            r#"{"id":"x","name":"x","version":"1","main":"missing.js"}"#,
        ]
        .iter()
        .enumerate()
        {
            let d = src.path().join(format!("a{i}"));
            write_addon(&d, m, &[("a.css", ""), ("a.js", "")]);
            assert!(addons.install(&d).is_err(), "should refuse {m}");
        }
        assert!(addons.install(&src.path().join("nope")).is_err());
    }

    #[test]
    fn grants_are_clamped_to_the_manifest() {
        let m: Manifest =
            serde_json::from_str(r#"{"id":"x","name":"x","version":"1","main":"a.js","permissions":["tasks:read"]}"#)
                .unwrap();
        assert_eq!(clamp(&m, &["network".into(), "tasks:read".into(), "tasks:read".into()]), vec!["tasks:read"]);
    }
}
