//! Notes: Markdown text, optionally about a goal or a task.
//!
//! - The body is plain Markdown; `- [ ]` / `- [x]` lines are checklist items
//!   the app can tick. tend never stores HTML.
//! - A note's body syncs as one field. When two devices change the same note
//!   before syncing, the later edit wins and the other is kept as a new note,
//!   "<title> (other version)", whose id is derived from the edit that lost,
//!   so every device makes the same copy once instead of each making its own.

use rusqlite::{params, OptionalExtension, Row};
use serde::{Deserialize, Serialize};

use crate::search::like;
use crate::time::now_stamp;
use crate::{Error, Result, Store};

/// The longest note body, in bytes (about 200 pages of text).
pub const MAX_NOTE_BYTES: usize = 512 * 1024;

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct Note {
    pub id: String,
    pub title: String,
    pub body: String,
    pub pinned: bool,
    pub goal_id: Option<String>,
    pub task_id: Option<String>,
    pub created_at: String,
    /// When it last changed (sync stamp form).
    pub updated_at: String,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct NoteInput {
    pub title: String,
    pub body: String,
    pub pinned: bool,
    pub goal_id: Option<String>,
    pub task_id: Option<String>,
}

const NOTE_COLS: &str = "id, title, body, pinned, goal_id, task_id, created_at, updated_at";

fn note_from_row(r: &Row) -> rusqlite::Result<Note> {
    Ok(Note {
        id: r.get(0)?,
        title: r.get(1)?,
        body: r.get(2)?,
        pinned: r.get(3)?,
        goal_id: r.get(4)?,
        task_id: r.get(5)?,
        created_at: r.get(6)?,
        updated_at: r.get(7)?,
    })
}

/// A note's title: the one given, else its first non-empty line without
/// Markdown marks, else "Untitled".
fn title_for(input: &NoteInput) -> String {
    let given = input.title.trim();
    let raw = if given.is_empty() {
        input
            .body
            .lines()
            .map(|l| {
                l.trim()
                    .trim_start_matches(['#', '-', '*', '>', ' '])
                    .trim_start_matches("[ ]")
                    .trim_start_matches("[x]")
                    .trim()
            })
            .find(|l| !l.is_empty())
            .unwrap_or("Untitled")
    } else {
        given
    };
    let t: String = raw.chars().take(200).collect();
    if t.is_empty() {
        "Untitled".into()
    } else {
        t
    }
}

impl Store {
    fn check_note(&self, input: &NoteInput) -> Result<()> {
        if input.body.len() > MAX_NOTE_BYTES {
            return Err(Error::Invalid(format!("a note can be at most {} KB", MAX_NOTE_BYTES / 1024)));
        }
        if let Some(g) = input.goal_id.as_deref() {
            self.goal(g)?;
        }
        if let Some(t) = input.task_id.as_deref() {
            self.task(t)?;
        }
        Ok(())
    }

    /// Notes, pinned first, then the most recently changed. With `query`,
    /// only those with every word in the title or body.
    pub fn notes(&self, query: Option<&str>, limit: usize) -> Result<Vec<Note>> {
        let words: Vec<String> = query.unwrap_or("").split_whitespace().map(|w| like(&w.to_lowercase())).collect();
        let cond: Vec<String> = (1..=words.len())
            .map(|i| format!("(lower(title) LIKE ?{i} ESCAPE '\\' OR lower(body) LIKE ?{i} ESCAPE '\\')"))
            .collect();
        let sql = format!(
            "SELECT {NOTE_COLS} FROM notes WHERE deleted = 0 {} ORDER BY pinned DESC, updated_at DESC, id LIMIT {}",
            if cond.is_empty() { String::new() } else { format!("AND {}", cond.join(" AND ")) },
            limit.clamp(1, 1000)
        );
        let mut st = self.conn.prepare(&sql)?;
        let args: Vec<&dyn rusqlite::ToSql> = words.iter().map(|w| w as &dyn rusqlite::ToSql).collect();
        let rows = st.query_map(args.as_slice(), note_from_row)?;
        Ok(rows.collect::<rusqlite::Result<_>>()?)
    }

    /// Notes about a goal or a task.
    pub fn notes_about(&self, goal_id: Option<&str>, task_id: Option<&str>) -> Result<Vec<Note>> {
        let mut st = self.conn.prepare_cached(&format!(
            "SELECT {NOTE_COLS} FROM notes WHERE deleted = 0 AND ((?1 IS NOT NULL AND goal_id = ?1) OR \
             (?2 IS NOT NULL AND task_id = ?2)) ORDER BY pinned DESC, updated_at DESC, id"
        ))?;
        let rows = st.query_map(params![goal_id, task_id], note_from_row)?;
        Ok(rows.collect::<rusqlite::Result<_>>()?)
    }

    pub fn note(&self, id: &str) -> Result<Note> {
        self.conn
            .query_row(&format!("SELECT {NOTE_COLS} FROM notes WHERE id = ?1 AND deleted = 0"), [id], note_from_row)
            .optional()?
            .ok_or_else(|| Error::NotFound(format!("note {id}")))
    }

    pub fn create_note(&self, input: NoteInput) -> Result<Note> {
        self.check_note(&input)?;
        let id = uuid::Uuid::new_v4().to_string();
        let now = now_stamp();
        self.conn.execute(
            "INSERT INTO notes (id, title, body, pinned, goal_id, task_id, created_at, updated_at) \
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?7)",
            params![id, title_for(&input), input.body, input.pinned, input.goal_id, input.task_id, now],
        )?;
        self.note(&id)
    }

    pub fn update_note(&self, id: &str, input: NoteInput) -> Result<Note> {
        let old = self.note(id)?;
        self.check_note(&input)?;
        let title = title_for(&input);
        // Saving what is already there changes nothing, so it can't make a conflict.
        if old.title == title
            && old.body == input.body
            && old.pinned == input.pinned
            && old.goal_id == input.goal_id
            && old.task_id == input.task_id
        {
            return Ok(old);
        }
        self.conn.execute(
            "UPDATE notes SET title = ?2, body = ?3, pinned = ?4, goal_id = ?5, task_id = ?6, updated_at = ?7 WHERE id = ?1",
            params![id, title, input.body, input.pinned, input.goal_id, input.task_id, now_stamp()],
        )?;
        self.note(id)
    }

    pub fn delete_note(&self, id: &str) -> Result<()> {
        self.set_note_deleted(id, true)
    }

    pub fn restore_note(&self, id: &str) -> Result<()> {
        self.set_note_deleted(id, false)
    }

    fn set_note_deleted(&self, id: &str, deleted: bool) -> Result<()> {
        let n = self.conn.execute(
            "UPDATE notes SET deleted = ?2, updated_at = ?3 WHERE id = ?1 AND deleted = ?4",
            params![id, deleted, now_stamp(), !deleted],
        )?;
        if n == 0 {
            return Err(Error::NotFound(format!("note {id}")));
        }
        Ok(())
    }

    /// After a sync merge: keep each note body that lost to an edit from
    /// another device as a note of its own. `since` is the conflicts table's
    /// last rowid before the merge. Returns how many notes were made.
    pub(crate) fn rescue_note_conflicts(&self, since: i64) -> Result<usize> {
        let mut st = self.conn.prepare(
            "SELECT c.item, c.lost, c.lost_stamp, n.title, n.goal_id, n.task_id FROM sync_conflicts c \
             JOIN notes n ON n.id = c.item WHERE c.rowid > ?1 AND c.tbl = 'notes' AND c.field = 'body'",
        )?;
        type Lost = (String, String, String, String, Option<String>, Option<String>);
        let lost: Vec<Lost> = st
            .query_map([since], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?, r.get(4)?, r.get(5)?)))?
            .collect::<rusqlite::Result<_>>()?;
        let mut made = 0;
        for (item, value, stamp, title, goal_id, task_id) in lost {
            // Conflicts keep values as JSON.
            let body = match serde_json::from_str::<serde_json::Value>(&value) {
                Ok(serde_json::Value::String(s)) => s,
                _ => continue,
            };
            let id = format!("{item}:{stamp}");
            let now = now_stamp();
            made += self.conn.execute(
                "INSERT OR IGNORE INTO notes (id, title, body, goal_id, task_id, created_at, updated_at) \
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?6)",
                params![id, format!("{title} (other version)"), body, goal_id, task_id, now],
            )?;
        }
        Ok(made)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn note(s: &Store, title: &str, body: &str) -> Note {
        s.create_note(NoteInput { title: title.into(), body: body.into(), ..Default::default() }).unwrap()
    }

    #[test]
    fn titles_come_from_the_first_line_when_left_out() {
        let s = Store::open_in_memory().unwrap();
        assert_eq!(note(&s, "", "\n\n# Trip ideas\n- Lisbon").title, "Trip ideas");
        assert_eq!(note(&s, "", "- [ ] buy film").title, "buy film");
        assert_eq!(note(&s, "  ", "").title, "Untitled");
        assert_eq!(note(&s, " Plan ", "x").title, "Plan");
    }

    #[test]
    fn notes_are_searched_listed_and_linked() {
        let s = Store::open_in_memory().unwrap();
        let g = s.create_goal(crate::GoalInput { title: "Run a 10k".into(), ..Default::default() }).unwrap();
        let a = note(&s, "Training plan", "Mondays: intervals\n- [ ] new shoes");
        let b = s
            .create_note(NoteInput {
                title: "Race day".into(),
                body: "Arrive at 7. 50% effort first km".into(),
                goal_id: Some(g.id.clone()),
                pinned: true,
                ..Default::default()
            })
            .unwrap();
        assert!(s.create_note(NoteInput { goal_id: Some("nope".into()), ..Default::default() }).is_err());
        assert!(s.create_note(NoteInput { body: "x".repeat(MAX_NOTE_BYTES + 1), ..Default::default() }).is_err());
        let all = s.notes(None, 100).unwrap();
        assert_eq!(all[0].id, b.id, "pinned first");
        assert_eq!(s.notes(Some("INTERVALS shoes"), 100).unwrap()[0].id, a.id);
        assert!(s.notes(Some("intervals race"), 100).unwrap().is_empty(), "every word must match");
        assert_eq!(s.notes(Some("50%"), 100).unwrap().len(), 1, "% matches itself");
        assert_eq!(s.notes_about(Some(&g.id), None).unwrap().len(), 1);

        let same = NoteInput { title: a.title.clone(), body: a.body.clone(), ..Default::default() };
        assert_eq!(s.update_note(&a.id, same).unwrap().updated_at, a.updated_at, "no change, no new stamp");
        let ticked = NoteInput { title: a.title.clone(), body: a.body.replace("[ ]", "[x]"), ..Default::default() };
        assert!(s.update_note(&a.id, ticked).unwrap().body.contains("[x] new shoes"));
        s.delete_note(&a.id).unwrap();
        assert_eq!(s.notes(None, 100).unwrap().len(), 1);
        s.restore_note(&a.id).unwrap();
        assert_eq!(s.notes(None, 100).unwrap().len(), 2);
    }
}
