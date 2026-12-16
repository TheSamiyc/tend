//! Folder sync for profiles.
//!
//! A synced profile lives in a folder that some other tool keeps in step
//! between devices (Google Drive, OneDrive, Syncthing, a USB stick...):
//!
//! ```text
//! <folder>/sync.json              salt + password check, no data
//! <folder>/devices/<device>.tend  one encrypted snapshot per device
//! <folder>/keys/<device>.tend     AI connections the person chose to sync (side file)
//! ```
//!
//! Each device only ever writes its own file, so the sync tool never sees
//! two devices editing the same file. To sync, a device merges every other
//! device's snapshot into its database field by field (see `merge.rs`: the
//! latest edit of each field wins, deletions are edits too, and conflicting
//! edits are logged), then writes its own snapshot. Edits to different items,
//! or to different fields of one item, on two offline devices all survive.
//!
//! Snapshot format 2 gives every field its own stamp. Format 1
//! files from older versions are still read; older versions can't read
//! format 2, and report such files as "made by a newer version of tend".
//!
//! Snapshots are encrypted with XChaCha20-Poly1305 using a key derived from
//! the sync password with Argon2id. The folder never holds readable data.

use std::collections::{BTreeMap, HashMap};
use std::fs;
use std::io;
use std::path::{Path, PathBuf};

use argon2::Argon2;
use chacha20poly1305::aead::rand_core::RngCore;
use chacha20poly1305::aead::{Aead, AeadCore, KeyInit, OsRng};
use chacha20poly1305::{XChaCha20Poly1305, XNonce};
use rusqlite::{params, OptionalExtension};
use serde::{Deserialize, Serialize};
use serde_json::Value as Json;

use crate::merge::{self, Field, Rows, Stamp};
use crate::{Error, Result, Store};

const MAGIC: &[u8] = b"TEND1";
const CHECK: &[u8] = b"tend sync check";
/// The sync folder's layout (`sync.json`, `devices/`).
const FORMAT: u32 = 1;
/// What's inside each device's file. 2: every field carries its own stamp.
const SNAPSHOT_FORMAT: u32 = 2;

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

/// Kinds of side files (see `read_side_files`).
pub const SIDE_KINDS: &[&str] = &["keys", "layouts", "look"];

/// Delete this device's snapshot and side files from the folder (used when
/// a profile stops syncing).
pub fn remove_device(folder: &Path, device_id: &str) -> Result<()> {
    let side = SIDE_KINDS.iter().map(|k| folder.join(k).join(format!("{device_id}.tend")));
    for f in std::iter::once(device_file(folder, device_id)).chain(side) {
        if f.exists() {
            fs::remove_file(f)?;
        }
    }
    Ok(())
}

// ---- snapshots ----

/// Format 1 snapshots (tend 0.1) held whole rows with one
/// `updated_at` each. They are still read, so a device that hasn't been
/// updated yet keeps syncing: each of its fields counts as edited at the
/// row's `updated_at`.
#[derive(Deserialize)]
struct SnapshotV1 {
    device_id: String,
    written_at: String,
    #[serde(default)]
    lists: Vec<BTreeMap<String, Json>>,
    #[serde(default)]
    tasks: Vec<BTreeMap<String, Json>>,
    #[serde(default)]
    events: Vec<BTreeMap<String, Json>>,
}

impl SnapshotV1 {
    fn rows(self) -> Rows {
        let mut out = Rows::new();
        for (tbl, rows) in [("lists", self.lists), ("tasks", self.tasks), ("events", self.events)] {
            let table = out.entry(tbl.to_string()).or_default();
            for mut row in rows {
                let Some(Json::String(id)) = row.remove("id") else { continue };
                let updated = row.remove("updated_at").and_then(|v| v.as_str().map(merge::ms_of)).unwrap_or(0);
                let stamp = Stamp { ms: updated, n: 0, dev: self.device_id.clone() };
                let fields = row
                    .into_iter()
                    .map(|(k, v)| (k, Field { value: merge::normalize(v), stamp: stamp.clone(), base: None }))
                    .collect();
                table.insert(id, fields);
            }
        }
        out
    }
}

/// Format 2: every field with its own stamp.
#[derive(Debug, Serialize, Deserialize, PartialEq)]
struct SnapshotV2 {
    format: u32,
    /// The database schema of the device that wrote it.
    schema: i64,
    device_id: String,
    #[serde(default)]
    device_name: String,
    written_at: String,
    /// Devices named in stamps, which refer to them by position.
    devices: Vec<String>,
    /// table → id → field → `[value, stamp]` or `[value, stamp, base]`, with
    /// stamps written `ms.counter.device-position`.
    tables: BTreeMap<String, BTreeMap<String, BTreeMap<String, Vec<Json>>>>,
}

impl SnapshotV2 {
    fn new(device_id: &str, device_name: &str, rows: &Rows) -> Self {
        let mut devices: Vec<String> = Vec::new();
        let mut index: HashMap<String, usize> = HashMap::new();
        let mut enc = |s: &Stamp| {
            let i = *index.entry(s.dev.clone()).or_insert_with(|| {
                devices.push(s.dev.clone());
                devices.len() - 1
            });
            Json::String(format!("{}.{}.{}", s.ms, s.n, i))
        };
        let mut tables = BTreeMap::new();
        for (tbl, ids) in rows {
            let t: &mut BTreeMap<_, _> = tables.entry(tbl.clone()).or_default();
            for (id, fields) in ids {
                let mut out = BTreeMap::new();
                for (name, f) in fields {
                    let mut v = vec![f.value.clone(), enc(&f.stamp)];
                    if let Some(b) = &f.base {
                        v.push(enc(b));
                    }
                    out.insert(name.clone(), v);
                }
                t.insert(id.clone(), out);
            }
        }
        SnapshotV2 {
            format: SNAPSHOT_FORMAT,
            schema: Store::schema_version(),
            device_id: device_id.to_string(),
            device_name: device_name.to_string(),
            written_at: crate::time::now_stamp(),
            devices,
            tables,
        }
    }

    fn rows(self) -> Result<Rows> {
        let devices = self.devices;
        let dec = |v: &Json| -> Result<Stamp> {
            let bad = || Error::Invalid("damaged snapshot (bad stamp)".into());
            let s = v.as_str().ok_or_else(bad)?;
            let mut p = s.splitn(3, '.');
            let ms = p.next().and_then(|x| x.parse().ok()).ok_or_else(bad)?;
            let n = p.next().and_then(|x| x.parse().ok()).ok_or_else(bad)?;
            let i: usize = p.next().and_then(|x| x.parse().ok()).ok_or_else(bad)?;
            Ok(Stamp { ms, n, dev: devices.get(i).ok_or_else(bad)?.clone() })
        };
        let mut out = Rows::new();
        for (tbl, ids) in self.tables {
            let t = out.entry(tbl).or_default();
            for (id, fields) in ids {
                let mut row = BTreeMap::new();
                for (name, mut v) in fields {
                    if v.len() < 2 {
                        return Err(Error::Invalid("damaged snapshot (bad field)".into()));
                    }
                    let base = v.get(2).map(&dec).transpose()?;
                    let stamp = dec(&v[1])?;
                    row.insert(name, Field { value: merge::normalize(v.swap_remove(0)), stamp, base });
                }
                t.insert(id, row);
            }
        }
        Ok(out)
    }

    fn same_data(&self, other: &SnapshotV2) -> bool {
        self.device_name == other.device_name && self.devices == other.devices && self.tables == other.tables
    }
}

/// Another device's snapshot, read and checked.
struct Incoming {
    format: u32,
    device_id: String,
    device_name: String,
    written_at: String,
    rows: Rows,
}

fn decrypt_json(path: &Path, key: &SyncKey) -> Result<Json> {
    Ok(serde_json::from_slice(&key.decrypt(&fs::read(path)?)?)?)
}

// ---- side files ----
//
// Small encrypted files beside the snapshots, one per device:
// `<folder>/<kind>/<device>.tend`, sealed with the folder's key like the
// snapshots. Older versions of tend never look in these folders.

fn side_dir(folder: &Path, kind: &str) -> Result<PathBuf> {
    if kind.is_empty() || kind == "devices" || !kind.chars().all(|c| c.is_ascii_lowercase()) {
        return Err(Error::Invalid(format!("bad side file kind {kind:?}")));
    }
    Ok(folder.join(kind))
}

/// The other devices' side files, by device id, and the ones that couldn't be read.
pub type SideFiles = (Vec<(String, Json)>, Vec<String>);

/// The `kind` files of the other devices in `folder`, decrypted, and a
/// problem for each one that couldn't be read (still being written by the
/// sync tool, damaged, or made with another password).
pub fn read_side_files(folder: &Path, kind: &str, key: &SyncKey, own_device: &str) -> Result<SideFiles> {
    let dir = side_dir(folder, kind)?;
    let (mut found, mut problems) = (Vec::new(), Vec::new());
    let mut paths: Vec<PathBuf> = match fs::read_dir(&dir) {
        Ok(entries) => entries.map(|e| e.map(|e| e.path())).collect::<io::Result<_>>()?,
        Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok((found, problems)),
        Err(e) => return Err(e.into()),
    };
    paths.sort();
    for path in paths {
        if path.extension().and_then(|e| e.to_str()) != Some("tend") {
            continue;
        }
        let stem = path.file_stem().and_then(|s| s.to_str()).unwrap_or_default().to_string();
        if stem == own_device {
            continue;
        }
        match decrypt_json(&path, key) {
            Ok(v) => found.push((stem, v)),
            Err(e) => problems.push(format!("{kind}/{stem}.tend: {e}")),
        }
    }
    Ok((found, problems))
}

/// This device's `kind` file, if there is one that can be read.
pub fn read_own_side_file(folder: &Path, kind: &str, key: &SyncKey, device_id: &str) -> Result<Option<Json>> {
    let path = side_dir(folder, kind)?.join(format!("{device_id}.tend"));
    if !path.exists() {
        return Ok(None);
    }
    Ok(decrypt_json(&path, key).ok())
}

/// Write this device's `kind` file. Returns false, writing nothing, when it
/// already holds `value`, so cloud tools don't upload it again and again.
pub fn write_side_file(folder: &Path, kind: &str, key: &SyncKey, device_id: &str, value: &Json) -> Result<bool> {
    if read_own_side_file(folder, kind, key, device_id)?.as_ref() == Some(value) {
        return Ok(false);
    }
    let dir = side_dir(folder, kind)?;
    fs::create_dir_all(&dir)?;
    atomic_write(&dir.join(format!("{device_id}.tend")), &key.encrypt(&serde_json::to_vec(value)?)?)?;
    Ok(true)
}

fn read_snapshot(path: &Path, key: &SyncKey) -> Result<Incoming> {
    let raw = decrypt_json(path, key)?;
    let format = raw.get("format").and_then(Json::as_u64).unwrap_or(1) as u32;
    if format > SNAPSHOT_FORMAT {
        return Err(Error::Invalid("made by a newer version of tend; update tend on this device".into()));
    }
    if format < 2 {
        let v1: SnapshotV1 = serde_json::from_value(raw)?;
        let (device_id, written_at) = (v1.device_id.clone(), v1.written_at.clone());
        return Ok(Incoming { format, device_id, device_name: String::new(), written_at, rows: v1.rows() });
    }
    let v2: SnapshotV2 = serde_json::from_value(raw)?;
    let (device_id, device_name, written_at) = (v2.device_id.clone(), v2.device_name.clone(), v2.written_at.clone());
    Ok(Incoming { format, device_id, device_name, written_at, rows: v2.rows()? })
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
    /// Fields that two devices changed without seeing each other's edit.
    pub conflicts: usize,
}

/// One sync attempt, for the profile's sync history.
#[derive(Debug, Clone, Serialize, PartialEq)]
pub struct SyncRun {
    pub at: String,
    pub pulled: i64,
    pub devices: i64,
    pub published: bool,
    pub conflicts: i64,
    /// Other devices' copies that couldn't be used, with why.
    pub problems: Vec<String>,
    /// Why the whole sync failed, if it did.
    pub error: Option<String>,
}

/// Another device seen in the sync folder.
#[derive(Debug, Clone, Serialize, PartialEq)]
pub struct SyncDevice {
    pub id: String,
    /// The name it gave itself; empty for older versions of tend.
    pub name: String,
    /// When it last wrote its copy.
    pub written_at: String,
    /// When this device last merged that copy.
    pub merged_at: String,
    /// Below 2: the device runs an older tend that merges whole items.
    pub format: u32,
}

/// A field two devices changed without seeing each other's edit.
#[derive(Debug, Clone, Serialize, PartialEq)]
pub struct SyncConflict {
    pub at: String,
    /// "list", "task" or "event".
    pub kind: String,
    pub item_id: String,
    /// The item's current title or name.
    pub title: String,
    pub field: String,
    pub kept: String,
    pub lost: String,
}

/// A stored value as a person would read it.
fn display(text: &str) -> String {
    match serde_json::from_str::<Json>(text) {
        Ok(Json::Null) => String::new(),
        Ok(Json::String(s)) => s,
        Ok(Json::Array(a)) => {
            a.iter().map(|v| v.as_str().map(str::to_string).unwrap_or(v.to_string())).collect::<Vec<_>>().join(", ")
        }
        Ok(v) => v.to_string(),
        Err(_) => text.to_string(),
    }
}

/// Size and modification time of a file, or "" if it can't be read.
fn fingerprint(path: &Path) -> String {
    fs::metadata(path)
        .ok()
        .and_then(|m| {
            let t = m.modified().ok()?.duration_since(std::time::UNIX_EPOCH).ok()?;
            Some(format!("{}:{}", m.len(), t.as_nanos()))
        })
        .unwrap_or_default()
}

/// What this device's copy looked like when it was last written or checked.
fn publish_mark(own: &Path, device_name: &str) -> String {
    format!("{}|{}|{}", own.display(), fingerprint(own), device_name)
}

const KEEP_RUNS: i64 = 100;
const KEEP_CONFLICTS: i64 = 500;

impl Store {
    /// Run `f` in a transaction that holds the write lock from the start, so
    /// no other writer (the MCP server) slips in between reading and writing.
    fn immediate<T>(&self, f: impl FnOnce() -> Result<T>) -> Result<T> {
        self.conn.execute_batch("BEGIN IMMEDIATE")?;
        let out = f().and_then(|v| {
            self.conn.execute_batch("COMMIT")?;
            Ok(v)
        });
        if out.is_err() {
            let _ = self.conn.execute_batch("ROLLBACK");
        }
        out
    }

    fn log_run(&self, report: Option<&SyncReport>, error: Option<&str>) -> Result<()> {
        let r = report.cloned().unwrap_or_default();
        self.conn.execute(
            "INSERT INTO sync_runs (at, pulled, devices, published, conflicts, problems, error) \
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7)",
            params![
                crate::time::now_stamp(),
                r.pulled as i64,
                r.devices as i64,
                r.published,
                r.conflicts as i64,
                serde_json::to_string(&r.skipped)?,
                error
            ],
        )?;
        self.conn.execute(
            "DELETE FROM sync_runs WHERE rowid NOT IN (SELECT rowid FROM sync_runs ORDER BY rowid DESC LIMIT ?1)",
            [KEEP_RUNS],
        )?;
        Ok(())
    }

    fn published_mark(&self) -> Result<Option<String>> {
        Ok(self.conn.query_row("SELECT v FROM sync_meta WHERE k = 'published'", [], |r| r.get(0)).optional()?)
    }

    /// Recent sync attempts, newest first.
    pub fn sync_history(&self, limit: usize) -> Result<Vec<SyncRun>> {
        let mut st = self.conn.prepare(
            "SELECT at, pulled, devices, published, conflicts, problems, error FROM sync_runs \
             ORDER BY rowid DESC LIMIT ?1",
        )?;
        let rows = st.query_map([limit as i64], |r| {
            let problems: String = r.get(5)?;
            Ok(SyncRun {
                at: r.get(0)?,
                pulled: r.get(1)?,
                devices: r.get(2)?,
                published: r.get(3)?,
                conflicts: r.get(4)?,
                problems: serde_json::from_str(&problems).unwrap_or_default(),
                error: r.get(6)?,
            })
        })?;
        Ok(rows.collect::<rusqlite::Result<_>>()?)
    }

    /// Other devices that share this profile, most recently heard from first.
    pub fn sync_devices(&self) -> Result<Vec<SyncDevice>> {
        let mut st = self
            .conn
            .prepare("SELECT device, name, written_at, merged_at, format FROM sync_devices ORDER BY written_at DESC")?;
        let rows = st.query_map([], |r| {
            Ok(SyncDevice {
                id: r.get(0)?,
                name: r.get(1)?,
                written_at: r.get(2)?,
                merged_at: r.get(3)?,
                format: r.get(4)?,
            })
        })?;
        Ok(rows.collect::<rusqlite::Result<_>>()?)
    }

    /// Forget a device (after its copy was removed from the folder).
    pub fn forget_sync_device(&self, device: &str) -> Result<()> {
        self.conn.execute("DELETE FROM sync_devices WHERE device = ?1", [device])?;
        Ok(())
    }

    /// Recent conflicts, newest first.
    pub fn sync_conflicts(&self, limit: usize) -> Result<Vec<SyncConflict>> {
        let mut st = self.conn.prepare(
            "SELECT c.at, c.tbl, c.item, c.field, c.kept, c.lost, \
                    COALESCE(t.title, e.title, l.name, h.name, tt.title, g.title, n.title, '') \
             FROM sync_conflicts c \
             LEFT JOIN tasks t ON c.tbl = 'tasks' AND t.id = c.item \
             LEFT JOIN events e ON c.tbl = 'events' AND e.id = c.item \
             LEFT JOIN lists l ON c.tbl = 'lists' AND l.id = c.item \
             LEFT JOIN habits h ON h.id = CASE c.tbl WHEN 'habits' THEN c.item \
                 WHEN 'habit_entries' THEN substr(c.item, 1, instr(c.item, ':') - 1) END \
             LEFT JOIN time_entries te ON c.tbl = 'time_entries' AND te.id = c.item \
             LEFT JOIN notes n ON c.tbl = 'notes' AND n.id = c.item \
             LEFT JOIN goal_milestones gm ON c.tbl = 'goal_milestones' AND gm.id = c.item \
             LEFT JOIN goals g ON g.id = CASE c.tbl WHEN 'goals' THEN c.item WHEN 'goal_milestones' THEN gm.goal_id END \
             LEFT JOIN tasks tt ON tt.id = te.task_id \
             ORDER BY c.rowid DESC LIMIT ?1",
        )?;
        let rows = st.query_map([limit as i64], |r| {
            let tbl: String = r.get(1)?;
            Ok(SyncConflict {
                at: r.get(0)?,
                kind: match tbl.as_str() {
                    "habit_entries" => "habit entry".to_string(),
                    "habit_schedules" => "habit schedule".to_string(),
                    "time_entries" => "time entry".to_string(),
                    "goal_milestones" => "milestone".to_string(),
                    t => t.trim_end_matches('s').to_string(),
                },
                item_id: r.get(2)?,
                field: r.get(3)?,
                kept: display(&r.get::<_, String>(4)?),
                lost: display(&r.get::<_, String>(5)?),
                title: r.get(6)?,
            })
        })?;
        Ok(rows.collect::<rusqlite::Result<_>>()?)
    }

    /// Pull every other device's changes from `folder`, then publish ours.
    pub fn sync_folder(&self, folder: &Path, key: &SyncKey, device_id: &str) -> Result<SyncReport> {
        self.sync_folder_named(folder, key, device_id, "")
    }

    /// [`Store::sync_folder`], with a name other devices can show for this one.
    /// Every attempt, failed or not, goes in the sync history.
    pub fn sync_folder_named(
        &self,
        folder: &Path,
        key: &SyncKey,
        device_id: &str,
        device_name: &str,
    ) -> Result<SyncReport> {
        let out = self.sync_inner(folder, key, device_id, device_name);
        match &out {
            Ok(r) => self.log_run(Some(r), None)?,
            Err(e) => {
                let _ = self.log_run(None, Some(&e.to_string()));
            }
        }
        out
    }

    fn sync_inner(&self, folder: &Path, key: &SyncKey, device_id: &str, device_name: &str) -> Result<SyncReport> {
        folder_info(folder)?;
        let dir = folder.join("devices");
        fs::create_dir_all(&dir)?;
        let mut report = SyncReport::default();
        let mut incoming = Vec::new();
        let mut names: Vec<PathBuf> = fs::read_dir(&dir)?.map(|e| e.map(|e| e.path())).collect::<io::Result<_>>()?;
        names.sort();
        for path in names {
            if path.extension().and_then(|e| e.to_str()) != Some("tend") {
                continue;
            }
            let stem = path.file_stem().and_then(|s| s.to_str()).unwrap_or_default().to_string();
            if stem == device_id {
                continue;
            }
            // Unchanged since it was last merged: nothing new in it.
            let fp = fingerprint(&path);
            let same: Option<i64> = self
                .conn
                .query_row("SELECT 1 FROM sync_devices WHERE device = ?1 AND file = ?2", params![stem, fp], |r| {
                    r.get(0)
                })
                .optional()?;
            if same.is_some() && !fp.is_empty() {
                report.devices += 1;
                continue;
            }
            // A file can't be used if the sync tool is still writing it, it is
            // damaged, or it was made with another password or a newer tend.
            // It is retried next time and reported, never silently ignored.
            match read_snapshot(&path, key) {
                Ok(s) => incoming.push((s, fp)),
                Err(e) => {
                    let name = path.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
                    report.skipped.push(format!("{name}: {e}"));
                }
            }
        }
        let own = device_file(folder, device_id);
        let conflicts_before: i64 = self.conn.query_row("SELECT COUNT(*) FROM sync_conflicts", [], |r| r.get(0))?;
        let conflicts_seen: i64 =
            self.conn.query_row("SELECT COALESCE(MAX(rowid), 0) FROM sync_conflicts", [], |r| r.get(0))?;
        let mine = self.immediate(|| {
            let mut shadow = self.load_shadow()?;
            self.refresh_shadow(&mut shadow, device_id)?;
            let now = crate::time::now_stamp();
            for (s, fp) in &incoming {
                // Any copy can be merged, even a stale duplicate a cloud tool
                // made ("A (1).tend"): older stamps simply lose.
                report.devices += 1;
                // A copy merged before and not rewritten since has nothing new.
                let seen: Option<String> = self
                    .conn
                    .query_row("SELECT written_at FROM sync_devices WHERE device = ?1", [&s.device_id], |r| r.get(0))
                    .optional()?;
                if seen.as_deref() != Some(s.written_at.as_str()) {
                    report.pulled += self.merge_rows(&mut shadow, &s.device_id, &s.rows)?;
                }
                self.conn.execute(
                    "INSERT INTO sync_devices (device, name, written_at, merged_at, format, file) \
                     VALUES (?1, ?2, ?3, ?4, ?5, ?6) ON CONFLICT (device) DO UPDATE SET name = excluded.name, \
                     written_at = excluded.written_at, merged_at = excluded.merged_at, \
                     format = excluded.format, file = excluded.file",
                    params![s.device_id, s.device_name, s.written_at, now, s.format, fp],
                )?;
            }
            if self.repair_subtasks()? + self.repair_timers()? + self.rescue_note_conflicts(conflicts_seen)? > 0 {
                self.refresh_shadow(&mut shadow, device_id)?;
            }
            self.conn.execute(
                "DELETE FROM sync_conflicts WHERE rowid NOT IN \
                 (SELECT rowid FROM sync_conflicts ORDER BY rowid DESC LIMIT ?1)",
                [KEEP_CONFLICTS],
            )?;
            // Nothing changed and our copy is as we left it: skip rebuilding it.
            if !shadow.changed && self.published_mark()? == Some(publish_mark(&own, device_name)) {
                return Ok(None);
            }
            Ok(Some(SnapshotV2::new(device_id, device_name, &Store::shadow_rows(&shadow))))
        })?;
        let conflicts_after: i64 = self.conn.query_row("SELECT COUNT(*) FROM sync_conflicts", [], |r| r.get(0))?;
        report.conflicts = (conflicts_after - conflicts_before).max(0) as usize;
        let Some(mine) = mine else { return Ok(report) };
        let unchanged = decrypt_json(&own, key)
            .ok()
            .and_then(|v| serde_json::from_value::<SnapshotV2>(v).ok())
            .is_some_and(|old| old.same_data(&mine));
        if !unchanged {
            atomic_write(&own, &key.encrypt(&serde_json::to_vec(&mine)?)?)?;
            report.published = true;
        }
        self.conn.execute(
            "INSERT OR REPLACE INTO sync_meta (k, v) VALUES ('published', ?1)",
            [publish_mark(&own, device_name)],
        )?;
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

    /// An edit as the app makes it: the value and `updated_at` now.
    fn set(s: &Store, tbl: &str, id: &str, col: &str, value: &str) {
        std::thread::sleep(std::time::Duration::from_millis(3));
        s.conn
            .execute(
                &format!("UPDATE {tbl} SET {col} = ?2, updated_at = ?3 WHERE id = ?1"),
                params![id, value, crate::time::now_stamp()],
            )
            .unwrap();
    }

    fn get(s: &Store, tbl: &str, id: &str, col: &str) -> Option<String> {
        s.conn.query_row(&format!("SELECT {col} FROM {tbl} WHERE id = ?1"), [id], |r| r.get(0)).unwrap()
    }

    fn pair() -> (tempfile::TempDir, PathBuf, SyncKey, Store, Store) {
        let dir = tempfile::tempdir().unwrap();
        let (folder, _, key) = create_folder(dir.path(), "Home", "correct horse").unwrap();
        (dir, folder, key, Store::open_in_memory().unwrap(), Store::open_in_memory().unwrap())
    }

    fn round(folder: &Path, key: &SyncKey, a: &Store, b: &Store) {
        for _ in 0..2 {
            a.sync_folder(folder, key, "A").unwrap();
            b.sync_folder(folder, key, "B").unwrap();
        }
    }

    #[test]
    fn occurrences_changed_on_two_devices_all_arrive() {
        let (_d, folder, key, a, b) = pair();
        let rule = Some("FREQ=WEEKLY;BYDAY=MO".to_string());
        let e = a
            .create_event(EventInput {
                title: "Standup".into(),
                start: "2026-12-07T09:00".into(),
                rrule: rule,
                ..Default::default()
            })
            .unwrap();
        round(&folder, &key, &a, &b);
        // Offline: A cancels one week, B moves another; both cancel a third.
        a.cancel_occurrence(&e.id, "2026-12-14T09:00").unwrap();
        let moved = EventInput { title: "Standup".into(), start: "2026-12-22T09:00".into(), ..Default::default() };
        b.edit_occurrence(&e.id, "2026-12-21T09:00", moved).unwrap();
        a.cancel_occurrence(&e.id, "2026-12-28T09:00").unwrap();
        b.cancel_occurrence(&e.id, "2026-12-28T09:00").unwrap();
        round(&folder, &key, &a, &b);
        for s in [&a, &b] {
            let starts: Vec<_> =
                s.events_between("2026-12-01", "2027-01-01").unwrap().into_iter().map(|o| o.start).collect();
            assert_eq!(starts, vec!["2026-12-07T09:00", "2026-12-22T09:00"]);
        }
    }

    #[test]
    fn saved_filters_and_templates_sync() {
        let (_d, folder, key, a, b) = pair();
        let spec = crate::TaskFilter { min_priority: 2, ..Default::default() };
        let f = a.create_filter("Important", spec).unwrap();
        let tpl = crate::TemplateSpec { title: "Pack".into(), subtasks: vec!["Passport".into()], ..Default::default() };
        let tpl = b.create_template("Packing", tpl).unwrap();
        round(&folder, &key, &a, &b);
        assert_eq!(b.saved_filters().unwrap(), vec![f.clone()]);
        assert_eq!(a.templates().unwrap(), vec![tpl], "templates sync too");
        b.update_filter(&f.id, "Important!", f.filter.clone()).unwrap();
        a.delete_filter(&f.id).unwrap();
        round(&folder, &key, &a, &b);
        for s in [&a, &b] {
            assert!(s.saved_filters().unwrap().is_empty(), "the delete and the rename both arrive");
            s.restore_filter(&f.id).unwrap();
            assert_eq!(s.filter(&f.id).unwrap().name, "Important!");
        }
    }

    #[test]
    fn habits_and_completions_sync() {
        let (_d, folder, key, a, b) = pair();
        let h = a
            .create_habit(crate::HabitInput {
                name: "Water".into(),
                kind: crate::HabitKind::Count,
                target: Some(8.0),
                ..Default::default()
            })
            .unwrap();
        let t = task(&a, "Post letter");
        a.complete_task(&t).unwrap();
        round(&folder, &key, &a, &b);
        assert_eq!(b.habits(false).unwrap()[0].name, "Water");
        assert_eq!(b.completions_between("2000-01-01", "2100-01-01").unwrap().len(), 1);
        // Both log the same day: one row, the later value everywhere.
        a.log_habit(&h.id, "2026-12-14", Some(3.0)).unwrap();
        b.log_habit(&h.id, "2026-12-14", Some(5.0)).unwrap();
        // And both change the schedule the same day: one schedule row.
        let weekly = |r: &str| crate::HabitInput {
            name: "Water".into(),
            kind: crate::HabitKind::Count,
            target: Some(8.0),
            rrule: Some(r.into()),
            ..Default::default()
        };
        a.update_habit(&h.id, weekly("FREQ=WEEKLY;BYDAY=MO")).unwrap();
        b.update_habit(&h.id, weekly("FREQ=WEEKLY;BYDAY=TU")).unwrap();
        round(&folder, &key, &a, &b);
        let va = a.habit_days(&h.id, "2026-12-14", "2026-12-15").unwrap()[0].value;
        let vb = b.habit_days(&h.id, "2026-12-14", "2026-12-15").unwrap()[0].value;
        assert_eq!(va, vb);
        assert_eq!(va, Some(5.0));
        assert_eq!(a.habit(&h.id).unwrap().rrule, b.habit(&h.id).unwrap().rrule);
        let n: i64 = a.conn.query_row("SELECT COUNT(*) FROM habit_schedules", [], |r| r.get(0)).unwrap();
        assert_eq!(n, 2);
    }

    #[test]
    fn timers_sync_and_only_one_keeps_running() {
        let (_d, folder, key, a, b) = pair();
        let t = task(&a, "Report");
        round(&folder, &key, &a, &b);
        let now = chrono::Utc::now();
        let on = |id: &str| crate::TimerStart { task_id: Some(id.into()), ..Default::default() };
        // Started on both devices before they synced: the later one wins.
        a.start_timer_at(on(&t), now - chrono::Duration::minutes(30)).unwrap();
        let later = b.start_timer_at(crate::TimerStart::default(), now - chrono::Duration::minutes(10)).unwrap();
        round(&folder, &key, &a, &b);
        round(&folder, &key, &a, &b);
        for s in [&a, &b] {
            assert_eq!(s.running_timer().unwrap().unwrap().id, later.id);
            let all = s.time_entries_between("2000-01-01", "2100-01-01");
            assert!(all.is_err(), "too long a range is refused");
            let day = crate::time::today();
            let from = crate::time::format((day - chrono::Duration::days(1)).and_hms_opt(0, 0, 0).unwrap(), true);
            let to = crate::time::format((day + chrono::Duration::days(1)).and_hms_opt(0, 0, 0).unwrap(), true);
            let all = s.time_entries_between(&from, &to).unwrap();
            assert_eq!(all.len(), 2);
            assert_eq!(all[0].seconds, 20 * 60, "stopped where the other began");
            assert_eq!(all[0].task_title.as_deref(), Some("Report"));
        }
        // Stopping on one device stops it on the other.
        b.stop_timer().unwrap();
        round(&folder, &key, &a, &b);
        assert!(a.running_timer().unwrap().is_none());
    }

    #[test]
    fn goals_and_their_links_sync() {
        let (_d, folder, key, a, b) = pair();
        let g = a.create_goal(crate::GoalInput { title: "Run a 10k".into(), ..Default::default() }).unwrap();
        let m = a.add_milestone(&g.id, "5k", None).unwrap();
        let t = task(&a, "Buy shoes");
        a.set_task_goal(&t, Some(&g.id)).unwrap();
        round(&folder, &key, &a, &b);
        let st = b.goal_status(&g.id).unwrap();
        assert_eq!((st.milestones.len(), st.tasks.len()), (1, 1));
        // One device ticks the milestone while the other renames the task: both stay.
        b.set_milestone_done(&m.id, true).unwrap();
        a.update_task(&t, TaskInput { title: "Buy running shoes".into(), ..Default::default() }).unwrap();
        round(&folder, &key, &a, &b);
        for s in [&a, &b] {
            let st = s.goal_status(&g.id).unwrap();
            assert!(st.milestones[0].done_at.is_some());
            assert_eq!(st.tasks[0].title, "Buy running shoes");
            assert_eq!(st.progress, Some(0.5));
        }
    }

    #[test]
    fn a_note_changed_on_two_devices_keeps_both_versions() {
        let (_d, folder, key, a, b) = pair();
        let n = a
            .create_note(crate::NoteInput { title: "Packing".into(), body: "socks".into(), ..Default::default() })
            .unwrap();
        round(&folder, &key, &a, &b);
        let edit = |body: &str| crate::NoteInput { title: "Packing".into(), body: body.into(), ..Default::default() };
        a.update_note(&n.id, edit("socks\nboots")).unwrap();
        std::thread::sleep(std::time::Duration::from_millis(5));
        b.update_note(&n.id, edit("socks\ncharger")).unwrap();
        round(&folder, &key, &a, &b);
        round(&folder, &key, &a, &b);
        for s in [&a, &b] {
            let all = s.notes(None, 10).unwrap();
            assert_eq!(all.len(), 2, "the losing edit is kept once, on both devices: {all:?}");
            assert_eq!(s.note(&n.id).unwrap().body, "socks\ncharger", "the later edit wins");
            let copy = all.iter().find(|x| x.id != n.id).unwrap();
            assert_eq!((copy.title.as_str(), copy.body.as_str()), ("Packing (other version)", "socks\nboots"));
        }
    }

    #[test]
    fn item_reminders_sync_but_snoozes_stay_local() {
        let (_d, folder, key, a, b) = pair();
        let t = a
            .create_task(crate::TaskInput {
                title: "Call".into(),
                due: Some("2026-12-14T14:00".into()),
                reminders: Some(vec![0, 30]),
                ..Default::default()
            })
            .unwrap();
        let r = a
            .reminders_between(
                &Default::default(),
                crate::time::parse("2026-12-14T00:00").unwrap(),
                crate::time::parse("2026-12-14T14:00").unwrap(),
            )
            .unwrap()
            .remove(0);
        a.snooze_reminder(&r, "2026-12-14T15:00").unwrap();
        round(&folder, &key, &a, &b);
        assert_eq!(b.task(&t.id).unwrap().reminders, Some(vec![0, 30]));
        let later = |s: &Store| {
            s.reminders_between(
                &Default::default(),
                crate::time::parse("2026-12-14T14:30").unwrap(),
                crate::time::parse("2026-12-14T15:30").unwrap(),
            )
            .unwrap()
            .len()
        };
        assert_eq!((later(&a), later(&b)), (1, 0));
        set(&b, "tasks", &t.id, "reminders", "[]");
        round(&folder, &key, &a, &b);
        assert_eq!(a.task(&t.id).unwrap().reminders, Some(vec![]));
    }

    #[test]
    fn edits_to_different_fields_both_survive() {
        let (_d, folder, key, a, b) = pair();
        let id = task(&a, "Pay rent");
        round(&folder, &key, &a, &b);
        set(&a, "tasks", &id, "due", "2026-12-31");
        set(&b, "tasks", &id, "title", "Pay rent and bills");
        round(&folder, &key, &a, &b);
        for s in [&a, &b] {
            let t = s.task(&id).unwrap();
            assert_eq!((t.title.as_str(), t.due.as_deref()), ("Pay rent and bills", Some("2026-12-31")));
        }
        assert!(a.sync_conflicts(10).unwrap().is_empty());
        assert_eq!(a.sync_folder(&folder, &key, "A").unwrap().pulled, 0);
    }

    #[test]
    fn same_field_conflicts_are_logged_and_later_edits_are_not_conflicts() {
        let (_d, folder, key, a, b) = pair();
        let id = task(&a, "Plan trip");
        round(&folder, &key, &a, &b);
        // One after the other, each seeing the last: no conflict.
        set(&a, "tasks", &id, "title", "Plan trip to Lima");
        round(&folder, &key, &a, &b);
        set(&b, "tasks", &id, "title", "Plan trip to Cusco");
        round(&folder, &key, &a, &b);
        assert_eq!(a.task(&id).unwrap().title, "Plan trip to Cusco");
        assert!(a.sync_conflicts(10).unwrap().is_empty() && b.sync_conflicts(10).unwrap().is_empty());
        // Both offline, both change the title: the later one wins, and both
        // devices keep a note of the one that lost.
        set(&a, "tasks", &id, "title", "From A");
        set(&b, "tasks", &id, "title", "From B");
        let r = a.sync_folder(&folder, &key, "A").unwrap();
        assert_eq!(r.conflicts, 0);
        let r = b.sync_folder(&folder, &key, "B").unwrap();
        assert_eq!(r.conflicts, 1);
        round(&folder, &key, &a, &b);
        for s in [&a, &b] {
            assert_eq!(s.task(&id).unwrap().title, "From B");
            let c = s.sync_conflicts(10).unwrap();
            assert_eq!(c.len(), 1, "{c:?}");
            assert_eq!((c[0].kind.as_str(), c[0].field.as_str()), ("task", "title"));
            assert_eq!((c[0].kept.as_str(), c[0].lost.as_str(), c[0].title.as_str()), ("From B", "From A", "From B"));
        }
    }

    #[test]
    fn an_edit_made_after_seeing_a_value_wins_even_with_a_slow_clock() {
        let (_d, folder, key, a, b) = pair();
        let id = task(&a, "Call mum");
        round(&folder, &key, &a, &b);
        set(&a, "tasks", &id, "notes", "after 6pm");
        round(&folder, &key, &a, &b);
        // B's clock is a day behind when it edits the notes it just received.
        b.conn
            .execute(
                "UPDATE tasks SET notes = 'after 7pm', updated_at = '2020-01-01T00:00:00.000Z' WHERE id = ?1",
                [&id],
            )
            .unwrap();
        round(&folder, &key, &a, &b);
        assert_eq!(get(&a, "tasks", &id, "notes").as_deref(), Some("after 7pm"));
        assert!(a.sync_conflicts(10).unwrap().is_empty());
    }

    #[test]
    fn a_device_on_the_old_format_still_syncs() {
        let (_d, folder, key, a, _) = pair();
        let id = task(&a, "Old title");
        a.sync_folder(&folder, &key, "A").unwrap();
        // tend 0.1 on device O: whole rows, one updated_at each, booleans.
        let later = "2030-01-01T00:00:00.000Z";
        let v1 = serde_json::json!({
            "format": 1, "device_id": "O", "written_at": later,
            "lists": [],
            "tasks": [{"id": id, "list_id": null, "parent_id": null, "title": "Title from O", "notes": "",
                       "due": null, "priority": 2, "rrule": null, "completed_at": null, "position": 0,
                       "created_at": later, "updated_at": later, "deleted": false, "tags": ["old"]}],
            "events": [{"id": "ev-o", "title": "Dinner", "notes": "", "location": "", "start": "2030-01-02T19:00",
                        "end": null, "all_day": false, "rrule": null, "ics_uid": null,
                        "created_at": later, "updated_at": later, "deleted": false}],
        });
        fs::write(folder.join("devices/O.tend"), key.encrypt(v1.to_string().as_bytes()).unwrap()).unwrap();
        let r = a.sync_folder(&folder, &key, "A").unwrap();
        assert_eq!((r.pulled, r.skipped.len()), (2, 0), "{r:?}");
        let t = a.task(&id).unwrap();
        assert_eq!((t.title.as_str(), t.priority, t.tags.clone()), ("Title from O", 2, vec!["old".to_string()]));
        assert_eq!(a.events_between("2030-01-02", "2030-01-03").unwrap().len(), 1);
        // Merging it again changes nothing; booleans and integers compare equal.
        assert_eq!(a.sync_folder(&folder, &key, "A").unwrap().pulled, 0);
        let devices = a.sync_devices().unwrap();
        assert_eq!((devices[0].id.as_str(), devices[0].format), ("O", 1));
    }

    #[test]
    fn fields_and_tables_from_a_newer_tend_are_passed_on() {
        let (_d, folder, key, a, b) = pair();
        let id = task(&a, "Stretch");
        a.sync_folder(&folder, &key, "A").unwrap();
        let newer = serde_json::json!({
            "format": 2, "schema": 99, "device_id": "N", "device_name": "Tablet", "written_at": "w",
            "devices": ["N"],
            "tables": {
                "tasks": {id.clone(): {"energy": ["high", "4102444800000.0.0"]}},
                "habits": {"h1": {"name": ["Walk", "4102444800000.0.0"]}}
            }
        });
        fs::write(folder.join("devices/N.tend"), key.encrypt(newer.to_string().as_bytes()).unwrap()).unwrap();
        a.sync_folder(&folder, &key, "A").unwrap();
        assert_eq!(a.task(&id).unwrap().title, "Stretch");
        // A passes them on in its own copy, so B gets them even without N.
        fs::remove_file(folder.join("devices/N.tend")).unwrap();
        b.sync_folder(&folder, &key, "B").unwrap();
        let mine: SnapshotV2 =
            serde_json::from_value(decrypt_json(&folder.join("devices/B.tend"), &key).unwrap()).unwrap();
        assert_eq!(mine.tables["habits"]["h1"]["name"][0], "Walk");
        assert_eq!(mine.tables["tasks"][&id]["energy"][0], "high");
        assert_eq!(a.sync_devices().unwrap()[0].name, "Tablet");
    }

    #[test]
    fn crossed_subtask_edits_are_untangled_the_same_way_everywhere() {
        let (_d, folder, key, a, b) = pair();
        let x = task(&a, "X");
        let y = task(&a, "Y");
        round(&folder, &key, &a, &b);
        set(&a, "tasks", &x, "parent_id", &y);
        set(&b, "tasks", &y, "parent_id", &x);
        round(&folder, &key, &a, &b);
        for s in [&a, &b] {
            let nested: i64 = s
                .conn
                .query_row(
                    "SELECT COUNT(*) FROM tasks t JOIN tasks p ON t.parent_id = p.id WHERE p.parent_id IS NOT NULL",
                    [],
                    |r| r.get(0),
                )
                .unwrap();
            assert_eq!(nested, 0);
        }
        assert_eq!(get(&a, "tasks", &x, "parent_id"), get(&b, "tasks", &x, "parent_id"));
        assert_eq!(get(&a, "tasks", &y, "parent_id"), get(&b, "tasks", &y, "parent_id"));
    }

    #[test]
    fn every_sync_is_kept_in_the_history() {
        let (dir, folder, key, a, b) = pair();
        task(&a, "One");
        round(&folder, &key, &a, &b);
        assert!(b.sync_folder(dir.path(), &key, "B").is_err());
        let h = b.sync_history(10).unwrap();
        assert_eq!(h.len(), 3);
        assert!(h[0].error.as_deref().unwrap().contains("sync.json"));
        assert!(h[1].error.is_none() && h[2].pulled == 1);
        let d = b.sync_devices().unwrap();
        assert_eq!(d.iter().map(|d| d.id.as_str()).collect::<Vec<_>>(), ["A"]);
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

    #[test]
    fn side_files_are_sealed_and_only_rewritten_when_changed() {
        let dir = tempfile::tempdir().unwrap();
        let (folder, _, key) = create_folder(dir.path(), "Home", "correct horse").unwrap();
        let v = serde_json::json!({ "secret": "sk-very-secret" });
        assert!(write_side_file(&folder, "keys", &key, "A", &v).unwrap());
        assert!(!write_side_file(&folder, "keys", &key, "A", &v).unwrap(), "unchanged: not rewritten");
        let raw = fs::read(folder.join("keys/A.tend")).unwrap();
        assert!(!String::from_utf8_lossy(&raw).contains("sk-very-secret"), "encrypted");
        assert_eq!(read_own_side_file(&folder, "keys", &key, "A").unwrap(), Some(v.clone()));
        // Other devices see it; the device itself doesn't read its own.
        let (found, problems) = read_side_files(&folder, "keys", &key, "B").unwrap();
        assert_eq!((found, problems.len()), (vec![("A".to_string(), v.clone())], 0));
        assert!(read_side_files(&folder, "keys", &key, "A").unwrap().0.is_empty());
        // Another password can't read it, and says so.
        let (_, _, other) = create_folder(dir.path(), "Other", "another password").unwrap();
        let (found, problems) = read_side_files(&folder, "keys", &other, "B").unwrap();
        assert!(found.is_empty() && problems[0].starts_with("keys/A.tend"), "{problems:?}");
        assert!(read_side_files(&folder, "devices", &key, "B").is_err());
        assert!(read_side_files(&folder, "../x", &key, "B").is_err());
        assert!(read_side_files(&folder, "none", &key, "B").unwrap().0.is_empty());
        remove_device(&folder, "A").unwrap();
        assert!(!folder.join("keys/A.tend").exists(), "leaves with the device");
    }
}
