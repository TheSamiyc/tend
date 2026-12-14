use std::fs;
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

use crate::{Error, Result, Store};

/// Whether a profile's data may leave this device.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "snake_case")]
pub enum SyncMode {
    /// Never leaves the device.
    #[default]
    Local,
    /// Synced (encrypted) through a folder the user picks. Sync itself arrives in step 2.
    Synced,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Profile {
    pub id: String,
    pub name: String,
    #[serde(default = "default_color")]
    pub color: String,
    #[serde(default)]
    pub sync: SyncMode,
    /// Folder used when `sync` is `Synced`.
    #[serde(default)]
    pub sync_folder: Option<String>,
    /// Whether Claude (through MCP) may see this profile.
    #[serde(default = "default_true")]
    pub claude_access: bool,
    /// Whether this profile's reminders show as notifications.
    #[serde(default = "default_true")]
    pub notify: bool,
}

fn default_color() -> String {
    "#6b8afd".into()
}
fn default_true() -> bool {
    true
}

#[derive(Debug, Default, Serialize, Deserialize)]
struct Registry {
    active: Option<String>,
    profiles: Vec<Profile>,
}

/// Keeps the list of profiles in `profiles.json` and one database per profile
/// under `profiles/<id>.sqlite`.
pub struct ProfileManager {
    root: PathBuf,
    registry: Registry,
}

impl ProfileManager {
    /// Open (or create) the profile registry in `root`. A first run gets a
    /// single local "Personal" profile.
    pub fn open(root: impl AsRef<Path>) -> Result<Self> {
        let root = root.as_ref().to_path_buf();
        fs::create_dir_all(root.join("profiles"))?;
        let path = root.join("profiles.json");
        let registry = if path.exists() {
            serde_json::from_str(&fs::read_to_string(&path)?)?
        } else {
            Registry::default()
        };
        let mut mgr = Self { root, registry };
        if mgr.registry.profiles.is_empty() {
            let p = mgr.create("Personal", SyncMode::Local)?;
            mgr.registry.active = Some(p.id);
            mgr.save()?;
        }
        Ok(mgr)
    }

    fn save(&self) -> Result<()> {
        let path = self.root.join("profiles.json");
        let tmp = self.root.join("profiles.json.tmp");
        fs::write(&tmp, serde_json::to_string_pretty(&self.registry)?)?;
        fs::rename(tmp, path)?;
        Ok(())
    }

    pub fn list(&self) -> &[Profile] {
        &self.registry.profiles
    }

    pub fn get(&self, id: &str) -> Result<&Profile> {
        self.registry
            .profiles
            .iter()
            .find(|p| p.id == id)
            .ok_or_else(|| Error::NotFound(format!("profile {id}")))
    }

    pub fn active(&self) -> Result<&Profile> {
        match &self.registry.active {
            Some(id) => self.get(id),
            None => self
                .registry
                .profiles
                .first()
                .ok_or_else(|| Error::NotFound("no profiles".into())),
        }
    }

    pub fn set_active(&mut self, id: &str) -> Result<()> {
        self.get(id)?;
        self.registry.active = Some(id.to_string());
        self.save()
    }

    pub fn create(&mut self, name: &str, sync: SyncMode) -> Result<Profile> {
        let name = name.trim();
        if name.is_empty() {
            return Err(Error::Invalid("profile name is empty".into()));
        }
        let p = Profile {
            id: uuid::Uuid::new_v4().to_string(),
            name: name.to_string(),
            color: default_color(),
            sync,
            sync_folder: None,
            claude_access: sync == SyncMode::Synced || self.registry.profiles.is_empty(),
            notify: true,
        };
        // Create the database now so a profile always has its file.
        Store::open(self.db_path(&p.id))?;
        self.registry.profiles.push(p.clone());
        self.save()?;
        Ok(p)
    }

    /// Replace a profile's settings. The id cannot change.
    pub fn update(&mut self, profile: Profile) -> Result<Profile> {
        if profile.name.trim().is_empty() {
            return Err(Error::Invalid("profile name is empty".into()));
        }
        let slot = self
            .registry
            .profiles
            .iter_mut()
            .find(|p| p.id == profile.id)
            .ok_or_else(|| Error::NotFound(format!("profile {}", profile.id)))?;
        *slot = profile.clone();
        self.save()?;
        Ok(profile)
    }

    /// Delete a profile and its data. The last profile cannot be deleted.
    pub fn delete(&mut self, id: &str) -> Result<()> {
        self.get(id)?;
        if self.registry.profiles.len() == 1 {
            return Err(Error::Invalid("cannot delete the only profile".into()));
        }
        self.registry.profiles.retain(|p| p.id != id);
        if self.registry.active.as_deref() == Some(id) {
            self.registry.active = self.registry.profiles.first().map(|p| p.id.clone());
        }
        self.save()?;
        for suffix in ["", "-wal", "-shm"] {
            let f = self.root.join("profiles").join(format!("{id}.sqlite{suffix}"));
            if f.exists() {
                fs::remove_file(f)?;
            }
        }
        Ok(())
    }

    pub fn db_path(&self, id: &str) -> PathBuf {
        self.root.join("profiles").join(format!("{id}.sqlite"))
    }

    pub fn open_store(&self, id: &str) -> Result<Store> {
        self.get(id)?;
        Store::open(self.db_path(id))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn first_run_creates_personal_profile() {
        let dir = tempfile::tempdir().unwrap();
        let mgr = ProfileManager::open(dir.path()).unwrap();
        assert_eq!(mgr.list().len(), 1);
        assert_eq!(mgr.active().unwrap().name, "Personal");
        assert!(mgr.db_path(&mgr.active().unwrap().id).exists());
    }

    #[test]
    fn profiles_have_separate_data() {
        let dir = tempfile::tempdir().unwrap();
        let mut mgr = ProfileManager::open(dir.path()).unwrap();
        let a = mgr.active().unwrap().id.clone();
        let b = mgr.create("Private", SyncMode::Local).unwrap().id;
        let sa = mgr.open_store(&a).unwrap();
        let sb = mgr.open_store(&b).unwrap();
        sa.create_task(crate::TaskInput { title: "only in A".into(), ..Default::default() })
            .unwrap();
        assert_eq!(sa.tasks(None, true).unwrap().len(), 1);
        assert_eq!(sb.tasks(None, true).unwrap().len(), 0);
    }

    #[test]
    fn registry_persists_and_last_profile_is_kept() {
        let dir = tempfile::tempdir().unwrap();
        let id;
        {
            let mut mgr = ProfileManager::open(dir.path()).unwrap();
            let p = mgr.create("Work", SyncMode::Synced).unwrap();
            mgr.set_active(&p.id).unwrap();
            id = p.id;
        }
        let mut mgr = ProfileManager::open(dir.path()).unwrap();
        assert_eq!(mgr.active().unwrap().id, id);
        assert_eq!(mgr.active().unwrap().sync, SyncMode::Synced);
        let other = mgr.list().iter().find(|p| p.id != id).unwrap().id.clone();
        mgr.delete(&other).unwrap();
        assert!(mgr.delete(&id).is_err());
    }
}
