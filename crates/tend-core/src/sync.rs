//! Folder sync for profiles.
//!
//! A synced profile lives in a folder that some other tool keeps in step
//! between devices (Google Drive, OneDrive, Syncthing, a USB stick...):
//!
//! ```text
//! <folder>/sync.json              salt + password check, no data
//! <folder>/devices/<device>.tend  one encrypted snapshot per device
//! ```
//!
//! Each device only ever writes its own file, so the sync tool never sees
//! two devices editing the same file. To sync, a device merges every other
//! device's snapshot into its database row by row (the newest edit of each
//! list, task or event wins; deletions are edits too), then writes its own
//! snapshot. Edits to different items on two offline devices both survive.
//!
//! Snapshots are encrypted with XChaCha20-Poly1305 using a key derived from
//! the sync password with Argon2id. The folder never holds readable data.

use std::fs;
use std::path::{Path, PathBuf};

use argon2::Argon2;
use chacha20poly1305::aead::rand_core::RngCore;
use chacha20poly1305::aead::{Aead, AeadCore, KeyInit, OsRng};
use chacha20poly1305::{XChaCha20Poly1305, XNonce};
use rusqlite::params;
use serde::{Deserialize, Serialize};

use crate::{Error, Result, Store};

const MAGIC: &[u8] = b"TEND1";
const CHECK: &[u8] = b"tend sync check";
const FORMAT: u32 = 1;

// ---- keys and encryption ----

#[derive(Clone)]
pub struct SyncKey([u8; 32]);

impl SyncKey {
    pub fn derive(password: &str, salt: &[u8], kdf: &Kdf) -> Result<Self> {
        if password.chars().count() < 8 {
            return Err(Error::Invalid("the sync password needs at least 8 characters".into()));
        }
        let mut key = [0u8; 32];
        kdf.argon2()?
            .hash_password_into(password.as_bytes(), salt, &mut key)
            .map_err(|e| Error::Invalid(format!("key derivation: {e}")))?;
        Ok(Self(key))
    }

    pub fn to_hex(&self) -> String {
        hex(&self.0)
    }

    pub fn from_hex(s: &str) -> Result<Self> {
        let v = unhex(s.trim())?;
        let arr: [u8; 32] = v.try_into().map_err(|_| Error::Invalid("bad sync key".into()))?;
        Ok(Self(arr))
    }

    fn encrypt(&self, plain: &[u8]) -> Result<Vec<u8>> {
        let cipher = XChaCha20Poly1305::new((&self.0).into());
        let nonce = XChaCha20Poly1305::generate_nonce(&mut OsRng);
        let ct = cipher.encrypt(&nonce, plain).map_err(|_| Error::Invalid("encryption failed".into()))?;
        Ok([MAGIC, nonce.as_slice(), &ct].concat())
    }

    fn decrypt(&self, data: &[u8]) -> Result<Vec<u8>> {
        let rest = data
            .strip_prefix(MAGIC)
            .filter(|r| r.len() > 24)
            .ok_or_else(|| Error::Invalid("not a tend sync file".into()))?;
        let (nonce, ct) = rest.split_at(24);
        XChaCha20Poly1305::new((&self.0).into())
            .decrypt(XNonce::from_slice(nonce), ct)
            .map_err(|_| Error::Invalid("wrong sync password, or the file is damaged".into()))
    }
}

fn hex(b: &[u8]) -> String {
    b.iter().map(|x| format!("{x:02x}")).collect()
}

fn unhex(s: &str) -> Result<Vec<u8>> {
    if !s.len().is_multiple_of(2) {
        return Err(Error::Invalid("bad hex".into()));
    }
    (0..s.len())
        .step_by(2)
        .map(|i| u8::from_str_radix(&s[i..i + 2], 16).map_err(|_| Error::Invalid("bad hex".into())))
        .collect()
}

/// How the key is derived from the sync password. Recorded in `sync.json`
/// so that a change of library defaults can never lock people out; folders
/// made before this was recorded used exactly [`Kdf::default`].
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Kdf {
    pub algorithm: String,
    pub memory_kib: u32,
    pub iterations: u32,
    pub parallelism: u32,
}

impl Default for Kdf {
    /// Argon2id, 19 MiB, 2 passes, 1 lane: the OWASP minimum, and what the
    /// `argon2` crate used by default when sync was first released.
    fn default() -> Self {
        Self { algorithm: "argon2id".into(), memory_kib: 19 * 1024, iterations: 2, parallelism: 1 }
    }
}

impl Kdf {
    fn argon2(&self) -> Result<Argon2<'static>> {
        if self.algorithm != "argon2id" {
            return Err(Error::Invalid(format!(
                "this sync folder uses \"{}\", which this version of tend doesn't know; update tend",
                self.algorithm
            )));
        }
        // Refuse settings that would hang or exhaust memory (a damaged or hostile sync.json).
        if self.memory_kib > 1024 * 1024 || self.iterations > 64 || self.parallelism > 16 {
            return Err(Error::Invalid("this sync folder asks for unreasonable key settings".into()));
        }
        let params = argon2::Params::new(self.memory_kib, self.iterations, self.parallelism, Some(32))
            .map_err(|e| Error::Invalid(format!("key settings: {e}")))?;
        Ok(Argon2::new(argon2::Algorithm::Argon2id, argon2::Version::V0x13, params))
    }
}

// ---- the folder ----

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SyncFolderInfo {
    pub format: u32,
    /// Shared by every device's copy of this profile.
    pub sync_id: String,
    /// The profile's name when sync was set up, to suggest when joining.
    pub name: String,
    salt: String,
    check: String,
    /// Missing in folders made before 0.2: those used `Kdf::default()`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    kdf: Option<Kdf>,
}

impl SyncFolderInfo {
    fn kdf(&self) -> Kdf {
        self.kdf.clone().unwrap_or_default()
    }
}

fn atomic_write(path: &Path, data: &[u8]) -> Result<()> {
    let tmp = path.with_extension("tmp");
    fs::write(&tmp, data)?;
    fs::rename(tmp, path)?;
    Ok(())
}

fn slug(name: &str) -> String {
    let s: String =
        name.chars().map(|c| if c.is_ascii_alphanumeric() { c.to_ascii_lowercase() } else { '-' }).collect();
    let s = s.trim_matches('-').to_string();
    if s.is_empty() {
        "profile".into()
    } else {
        s
    }
}

/// Set up a new sync folder inside `parent`. Returns the folder and its key.
pub fn create_folder(parent: &Path, name: &str, password: &str) -> Result<(PathBuf, SyncFolderInfo, SyncKey)> {
    if !parent.is_dir() {
        return Err(Error::Invalid(format!("folder not found: {}", parent.display())));
    }
    let sync_id = uuid::Uuid::new_v4().to_string();
    let folder = parent.join(format!("tend-{}-{}", slug(name), &sync_id[..8]));
    let mut salt = [0u8; 16];
    OsRng.fill_bytes(&mut salt);
    let kdf = Kdf::default();
    let key = SyncKey::derive(password, &salt, &kdf)?;
    let info = SyncFolderInfo {
        format: FORMAT,
        sync_id,
        name: name.to_string(),
        salt: hex(&salt),
        check: hex(&key.encrypt(CHECK)?),
        kdf: Some(kdf),
    };
    fs::create_dir_all(folder.join("devices"))?;
    atomic_write(&folder.join("sync.json"), serde_json::to_string_pretty(&info)?.as_bytes())?;
    Ok((folder, info, key))
}

/// Read a sync folder's info without a password, e.g. to show its name.
pub fn folder_info(folder: &Path) -> Result<SyncFolderInfo> {
    let path = folder.join("sync.json");
    if !path.exists() {
        return Err(Error::Invalid("this folder isn't a tend sync folder (no sync.json)".into()));
    }
    let info: SyncFolderInfo = serde_json::from_str(&fs::read_to_string(path)?)?;
    if info.format > FORMAT {
        return Err(Error::Invalid("this sync folder was made by a newer version of tend".into()));
    }
    Ok(info)
}

/// Check the password for an existing sync folder and return its key.
pub fn unlock_folder(folder: &Path, password: &str) -> Result<(SyncFolderInfo, SyncKey)> {
    let info = folder_info(folder)?;
    let key = SyncKey::derive(password, &unhex(&info.salt)?, &info.kdf())?;
    key.decrypt(&unhex(&info.check)?).map_err(|_| Error::Invalid("wrong sync password".into()))?;
    Ok((info, key))
}

fn device_file(folder: &Path, device_id: &str) -> PathBuf {
    folder.join("devices").join(format!("{device_id}.tend"))
}

/// Delete this device's snapshot from the folder (used when a profile stops syncing).
pub fn remove_device(folder: &Path, device_id: &str) -> Result<()> {
    let f = device_file(folder, device_id);
    if f.exists() {
        fs::remove_file(f)?;
    }
    Ok(())
}

// ---- snapshots and merging ----

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
struct ListRow {
    id: String,
    name: String,
    color: Option<String>,
    position: i64,
    created_at: String,
    updated_at: String,
    deleted: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
struct TaskRow {
    id: String,
    list_id: Option<String>,
    parent_id: Option<String>,
    title: String,
    notes: String,
    due: Option<String>,
    priority: i64,
    rrule: Option<String>,
    completed_at: Option<String>,
    position: i64,
    created_at: String,
    updated_at: String,
    deleted: bool,
    tags: Vec<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
struct EventRow {
    id: String,
    title: String,
    notes: String,
    location: String,
    start: String,
    end: Option<String>,
    all_day: bool,
    rrule: Option<String>,
    ics_uid: Option<String>,
    created_at: String,
    updated_at: String,
    deleted: bool,
}

fn read_snapshot(path: &Path, key: &SyncKey) -> Result<Snapshot> {
    let snap: Snapshot = serde_json::from_slice(&key.decrypt(&fs::read(path)?)?)?;
    if snap.format > FORMAT {
        return Err(Error::Invalid("made by a newer version of tend; update tend on this device".into()));
    }
    Ok(snap)
}

#[derive(Debug, Serialize, Deserialize)]
struct Snapshot {
    format: u32,
    device_id: String,
    written_at: String,
    lists: Vec<ListRow>,
    tasks: Vec<TaskRow>,
    events: Vec<EventRow>,
}

#[derive(Debug, Default, Clone, Serialize, PartialEq)]
pub struct SyncReport {
    /// Items changed here by other devices' edits.
    pub pulled: usize,
    /// Other devices whose copies were merged.
    pub devices: usize,
    /// Other devices' copies that couldn't be used this time, with why.
    pub skipped: Vec<String>,
    /// Whether this device's copy in the folder was rewritten (it isn't when
    /// nothing changed, so cloud folders don't upload the same data again).
    pub published: bool,
}

impl Snapshot {
    fn same_data(&self, other: &Snapshot) -> bool {
        self.lists == other.lists && self.tasks == other.tasks && self.events == other.events
    }
}

impl Store {
    fn snapshot(&self, device_id: &str) -> Result<Snapshot> {
        let lists = self
            .conn
            .prepare("SELECT id, name, color, position, created_at, updated_at, deleted FROM lists ORDER BY id")?
            .query_map([], |r| {
                Ok(ListRow {
                    id: r.get(0)?,
                    name: r.get(1)?,
                    color: r.get(2)?,
                    position: r.get(3)?,
                    created_at: r.get(4)?,
                    updated_at: r.get(5)?,
                    deleted: r.get(6)?,
                })
            })?
            .collect::<rusqlite::Result<_>>()?;
        let mut tags_st = self.conn.prepare("SELECT tag FROM task_tags WHERE task_id = ?1 ORDER BY tag")?;
        let mut tasks: Vec<TaskRow> = self
            .conn
            .prepare(
                "SELECT id, list_id, parent_id, title, notes, due, priority, rrule, completed_at, \
                 position, created_at, updated_at, deleted FROM tasks ORDER BY id",
            )?
            .query_map([], |r| {
                Ok(TaskRow {
                    id: r.get(0)?,
                    list_id: r.get(1)?,
                    parent_id: r.get(2)?,
                    title: r.get(3)?,
                    notes: r.get(4)?,
                    due: r.get(5)?,
                    priority: r.get(6)?,
                    rrule: r.get(7)?,
                    completed_at: r.get(8)?,
                    position: r.get(9)?,
                    created_at: r.get(10)?,
                    updated_at: r.get(11)?,
                    deleted: r.get(12)?,
                    tags: Vec::new(),
                })
            })?
            .collect::<rusqlite::Result<_>>()?;
        for t in &mut tasks {
            t.tags = tags_st.query_map([&t.id], |r| r.get(0))?.collect::<rusqlite::Result<_>>()?;
        }
        let events = self
            .conn
            .prepare(
                "SELECT id, title, notes, location, start, end, all_day, rrule, ics_uid, \
                 created_at, updated_at, deleted FROM events ORDER BY id",
            )?
            .query_map([], |r| {
                Ok(EventRow {
                    id: r.get(0)?,
                    title: r.get(1)?,
                    notes: r.get(2)?,
                    location: r.get(3)?,
                    start: r.get(4)?,
                    end: r.get(5)?,
                    all_day: r.get(6)?,
                    rrule: r.get(7)?,
                    ics_uid: r.get(8)?,
                    created_at: r.get(9)?,
                    updated_at: r.get(10)?,
                    deleted: r.get(11)?,
                })
            })?
            .collect::<rusqlite::Result<_>>()?;
        Ok(Snapshot {
            format: FORMAT,
            device_id: device_id.to_string(),
            written_at: crate::time::now_stamp(),
            lists,
            tasks,
            events,
        })
    }

    /// `Some(updated_at)` if the row exists here.
    fn local_stamp(&self, table: &str, id: &str) -> Result<Option<String>> {
        use rusqlite::OptionalExtension;
        Ok(self
            .conn
            .query_row(&format!("SELECT updated_at FROM {table} WHERE id = ?1"), [id], |r| r.get(0))
            .optional()?)
    }

    fn newer(&self, table: &str, id: &str, remote: &str) -> Result<bool> {
        Ok(match self.local_stamp(table, id)? {
            None => true,
            Some(local) => remote > local.as_str(),
        })
    }

    fn event_row(&self, id: &str) -> Result<EventRow> {
        Ok(self.conn.query_row(
            "SELECT id, title, notes, location, start, end, all_day, rrule, ics_uid, created_at, updated_at, deleted \
             FROM events WHERE id = ?1",
            [id],
            |r| {
                Ok(EventRow {
                    id: r.get(0)?,
                    title: r.get(1)?,
                    notes: r.get(2)?,
                    location: r.get(3)?,
                    start: r.get(4)?,
                    end: r.get(5)?,
                    all_day: r.get(6)?,
                    rrule: r.get(7)?,
                    ics_uid: r.get(8)?,
                    created_at: r.get(9)?,
                    updated_at: r.get(10)?,
                    deleted: r.get(11)?,
                })
            },
        )?)
    }

    fn put_event(&self, e: &EventRow) -> Result<()> {
        self.conn.execute(
            "INSERT OR REPLACE INTO events (id, title, notes, location, start, end, all_day, rrule, \
             ics_uid, created_at, updated_at, deleted) \
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12)",
            params![
                e.id,
                e.title,
                e.notes,
                e.location,
                e.start,
                e.end,
                e.all_day,
                e.rrule,
                e.ics_uid,
                e.created_at,
                e.updated_at,
                e.deleted
            ],
        )?;
        Ok(())
    }

    /// Merge another device's snapshot. Returns how many items changed.
    fn merge(&self, snap: &Snapshot) -> Result<usize> {
        let tx = self.conn.unchecked_transaction()?;
        let mut changed = 0;
        for l in &snap.lists {
            if self.newer("lists", &l.id, &l.updated_at)? {
                self.conn.execute(
                    "INSERT OR REPLACE INTO lists (id, name, color, position, created_at, updated_at, deleted) \
                     VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7)",
                    params![l.id, l.name, l.color, l.position, l.created_at, l.updated_at, l.deleted],
                )?;
                changed += 1;
            }
        }
        for t in &snap.tasks {
            if self.newer("tasks", &t.id, &t.updated_at)? {
                self.conn.execute(
                    "INSERT OR REPLACE INTO tasks (id, list_id, parent_id, title, notes, due, priority, rrule, \
                     completed_at, position, created_at, updated_at, deleted) \
                     VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13)",
                    params![
                        t.id,
                        t.list_id,
                        t.parent_id,
                        t.title,
                        t.notes,
                        t.due,
                        t.priority,
                        t.rrule,
                        t.completed_at,
                        t.position,
                        t.created_at,
                        t.updated_at,
                        t.deleted
                    ],
                )?;
                self.conn.execute("DELETE FROM task_tags WHERE task_id = ?1", [&t.id])?;
                for tag in &t.tags {
                    self.conn.execute(
                        "INSERT OR IGNORE INTO task_tags (task_id, tag) VALUES (?1, ?2)",
                        params![t.id, tag],
                    )?;
                }
                changed += 1;
            }
        }
        for e in &snap.events {
            if self.newer("events", &e.id, &e.updated_at)? {
                // Two devices importing the same .ics make two rows with one
                // calendar UID. Every device settles on the smaller id, keeping
                // whichever copy was edited last.
                if let Some(uid) = &e.ics_uid {
                    if let Some(other) = self.event_id_by_uid(uid)? {
                        if other != e.id {
                            if e.id > other {
                                continue; // ours wins; the other device adopts it
                            }
                            let mine = self.event_row(&other)?;
                            self.conn.execute("DELETE FROM events WHERE id = ?1", [&other])?;
                            let row = if mine.updated_at > e.updated_at {
                                // Our edit is newer: keep it under the winning id,
                                // stamped now so other devices take it.
                                EventRow { id: e.id.clone(), updated_at: crate::time::now_stamp(), ..mine }
                            } else {
                                e.clone()
                            };
                            self.put_event(&row)?;
                            changed += 1;
                            continue;
                        }
                    }
                }
                self.put_event(e)?;
                changed += 1;
            }
        }
        tx.commit()?;
        Ok(changed)
    }

    /// Pull every other device's changes from `folder`, then publish ours.
    pub fn sync_folder(&self, folder: &Path, key: &SyncKey, device_id: &str) -> Result<SyncReport> {
        folder_info(folder)?;
        let dir = folder.join("devices");
        fs::create_dir_all(&dir)?;
        let mut report = SyncReport::default();
        for entry in fs::read_dir(&dir)? {
            let path = entry?.path();
            if path.extension().and_then(|e| e.to_str()) != Some("tend") {
                continue;
            }
            let name = path.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
            if path.file_stem().and_then(|s| s.to_str()) == Some(device_id) {
                continue;
            }
            // A file can't be used if the sync tool is still writing it, it is
            // damaged, or it was made with another password or a newer tend.
            // It is retried next time and reported, never silently ignored.
            match read_snapshot(&path, key) {
                Ok(snap) => {
                    report.devices += 1;
                    report.pulled += self.merge(&snap)?;
                }
                Err(e) => report.skipped.push(format!("{name}: {e}")),
            }
        }
        let mine = self.snapshot(device_id)?;
        let own = device_file(folder, device_id);
        let unchanged = read_snapshot(&own, key).is_ok_and(|old| old.same_data(&mine));
        if !unchanged {
            let plain = serde_json::to_vec(&mine)?;
            atomic_write(&own, &key.encrypt(&plain)?)?;
            report.published = true;
        }
        Ok(report)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{EventInput, TaskInput};

    fn task(s: &Store, title: &str) -> String {
        s.create_task(TaskInput { title: title.into(), ..Default::default() }).unwrap().id
    }

    #[test]
    fn wrong_password_and_short_password() {
        let dir = tempfile::tempdir().unwrap();
        assert!(create_folder(dir.path(), "Work", "short").is_err());
        let (folder, info, _) = create_folder(dir.path(), "Work stuff", "correct horse").unwrap();
        assert!(folder.file_name().unwrap().to_str().unwrap().starts_with("tend-work-stuff-"));
        assert!(unlock_folder(&folder, "wrong password").is_err());
        let (again, _) = unlock_folder(&folder, "correct horse").unwrap();
        assert_eq!(again.sync_id, info.sync_id);
        assert!(folder_info(dir.path()).is_err());
    }

    #[test]
    fn two_devices_merge_offline_edits() {
        let dir = tempfile::tempdir().unwrap();
        let (folder, _, key) = create_folder(dir.path(), "Home", "correct horse").unwrap();
        let a = Store::open_in_memory().unwrap();
        let b = Store::open_in_memory().unwrap();

        // A creates things and syncs; B joins and pulls them.
        let shared = task(&a, "Shared task");
        let gone = task(&a, "Will be deleted");
        a.create_event(EventInput { title: "Party".into(), start: "2026-12-31T20:00".into(), ..Default::default() })
            .unwrap();
        a.sync_folder(&folder, &key, "A").unwrap();
        let r = b.sync_folder(&folder, &key, "B").unwrap();
        assert_eq!((r.pulled, r.devices, r.skipped.len(), r.published), (3, 1, 0, true));
        assert_eq!(b.tasks(None, true).unwrap().len(), 2);

        // Both edit offline: different items, plus the same item.
        std::thread::sleep(std::time::Duration::from_millis(5));
        let only_a = task(&a, "Added on A");
        a.update_task(&shared, TaskInput { title: "Renamed on A".into(), ..Default::default() }).unwrap();
        std::thread::sleep(std::time::Duration::from_millis(5));
        let only_b = task(&b, "Added on B");
        b.delete_task(&gone).unwrap();
        b.update_task(
            &shared,
            TaskInput { title: "Renamed on B".into(), tags: vec!["x".into()], ..Default::default() },
        )
        .unwrap();

        a.sync_folder(&folder, &key, "A").unwrap();
        b.sync_folder(&folder, &key, "B").unwrap();
        a.sync_folder(&folder, &key, "A").unwrap();

        for s in [&a, &b] {
            let titles: Vec<String> = s.tasks(None, true).unwrap().into_iter().map(|t| t.title).collect();
            assert!(titles.contains(&"Added on A".to_string()));
            assert!(titles.contains(&"Added on B".to_string()));
            assert!(!titles.contains(&"Will be deleted".to_string()));
            // The later edit of the same task wins, tags included.
            let t = s.task(&shared).unwrap();
            assert_eq!(t.title, "Renamed on B");
            assert_eq!(t.tags, vec!["x"]);
            assert!(s.task(&only_a).is_ok() && s.task(&only_b).is_ok());
            assert_eq!(s.events_between("2026-12-31", "2027-01-01").unwrap().len(), 1);
        }
        // Nothing left to pull once both are in step.
        assert_eq!(b.sync_folder(&folder, &key, "B").unwrap().pulled, 0);
    }

    #[test]
    fn pinned_key_settings_match_the_original_defaults() {
        // Folders made by 0.1 have no kdf field and were derived with Argon2::default().
        let salt = [7u8; 16];
        let mut old = [0u8; 32];
        Argon2::default().hash_password_into(b"correct horse", &salt, &mut old).unwrap();
        assert_eq!(SyncKey::derive("correct horse", &salt, &Kdf::default()).unwrap().0, old);
        // And such a folder still unlocks.
        let dir = tempfile::tempdir().unwrap();
        let (folder, _, _) = create_folder(dir.path(), "Old", "correct horse").unwrap();
        let path = folder.join("sync.json");
        let mut v: serde_json::Value = serde_json::from_str(&fs::read_to_string(&path).unwrap()).unwrap();
        assert!(v.get("kdf").is_some());
        v.as_object_mut().unwrap().remove("kdf");
        fs::write(&path, v.to_string()).unwrap();
        assert!(unlock_folder(&folder, "correct horse").is_ok());
        // Unknown or absurd settings are refused rather than run.
        v["kdf"] = serde_json::json!({"algorithm": "scrypt", "memory_kib": 1, "iterations": 1, "parallelism": 1});
        fs::write(&path, v.to_string()).unwrap();
        assert!(unlock_folder(&folder, "correct horse").err().unwrap().to_string().contains("scrypt"));
        v["kdf"] =
            serde_json::json!({"algorithm": "argon2id", "memory_kib": 99999999, "iterations": 1, "parallelism": 1});
        fs::write(&path, v.to_string()).unwrap();
        assert!(unlock_folder(&folder, "correct horse").is_err());
    }

    #[test]
    fn same_calendar_on_two_devices_converges() {
        let dir = tempfile::tempdir().unwrap();
        let (folder, _, key) = create_folder(dir.path(), "Home", "correct horse").unwrap();
        let (a, b) = (Store::open_in_memory().unwrap(), Store::open_in_memory().unwrap());
        let ics = "BEGIN:VCALENDAR\r\nBEGIN:VEVENT\r\nUID:same\r\nSUMMARY:Holiday\r\nDTSTART;VALUE=DATE:20261225\r\nEND:VEVENT\r\nEND:VCALENDAR\r\n";
        a.import_ics(ics).unwrap();
        b.import_ics(ics).unwrap();
        let round = || {
            for _ in 0..2 {
                a.sync_folder(&folder, &key, "A").unwrap();
                b.sync_folder(&folder, &key, "B").unwrap();
            }
        };
        let only = |s: &Store| {
            let v = s.events_between("2026-12-25", "2026-12-26").unwrap();
            assert_eq!(v.len(), 1);
            v[0].event.clone()
        };
        round();
        assert_eq!(only(&a).id, only(&b).id);
        // Whichever device made the losing row, its later edit survives.
        std::thread::sleep(std::time::Duration::from_millis(5));
        let id = only(&a).id;
        a.update_event(
            &id,
            EventInput { title: "Christmas".into(), start: "2026-12-25".into(), all_day: true, ..Default::default() },
        )
        .unwrap();
        round();
        assert_eq!(only(&b).title, "Christmas");
        std::thread::sleep(std::time::Duration::from_millis(5));
        b.update_event(
            &id,
            EventInput { title: "Xmas".into(), start: "2026-12-25".into(), all_day: true, ..Default::default() },
        )
        .unwrap();
        round();
        assert_eq!(only(&a).title, "Xmas");
    }

    #[test]
    fn unchanged_data_is_not_rewritten_and_bad_files_are_reported() {
        let dir = tempfile::tempdir().unwrap();
        let (folder, _, key) = create_folder(dir.path(), "Home", "correct horse").unwrap();
        let s = Store::open_in_memory().unwrap();
        task(&s, "One");
        assert!(s.sync_folder(&folder, &key, "A").unwrap().published);
        let before = fs::read(folder.join("devices/A.tend")).unwrap();
        let r = s.sync_folder(&folder, &key, "A").unwrap();
        assert!(!r.published);
        assert_eq!(before, fs::read(folder.join("devices/A.tend")).unwrap());
        task(&s, "Two");
        assert!(s.sync_folder(&folder, &key, "A").unwrap().published);

        fs::write(folder.join("devices/broken.tend"), b"TEND1 not really").unwrap();
        let other = SyncKey::derive("another password", &[1u8; 16], &Kdf::default()).unwrap();
        Store::open_in_memory().unwrap().sync_folder(&folder, &other, "C").unwrap();
        let r = s.sync_folder(&folder, &key, "A").unwrap();
        assert_eq!(r.skipped.len(), 2, "{:?}", r.skipped);
        assert!(r.skipped.iter().any(|m| m.starts_with("broken.tend")));
        assert!(r.skipped.iter().any(|m| m.starts_with("C.tend") && m.contains("password")));

        // A snapshot from a newer tend is refused, not half-understood.
        let newer = serde_json::json!({"format": 99, "device_id": "D", "written_at": "x", "lists": [], "tasks": [], "events": []});
        fs::write(folder.join("devices/D.tend"), key.encrypt(newer.to_string().as_bytes()).unwrap()).unwrap();
        let r = s.sync_folder(&folder, &key, "A").unwrap();
        assert!(r.skipped.iter().any(|m| m.starts_with("D.tend") && m.contains("newer version")));
    }

    #[test]
    fn files_in_folder_are_not_readable() {
        let dir = tempfile::tempdir().unwrap();
        let (folder, _, key) = create_folder(dir.path(), "Private", "correct horse").unwrap();
        let s = Store::open_in_memory().unwrap();
        task(&s, "secret dentist appointment");
        s.sync_folder(&folder, &key, "A").unwrap();
        let raw = fs::read(folder.join("devices/A.tend")).unwrap();
        assert!(!String::from_utf8_lossy(&raw).contains("dentist"));
        remove_device(&folder, "A").unwrap();
        assert!(!folder.join("devices/A.tend").exists());
    }
}
