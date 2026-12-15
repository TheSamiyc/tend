use std::fs;
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

use crate::sync::{self, SyncKey, SyncReport};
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
    /// Shared by every device's copy of a synced profile.
    #[serde(default)]
    pub sync_id: Option<String>,
    /// When this device last synced the profile.
    #[serde(default)]
    pub last_synced: Option<String>,
    /// Which addons are on in this profile, and what they may do.
    #[serde(default)]
    pub addons: crate::addons::AddonGrants,
}

fn default_color() -> String {
    "#6b8afd".into()
}
fn default_true() -> bool {
    true
}

#[derive(Debug, Default, Serialize, Deserialize)]
struct Registry {
    /// Names this device's file in sync folders.
    #[serde(default)]
    device_id: Option<String>,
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
        if mgr.registry.device_id.is_none() {
            mgr.registry.device_id = Some(uuid::Uuid::new_v4().to_string());
            mgr.save()?;
        }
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
            sync_id: None,
            last_synced: None,
            addons: Default::default(),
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
        // Sync settings change only through the sync methods below.
        let profile = Profile {
            sync: slot.sync,
            sync_folder: slot.sync_folder.clone(),
            sync_id: slot.sync_id.clone(),
            last_synced: slot.last_synced.clone(),
            addons: slot.addons.clone(),
            ..profile
        };
        *slot = profile.clone();
        self.save()?;
        Ok(profile)
    }

    /// Turn an addon on or off for a profile, with the permissions it may use.
    pub fn set_addon(&mut self, id: &str, manifest: &crate::addons::Manifest, enabled: bool, permissions: &[String]) -> Result<Profile> {
        let grant = crate::addons::AddonGrant { enabled, permissions: crate::addons::clamp(manifest, permissions) };
        let slot = self.slot(id)?;
        slot.addons.insert(manifest.id.clone(), grant);
        let p = slot.clone();
        self.save()?;
        Ok(p)
    }

    /// Forget an addon in every profile (after it's removed).
    pub fn forget_addon(&mut self, addon_id: &str) -> Result<()> {
        for p in &mut self.registry.profiles {
            p.addons.remove(addon_id);
        }
        self.save()
    }

    pub fn data_dir(&self) -> &Path {
        &self.root
    }

    pub fn device_id(&self) -> &str {
        self.registry.device_id.as_deref().unwrap_or("unknown-device")
    }

    fn key_path(&self, id: &str) -> PathBuf {
        self.root.join("keys").join(format!("{id}.key"))
    }

    fn slot(&mut self, id: &str) -> Result<&mut Profile> {
        self.registry
            .profiles
            .iter_mut()
            .find(|p| p.id == id)
            .ok_or_else(|| Error::NotFound(format!("profile {id}")))
    }

    fn store_key(&self, id: &str, key: &SyncKey) -> Result<()> {
        fs::create_dir_all(self.root.join("keys"))?;
        fs::write(self.key_path(id), key.to_hex())?;
        Ok(())
    }

    /// The profile's sync key, kept on this device so sync runs without asking.
    pub fn sync_key(&self, id: &str) -> Result<Option<SyncKey>> {
        let p = self.key_path(id);
        if !p.exists() {
            return Ok(None);
        }
        Ok(Some(SyncKey::from_hex(&fs::read_to_string(p)?)?))
    }

    /// Start syncing an existing profile through a new folder inside `parent`.
    pub fn enable_sync(&mut self, id: &str, parent: &Path, password: &str) -> Result<Profile> {
        let name = self.get(id)?.name.clone();
        let (folder, info, key) = sync::create_folder(parent, &name, password)?;
        self.store_key(id, &key)?;
        let slot = self.slot(id)?;
        slot.sync = SyncMode::Synced;
        slot.sync_folder = Some(folder.to_string_lossy().into_owned());
        slot.sync_id = Some(info.sync_id);
        let p = slot.clone();
        self.save()?;
        Ok(p)
    }

    /// Add a profile that another device already syncs through `folder`.
    pub fn join_sync(&mut self, folder: &Path, password: &str) -> Result<Profile> {
        let (info, key) = sync::unlock_folder(folder, password)?;
        if let Some(p) = self.registry.profiles.iter().find(|p| p.sync_id.as_deref() == Some(info.sync_id.as_str())) {
            return Err(Error::Invalid(format!("this device already syncs that profile as \"{}\"", p.name)));
        }
        let p = self.create(&info.name, SyncMode::Synced)?;
        self.store_key(&p.id, &key)?;
        let slot = self.slot(&p.id)?;
        slot.sync_folder = Some(folder.to_string_lossy().into_owned());
        slot.sync_id = Some(info.sync_id);
        let p = slot.clone();
        self.save()?;
        Ok(p)
    }

    /// Stop syncing. The data stays on this device. With `remove_copy`, this
    /// device's encrypted copy is also deleted from the sync folder.
    pub fn disable_sync(&mut self, id: &str, remove_copy: bool) -> Result<Profile> {
        let device = self.device_id().to_string();
        let folder = self.get(id)?.sync_folder.clone();
        if remove_copy {
            if let Some(f) = &folder {
                sync::remove_device(Path::new(f), &device)?;
            }
        }
        let kp = self.key_path(id);
        if kp.exists() {
            fs::remove_file(kp)?;
        }
        let slot = self.slot(id)?;
        slot.sync = SyncMode::Local;
        slot.sync_folder = None;
        slot.sync_id = None;
        slot.last_synced = None;
        let p = slot.clone();
        self.save()?;
        Ok(p)
    }

    /// Sync one profile now. Does nothing for local-only profiles.
    pub fn sync_profile(&mut self, id: &str) -> Result<Option<SyncReport>> {
        let p = self.get(id)?.clone();
        let (SyncMode::Synced, Some(folder)) = (p.sync, p.sync_folder.as_deref()) else {
            return Ok(None);
        };
        let key = self
            .sync_key(id)?
            .ok_or_else(|| Error::Invalid(format!("{}: sync password needed again", p.name)))?;
        let report = self.open_store(id)?.sync_folder(Path::new(folder), &key, self.device_id())?;
        self.slot(id)?.last_synced = Some(crate::time::now_stamp());
        self.save()?;
        Ok(Some(report))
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
        let kp = self.key_path(id);
        if kp.exists() {
            fs::remove_file(kp)?;
        }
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
    fn enable_join_and_disable_sync() {
        let sync_dir = tempfile::tempdir().unwrap();
        let (a_dir, b_dir) = (tempfile::tempdir().unwrap(), tempfile::tempdir().unwrap());
        let mut a = ProfileManager::open(a_dir.path()).unwrap();
        let mut b = ProfileManager::open(b_dir.path()).unwrap();
        assert_ne!(a.device_id(), b.device_id());

        let pa = a.active().unwrap().clone();
        a.open_store(&pa.id).unwrap().create_task(crate::TaskInput { title: "From A".into(), ..Default::default() }).unwrap();
        let pa = a.enable_sync(&pa.id, sync_dir.path(), "correct horse").unwrap();
        assert_eq!(pa.sync, SyncMode::Synced);
        a.sync_profile(&pa.id).unwrap();

        let folder = PathBuf::from(pa.sync_folder.clone().unwrap());
        assert!(b.join_sync(&folder, "wrong password").is_err());
        let pb = b.join_sync(&folder, "correct horse").unwrap();
        assert_eq!(pb.name, "Personal");
        assert!(b.join_sync(&folder, "correct horse").is_err());
        let r = b.sync_profile(&pb.id).unwrap().unwrap();
        assert_eq!(r.pulled, 1);
        assert!(b.get(&pb.id).unwrap().last_synced.is_some());

        // Editing settings can't silently change sync fields.
        let renamed = b.update(Profile { name: "Home".into(), sync: SyncMode::Local, ..pb.clone() }).unwrap();
        assert_eq!(renamed.sync, SyncMode::Synced);

        let off = b.disable_sync(&pb.id, true).unwrap();
        assert_eq!(off.sync, SyncMode::Local);
        assert!(b.sync_key(&pb.id).unwrap().is_none());
        assert!(b.sync_profile(&pb.id).unwrap().is_none());
        assert_eq!(std::fs::read_dir(folder.join("devices")).unwrap().count(), 1);
        // The data stays on the device.
        assert_eq!(b.open_store(&pb.id).unwrap().tasks(None, true).unwrap().len(), 1);
    }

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
