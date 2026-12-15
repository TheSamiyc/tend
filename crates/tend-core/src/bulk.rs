//! Changing many tasks at once. Each change runs through the same checks as
//! a single edit, and either every task changes or none does.

use serde::{Deserialize, Deserializer, Serialize};

use crate::{Result, Store, Task, TaskInput};

/// `null` → `Some(None)` (clear it); missing → `None` (leave it).
fn clear_or_set<'de, D: Deserializer<'de>, T: Deserialize<'de>>(
    d: D,
) -> std::result::Result<Option<Option<T>>, D::Error> {
    Option::<T>::deserialize(d).map(Some)
}

/// What to change on every chosen task. Missing parts are left as they are.
#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq)]
#[serde(default)]
pub struct BulkTaskChange {
    /// `Some(None)`: no list.
    #[serde(deserialize_with = "clear_or_set")]
    pub list_id: Option<Option<String>>,
    /// `Some(None)`: no due date.
    #[serde(deserialize_with = "clear_or_set")]
    pub due: Option<Option<String>>,
    pub priority: Option<u8>,
    pub add_tags: Vec<String>,
    pub remove_tags: Vec<String>,
}

/// Most tasks one bulk change takes.
const MAX: usize = 5000;

fn too_many(ids: &[String]) -> Result<()> {
    if ids.len() > MAX {
        return Err(crate::Error::Invalid(format!("at most {MAX} tasks at once")));
    }
    Ok(())
}

impl Store {
    pub fn bulk_update_tasks(&self, ids: &[String], change: &BulkTaskChange) -> Result<Vec<Task>> {
        too_many(ids)?;
        let norm = |t: &String| t.trim().trim_start_matches('#').to_lowercase();
        let remove: Vec<String> = change.remove_tags.iter().map(norm).collect();
        self.atomic(|| {
            let mut out = Vec::with_capacity(ids.len());
            for id in ids {
                let t = self.task(id)?;
                let mut input = TaskInput::from(&t);
                if let Some(list) = &change.list_id {
                    input.list_id = list.clone();
                }
                if let Some(due) = &change.due {
                    input.due = due.clone();
                }
                if let Some(p) = change.priority {
                    input.priority = p;
                }
                input.tags.retain(|tag| !remove.contains(tag));
                input.tags.extend(change.add_tags.iter().cloned());
                out.push(self.update_task_inner(id, input)?);
            }
            Ok(out)
        })
    }

    /// Complete every task (a repeating one moves to its next date).
    pub fn bulk_complete_tasks(&self, ids: &[String]) -> Result<Vec<Task>> {
        too_many(ids)?;
        self.atomic(|| ids.iter().map(|id| self.complete_task_inner(id)).collect())
    }

    /// Delete every task (and their subtasks). `bulk_restore_tasks` with the
    /// same ids undoes it.
    pub fn bulk_delete_tasks(&self, ids: &[String]) -> Result<()> {
        too_many(ids)?;
        self.atomic(|| ids.iter().try_for_each(|id| self.delete_task(id)))
    }

    pub fn bulk_restore_tasks(&self, ids: &[String]) -> Result<Vec<Task>> {
        too_many(ids)?;
        self.atomic(|| {
            // Parents first: a subtask can only come back after its parent,
            // and one deleted along with its parent comes back with it.
            let mut order: Vec<(bool, &String)> = Vec::new();
            for id in ids {
                let is_sub: bool =
                    self.conn.query_row("SELECT parent_id IS NOT NULL FROM tasks WHERE id = ?1", [id], |r| r.get(0))?;
                order.push((is_sub, id));
            }
            order.sort_by_key(|(sub, _)| *sub);
            let mut out = Vec::new();
            for (_, id) in order {
                let deleted: bool =
                    self.conn.query_row("SELECT deleted FROM tasks WHERE id = ?1", [id], |r| r.get(0))?;
                out.push(if deleted { self.restore_task(id)? } else { self.task(id)? });
            }
            Ok(out)
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn task(s: &Store, title: &str, f: impl FnOnce(&mut TaskInput)) -> Task {
        let mut i = TaskInput { title: title.into(), ..Default::default() };
        f(&mut i);
        s.create_task(i).unwrap()
    }

    #[test]
    fn changes_many_tasks_or_none() {
        let s = Store::open_in_memory().unwrap();
        let home = s.create_list("Home").unwrap();
        let a = task(&s, "A", |i| i.tags = vec!["old".into(), "keep".into()]);
        let b = task(&s, "B", |i| i.due = Some("2026-12-20".into()));
        let sub = task(&s, "B.1", |i| i.parent_id = Some(b.id.clone()));
        let ids = vec![a.id.clone(), b.id.clone()];

        let change: BulkTaskChange = serde_json::from_value(serde_json::json!({
            "list_id": home.id, "due": null, "priority": 3, "add_tags": ["#New"], "remove_tags": ["OLD"]
        }))
        .unwrap();
        assert_eq!(change.due, Some(None), "null clears the due date");
        let out = s.bulk_update_tasks(&ids, &change).unwrap();
        for t in &out {
            assert_eq!(t.list_id.as_deref(), Some(home.id.as_str()));
            assert_eq!(t.due, None);
            assert_eq!(t.priority, 3);
            assert!(t.tags.contains(&"new".to_string()) && !t.tags.contains(&"old".to_string()));
        }
        assert_eq!(out[0].tags, ["keep", "new"]);
        assert_eq!(s.task(&sub.id).unwrap().list_id.as_deref(), Some(home.id.as_str()), "subtasks follow");
        // Missing parts are left alone.
        let out = s.bulk_update_tasks(&ids, &BulkTaskChange { priority: Some(1), ..Default::default() }).unwrap();
        assert!(out.iter().all(|t| t.list_id.as_deref() == Some(home.id.as_str()) && t.priority == 1));

        // One bad task: nothing changes.
        let bad = vec![a.id.clone(), "missing".to_string()];
        assert!(s.bulk_update_tasks(&bad, &BulkTaskChange { priority: Some(2), ..Default::default() }).is_err());
        assert_eq!(s.task(&a.id).unwrap().priority, 1);
        let bad_due = BulkTaskChange { due: Some(Some("someday".into())), ..Default::default() };
        assert!(s.bulk_update_tasks(&ids, &bad_due).is_err());
        assert_eq!(s.task(&b.id).unwrap().due, None);
    }

    #[test]
    fn deletes_and_restores_with_subtasks() {
        let s = Store::open_in_memory().unwrap();
        let p = task(&s, "Parent", |_| {});
        let sub = task(&s, "Sub", |i| i.parent_id = Some(p.id.clone()));
        let other = task(&s, "Other", |_| {});
        // The subtask is chosen too, and listed before its parent.
        let ids = vec![sub.id.clone(), p.id.clone(), other.id.clone()];
        s.bulk_delete_tasks(&ids).unwrap();
        assert!(s.tasks(None, true).unwrap().is_empty());
        s.bulk_restore_tasks(&ids).unwrap();
        assert_eq!(s.tasks(None, true).unwrap().len(), 3);

        let done = s.bulk_complete_tasks(&[p.id.clone(), other.id.clone()]).unwrap();
        assert!(done.iter().all(|t| t.completed_at.is_some()));
    }
}
