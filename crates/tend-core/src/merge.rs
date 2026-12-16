//! Per-field merge for sync (snapshot format 2).
//!
//! Every synced value carries a stamp: when it was set, a counter, and the
//! device that set it. Two devices that edit different fields of one task
//! both keep their edits; when they edit the same field, the later stamp
//! wins on every device, so all copies end up the same.
//!
//! Stamps live in `sync_fields`, a shadow copy of what was last synced. At
//! each sync, rows are compared with it: a field whose value changed since is
//! an edit made on this device, stamped with the row's `updated_at`. That
//! works whoever wrote the row (the app, Claude through MCP, an addon), and
//! nothing has to remember to record edits as they happen.
//!
//! A stamp is never older than the stamp of the value it replaced on this
//! device, so an edit made after seeing another device's value always beats
//! it, even if this device's clock is behind. That is the "hybrid logical
//! clock" part. Each stamp also records the stamp it replaced (`base`), which
//! tells a real conflict (two devices changed a field without seeing each
//! other's edit) from an ordinary later edit. Conflicts go in
//! `sync_conflicts`, with the value that lost, so nothing disappears unseen.
//!
//! Fields and tables this version doesn't know (written by a newer tend) are
//! kept in the shadow and passed on unchanged, so an older device in the
//! middle never strips them.

use std::collections::{BTreeMap, HashMap};

use rusqlite::types::Value as Sql;
use rusqlite::{params, OptionalExtension};
use serde_json::Value as Json;

use crate::{Result, Store};

#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub(crate) struct Stamp {
    /// Milliseconds since 1970 (UTC).
    pub ms: i64,
    /// Orders edits within the same millisecond, or made by a clock that is behind.
    pub n: u32,
    /// Breaks exact ties, so every device picks the same winner.
    pub dev: String,
}

impl Stamp {
    pub fn parse(s: &str) -> Option<Stamp> {
        let mut p = s.splitn(3, '.');
        Some(Stamp { ms: p.next()?.parse().ok()?, n: p.next()?.parse().ok()?, dev: p.next()?.to_string() })
    }

    pub fn to_db(&self) -> String {
        format!("{:013}.{:04}.{}", self.ms, self.n, self.dev)
    }

    /// The stamp for an edit made at `ms`, after `prev` was the field's stamp.
    fn after(prev: Option<&Stamp>, ms: i64, dev: &str) -> Stamp {
        match prev {
            Some(p) if p.ms >= ms => Stamp { ms: p.ms, n: p.n + 1, dev: dev.to_string() },
            _ => Stamp { ms, n: 0, dev: dev.to_string() },
        }
    }
}

/// Milliseconds of an `updated_at` stamp (RFC 3339); 0 if unreadable.
pub(crate) fn ms_of(stamp: &str) -> i64 {
    chrono::DateTime::parse_from_rfc3339(stamp).map(|d| d.timestamp_millis()).unwrap_or(0)
}

fn rfc_of(ms: i64) -> String {
    chrono::DateTime::from_timestamp_millis(ms).unwrap_or_default().to_rfc3339_opts(chrono::SecondsFormat::Millis, true)
}

/// A synced table: its columns (besides `id` and `updated_at`) and the ones a
/// new row can't be made without.
pub(crate) struct Table {
    pub name: &'static str,
    pub cols: &'static [&'static str],
    pub required: &'static [&'static str],
}

pub(crate) const TABLES: &[Table] = &[
    Table {
        name: "lists",
        cols: &["name", "color", "position", "created_at", "deleted"],
        required: &["name", "created_at"],
    },
    Table {
        name: "tasks",
        cols: &[
            "list_id",
            "parent_id",
            "title",
            "notes",
            "due",
            "start",
            "deadline",
            "estimate",
            "priority",
            "rrule",
            "completed_at",
            "position",
            "reminders",
            "goal_id",
            "created_at",
            "deleted",
        ],
        required: &["title", "created_at"],
    },
    Table {
        name: "events",
        cols: &[
            "title",
            "notes",
            "location",
            "start",
            "end",
            "all_day",
            "rrule",
            "ics_uid",
            "series_id",
            "recurrence_id",
            "cancelled",
            "tz",
            "reminders",
            "created_at",
            "deleted",
        ],
        required: &["title", "start", "created_at"],
    },
    Table {
        name: "filters",
        cols: &["name", "spec", "position", "created_at", "deleted"],
        required: &["name", "created_at"],
    },
    Table { name: "templates", cols: &["name", "spec", "created_at", "deleted"], required: &["name", "created_at"] },
    Table {
        name: "completions",
        cols: &["task_id", "title", "due", "at", "created_at", "deleted"],
        required: &["task_id", "title", "at", "created_at"],
    },
    Table {
        name: "habits",
        cols: &[
            "name",
            "kind",
            "target",
            "unit",
            "color",
            "remind_at",
            "archived",
            "position",
            "goal_id",
            "created_at",
            "deleted",
        ],
        required: &["name", "created_at"],
    },
    Table {
        name: "habit_schedules",
        cols: &["habit_id", "rrule", "start_date", "created_at", "deleted"],
        required: &["habit_id", "rrule", "start_date", "created_at"],
    },
    Table {
        name: "habit_entries",
        cols: &["habit_id", "date", "value", "note", "created_at", "deleted"],
        required: &["habit_id", "date", "created_at"],
    },
    Table {
        name: "time_entries",
        cols: &["task_id", "note", "kind", "start", "end", "planned", "created_at", "deleted"],
        required: &["kind", "start", "created_at"],
    },
    Table {
        name: "goals",
        cols: &["title", "notes", "due", "color", "completed_at", "archived", "position", "created_at", "deleted"],
        required: &["title", "created_at"],
    },
    Table {
        name: "goal_milestones",
        cols: &["goal_id", "title", "due", "done_at", "position", "created_at", "deleted"],
        required: &["goal_id", "title", "created_at"],
    },
    Table {
        name: "notes",
        cols: &["title", "body", "pinned", "goal_id", "task_id", "created_at", "deleted"],
        required: &["created_at"],
    },
];

/// Tasks' tags travel as one field holding the sorted list.
const TAGS: &str = "tags";

fn table(name: &str) -> Option<&'static Table> {
    TABLES.iter().find(|t| t.name == name)
}

fn known_field(t: &Table, field: &str) -> bool {
    t.cols.contains(&field) || (t.name == "tasks" && field == TAGS)
}

fn to_json(v: Sql) -> Json {
    match v {
        Sql::Null => Json::Null,
        Sql::Integer(i) => i.into(),
        Sql::Real(f) => serde_json::Number::from_f64(f).map(Json::Number).unwrap_or(Json::Null),
        Sql::Text(s) => Json::String(s),
        Sql::Blob(b) => Json::String(b.iter().map(|x| format!("{x:02x}")).collect()),
    }
}

fn to_sql(v: &Json) -> Sql {
    match v {
        Json::Null => Sql::Null,
        Json::Bool(b) => Sql::Integer(*b as i64),
        Json::Number(n) => n.as_i64().map(Sql::Integer).unwrap_or_else(|| Sql::Real(n.as_f64().unwrap_or(0.0))),
        Json::String(s) => Sql::Text(s.clone()),
        other => Sql::Text(other.to_string()),
    }
}

/// Values compare as stored: SQLite has no booleans, so `true` is 1.
pub(crate) fn normalize(v: Json) -> Json {
    match v {
        Json::Bool(b) => Json::from(b as i64),
        other => other,
    }
}

#[derive(Clone, Debug, PartialEq)]
pub(crate) struct Field {
    pub value: Json,
    pub stamp: Stamp,
    /// The stamp of the value this one replaced, if any.
    pub base: Option<Stamp>,
}

/// table → id → field → value.
pub(crate) type Rows = BTreeMap<String, BTreeMap<String, BTreeMap<String, Field>>>;

#[derive(Clone)]
struct Entry {
    /// Canonical JSON text of the value.
    text: String,
    stamp: Stamp,
    base: Option<Stamp>,
}

/// The shadow table, loaded once per sync and written through.
pub(crate) struct Shadow {
    map: HashMap<(String, String, String), Entry>,
    /// Whether anything changed since it was loaded.
    pub changed: bool,
}

type Key = (String, String, String);

impl Store {
    pub(crate) fn load_shadow(&self) -> Result<Shadow> {
        let mut map = HashMap::new();
        let mut st = self.conn.prepare("SELECT tbl, id, field, value, stamp, base FROM sync_fields")?;
        let mut rows = st.query([])?;
        while let Some(r) = rows.next()? {
            let stamp: String = r.get(4)?;
            let base: Option<String> = r.get(5)?;
            let Some(stamp) = Stamp::parse(&stamp) else { continue };
            map.insert(
                (r.get(0)?, r.get(1)?, r.get(2)?),
                Entry { text: r.get(3)?, stamp, base: base.as_deref().and_then(Stamp::parse) },
            );
        }
        Ok(Shadow { map, changed: false })
    }

    fn put_shadow(&self, shadow: &mut Shadow, key: Key, e: Entry) -> Result<()> {
        self.conn
            .prepare_cached(
                "INSERT INTO sync_fields (tbl, id, field, value, stamp, base) VALUES (?1, ?2, ?3, ?4, ?5, ?6) \
                 ON CONFLICT (tbl, id, field) DO UPDATE SET value = excluded.value, stamp = excluded.stamp, \
                 base = excluded.base",
            )?
            .execute(params![key.0, key.1, key.2, e.text, e.stamp.to_db(), e.base.as_ref().map(Stamp::to_db)])?;
        shadow.map.insert(key, e);
        shadow.changed = true;
        Ok(())
    }

    /// Every synced row as it is now: table → id → (updated_at, field → value).
    #[allow(clippy::type_complexity)]
    fn current_rows(&self, t: &Table) -> Result<Vec<(String, String, Vec<(&'static str, Json)>)>> {
        let sql = format!("SELECT id, updated_at, {} FROM {}", t.cols.join(", "), t.name);
        let mut st = self.conn.prepare(&sql)?;
        let mut rows = st.query([])?;
        let mut out = Vec::new();
        while let Some(r) = rows.next()? {
            let mut fields = Vec::with_capacity(t.cols.len() + 1);
            for (i, c) in t.cols.iter().enumerate() {
                fields.push((*c, to_json(r.get::<_, Sql>(i + 2)?)));
            }
            out.push((r.get::<_, String>(0)?, r.get::<_, String>(1)?, fields));
        }
        if t.name == "tasks" {
            let mut tags: HashMap<String, Vec<Json>> = HashMap::new();
            let mut st = self.conn.prepare("SELECT task_id, tag FROM task_tags ORDER BY task_id, tag")?;
            let mut rows = st.query([])?;
            while let Some(r) = rows.next()? {
                tags.entry(r.get(0)?).or_default().push(Json::String(r.get(1)?));
            }
            for (id, _, fields) in &mut out {
                fields.push((TAGS, Json::Array(tags.remove(id.as_str()).unwrap_or_default())));
            }
        }
        Ok(out)
    }

    /// Stamp every field edited on this device since the last sync.
    pub(crate) fn refresh_shadow(&self, shadow: &mut Shadow, device: &str) -> Result<usize> {
        let mut stamped = 0;
        for t in TABLES {
            for (id, updated_at, fields) in self.current_rows(t)? {
                let ms = ms_of(&updated_at);
                for (field, value) in fields {
                    let key = (t.name.to_string(), id.clone(), field.to_string());
                    let text = value.to_string();
                    let prev = shadow.map.get(&key);
                    if prev.is_some_and(|p| p.text == text) {
                        continue;
                    }
                    let base = prev.map(|p| p.stamp.clone());
                    let stamp = Stamp::after(base.as_ref(), ms, device);
                    self.put_shadow(shadow, key, Entry { text, stamp, base })?;
                    stamped += 1;
                }
            }
        }
        Ok(stamped)
    }

    /// This device's view of everything synced, for its snapshot.
    pub(crate) fn shadow_rows(shadow: &Shadow) -> Rows {
        let mut out = Rows::new();
        for ((tbl, id, field), e) in &shadow.map {
            out.entry(tbl.clone()).or_default().entry(id.clone()).or_default().insert(
                field.clone(),
                Field {
                    value: serde_json::from_str(&e.text).unwrap_or(Json::Null),
                    stamp: e.stamp.clone(),
                    base: e.base.clone(),
                },
            );
        }
        out
    }

    fn row_exists(&self, tbl: &str, id: &str) -> Result<bool> {
        Ok(self
            .conn
            .prepare_cached(&format!("SELECT 1 FROM {tbl} WHERE id = ?1"))?
            .query_row([id], |_| Ok(()))
            .optional()?
            .is_some())
    }

    fn log_conflict(&self, device: &str, key: &Key, kept: &str, lost: &str, lost_stamp: &Stamp) -> Result<()> {
        self.conn
            .prepare_cached(
                "INSERT OR IGNORE INTO sync_conflicts (at, device, tbl, item, field, kept, lost, lost_stamp) \
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8)",
            )?
            .execute(params![crate::time::now_stamp(), device, key.0, key.1, key.2, kept, lost, lost_stamp.to_db()])?;
        Ok(())
    }

    /// Two devices that import the same .ics make two events with one
    /// calendar UID. Every device settles on the smaller id. Returns false
    /// when the incoming row is the one to drop.
    fn settle_ics_uid(&self, shadow: &mut Shadow, id: &str, fields: &BTreeMap<String, Field>) -> Result<bool> {
        let Some(Json::String(uid)) = fields.get("ics_uid").map(|f| &f.value) else { return Ok(true) };
        let Some(other) = self.event_id_by_uid(uid)? else { return Ok(true) };
        if other == id {
            return Ok(true);
        }
        if other.as_str() < id {
            return Ok(false); // ours stays; the other device adopts it
        }
        if self.row_exists("events", id)? {
            // Both rows are here already (the smaller one under another UID
            // until now): retire ours. Other devices see it deleted.
            self.conn.execute(
                "UPDATE events SET ics_uid = NULL, deleted = 1, updated_at = ?2 WHERE id = ?1",
                params![other, crate::time::now_stamp()],
            )?;
            return Ok(true);
        }
        self.conn.execute("UPDATE events SET id = ?2 WHERE id = ?1", [&other, id])?;
        // Our stamps move with our values, so the field merge below keeps
        // whichever edit of each field was made last.
        let moved: Vec<(Key, Entry)> = shadow
            .map
            .iter()
            .filter(|((t, i, _), _)| t == "events" && *i == other)
            .map(|(k, e)| (k.clone(), e.clone()))
            .collect();
        shadow.changed = true;
        for ((t, _, f), e) in moved {
            shadow.map.remove(&(t.clone(), other.clone(), f.clone()));
            let key = (t, id.to_string(), f);
            if shadow.map.get(&key).is_none_or(|cur| e.stamp > cur.stamp) {
                self.put_shadow(shadow, key, e)?;
            }
        }
        self.conn.execute("DELETE FROM sync_fields WHERE tbl = 'events' AND id = ?1", [&other])?;
        Ok(true)
    }

    /// Merge another device's rows. Returns how many rows changed here.
    pub(crate) fn merge_rows(&self, shadow: &mut Shadow, device: &str, rows: &Rows) -> Result<usize> {
        let mut changed_rows = 0;
        for (tbl, ids) in rows {
            let known = table(tbl);
            for (id, fields) in ids {
                if tbl == "events" && !self.settle_ics_uid(shadow, id, fields)? {
                    continue;
                }
                let mut changed: Vec<&str> = Vec::new();
                let mut newest = 0;
                for (field, f) in fields {
                    let key = (tbl.clone(), id.clone(), field.clone());
                    let value = normalize(f.value.clone());
                    let text = value.to_string();
                    match shadow.map.get(&key).cloned() {
                        None => {}
                        Some(local) if f.stamp > local.stamp => {
                            // Theirs is newer. A conflict if they hadn't seen ours.
                            if local.text != text && f.base.as_ref().is_none_or(|b| *b < local.stamp) {
                                self.log_conflict(device, &key, &text, &local.text, &local.stamp)?;
                            }
                            if local.text == text {
                                // Same value: adopt the stamp so both sides agree.
                                self.put_shadow(
                                    shadow,
                                    key,
                                    Entry { text, stamp: f.stamp.clone(), base: f.base.clone() },
                                )?;
                                continue;
                            }
                        }
                        Some(local) => {
                            // Ours is newer. A conflict if we hadn't seen theirs.
                            if f.stamp < local.stamp
                                && local.text != text
                                && local.base.as_ref().is_none_or(|b| *b < f.stamp)
                            {
                                self.log_conflict(device, &key, &local.text, &text, &f.stamp)?;
                            }
                            continue;
                        }
                    }
                    newest = newest.max(f.stamp.ms);
                    self.put_shadow(shadow, key, Entry { text, stamp: f.stamp.clone(), base: f.base.clone() })?;
                    if known.is_some_and(|t| known_field(t, field)) {
                        changed.push(field);
                    }
                }
                let Some(t) = known else { continue };
                if self.write_row(shadow, t, id, &changed, newest)? {
                    changed_rows += 1;
                }
            }
        }
        Ok(changed_rows)
    }

    /// Bring a row in line with the shadow after a merge.
    fn write_row(&self, shadow: &Shadow, t: &Table, id: &str, changed: &[&str], newest: i64) -> Result<bool> {
        let value = |f: &str| {
            shadow.map.get(&(t.name.to_string(), id.to_string(), f.to_string())).map(|e| {
                let v: Json = serde_json::from_str(&e.text).unwrap_or(Json::Null);
                v
            })
        };
        let exists = self.row_exists(t.name, id)?;
        let cols: Vec<&str> = if exists {
            if changed.is_empty() {
                return Ok(false);
            }
            changed.iter().copied().filter(|c| *c != TAGS).collect()
        } else {
            // A new row needs its required fields; until they arrive it waits
            // in the shadow (and is still passed on to other devices).
            if t.required.iter().any(|c| value(c).is_none_or(|v| v.is_null())) {
                return Ok(false);
            }
            t.cols.iter().copied().filter(|c| value(c).is_some()).collect()
        };
        let updated = rfc_of(newest);
        if exists {
            let mut sql = format!("UPDATE {} SET updated_at = MAX(updated_at, ?1)", t.name);
            let mut args: Vec<Sql> = vec![Sql::Text(updated)];
            for c in &cols {
                args.push(to_sql(&value(c).unwrap_or(Json::Null)));
                sql.push_str(&format!(", {c} = ?{}", args.len()));
            }
            args.push(Sql::Text(id.to_string()));
            sql.push_str(&format!(" WHERE id = ?{}", args.len()));
            self.conn.execute(&sql, rusqlite::params_from_iter(args))?;
        } else {
            let mut args: Vec<Sql> = vec![Sql::Text(id.to_string()), Sql::Text(updated)];
            let mut names = vec!["id", "updated_at"];
            for c in &cols {
                names.push(c);
                args.push(to_sql(&value(c).unwrap_or(Json::Null)));
            }
            let marks: Vec<String> = (1..=args.len()).map(|i| format!("?{i}")).collect();
            self.conn.execute(
                &format!("INSERT INTO {} ({}) VALUES ({})", t.name, names.join(", "), marks.join(", ")),
                rusqlite::params_from_iter(args),
            )?;
        }
        if t.name == "tasks" && (!exists || changed.contains(&TAGS)) {
            self.conn.execute("DELETE FROM task_tags WHERE task_id = ?1", [id])?;
            if let Some(Json::Array(tags)) = value(TAGS) {
                for tag in tags.iter().filter_map(|t| t.as_str()) {
                    self.conn
                        .execute("INSERT OR IGNORE INTO task_tags (task_id, tag) VALUES (?1, ?2)", params![id, tag])?;
                }
            }
        }
        Ok(true)
    }

    /// Edits merged field by field can leave a subtask under a subtask, or
    /// two tasks under each other. Such tasks are moved to the top level, the
    /// same way on every device. Returns how many were moved.
    pub(crate) fn repair_subtasks(&self) -> Result<usize> {
        Ok(self.conn.execute(
            "UPDATE tasks SET parent_id = NULL, updated_at = ?1 \
             WHERE parent_id IN (SELECT id FROM tasks WHERE parent_id IS NOT NULL) \
                OR parent_id = id",
            [crate::time::now_stamp()],
        )?)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn stamps_order_by_time_then_counter_then_device() {
        let a = Stamp { ms: 5, n: 0, dev: "b".into() };
        let b = Stamp { ms: 5, n: 1, dev: "a".into() };
        let c = Stamp { ms: 6, n: 0, dev: "a".into() };
        assert!(a < b && b < c);
        assert_eq!(Stamp::parse(&b.to_db()), Some(b.clone()));
        // An edit made "before" the value it replaced (slow clock) still comes after it.
        let next = Stamp::after(Some(&c), 3, "z");
        assert!(next > c);
        assert_eq!(Stamp::after(Some(&a), 9, "z"), Stamp { ms: 9, n: 0, dev: "z".into() });
    }
}
