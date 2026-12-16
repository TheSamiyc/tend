use rusqlite::{params, OptionalExtension, Row};
use serde::{Deserialize, Serialize};

use crate::time::{format, is_date_only, now_stamp, parse};
use crate::{recurrence, Error, Result, Store};

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct List {
    pub id: String,
    pub name: String,
    pub color: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct Task {
    pub id: String,
    pub list_id: Option<String>,
    pub parent_id: Option<String>,
    pub title: String,
    pub notes: String,
    /// `YYYY-MM-DD` or `YYYY-MM-DDTHH:MM`.
    pub due: Option<String>,
    /// 0 none, 1 low, 2 medium, 3 high.
    pub priority: u8,
    /// iCalendar RRULE. Completing a repeating task moves it to its next date.
    pub rrule: Option<String>,
    pub completed_at: Option<String>,
    pub tags: Vec<String>,
    pub created_at: String,
    /// When work can start (`YYYY-MM-DD` or with a time). The task shows in
    /// Today from then.
    pub start: Option<String>,
    /// A hard deadline, besides the planned `due` date.
    pub deadline: Option<String>,
    /// How long it should take, in minutes.
    pub estimate_minutes: Option<u32>,
    /// Its own reminders, in minutes before it is due. None: the default.
    #[serde(default)]
    pub reminders: Option<Vec<u32>>,
    /// The goal it counts toward; set with `set_task_goal`.
    #[serde(default)]
    pub goal_id: Option<String>,
}

/// The editable fields of a task. Used for both create and update.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct TaskInput {
    pub title: String,
    pub notes: String,
    pub list_id: Option<String>,
    pub parent_id: Option<String>,
    pub due: Option<String>,
    pub priority: u8,
    pub rrule: Option<String>,
    pub tags: Vec<String>,
    pub start: Option<String>,
    pub deadline: Option<String>,
    pub estimate_minutes: Option<u32>,
    /// See `Task::reminders`.
    pub reminders: Option<Vec<u32>>,
}

impl From<&Task> for TaskInput {
    /// The task's editable fields, to change some and save.
    fn from(t: &Task) -> Self {
        TaskInput {
            title: t.title.clone(),
            notes: t.notes.clone(),
            list_id: t.list_id.clone(),
            parent_id: t.parent_id.clone(),
            due: t.due.clone(),
            priority: t.priority,
            rrule: t.rrule.clone(),
            tags: t.tags.clone(),
            start: t.start.clone(),
            deadline: t.deadline.clone(),
            estimate_minutes: t.estimate_minutes,
            reminders: t.reminders.clone(),
        }
    }
}

/// Longest estimate tend takes: a year of minutes.
const MAX_ESTIMATE: u32 = 525_600;

fn clean_time(v: Option<String>) -> Result<Option<String>> {
    match empty_to_none(v) {
        Some(d) => Ok(Some(format(parse(&d)?, is_date_only(&d)))),
        None => Ok(None),
    }
}

fn empty_to_none(v: Option<String>) -> Option<String> {
    v.map(|s| s.trim().to_string()).filter(|s| !s.is_empty())
}

impl TaskInput {
    pub(crate) fn clean(mut self) -> Result<Self> {
        self.title = self.title.trim().to_string();
        if self.title.is_empty() {
            return Err(Error::Invalid("task title is empty".into()));
        }
        self.list_id = empty_to_none(self.list_id);
        self.parent_id = empty_to_none(self.parent_id);
        self.due = empty_to_none(self.due);
        self.rrule = empty_to_none(self.rrule);
        self.due = clean_time(self.due)?;
        self.start = clean_time(self.start)?;
        self.deadline = clean_time(self.deadline)?;
        if let (Some(s), Some(d)) = (&self.start, &self.deadline) {
            if parse(s)? > parse(d)? {
                return Err(Error::Invalid("the task starts after its deadline".into()));
            }
        }
        if let (Some(s), Some(d)) = (&self.start, &self.due) {
            if parse(s)? > parse(d)? {
                return Err(Error::Invalid("the task starts after it is due".into()));
            }
        }
        self.estimate_minutes = self.estimate_minutes.filter(|m| *m > 0).map(|m| m.min(MAX_ESTIMATE));
        self.reminders = crate::reminders::clean_offsets(self.reminders)?;
        if let Some(r) = &self.rrule {
            recurrence::validate(r)?;
            let Some(due) = &self.due else {
                return Err(Error::Invalid("a repeating task needs a due date".into()));
            };
            // Completing a task moves its due date, which restarts the rule,
            // so a count ("3 times") would never run out. Fix the end as a date.
            self.rrule = Some(recurrence::count_to_until(r, parse(due)?)?);
        }
        self.priority = self.priority.min(3);
        let mut tags: Vec<String> = self
            .tags
            .iter()
            .map(|t| t.trim().trim_start_matches('#').to_lowercase())
            .filter(|t| !t.is_empty())
            .collect();
        tags.sort();
        tags.dedup();
        self.tags = tags;
        Ok(self)
    }
}

const TASK_COLS: &str =
    "id, list_id, parent_id, title, notes, due, priority, rrule, completed_at, created_at, start, deadline, estimate, \
     reminders, goal_id";

fn task_from_row(r: &Row) -> rusqlite::Result<Task> {
    Ok(Task {
        id: r.get(0)?,
        list_id: r.get(1)?,
        parent_id: r.get(2)?,
        title: r.get(3)?,
        notes: r.get(4)?,
        due: r.get(5)?,
        priority: r.get(6)?,
        rrule: r.get(7)?,
        completed_at: r.get(8)?,
        created_at: r.get(9)?,
        tags: Vec::new(),
        start: r.get(10)?,
        deadline: r.get(11)?,
        estimate_minutes: r.get(12)?,
        reminders: crate::reminders::decode_offsets(r.get(13)?),
        goal_id: r.get(14)?,
    })
}

impl Store {
    // ---- lists ----

    pub fn lists(&self) -> Result<Vec<List>> {
        let mut st =
            self.conn.prepare("SELECT id, name, color FROM lists WHERE deleted = 0 ORDER BY position, created_at")?;
        let rows = st.query_map([], |r| Ok(List { id: r.get(0)?, name: r.get(1)?, color: r.get(2)? }))?;
        Ok(rows.collect::<rusqlite::Result<_>>()?)
    }

    pub fn create_list(&self, name: &str) -> Result<List> {
        let name = name.trim();
        if name.is_empty() {
            return Err(Error::Invalid("list name is empty".into()));
        }
        let id = uuid::Uuid::new_v4().to_string();
        let now = now_stamp();
        let pos: i64 = self.conn.query_row("SELECT COALESCE(MAX(position), 0) + 1 FROM lists", [], |r| r.get(0))?;
        self.conn.execute(
            "INSERT INTO lists (id, name, position, created_at, updated_at) VALUES (?1, ?2, ?3, ?4, ?4)",
            params![id, name, pos, now],
        )?;
        Ok(List { id, name: name.to_string(), color: None })
    }

    pub fn rename_list(&self, id: &str, name: &str) -> Result<()> {
        let name = name.trim();
        if name.is_empty() {
            return Err(Error::Invalid("list name is empty".into()));
        }
        let n = self.conn.execute(
            "UPDATE lists SET name = ?2, updated_at = ?3 WHERE id = ?1 AND deleted = 0",
            params![id, name, now_stamp()],
        )?;
        if n == 0 {
            return Err(Error::NotFound(format!("list {id}")));
        }
        Ok(())
    }

    /// Delete a list and every task in it.
    pub fn delete_list(&self, id: &str) -> Result<()> {
        self.atomic(|| self.delete_list_inner(id))
    }

    /// Undo `delete_list`: the list and the tasks deleted with it come back.
    pub fn restore_list(&self, id: &str) -> Result<List> {
        self.atomic(|| {
            let stamp: Option<String> = self
                .conn
                .query_row("SELECT updated_at FROM lists WHERE id = ?1 AND deleted = 1", [id], |r| r.get(0))
                .optional()?;
            let stamp = stamp.ok_or_else(|| Error::NotFound(format!("deleted list {id}")))?;
            let now = now_stamp();
            self.conn.execute("UPDATE lists SET deleted = 0, updated_at = ?2 WHERE id = ?1", params![id, now])?;
            self.conn.execute(
                "UPDATE tasks SET deleted = 0, updated_at = ?3 WHERE deleted = 1 AND list_id = ?1 AND updated_at = ?2",
                params![id, stamp, now],
            )?;
            self.lists()?.into_iter().find(|l| l.id == id).ok_or_else(|| Error::NotFound(format!("list {id}")))
        })
    }

    fn delete_list_inner(&self, id: &str) -> Result<()> {
        let now = now_stamp();
        let n = self
            .conn
            .execute("UPDATE lists SET deleted = 1, updated_at = ?2 WHERE id = ?1 AND deleted = 0", params![id, now])?;
        if n == 0 {
            return Err(Error::NotFound(format!("list {id}")));
        }
        // Only tasks still there, so undo doesn't revive ones deleted earlier.
        self.conn.execute(
            "UPDATE tasks SET deleted = 1, updated_at = ?2 WHERE list_id = ?1 AND deleted = 0",
            params![id, now],
        )?;
        Ok(())
    }

    // ---- tasks ----

    fn fill_tags(&self, tasks: &mut [Task]) -> Result<()> {
        let mut st = self.conn.prepare_cached("SELECT tag FROM task_tags WHERE task_id = ?1 ORDER BY tag")?;
        for t in tasks.iter_mut() {
            t.tags = st.query_map([&t.id], |r| r.get(0))?.collect::<rusqlite::Result<_>>()?;
        }
        Ok(())
    }

    pub(crate) fn query_tasks(&self, where_sql: &str, args: &[&dyn rusqlite::ToSql]) -> Result<Vec<Task>> {
        self.query_tasks_ordered(
            where_sql,
            args,
            "completed_at IS NOT NULL, due IS NULL, due, priority DESC, position, created_at",
            usize::MAX,
        )
    }

    pub(crate) fn query_tasks_ordered(
        &self,
        where_sql: &str,
        args: &[&dyn rusqlite::ToSql],
        order: &str,
        limit: usize,
    ) -> Result<Vec<Task>> {
        let limit = i64::try_from(limit).unwrap_or(i64::MAX);
        let sql =
            format!("SELECT {TASK_COLS} FROM tasks WHERE deleted = 0 AND ({where_sql}) ORDER BY {order} LIMIT {limit}");
        let mut st = self.conn.prepare(&sql)?;
        let mut tasks: Vec<Task> = st.query_map(args, task_from_row)?.collect::<rusqlite::Result<_>>()?;
        self.fill_tags(&mut tasks)?;
        Ok(tasks)
    }

    /// Tasks in a list (or every task when `list_id` is `None`), subtasks
    /// included. The caller builds the tree from `parent_id`.
    pub fn tasks(&self, list_id: Option<&str>, include_completed: bool) -> Result<Vec<Task>> {
        let done = if include_completed { "1" } else { "completed_at IS NULL" };
        match list_id {
            Some(l) => self.query_tasks(&format!("list_id = ?1 AND {done}"), &[&l]),
            None => self.query_tasks(done, &[]),
        }
    }

    /// Open tasks carrying a tag.
    pub fn tasks_with_tag(&self, tag: &str) -> Result<Vec<Task>> {
        self.query_tasks(
            "completed_at IS NULL AND id IN (SELECT task_id FROM task_tags WHERE tag = ?1)",
            &[&tag.to_lowercase()],
        )
    }

    /// Open tasks due in `[from, to)`, for the calendar and the Today view.
    pub fn tasks_due_between(&self, from: &str, to: &str) -> Result<Vec<Task>> {
        // Keep the caller's precision: "2026-12-20" sorts before "2026-12-20T09:00".
        let from = format(parse(from)?, is_date_only(from));
        let to = format(parse(to)?, is_date_only(to));
        self.query_tasks("completed_at IS NULL AND due IS NOT NULL AND due >= ?1 AND due < ?2", &[&from, &to])
    }

    /// Open tasks for the calendar: due in `[from, to)`, or with a start time
    /// (a time set aside to work on them) in it.
    pub fn tasks_on_calendar(&self, from: &str, to: &str) -> Result<Vec<Task>> {
        let from = format(parse(from)?, is_date_only(from));
        let to = format(parse(to)?, is_date_only(to));
        self.query_tasks(
            "completed_at IS NULL AND ((due >= ?1 AND due < ?2) \
             OR (start >= ?1 AND start < ?2 AND instr(start, 'T') > 0))",
            &[&from, &to],
        )
    }

    /// Open tasks for the Today view: due, starting or at their deadline
    /// before `until` (overdue ones included).
    pub fn tasks_today(&self, until: &str) -> Result<Vec<Task>> {
        let until = format(parse(until)?, is_date_only(until));
        self.query_tasks("completed_at IS NULL AND (due < ?1 OR start < ?1 OR deadline < ?1)", &[&until])
    }

    pub fn task(&self, id: &str) -> Result<Task> {
        let mut t = self
            .conn
            .query_row(&format!("SELECT {TASK_COLS} FROM tasks WHERE id = ?1 AND deleted = 0"), [id], task_from_row)
            .optional()?
            .ok_or_else(|| Error::NotFound(format!("task {id}")))?;
        self.fill_tags(std::slice::from_mut(&mut t))?;
        Ok(t)
    }

    pub fn all_tags(&self) -> Result<Vec<String>> {
        let mut st = self.conn.prepare(
            "SELECT DISTINCT tag FROM task_tags JOIN tasks ON tasks.id = task_id \
             WHERE tasks.deleted = 0 ORDER BY tag",
        )?;
        let rows = st.query_map([], |r| r.get(0))?;
        Ok(rows.collect::<rusqlite::Result<_>>()?)
    }

    fn set_tags(&self, id: &str, tags: &[String]) -> Result<()> {
        self.conn.execute("DELETE FROM task_tags WHERE task_id = ?1", [id])?;
        for tag in tags {
            self.conn.execute("INSERT INTO task_tags (task_id, tag) VALUES (?1, ?2)", params![id, tag])?;
        }
        Ok(())
    }

    fn check_parent(&self, input: &mut TaskInput, self_id: Option<&str>) -> Result<()> {
        if let Some(pid) = input.parent_id.clone() {
            if Some(pid.as_str()) == self_id {
                return Err(Error::Invalid("a task cannot be its own subtask".into()));
            }
            let parent = self.task(&pid)?;
            if parent.parent_id.is_some() {
                return Err(Error::Invalid("subtasks can only go one level deep".into()));
            }
            if let Some(me) = self_id {
                let has_children: bool = self.conn.query_row(
                    "SELECT EXISTS (SELECT 1 FROM tasks WHERE parent_id = ?1 AND deleted = 0)",
                    [me],
                    |r| r.get(0),
                )?;
                if has_children {
                    return Err(Error::Invalid(
                        "a task that has subtasks can't become a subtask (subtasks go one level deep)".into(),
                    ));
                }
            }
            // Subtasks always live in their parent's list.
            input.list_id = parent.list_id;
        }
        Ok(())
    }

    pub fn create_task(&self, input: TaskInput) -> Result<Task> {
        self.atomic(|| self.create_task_inner(input))
    }

    fn create_task_inner(&self, input: TaskInput) -> Result<Task> {
        let mut input = input.clean()?;
        self.check_parent(&mut input, None)?;
        let id = uuid::Uuid::new_v4().to_string();
        let now = now_stamp();
        self.conn.execute(
            "INSERT INTO tasks (id, list_id, parent_id, title, notes, due, priority, rrule, created_at, updated_at, \
             start, deadline, estimate, reminders) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?9, ?10, ?11, ?12, ?13)",
            params![
                id,
                input.list_id,
                input.parent_id,
                input.title,
                input.notes,
                input.due,
                input.priority,
                input.rrule,
                now,
                input.start,
                input.deadline,
                input.estimate_minutes,
                crate::reminders::encode_offsets(&input.reminders)
            ],
        )?;
        self.set_tags(&id, &input.tags)?;
        self.task(&id)
    }

    pub fn update_task(&self, id: &str, input: TaskInput) -> Result<Task> {
        self.atomic(|| self.update_task_inner(id, input))
    }

    pub(crate) fn update_task_inner(&self, id: &str, input: TaskInput) -> Result<Task> {
        let mut input = input.clean()?;
        let now = now_stamp();
        self.check_parent(&mut input, Some(id))?;
        let n = self.conn.execute(
            "UPDATE tasks SET list_id = ?2, parent_id = ?3, title = ?4, notes = ?5, due = ?6, \
             priority = ?7, rrule = ?8, updated_at = ?9, start = ?10, deadline = ?11, estimate = ?12, reminders = ?13 \
             WHERE id = ?1 AND deleted = 0",
            params![
                id,
                input.list_id,
                input.parent_id,
                input.title,
                input.notes,
                input.due,
                input.priority,
                input.rrule,
                now,
                input.start,
                input.deadline,
                input.estimate_minutes,
                crate::reminders::encode_offsets(&input.reminders)
            ],
        )?;
        if n == 0 {
            return Err(Error::NotFound(format!("task {id}")));
        }
        // Keep subtasks in the same list as their parent.
        self.conn.execute(
            "UPDATE tasks SET list_id = ?2, updated_at = ?3 WHERE parent_id = ?1 AND list_id IS NOT ?2",
            params![id, input.list_id, now],
        )?;
        self.set_tags(id, &input.tags)?;
        self.task(id)
    }

    /// Delete a task and its subtasks. They are only marked deleted, so
    /// `restore_task` can bring them back.
    pub fn delete_task(&self, id: &str) -> Result<()> {
        self.conn.execute(
            "UPDATE tasks SET deleted = 1, updated_at = ?2 WHERE (id = ?1 OR parent_id = ?1) AND deleted = 0",
            params![id, now_stamp()],
        )?;
        Ok(())
    }

    /// Undo `delete_task`: bring back the task and the subtasks deleted with
    /// it (not ones deleted earlier on their own).
    pub fn restore_task(&self, id: &str) -> Result<Task> {
        self.atomic(|| {
            let stamp: Option<String> = self
                .conn
                .query_row("SELECT updated_at FROM tasks WHERE id = ?1 AND deleted = 1", [id], |r| r.get(0))
                .optional()?;
            let stamp = stamp.ok_or_else(|| Error::NotFound(format!("deleted task {id}")))?;
            // A subtask can only come back if its parent is there.
            if let Some(pid) = self
                .conn
                .query_row("SELECT parent_id FROM tasks WHERE id = ?1", [id], |r| r.get::<_, Option<String>>(0))?
            {
                self.task(&pid)
                    .map_err(|_| Error::Invalid("its parent task was deleted; restore that first".into()))?;
            }
            self.conn.execute(
                "UPDATE tasks SET deleted = 0, updated_at = ?3 \
                 WHERE deleted = 1 AND (id = ?1 OR parent_id = ?1) AND updated_at = ?2",
                params![id, stamp, now_stamp()],
            )?;
            self.task(id)
        })
    }

    /// Mark a task done. A repeating task instead moves to its next due date
    /// and its subtasks are reopened; if the series has ended it is completed.
    pub fn complete_task(&self, id: &str) -> Result<Task> {
        self.atomic(|| self.complete_task_inner(id))
    }

    pub(crate) fn complete_task_inner(&self, id: &str) -> Result<Task> {
        let t = self.task(id)?;
        let now = now_stamp();
        if t.completed_at.is_none() {
            self.record_completion(&t, &now)?;
        }
        if let (Some(rule), Some(due)) = (&t.rrule, &t.due) {
            let due_dt = parse(due)?;
            // Skip past dates so an overdue daily task lands on today or later.
            let today = crate::time::today().and_time(chrono::NaiveTime::MIN);
            let after = std::cmp::max(due_dt, today - chrono::Duration::seconds(1));
            if let Some(next) = recurrence::next_after(rule, due_dt, after)? {
                // Start and deadline move along with the due date.
                let by = next - due_dt;
                let moved = |v: &Option<String>| -> Result<Option<String>> {
                    match v {
                        Some(v) => Ok(Some(format(parse(v)? + by, is_date_only(v)))),
                        None => Ok(None),
                    }
                };
                self.conn.execute(
                    "UPDATE tasks SET due = ?2, start = ?4, deadline = ?5, updated_at = ?3 WHERE id = ?1",
                    params![id, format(next, is_date_only(due)), now, moved(&t.start)?, moved(&t.deadline)?],
                )?;
                self.conn.execute(
                    "UPDATE tasks SET completed_at = NULL, updated_at = ?2 WHERE parent_id = ?1",
                    params![id, now],
                )?;
                return self.task(id);
            }
        }
        self.conn.execute("UPDATE tasks SET completed_at = ?2, updated_at = ?2 WHERE id = ?1", params![id, now])?;
        self.task(id)
    }

    pub fn reopen_task(&self, id: &str) -> Result<Task> {
        let now = now_stamp();
        let was_done = self.task(id)?.completed_at.is_some();
        self.conn.execute("UPDATE tasks SET completed_at = NULL, updated_at = ?2 WHERE id = ?1", params![id, now])?;
        if was_done {
            // It wasn't done after all: take back its latest completion.
            self.conn.execute(
                "UPDATE completions SET deleted = 1, updated_at = ?2 WHERE id = \
                 (SELECT id FROM completions WHERE task_id = ?1 AND deleted = 0 ORDER BY at DESC, rowid DESC LIMIT 1)",
                params![id, now],
            )?;
        }
        self.task(id)
    }

    /// Note that `t` was completed now, for history and analytics. `at` is
    /// local wall-clock time, so a day's completions are that day's here.
    fn record_completion(&self, t: &Task, stamp: &str) -> Result<()> {
        let at = format(chrono::Local::now().naive_local(), false);
        self.conn.execute(
            "INSERT INTO completions (id, task_id, title, due, at, created_at, updated_at) \
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?6)",
            params![uuid::Uuid::new_v4().to_string(), t.id, t.title, t.due, at, stamp],
        )?;
        Ok(())
    }

    /// Tasks completed in `[from, to)` (local times), oldest first.
    pub fn completions_between(&self, from: &str, to: &str) -> Result<Vec<Completion>> {
        let from = format(parse(from)?, false);
        let to = format(parse(to)?, false);
        let mut st = self.conn.prepare_cached(
            "SELECT id, task_id, title, due, at FROM completions \
             WHERE deleted = 0 AND at >= ?1 AND at < ?2 ORDER BY at, rowid",
        )?;
        let rows = st.query_map(params![from, to], |r| {
            Ok(Completion { id: r.get(0)?, task_id: r.get(1)?, title: r.get(2)?, due: r.get(3)?, at: r.get(4)? })
        })?;
        Ok(rows.collect::<rusqlite::Result<_>>()?)
    }
}

/// A task completed once: a repeating task has one per occurrence.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct Completion {
    pub id: String,
    pub task_id: String,
    /// The task's title when it was completed.
    pub title: String,
    /// The due date it was completed for, if any.
    pub due: Option<String>,
    /// When, local time.
    pub at: String,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn completions_are_recorded_and_taken_back() {
        let s = Store::open_in_memory().unwrap();
        let once = s.create_task(input("Post letter")).unwrap();
        let daily = s
            .create_task(TaskInput {
                due: Some("2026-12-14".into()),
                rrule: Some("FREQ=DAILY".into()),
                ..input("Stretch")
            })
            .unwrap();
        s.complete_task(&daily.id).unwrap();
        s.complete_task(&daily.id).unwrap();
        s.complete_task(&once.id).unwrap();
        s.complete_task(&once.id).unwrap(); // already done: not counted twice
        let all = s.completions_between("2000-01-01", "2100-01-01").unwrap();
        let titles: Vec<_> = all.iter().map(|c| (c.title.as_str(), c.due.as_deref())).collect();
        assert_eq!(titles[0], ("Stretch", Some("2026-12-14")));
        assert_eq!(titles.len(), 3);
        assert_eq!(titles[2], ("Post letter", None));
        s.reopen_task(&once.id).unwrap();
        s.reopen_task(&once.id).unwrap(); // not done: nothing to take back
        let left = s.completions_between("2000-01-01", "2100-01-01").unwrap();
        assert_eq!(left.iter().map(|c| c.title.as_str()).collect::<Vec<_>>(), vec!["Stretch", "Stretch"]);
    }

    fn input(title: &str) -> TaskInput {
        TaskInput { title: title.into(), ..Default::default() }
    }

    #[test]
    fn create_update_tags_and_lists() {
        let s = Store::open_in_memory().unwrap();
        let list = s.create_list("Home").unwrap();
        let t = s
            .create_task(TaskInput {
                list_id: Some(list.id.clone()),
                tags: vec!["#Errands".into(), "errands".into(), " ".into()],
                due: Some("2026-12-20".into()),
                priority: 9,
                ..input("Buy milk")
            })
            .unwrap();
        assert_eq!(t.tags, vec!["errands"]);
        assert_eq!(t.priority, 3);
        assert_eq!(s.tasks(Some(&list.id), false).unwrap().len(), 1);
        assert_eq!(s.tasks_with_tag("errands").unwrap().len(), 1);
        assert_eq!(s.tasks_due_between("2026-12-20", "2026-12-21").unwrap().len(), 1);
        let t = s.update_task(&t.id, TaskInput { tags: vec![], ..input("Buy oat milk") }).unwrap();
        assert_eq!(t.title, "Buy oat milk");
        assert!(t.list_id.is_none());
        assert!(s.all_tags().unwrap().is_empty());
        s.delete_list(&list.id).unwrap();
        assert!(s.lists().unwrap().is_empty());
        assert!(s.create_task(input("  ")).is_err());
    }

    #[test]
    fn subtasks_follow_parent() {
        let s = Store::open_in_memory().unwrap();
        let list = s.create_list("Work").unwrap();
        let p = s.create_task(TaskInput { list_id: Some(list.id.clone()), ..input("Ship") }).unwrap();
        let c = s.create_task(TaskInput { parent_id: Some(p.id.clone()), ..input("Write tests") }).unwrap();
        assert_eq!(c.list_id.as_deref(), Some(list.id.as_str()));
        assert!(s.create_task(TaskInput { parent_id: Some(c.id.clone()), ..input("Too deep") }).is_err());
        s.delete_task(&p.id).unwrap();
        assert!(s.task(&c.id).is_err());
    }

    #[test]
    fn repeating_task_advances() {
        let s = Store::open_in_memory().unwrap();
        let future = crate::time::today() + chrono::Duration::days(3);
        let due = future.format("%Y-%m-%d").to_string();
        let t =
            s.create_task(TaskInput { due: Some(due), rrule: Some("FREQ=WEEKLY".into()), ..input("Bins") }).unwrap();
        let sub = s.create_task(TaskInput { parent_id: Some(t.id.clone()), ..input("Recycling") }).unwrap();
        s.complete_task(&sub.id).unwrap();
        let t = s.complete_task(&t.id).unwrap();
        assert!(t.completed_at.is_none());
        assert_eq!(t.due.unwrap(), (future + chrono::Duration::days(7)).format("%Y-%m-%d").to_string());
        assert!(s.task(&sub.id).unwrap().completed_at.is_none());
        assert!(s.create_task(TaskInput { rrule: Some("FREQ=DAILY".into()), ..input("No due") }).is_err());
    }

    #[test]
    fn counted_repeat_ends() {
        let s = Store::open_in_memory().unwrap();
        let t = s
            .create_task(TaskInput {
                due: Some("2030-01-01".into()),
                rrule: Some("FREQ=DAILY;COUNT=2".into()),
                ..input("Twice")
            })
            .unwrap();
        assert!(s.complete_task(&t.id).unwrap().completed_at.is_none());
        let t = s.complete_task(&t.id).unwrap();
        assert!(t.completed_at.is_some(), "the second completion ends the series");
    }

    #[test]
    fn parent_with_subtasks_cannot_become_subtask() {
        let s = Store::open_in_memory().unwrap();
        let a = s.create_task(input("A")).unwrap();
        let b = s.create_task(input("B")).unwrap();
        s.create_task(TaskInput { parent_id: Some(b.id.clone()), ..input("C") }).unwrap();
        assert!(s.update_task(&b.id, TaskInput { parent_id: Some(a.id.clone()), ..input("B") }).is_err());
    }

    #[test]
    fn failed_change_leaves_nothing_behind() {
        let s = Store::open_in_memory().unwrap();
        s.conn
            .execute_batch(
                "CREATE TRIGGER boom BEFORE INSERT ON task_tags WHEN NEW.tag = 'boom' \
                 BEGIN SELECT RAISE(ABORT, 'boom'); END;",
            )
            .unwrap();
        assert!(s.create_task(TaskInput { tags: vec!["ok".into(), "boom".into()], ..input("X") }).is_err());
        assert!(s.tasks(None, true).unwrap().is_empty());
        let t = s.create_task(TaskInput { tags: vec!["ok".into()], ..input("Y") }).unwrap();
        assert!(s.update_task(&t.id, TaskInput { tags: vec!["boom".into()], ..input("Y2") }).is_err());
        let t = s.task(&t.id).unwrap();
        assert_eq!((t.title.as_str(), t.tags.clone()), ("Y", vec!["ok".to_string()]));
    }

    #[test]
    fn deleted_tasks_and_lists_can_be_restored() {
        let s = Store::open_in_memory().unwrap();
        let list = s.create_list("Home").unwrap();
        let p = s.create_task(TaskInput { list_id: Some(list.id.clone()), ..input("Parent") }).unwrap();
        let early = s.create_task(TaskInput { parent_id: Some(p.id.clone()), ..input("Gone earlier") }).unwrap();
        s.delete_task(&early.id).unwrap();
        std::thread::sleep(std::time::Duration::from_millis(3));
        let kid = s.create_task(TaskInput { parent_id: Some(p.id.clone()), ..input("Kid") }).unwrap();
        s.delete_task(&p.id).unwrap();
        assert!(s.restore_task(&kid.id).is_err(), "parent is still deleted");
        s.restore_task(&p.id).unwrap();
        assert!(s.task(&kid.id).is_ok());
        assert!(s.task(&early.id).is_err(), "deleted before, stays deleted");
        assert!(s.restore_task(&p.id).is_err(), "nothing to restore");

        std::thread::sleep(std::time::Duration::from_millis(3));
        s.delete_list(&list.id).unwrap();
        assert!(s.task(&p.id).is_err());
        s.restore_list(&list.id).unwrap();
        assert_eq!(s.tasks(Some(&list.id), false).unwrap().len(), 2);
    }

    #[test]
    fn plain_task_completes_and_reopens() {
        let s = Store::open_in_memory().unwrap();
        let t = s.create_task(input("Call mum")).unwrap();
        assert!(s.complete_task(&t.id).unwrap().completed_at.is_some());
        assert!(s.tasks(None, false).unwrap().is_empty());
        assert!(s.reopen_task(&t.id).unwrap().completed_at.is_none());
    }

    #[test]
    fn start_deadline_and_estimate() {
        let s = Store::open_in_memory().unwrap();
        let t = |title: &str, f: fn(&mut TaskInput)| {
            let mut i = TaskInput { title: title.into(), ..Default::default() };
            f(&mut i);
            s.create_task(i)
        };
        t("Started", |i| i.start = Some("2026-12-10".into())).unwrap();
        t("Later", |i| i.start = Some("2026-12-20".into())).unwrap();
        t("Deadline today", |i| i.deadline = Some("2026-12-15T17:00".into())).unwrap();
        t("Due", |i| i.due = Some("2026-12-15".into())).unwrap();
        let est = t("Estimate", |i| i.estimate_minutes = Some(0)).unwrap();
        assert_eq!(est.estimate_minutes, None);
        let est = t("Estimate", |i| i.estimate_minutes = Some(u32::MAX)).unwrap();
        assert_eq!(est.estimate_minutes, Some(MAX_ESTIMATE));
        let mut today: Vec<_> = s.tasks_today("2026-12-16").unwrap().into_iter().map(|t| t.title).collect();
        today.sort();
        assert_eq!(today, vec!["Deadline today", "Due", "Started"]);
        // The calendar shows due dates, and start times (not start dates).
        t("Block", |i| i.start = Some("2026-12-15T14:00".into())).unwrap();
        let mut cal: Vec<_> =
            s.tasks_on_calendar("2026-12-15", "2026-12-16").unwrap().into_iter().map(|t| t.title).collect();
        cal.sort();
        assert_eq!(cal, vec!["Block", "Due"]);
        assert!(s.tasks_on_calendar("2026-12-10", "2026-12-11").unwrap().is_empty());
        // Starting after the deadline or the due date makes no sense.
        assert!(t("x", |i| {
            i.start = Some("2026-12-20".into());
            i.deadline = Some("2026-12-19".into());
        })
        .is_err());
        assert!(t("x", |i| {
            i.start = Some("2026-12-20".into());
            i.due = Some("2026-12-19".into());
        })
        .is_err());
    }

    #[test]
    fn repeating_task_moves_its_start_and_deadline_too() {
        let s = Store::open_in_memory().unwrap();
        let today = crate::time::today();
        let d = |n: i64| format((today + chrono::Duration::days(n)).and_time(chrono::NaiveTime::MIN), true);
        let task = s
            .create_task(TaskInput {
                title: "Report".into(),
                due: Some(d(2)),
                start: Some(d(0)),
                deadline: Some(d(3)),
                rrule: Some("FREQ=WEEKLY".into()),
                estimate_minutes: Some(90),
                ..Default::default()
            })
            .unwrap();
        let next = s.complete_task(&task.id).unwrap();
        assert_eq!(next.due, Some(d(9)));
        assert_eq!(next.start, Some(d(7)));
        assert_eq!(next.deadline, Some(d(10)));
        assert_eq!(next.estimate_minutes, Some(90));
    }
}
