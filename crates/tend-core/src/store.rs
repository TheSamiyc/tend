use std::path::Path;

use rusqlite::Connection;

use crate::{Error, Result};

/// One profile's database. Rows are never hard-deleted (`deleted = 1`) and
/// carry `updated_at`, so sync can merge two devices' changes later.
pub struct Store {
    pub(crate) conn: Connection,
}

const MIGRATIONS: &[&str] = &[
    r#"
CREATE TABLE lists (
    id TEXT PRIMARY KEY,
    name TEXT NOT NULL,
    color TEXT,
    position INTEGER NOT NULL DEFAULT 0,
    created_at TEXT NOT NULL,
    updated_at TEXT NOT NULL,
    deleted INTEGER NOT NULL DEFAULT 0
);
CREATE TABLE tasks (
    id TEXT PRIMARY KEY,
    list_id TEXT,
    parent_id TEXT,
    title TEXT NOT NULL,
    notes TEXT NOT NULL DEFAULT '',
    due TEXT,
    priority INTEGER NOT NULL DEFAULT 0,
    rrule TEXT,
    completed_at TEXT,
    position INTEGER NOT NULL DEFAULT 0,
    created_at TEXT NOT NULL,
    updated_at TEXT NOT NULL,
    deleted INTEGER NOT NULL DEFAULT 0
);
CREATE INDEX tasks_list ON tasks(list_id);
CREATE INDEX tasks_parent ON tasks(parent_id);
CREATE INDEX tasks_due ON tasks(due);
CREATE TABLE task_tags (
    task_id TEXT NOT NULL,
    tag TEXT NOT NULL,
    PRIMARY KEY (task_id, tag)
);
CREATE TABLE events (
    id TEXT PRIMARY KEY,
    title TEXT NOT NULL,
    notes TEXT NOT NULL DEFAULT '',
    location TEXT NOT NULL DEFAULT '',
    start TEXT NOT NULL,
    end TEXT,
    all_day INTEGER NOT NULL DEFAULT 0,
    rrule TEXT,
    ics_uid TEXT,
    created_at TEXT NOT NULL,
    updated_at TEXT NOT NULL,
    deleted INTEGER NOT NULL DEFAULT 0
);
CREATE INDEX events_start ON events(start);
CREATE UNIQUE INDEX events_ics_uid ON events(ics_uid) WHERE ics_uid IS NOT NULL;
"#,
    r#"
-- Reminders already shown, so each one fires once per device.
-- IF NOT EXISTS: versions before 0.2 could stop between creating this table
-- and recording the new version, which made the profile fail to open.
CREATE TABLE IF NOT EXISTS notified (
    key TEXT PRIMARY KEY,
    at TEXT NOT NULL
);
"#,
    r#"
-- Sync format 2: what was last synced, field by field, with stamps.
CREATE TABLE sync_fields (
    tbl TEXT NOT NULL,
    id TEXT NOT NULL,
    field TEXT NOT NULL,
    value TEXT NOT NULL,
    stamp TEXT NOT NULL,
    base TEXT,
    PRIMARY KEY (tbl, id, field)
) WITHOUT ROWID;
-- Fields two devices changed without seeing each other's edit.
CREATE TABLE sync_conflicts (
    at TEXT NOT NULL,
    device TEXT NOT NULL,
    tbl TEXT NOT NULL,
    item TEXT NOT NULL,
    field TEXT NOT NULL,
    kept TEXT NOT NULL,
    lost TEXT NOT NULL,
    lost_stamp TEXT NOT NULL,
    UNIQUE (tbl, item, field, lost_stamp)
);
CREATE TABLE sync_runs (
    at TEXT NOT NULL,
    pulled INTEGER NOT NULL DEFAULT 0,
    devices INTEGER NOT NULL DEFAULT 0,
    published INTEGER NOT NULL DEFAULT 0,
    conflicts INTEGER NOT NULL DEFAULT 0,
    problems TEXT NOT NULL DEFAULT '[]',
    error TEXT
);
CREATE TABLE sync_devices (
    device TEXT PRIMARY KEY,
    name TEXT NOT NULL DEFAULT '',
    written_at TEXT NOT NULL,
    merged_at TEXT NOT NULL,
    format INTEGER NOT NULL,
    -- Size and modification time of its file when last merged, so an
    -- unchanged file isn't decrypted again.
    file TEXT NOT NULL DEFAULT ''
);
CREATE TABLE sync_meta (
    k TEXT PRIMARY KEY,
    v TEXT NOT NULL
);
"#,
    r#"
-- One occurrence of a repeating event, changed or cancelled on its own. Its
-- id is "<series id>:<recurrence_id>", so two devices that change the same
-- occurrence change the same row. recurrence_id is the occurrence's original
-- start, in the series' format.
ALTER TABLE events ADD COLUMN series_id TEXT;
ALTER TABLE events ADD COLUMN recurrence_id TEXT;
ALTER TABLE events ADD COLUMN cancelled INTEGER NOT NULL DEFAULT 0;
-- An IANA time zone (e.g. America/New_York) the event's times are in; NULL
-- means the device's own time, as before.
ALTER TABLE events ADD COLUMN tz TEXT;
-- Tasks: when work can start (it shows in Today from then), a hard
-- deadline besides the planned due date, and an estimate in minutes.
ALTER TABLE tasks ADD COLUMN start TEXT;
ALTER TABLE tasks ADD COLUMN deadline TEXT;
ALTER TABLE tasks ADD COLUMN estimate INTEGER;
CREATE INDEX events_series ON events(series_id) WHERE series_id IS NOT NULL;
"#,
    r#"
-- Task filters saved by name. spec is a JSON TaskFilter.
CREATE TABLE filters (
    id TEXT PRIMARY KEY,
    name TEXT NOT NULL,
    spec TEXT NOT NULL DEFAULT '{}',
    position INTEGER NOT NULL DEFAULT 0,
    created_at TEXT NOT NULL,
    updated_at TEXT NOT NULL,
    deleted INTEGER NOT NULL DEFAULT 0
);
-- Task templates. spec is a JSON TemplateSpec.
CREATE TABLE templates (
    id TEXT PRIMARY KEY,
    name TEXT NOT NULL,
    spec TEXT NOT NULL DEFAULT '{}',
    created_at TEXT NOT NULL,
    updated_at TEXT NOT NULL,
    deleted INTEGER NOT NULL DEFAULT 0
);
"#,
    r#"
-- An item's own reminders: a JSON array of minutes before it (before the
-- start of its day, for date-only items). NULL: the profile's default.
ALTER TABLE tasks ADD COLUMN reminders TEXT;
ALTER TABLE events ADD COLUMN reminders TEXT;
-- Reminders put off until later. Kept on this device only: a snooze is
-- about the notification someone just saw here.
-- key is the reminder's own key; kind, item_id and item_when say what it is
-- about, as on Reminder.
CREATE TABLE snoozed (
    key TEXT PRIMARY KEY,
    kind TEXT NOT NULL,
    item_id TEXT NOT NULL,
    item_when TEXT NOT NULL,
    title TEXT NOT NULL,
    body TEXT NOT NULL,
    until TEXT NOT NULL
);
CREATE INDEX snoozed_until ON snoozed(until);
-- Reminders put away from the recent reminders list.
ALTER TABLE notified ADD COLUMN dismissed INTEGER NOT NULL DEFAULT 0;
"#,
    r#"
-- Every time a task was completed (a repeating task once per occurrence),
-- for history and analytics. Reopening a task deletes its latest one.
CREATE TABLE completions (
    id TEXT PRIMARY KEY,
    task_id TEXT NOT NULL,
    title TEXT NOT NULL,
    due TEXT,
    at TEXT NOT NULL,
    created_at TEXT NOT NULL,
    updated_at TEXT NOT NULL,
    deleted INTEGER NOT NULL DEFAULT 0
);
CREATE INDEX completions_at ON completions(at);
CREATE INDEX completions_task ON completions(task_id);
-- Habits. kind: check, count or duration (minutes); target: the day's goal.
CREATE TABLE habits (
    id TEXT PRIMARY KEY,
    name TEXT NOT NULL,
    kind TEXT NOT NULL DEFAULT 'check',
    target REAL NOT NULL DEFAULT 1,
    unit TEXT NOT NULL DEFAULT '',
    color TEXT,
    remind_at TEXT,
    archived INTEGER NOT NULL DEFAULT 0,
    position INTEGER NOT NULL DEFAULT 0,
    created_at TEXT NOT NULL,
    updated_at TEXT NOT NULL,
    deleted INTEGER NOT NULL DEFAULT 0
);
-- Which days a habit is due: a repeat rule from start_date until the next
-- schedule's start_date, so a new schedule never rewrites past days. id is
-- "<habit id>:<start_date>": two devices changing it the same day edit one row.
CREATE TABLE habit_schedules (
    id TEXT PRIMARY KEY,
    habit_id TEXT NOT NULL,
    rrule TEXT NOT NULL,
    start_date TEXT NOT NULL,
    created_at TEXT NOT NULL,
    updated_at TEXT NOT NULL,
    deleted INTEGER NOT NULL DEFAULT 0
);
CREATE INDEX habit_schedules_habit ON habit_schedules(habit_id);
-- One row per habit and day; id is "<habit id>:<date>" for the same reason.
CREATE TABLE habit_entries (
    id TEXT PRIMARY KEY,
    habit_id TEXT NOT NULL,
    date TEXT NOT NULL,
    value REAL NOT NULL DEFAULT 0,
    note TEXT NOT NULL DEFAULT '',
    created_at TEXT NOT NULL,
    updated_at TEXT NOT NULL,
    deleted INTEGER NOT NULL DEFAULT 0
);
CREATE INDEX habit_entries_habit ON habit_entries(habit_id, date);
"#,
    r#"
-- Time spent: timers, typed-in entries, focus sessions and their breaks.
-- start and end are UTC instants (YYYY-MM-DDTHH:MM:SSZ); end is NULL while
-- running. planned: minutes, for focus sessions and breaks.
CREATE TABLE time_entries (
    id TEXT PRIMARY KEY,
    task_id TEXT,
    note TEXT NOT NULL DEFAULT '',
    kind TEXT NOT NULL DEFAULT 'track',
    start TEXT NOT NULL,
    "end" TEXT,
    planned INTEGER,
    created_at TEXT NOT NULL,
    updated_at TEXT NOT NULL,
    deleted INTEGER NOT NULL DEFAULT 0
);
CREATE INDEX time_entries_start ON time_entries(start);
CREATE INDEX time_entries_task ON time_entries(task_id);
"#,
    r#"
-- Goals: something bigger, with milestones, and the tasks and habits that
-- count toward it (tasks.goal_id, habits.goal_id).
CREATE TABLE goals (
    id TEXT PRIMARY KEY,
    title TEXT NOT NULL,
    notes TEXT NOT NULL DEFAULT '',
    due TEXT,
    color TEXT,
    completed_at TEXT,
    archived INTEGER NOT NULL DEFAULT 0,
    position INTEGER NOT NULL DEFAULT 0,
    created_at TEXT NOT NULL,
    updated_at TEXT NOT NULL,
    deleted INTEGER NOT NULL DEFAULT 0
);
CREATE TABLE goal_milestones (
    id TEXT PRIMARY KEY,
    goal_id TEXT NOT NULL,
    title TEXT NOT NULL,
    due TEXT,
    done_at TEXT,
    position INTEGER NOT NULL DEFAULT 0,
    created_at TEXT NOT NULL,
    updated_at TEXT NOT NULL,
    deleted INTEGER NOT NULL DEFAULT 0
);
CREATE INDEX goal_milestones_goal ON goal_milestones(goal_id);
ALTER TABLE tasks ADD COLUMN goal_id TEXT;
ALTER TABLE habits ADD COLUMN goal_id TEXT;
CREATE INDEX tasks_goal ON tasks(goal_id);
"#,
    r#"
-- Notes: Markdown, optionally about a goal or a task.
CREATE TABLE notes (
    id TEXT PRIMARY KEY,
    title TEXT NOT NULL DEFAULT '',
    body TEXT NOT NULL DEFAULT '',
    pinned INTEGER NOT NULL DEFAULT 0,
    goal_id TEXT,
    task_id TEXT,
    created_at TEXT NOT NULL,
    updated_at TEXT NOT NULL,
    deleted INTEGER NOT NULL DEFAULT 0
);
CREATE INDEX notes_goal ON notes(goal_id);
CREATE INDEX notes_task ON notes(task_id);
"#,
];

impl Store {
    /// Open a profile's database, upgrading it first if it was made by an
    /// older version. Before an upgrade the file is copied next to itself
    /// (`<name>.before-v<N>.bak`), so a failed or unwanted upgrade can be
    /// undone by hand.
    pub fn open(path: impl AsRef<Path>) -> Result<Self> {
        let path = path.as_ref();
        let conn = Connection::open(path)?;
        Self::init(conn, Some(path), MIGRATIONS)
    }

    pub fn open_in_memory() -> Result<Self> {
        Self::init(Connection::open_in_memory()?, None, MIGRATIONS)
    }

    /// Changes whenever another connection (the MCP server, sync) commits.
    pub fn data_version(&self) -> Result<i64> {
        Ok(self.conn.query_row("PRAGMA data_version", [], |r| r.get(0))?)
    }

    /// The schema version this build writes.
    pub fn schema_version() -> i64 {
        MIGRATIONS.len() as i64
    }

    fn init(conn: Connection, path: Option<&Path>, migrations: &[&str]) -> Result<Self> {
        // The app and background sync can both write; wait instead of failing.
        conn.busy_timeout(std::time::Duration::from_secs(5))?;
        conn.pragma_update(None, "journal_mode", "WAL")?;
        conn.pragma_update(None, "foreign_keys", "ON")?;
        migrate(&conn, path, migrations)?;
        Ok(Self { conn })
    }

    /// Run `f` so that either all of its changes are saved or none are.
    /// Nests: an inner call becomes part of the outer one.
    pub(crate) fn atomic<T>(&self, f: impl FnOnce() -> Result<T>) -> Result<T> {
        self.conn.execute_batch("SAVEPOINT tend_atomic")?;
        let out = f().and_then(|v| {
            self.conn.execute_batch("RELEASE tend_atomic")?;
            Ok(v)
        });
        if out.is_err() {
            // Undo this level's changes and leave the savepoint.
            let _ = self.conn.execute_batch("ROLLBACK TO tend_atomic; RELEASE tend_atomic");
        }
        out
    }
}

fn user_version(conn: &Connection) -> Result<i64> {
    Ok(conn.query_row("PRAGMA user_version", [], |r| r.get(0))?)
}

/// Bring the schema up to date. Each step and its version number are saved
/// in one transaction, so an interrupted upgrade leaves the database at the
/// last finished step and the next open carries on from there.
fn migrate(conn: &Connection, path: Option<&Path>, migrations: &[&str]) -> Result<()> {
    let target = migrations.len() as i64;
    let version = user_version(conn)?;
    if version > target {
        return Err(Error::Invalid(format!(
            "this profile was saved by a newer version of tend (data version {version}, this version reads up to \
             {target}); update tend to open it"
        )));
    }
    if version == target {
        return Ok(());
    }
    if let (Some(path), true) = (path, version > 0) {
        backup(conn, path, target)?;
    }
    for (i, sql) in migrations.iter().enumerate().skip(version as usize) {
        let step = i as i64 + 1;
        // IMMEDIATE takes the write lock up front, so two processes opening
        // the same file (the app and the MCP server) can't both run a step.
        conn.execute_batch("BEGIN IMMEDIATE")?;
        let res = (|| {
            if user_version(conn)? >= step {
                return Ok(()); // another process already did this step
            }
            conn.execute_batch(sql)?;
            conn.pragma_update(None, "user_version", step)?;
            Ok(())
        })();
        match res {
            Ok(()) => conn.execute_batch("COMMIT")?,
            Err(e) => {
                let _ = conn.execute_batch("ROLLBACK");
                return Err(e);
            }
        }
    }
    Ok(())
}

/// Copy the database before upgrading it. Refuses to upgrade if the copy fails.
fn backup(conn: &Connection, path: &Path, target: i64) -> Result<()> {
    let name = path.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_else(|| "profile".into());
    let dest = path.with_file_name(format!("{name}.before-v{target}.bak"));
    if dest.exists() {
        return Ok(()); // an earlier, interrupted attempt already made it
    }
    let tmp = path.with_file_name(format!("{name}.before-v{target}.bak.tmp"));
    let _ = std::fs::remove_file(&tmp);
    conn.execute("VACUUM INTO ?1", [tmp.to_string_lossy()])
        .map_err(|e| Error::Invalid(format!("could not back up the profile before upgrading it: {e}")))?;
    std::fs::rename(&tmp, &dest)?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn raw(path: &Path) -> Connection {
        Connection::open(path).unwrap()
    }

    /// A database exactly as version 0.1.0 left it after its first step.
    fn v1_database(path: &Path) {
        let c = raw(path);
        c.execute_batch(MIGRATIONS[0]).unwrap();
        c.execute_batch(
            "INSERT INTO tasks (id, title, created_at, updated_at) VALUES ('t1', 'Old task', 'x', 'x');
             INSERT INTO task_tags VALUES ('t1', 'home');
             PRAGMA user_version = 1;",
        )
        .unwrap();
    }

    #[test]
    fn fresh_database_gets_every_step_and_no_backup() {
        let dir = tempfile::tempdir().unwrap();
        let p = dir.path().join("a.sqlite");
        Store::open(&p).unwrap();
        assert_eq!(user_version(&raw(&p)).unwrap(), Store::schema_version());
        assert_eq!(
            std::fs::read_dir(dir.path())
                .unwrap()
                .filter_map(|e| e.ok())
                .filter(|e| e.file_name().to_string_lossy().ends_with(".bak"))
                .count(),
            0
        );
    }

    #[test]
    fn old_database_upgrades_keeps_data_and_is_backed_up() {
        let dir = tempfile::tempdir().unwrap();
        let p = dir.path().join("a.sqlite");
        v1_database(&p);
        let s = Store::open(&p).unwrap();
        let t = s.task("t1").unwrap();
        assert_eq!((t.title.as_str(), t.tags.clone()), ("Old task", vec!["home".to_string()]));
        drop(s);
        let bak = dir.path().join(format!("a.sqlite.before-v{}.bak", Store::schema_version()));
        assert!(bak.exists());
        // The backup is the old version, untouched.
        assert_eq!(user_version(&raw(&bak)).unwrap(), 1);
        // Opening again does nothing more.
        Store::open(&p).unwrap();
    }

    #[test]
    fn upgrade_interrupted_by_older_versions_still_opens() {
        // 0.1.0 could create `notified` and stop before recording version 2.
        let dir = tempfile::tempdir().unwrap();
        let p = dir.path().join("a.sqlite");
        v1_database(&p);
        raw(&p).execute_batch(MIGRATIONS[1]).unwrap();
        assert_eq!(user_version(&raw(&p)).unwrap(), 1);
        let s = Store::open(&p).unwrap();
        assert_eq!(s.task("t1").unwrap().title, "Old task");
    }

    #[test]
    fn failed_step_changes_nothing() {
        let dir = tempfile::tempdir().unwrap();
        let p = dir.path().join("a.sqlite");
        let steps: &[&str] = &[MIGRATIONS[0], "CREATE TABLE half_done (x); SELECT no_such_function();"];
        assert!(Store::init(raw(&p), Some(&p), steps).is_err());
        let c = raw(&p);
        assert_eq!(user_version(&c).unwrap(), 1);
        let half: i64 =
            c.query_row("SELECT COUNT(*) FROM sqlite_master WHERE name = 'half_done'", [], |r| r.get(0)).unwrap();
        assert_eq!(half, 0);
    }

    #[test]
    fn newer_database_is_refused_untouched() {
        let dir = tempfile::tempdir().unwrap();
        let p = dir.path().join("a.sqlite");
        Store::open(&p).unwrap();
        raw(&p).pragma_update(None, "user_version", 99).unwrap();
        let err = Store::open(&p).err().unwrap().to_string();
        assert!(err.contains("newer version of tend"), "{err}");
        assert_eq!(user_version(&raw(&p)).unwrap(), 99);
    }

    #[test]
    fn atomic_rolls_back_and_nests() {
        let s = Store::open_in_memory().unwrap();
        let r: Result<()> = s.atomic(|| {
            s.conn.execute("INSERT INTO lists (id, name, created_at, updated_at) VALUES ('l', 'L', 'x', 'x')", [])?;
            s.atomic(|| Ok(()))?;
            Err(Error::Invalid("boom".into()))
        });
        assert!(r.is_err());
        assert!(s.lists().unwrap().is_empty());
        s.atomic(|| {
            s.conn.execute("INSERT INTO lists (id, name, created_at, updated_at) VALUES ('l', 'L', 'x', 'x')", [])?;
            Ok(())
        })
        .unwrap();
        assert_eq!(s.lists().unwrap().len(), 1);
    }
}
