//! Task filters and sorts, and filters saved by name ("smart lists"). Saved
//! filters belong to the profile and sync like lists do.

use rusqlite::params;
use serde::{Deserialize, Serialize};

use crate::search::like;
use crate::time::{format, now_stamp, today};
use crate::{Error, Result, Store, Task};

/// Which due dates a filter keeps. Days are the device's own.
#[derive(Debug, Clone, Copy, Default, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum DueFilter {
    #[default]
    Any,
    /// Due before today.
    Overdue,
    /// Due today or earlier.
    Today,
    /// Due in the next 7 days or earlier.
    Week,
    /// Has a due date.
    Dated,
    /// Has no due date.
    Undated,
}

#[derive(Debug, Clone, Copy, Default, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum TaskSort {
    /// Due date, then priority, then the list's own order.
    #[default]
    Due,
    Priority,
    Deadline,
    Title,
    /// Newest first.
    Created,
}

/// Which tasks to show, and in what order. Every part is optional; an empty
/// filter keeps every open task. Unknown fields (from a newer tend) are ignored.
#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq)]
#[serde(default)]
pub struct TaskFilter {
    /// List ids; `""` is tasks in no list. Empty: every list.
    pub lists: Vec<String>,
    /// Tasks with any of these tags. Empty: any tags.
    pub tags: Vec<String>,
    /// 0 to 3.
    pub min_priority: u8,
    pub due: DueFilter,
    /// Every word must appear in the title, notes or tags.
    pub text: String,
    pub include_completed: bool,
    pub sort: TaskSort,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct SavedFilter {
    pub id: String,
    pub name: String,
    pub filter: TaskFilter,
}

/// Add a query argument; its placeholder.
fn arg(v: Box<dyn rusqlite::ToSql>, args: &mut Vec<Box<dyn rusqlite::ToSql>>) -> String {
    args.push(v);
    format!("?{}", args.len())
}

/// Most tasks one filter returns.
const LIMIT: usize = 10_000;

impl TaskFilter {
    fn clean(mut self) -> Result<Self> {
        if self.min_priority > 3 {
            return Err(Error::Invalid("priority goes from 0 to 3".into()));
        }
        self.tags = self.tags.iter().map(|t| t.trim().trim_start_matches('#').to_lowercase()).collect();
        self.tags.retain(|t| !t.is_empty());
        self.tags.sort();
        self.tags.dedup();
        self.lists.sort();
        self.lists.dedup();
        self.text = self.text.trim().to_string();
        Ok(self)
    }
}

impl Store {
    /// Tasks that match `filter`, in its order. Subtasks are matched on their
    /// own; the caller shows the ones whose parent isn't listed at the top.
    pub fn filter_tasks(&self, filter: &TaskFilter) -> Result<Vec<Task>> {
        let f = filter.clone().clean()?;
        let mut conds: Vec<String> = Vec::new();
        let mut args: Vec<Box<dyn rusqlite::ToSql>> = Vec::new();
        if !f.include_completed {
            conds.push("completed_at IS NULL".into());
        }
        if !f.lists.is_empty() {
            let mut parts = Vec::new();
            let named: Vec<&String> = f.lists.iter().filter(|l| !l.is_empty()).collect();
            if named.len() < f.lists.len() {
                parts.push("list_id IS NULL".to_string());
            }
            if !named.is_empty() {
                let marks: Vec<String> = named.iter().map(|l| arg(Box::new((*l).clone()), &mut args)).collect();
                parts.push(format!("list_id IN ({})", marks.join(", ")));
            }
            conds.push(format!("({})", parts.join(" OR ")));
        }
        if !f.tags.is_empty() {
            let marks: Vec<String> = f.tags.iter().map(|t| arg(Box::new(t.clone()), &mut args)).collect();
            conds.push(format!("id IN (SELECT task_id FROM task_tags WHERE tag IN ({}))", marks.join(", ")));
        }
        if f.min_priority > 0 {
            let m = arg(Box::new(f.min_priority), &mut args);
            conds.push(format!("priority >= {m}"));
        }
        let day = |n: i64| format((today() + chrono::Duration::days(n)).and_time(chrono::NaiveTime::MIN), true);
        match f.due {
            DueFilter::Any => {}
            DueFilter::Dated => conds.push("due IS NOT NULL".into()),
            DueFilter::Undated => conds.push("due IS NULL".into()),
            // Dates sort before times on the same day, so "< tomorrow" keeps all of today.
            DueFilter::Overdue => conds.push(format!("due < {}", arg(Box::new(day(0)), &mut args))),
            DueFilter::Today => conds.push(format!("due < {}", arg(Box::new(day(1)), &mut args))),
            DueFilter::Week => conds.push(format!("due < {}", arg(Box::new(day(7)), &mut args))),
        }
        for word in f.text.split_whitespace() {
            let m = arg(Box::new(like(&word.trim_start_matches('#').to_lowercase())), &mut args);
            conds.push(format!(
                "(lower(title) LIKE {m} ESCAPE '\\' OR lower(notes) LIKE {m} ESCAPE '\\' \
                 OR id IN (SELECT task_id FROM task_tags WHERE tag LIKE {m} ESCAPE '\\'))"
            ));
        }
        let order = match f.sort {
            TaskSort::Due => "due IS NULL, due, priority DESC, position, created_at",
            TaskSort::Priority => "priority DESC, due IS NULL, due, position, created_at",
            TaskSort::Deadline => "deadline IS NULL, deadline, due IS NULL, due, priority DESC",
            TaskSort::Title => "lower(title), created_at",
            TaskSort::Created => "created_at DESC, rowid DESC",
        };
        let where_sql = if conds.is_empty() { "1".to_string() } else { conds.join(" AND ") };
        let refs: Vec<&dyn rusqlite::ToSql> = args.iter().map(|a| a.as_ref()).collect();
        self.query_tasks_ordered(&where_sql, &refs, &format!("completed_at IS NOT NULL, {order}"), LIMIT)
    }

    // ---- saved filters ----

    pub fn saved_filters(&self) -> Result<Vec<SavedFilter>> {
        let mut st =
            self.conn.prepare("SELECT id, name, spec FROM filters WHERE deleted = 0 ORDER BY position, created_at")?;
        let rows =
            st.query_map([], |r| Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?, r.get::<_, String>(2)?)))?;
        let mut out = Vec::new();
        for row in rows {
            let (id, name, spec) = row?;
            // A filter another device wrote in a form this one can't read still shows (as everything).
            let filter = serde_json::from_str(&spec).unwrap_or_default();
            out.push(SavedFilter { id, name, filter });
        }
        Ok(out)
    }

    pub fn create_filter(&self, name: &str, filter: TaskFilter) -> Result<SavedFilter> {
        let name = clean_name(name)?;
        let filter = filter.clean()?;
        let id = uuid::Uuid::new_v4().to_string();
        let now = now_stamp();
        let pos: i64 = self.conn.query_row("SELECT COALESCE(MAX(position), 0) + 1 FROM filters", [], |r| r.get(0))?;
        self.conn.execute(
            "INSERT INTO filters (id, name, spec, position, created_at, updated_at) VALUES (?1, ?2, ?3, ?4, ?5, ?5)",
            params![id, name, serde_json::to_string(&filter)?, pos, now],
        )?;
        Ok(SavedFilter { id, name, filter })
    }

    pub fn update_filter(&self, id: &str, name: &str, filter: TaskFilter) -> Result<SavedFilter> {
        let name = clean_name(name)?;
        let filter = filter.clean()?;
        let n = self.conn.execute(
            "UPDATE filters SET name = ?2, spec = ?3, updated_at = ?4 WHERE id = ?1 AND deleted = 0",
            params![id, name, serde_json::to_string(&filter)?, now_stamp()],
        )?;
        if n == 0 {
            return Err(Error::NotFound(format!("filter {id}")));
        }
        Ok(SavedFilter { id: id.to_string(), name, filter })
    }

    /// Delete a saved filter (not its tasks). `restore_filter` undoes it.
    pub fn delete_filter(&self, id: &str) -> Result<()> {
        self.set_filter_deleted(id, true)
    }

    pub fn restore_filter(&self, id: &str) -> Result<()> {
        self.set_filter_deleted(id, false)
    }

    fn set_filter_deleted(&self, id: &str, deleted: bool) -> Result<()> {
        let n = self.conn.execute(
            "UPDATE filters SET deleted = ?2, updated_at = ?3 WHERE id = ?1 AND deleted = ?4",
            params![id, deleted, now_stamp(), !deleted],
        )?;
        if n == 0 {
            return Err(Error::NotFound(format!("filter {id}")));
        }
        Ok(())
    }

    pub fn filter(&self, id: &str) -> Result<SavedFilter> {
        self.saved_filters()?.into_iter().find(|f| f.id == id).ok_or_else(|| Error::NotFound(format!("filter {id}")))
    }

    #[cfg(test)]
    fn filter_spec(&self, id: &str) -> Result<Option<String>> {
        use rusqlite::OptionalExtension;
        Ok(self.conn.query_row("SELECT spec FROM filters WHERE id = ?1", [id], |r| r.get(0)).optional()?)
    }
}

fn clean_name(name: &str) -> Result<String> {
    let name = name.trim();
    if name.is_empty() {
        return Err(Error::Invalid("filter name is empty".into()));
    }
    Ok(name.chars().take(200).collect())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::TaskInput;

    fn task(s: &Store, title: &str, f: impl FnOnce(&mut TaskInput)) -> Task {
        let mut i = TaskInput { title: title.into(), ..Default::default() };
        f(&mut i);
        s.create_task(i).unwrap()
    }

    fn titles(s: &Store, f: TaskFilter) -> Vec<String> {
        s.filter_tasks(&f).unwrap().into_iter().map(|t| t.title).collect()
    }

    #[test]
    fn filters_and_sorts() {
        let s = Store::open_in_memory().unwrap();
        let work = s.create_list("Work").unwrap();
        let d = |n: i64| format((today() + chrono::Duration::days(n)).and_time(chrono::NaiveTime::MIN), true);
        task(&s, "Old report", |i| {
            i.list_id = Some(work.id.clone());
            i.due = Some(d(-2));
            i.priority = 1;
            i.tags = vec!["Office".into()];
        });
        task(&s, "Call 100% sure", |i| {
            i.due = Some(format!("{}T18:00", d(0)));
            i.priority = 3;
        });
        task(&s, "Plan trip", |i| {
            i.due = Some(d(5));
            i.deadline = Some(d(6));
            i.tags = vec!["home".into()];
        });
        task(&s, "Someday", |_| {});
        let done = task(&s, "Done thing", |i| i.list_id = Some(work.id.clone()));
        s.complete_task(&done.id).unwrap();

        let all = TaskFilter::default();
        assert_eq!(titles(&s, all.clone()), ["Old report", "Call 100% sure", "Plan trip", "Someday"]);
        let f = |g: fn(&mut TaskFilter)| {
            let mut f = TaskFilter::default();
            g(&mut f);
            f
        };
        assert_eq!(titles(&s, f(|f| f.due = DueFilter::Overdue)), ["Old report"]);
        assert_eq!(titles(&s, f(|f| f.due = DueFilter::Today)), ["Old report", "Call 100% sure"]);
        assert_eq!(titles(&s, f(|f| f.due = DueFilter::Week)), ["Old report", "Call 100% sure", "Plan trip"]);
        assert_eq!(titles(&s, f(|f| f.due = DueFilter::Undated)), ["Someday"]);
        assert_eq!(titles(&s, f(|f| f.min_priority = 2)), ["Call 100% sure"]);
        assert_eq!(titles(&s, f(|f| f.tags = vec!["#OFFICE".into(), "home".into()])), ["Old report", "Plan trip"]);
        assert_eq!(titles(&s, f(|f| f.lists = vec![String::new()])), ["Call 100% sure", "Plan trip", "Someday"]);
        let mut in_work = f(|f| f.include_completed = true);
        in_work.lists = vec![work.id.clone()];
        assert_eq!(titles(&s, in_work), ["Old report", "Done thing"]);
        assert_eq!(titles(&s, f(|f| f.text = "100%".into())), ["Call 100% sure"]);
        assert!(titles(&s, f(|f| f.text = "1%0".into())).is_empty(), "% matches itself");
        assert_eq!(
            titles(&s, f(|f| f.sort = TaskSort::Priority)),
            ["Call 100% sure", "Old report", "Plan trip", "Someday"]
        );
        assert_eq!(
            titles(&s, f(|f| f.sort = TaskSort::Title)),
            ["Call 100% sure", "Old report", "Plan trip", "Someday"]
        );
        assert_eq!(titles(&s, f(|f| f.sort = TaskSort::Deadline))[0], "Plan trip");
        assert_eq!(titles(&s, f(|f| f.sort = TaskSort::Created))[0], "Someday");
        assert!(s.filter_tasks(&f(|f| f.min_priority = 4)).is_err());
    }

    #[test]
    fn saved_filters_round_trip() {
        let s = Store::open_in_memory().unwrap();
        let spec = TaskFilter { tags: vec!["#Home".into()], due: DueFilter::Week, ..Default::default() };
        let saved = s.create_filter("  This week at home ", spec).unwrap();
        assert_eq!(saved.name, "This week at home");
        assert_eq!(saved.filter.tags, ["home"]);
        assert_eq!(s.saved_filters().unwrap(), vec![saved.clone()]);
        let changed =
            s.update_filter(&saved.id, "Home", TaskFilter { sort: TaskSort::Title, ..saved.filter.clone() }).unwrap();
        assert_eq!(s.filter(&saved.id).unwrap(), changed);
        s.delete_filter(&saved.id).unwrap();
        assert!(s.saved_filters().unwrap().is_empty());
        s.restore_filter(&saved.id).unwrap();
        assert_eq!(s.saved_filters().unwrap().len(), 1);
        assert!(s.create_filter(" ", TaskFilter::default()).is_err());
        // A newer tend's fields are ignored, not an error.
        let spec: TaskFilter = serde_json::from_str(r#"{"due":"today","future":1}"#).unwrap();
        assert_eq!(spec.due, DueFilter::Today);
        assert!(s.filter_spec(&saved.id).unwrap().unwrap().contains("\"sort\":\"title\""));
    }
}
