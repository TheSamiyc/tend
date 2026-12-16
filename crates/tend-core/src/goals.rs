//! Goals: something bigger than a task, with milestones, and the tasks and
//! habits that count toward it.
//!
//! Progress is the share of a goal's parts that are done. Each milestone and
//! each one-off task counts as one part, done or not. Each habit counts as one
//! part worth how often it was met over the last 30 days. Repeating tasks keep
//! going, so they are listed but don't count. A goal with no parts has no
//! progress (None), and completing a goal doesn't change its parts.

use chrono::NaiveDate;
use rusqlite::{params, OptionalExtension, Row};
use serde::{Deserialize, Serialize};

use crate::time::{now_stamp, today};
use crate::{Error, Result, Store};

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct Goal {
    pub id: String,
    pub title: String,
    pub notes: String,
    /// Target date, `YYYY-MM-DD`.
    pub due: Option<String>,
    pub color: Option<String>,
    pub completed_at: Option<String>,
    pub archived: bool,
    pub created_at: String,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct GoalInput {
    pub title: String,
    pub notes: String,
    pub due: Option<String>,
    pub color: Option<String>,
    pub archived: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct Milestone {
    pub id: String,
    pub goal_id: String,
    pub title: String,
    pub due: Option<String>,
    pub done_at: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct GoalTask {
    pub id: String,
    pub title: String,
    pub due: Option<String>,
    pub done: bool,
    /// Repeating tasks don't count toward progress.
    pub repeats: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct GoalHabit {
    pub id: String,
    pub name: String,
    /// Share of due days met in the last 30, if it has any.
    pub rate_30: Option<f64>,
    pub streak: u32,
}

/// A goal with its parts and progress.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct GoalStatus {
    pub goal: Goal,
    pub milestones: Vec<Milestone>,
    pub tasks: Vec<GoalTask>,
    pub habits: Vec<GoalHabit>,
    /// 0 to 1, or None when nothing counts toward it yet.
    pub progress: Option<f64>,
}

const GOAL_COLS: &str = "id, title, notes, due, color, completed_at, archived, created_at";

fn goal_from_row(r: &Row) -> rusqlite::Result<Goal> {
    Ok(Goal {
        id: r.get(0)?,
        title: r.get(1)?,
        notes: r.get(2)?,
        due: r.get(3)?,
        color: r.get(4)?,
        completed_at: r.get(5)?,
        archived: r.get(6)?,
        created_at: r.get(7)?,
    })
}

fn clean_title(t: &str) -> Result<String> {
    let t = t.trim();
    if t.is_empty() {
        return Err(Error::Invalid("a title is needed".into()));
    }
    if t.chars().count() > 200 {
        return Err(Error::Invalid("titles are at most 200 characters".into()));
    }
    Ok(t.to_string())
}

fn clean_date(d: Option<String>) -> Result<Option<String>> {
    match d.map(|s| s.trim().to_string()).filter(|s| !s.is_empty()) {
        None => Ok(None),
        Some(s) => NaiveDate::parse_from_str(&s, "%Y-%m-%d")
            .map(|d| Some(d.format("%Y-%m-%d").to_string()))
            .map_err(|_| Error::Invalid(format!("not a date (YYYY-MM-DD): {s}"))),
    }
}

/// Progress from the parts, as described at the top of this file.
pub(crate) fn progress(milestones: &[Milestone], tasks: &[GoalTask], habits: &[GoalHabit]) -> Option<f64> {
    let mut parts = 0.0;
    let mut done = 0.0;
    for m in milestones {
        parts += 1.0;
        done += f64::from(u8::from(m.done_at.is_some()));
    }
    for t in tasks.iter().filter(|t| !t.repeats) {
        parts += 1.0;
        done += f64::from(u8::from(t.done));
    }
    for h in habits {
        parts += 1.0;
        done += h.rate_30.unwrap_or(0.0);
    }
    (parts > 0.0).then(|| (done / parts).clamp(0.0, 1.0))
}

impl Store {
    /// Goals in order: open ones, then done ones if asked; archived only if asked.
    pub fn goals(&self, include_done: bool, include_archived: bool) -> Result<Vec<Goal>> {
        let mut st = self.conn.prepare_cached(&format!(
            "SELECT {GOAL_COLS} FROM goals WHERE deleted = 0 AND (completed_at IS NULL OR ?1) AND (archived = 0 OR ?2) \
             ORDER BY completed_at IS NOT NULL, position, due IS NULL, due, created_at, id"
        ))?;
        let rows = st.query_map(params![include_done, include_archived], goal_from_row)?;
        Ok(rows.collect::<rusqlite::Result<_>>()?)
    }

    pub fn goal(&self, id: &str) -> Result<Goal> {
        self.conn
            .query_row(&format!("SELECT {GOAL_COLS} FROM goals WHERE id = ?1 AND deleted = 0"), [id], goal_from_row)
            .optional()?
            .ok_or_else(|| Error::NotFound(format!("goal {id}")))
    }

    pub fn create_goal(&self, input: GoalInput) -> Result<Goal> {
        let title = clean_title(&input.title)?;
        let due = clean_date(input.due)?;
        let id = uuid::Uuid::new_v4().to_string();
        let now = now_stamp();
        let position: i64 =
            self.conn.query_row("SELECT COALESCE(MAX(position), 0) + 1 FROM goals", [], |r| r.get(0))?;
        self.conn.execute(
            "INSERT INTO goals (id, title, notes, due, color, archived, position, created_at, updated_at) \
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?8)",
            params![id, title, input.notes.trim(), due, input.color, input.archived, position, now],
        )?;
        self.goal(&id)
    }

    pub fn update_goal(&self, id: &str, input: GoalInput) -> Result<Goal> {
        let title = clean_title(&input.title)?;
        let due = clean_date(input.due)?;
        self.goal(id)?;
        self.conn.execute(
            "UPDATE goals SET title = ?2, notes = ?3, due = ?4, color = ?5, archived = ?6, updated_at = ?7 WHERE id = ?1",
            params![id, title, input.notes.trim(), due, input.color, input.archived, now_stamp()],
        )?;
        self.goal(id)
    }

    /// Marks a goal reached, or open again.
    pub fn set_goal_done(&self, id: &str, done: bool) -> Result<Goal> {
        let g = self.goal(id)?;
        if g.completed_at.is_some() != done {
            let now = now_stamp();
            self.conn.execute(
                "UPDATE goals SET completed_at = ?2, updated_at = ?3 WHERE id = ?1",
                params![id, done.then_some(&now), now],
            )?;
        }
        self.goal(id)
    }

    /// Deletes a goal and its milestones; its tasks and habits stay, unlinked
    /// only in effect (they keep goal_id so a restore brings them back).
    pub fn delete_goal(&self, id: &str) -> Result<()> {
        self.set_goal_deleted(id, true)
    }

    pub fn restore_goal(&self, id: &str) -> Result<()> {
        self.set_goal_deleted(id, false)
    }

    fn set_goal_deleted(&self, id: &str, deleted: bool) -> Result<()> {
        let n = self.conn.execute(
            "UPDATE goals SET deleted = ?2, updated_at = ?3 WHERE id = ?1 AND deleted = ?4",
            params![id, deleted, now_stamp(), !deleted],
        )?;
        if n == 0 {
            return Err(Error::NotFound(format!("goal {id}")));
        }
        Ok(())
    }

    // ---- milestones ----

    pub fn milestones(&self, goal_id: &str) -> Result<Vec<Milestone>> {
        let mut st = self.conn.prepare_cached(
            "SELECT id, goal_id, title, due, done_at FROM goal_milestones WHERE goal_id = ?1 AND deleted = 0 \
             ORDER BY position, created_at, id",
        )?;
        let rows = st.query_map([goal_id], |r| {
            Ok(Milestone { id: r.get(0)?, goal_id: r.get(1)?, title: r.get(2)?, due: r.get(3)?, done_at: r.get(4)? })
        })?;
        Ok(rows.collect::<rusqlite::Result<_>>()?)
    }

    fn milestone(&self, id: &str) -> Result<Milestone> {
        self.conn
            .query_row(
                "SELECT id, goal_id, title, due, done_at FROM goal_milestones WHERE id = ?1 AND deleted = 0",
                [id],
                |r| {
                    Ok(Milestone {
                        id: r.get(0)?,
                        goal_id: r.get(1)?,
                        title: r.get(2)?,
                        due: r.get(3)?,
                        done_at: r.get(4)?,
                    })
                },
            )
            .optional()?
            .ok_or_else(|| Error::NotFound(format!("milestone {id}")))
    }

    pub fn add_milestone(&self, goal_id: &str, title: &str, due: Option<String>) -> Result<Milestone> {
        self.goal(goal_id)?;
        let title = clean_title(title)?;
        let due = clean_date(due)?;
        if self.milestones(goal_id)?.len() >= 100 {
            return Err(Error::Invalid("a goal can have at most 100 milestones".into()));
        }
        let id = uuid::Uuid::new_v4().to_string();
        let now = now_stamp();
        let position: i64 = self.conn.query_row(
            "SELECT COALESCE(MAX(position), 0) + 1 FROM goal_milestones WHERE goal_id = ?1",
            [goal_id],
            |r| r.get(0),
        )?;
        self.conn.execute(
            "INSERT INTO goal_milestones (id, goal_id, title, due, position, created_at, updated_at) \
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?6)",
            params![id, goal_id, title, due, position, now],
        )?;
        self.milestone(&id)
    }

    pub fn update_milestone(&self, id: &str, title: &str, due: Option<String>) -> Result<Milestone> {
        self.milestone(id)?;
        let title = clean_title(title)?;
        let due = clean_date(due)?;
        self.conn.execute(
            "UPDATE goal_milestones SET title = ?2, due = ?3, updated_at = ?4 WHERE id = ?1",
            params![id, title, due, now_stamp()],
        )?;
        self.milestone(id)
    }

    pub fn set_milestone_done(&self, id: &str, done: bool) -> Result<Milestone> {
        let m = self.milestone(id)?;
        if m.done_at.is_some() != done {
            let now = now_stamp();
            self.conn.execute(
                "UPDATE goal_milestones SET done_at = ?2, updated_at = ?3 WHERE id = ?1",
                params![id, done.then_some(&now), now],
            )?;
        }
        self.milestone(id)
    }

    pub fn delete_milestone(&self, id: &str) -> Result<()> {
        self.set_milestone_deleted(id, true)
    }

    pub fn restore_milestone(&self, id: &str) -> Result<()> {
        self.set_milestone_deleted(id, false)
    }

    fn set_milestone_deleted(&self, id: &str, deleted: bool) -> Result<()> {
        let n = self.conn.execute(
            "UPDATE goal_milestones SET deleted = ?2, updated_at = ?3 WHERE id = ?1 AND deleted = ?4",
            params![id, deleted, now_stamp(), !deleted],
        )?;
        if n == 0 {
            return Err(Error::NotFound(format!("milestone {id}")));
        }
        Ok(())
    }

    // ---- links ----

    /// Links a task to a goal, or unlinks it with None.
    pub fn set_task_goal(&self, task_id: &str, goal_id: Option<&str>) -> Result<()> {
        self.task(task_id)?;
        if let Some(g) = goal_id {
            self.goal(g)?;
        }
        self.conn.execute(
            "UPDATE tasks SET goal_id = ?2, updated_at = ?3 WHERE id = ?1",
            params![task_id, goal_id, now_stamp()],
        )?;
        Ok(())
    }

    /// Links a habit to a goal, or unlinks it with None.
    pub fn set_habit_goal(&self, habit_id: &str, goal_id: Option<&str>) -> Result<()> {
        self.habit(habit_id)?;
        if let Some(g) = goal_id {
            self.goal(g)?;
        }
        self.conn.execute(
            "UPDATE habits SET goal_id = ?2, updated_at = ?3 WHERE id = ?1",
            params![habit_id, goal_id, now_stamp()],
        )?;
        Ok(())
    }

    // ---- status ----

    pub fn goal_status(&self, id: &str) -> Result<GoalStatus> {
        let goal = self.goal(id)?;
        self.status_of(goal)
    }

    /// Every goal shown in the Goals view (open ones, and done ones if asked),
    /// with its parts and progress.
    pub fn goal_statuses(&self, include_done: bool) -> Result<Vec<GoalStatus>> {
        self.goals(include_done, false)?.into_iter().map(|g| self.status_of(g)).collect()
    }

    fn status_of(&self, goal: Goal) -> Result<GoalStatus> {
        let milestones = self.milestones(&goal.id)?;
        let mut st = self.conn.prepare_cached(
            "SELECT id, title, due, completed_at IS NOT NULL, rrule IS NOT NULL FROM tasks \
             WHERE goal_id = ?1 AND deleted = 0 ORDER BY completed_at IS NOT NULL, due IS NULL, due, position, created_at",
        )?;
        let tasks = st
            .query_map([&goal.id], |r| {
                Ok(GoalTask { id: r.get(0)?, title: r.get(1)?, due: r.get(2)?, done: r.get(3)?, repeats: r.get(4)? })
            })?
            .collect::<rusqlite::Result<Vec<_>>>()?;
        let mut habits = Vec::new();
        let day = today();
        for h in self.habits(true)?.into_iter().filter(|h| h.goal_id.as_deref() == Some(goal.id.as_str())) {
            let s = self.habit_status_on(h, day)?;
            habits.push(GoalHabit { id: s.habit.id, name: s.habit.name, rate_30: s.rate_30, streak: s.streak });
        }
        let progress = progress(&milestones, &tasks, &habits);
        Ok(GoalStatus { goal, milestones, tasks, habits, progress })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn goal(s: &Store, title: &str) -> Goal {
        s.create_goal(GoalInput { title: title.into(), ..Default::default() }).unwrap()
    }

    #[test]
    fn progress_counts_milestones_tasks_and_habits() {
        let m = |done: bool| Milestone {
            id: "m".into(),
            goal_id: "g".into(),
            title: "m".into(),
            due: None,
            done_at: done.then(|| "x".into()),
        };
        let t = |done, repeats| GoalTask { id: "t".into(), title: "t".into(), due: None, done, repeats };
        let h = |rate| GoalHabit { id: "h".into(), name: "h".into(), rate_30: rate, streak: 0 };
        assert_eq!(progress(&[], &[], &[]), None);
        assert_eq!(progress(&[m(true), m(false)], &[], &[]), Some(0.5));
        // A repeating task doesn't count; a habit counts by its rate.
        assert_eq!(progress(&[m(true)], &[t(false, false), t(false, true)], &[h(Some(0.5))]), Some(0.5));
        assert_eq!(progress(&[], &[], &[h(None)]), Some(0.0));
    }

    #[test]
    fn goals_milestones_and_links() {
        let s = Store::open_in_memory().unwrap();
        assert!(s.create_goal(GoalInput { title: "  ".into(), ..Default::default() }).is_err());
        assert!(s
            .create_goal(GoalInput { title: "X".into(), due: Some("soon".into()), ..Default::default() })
            .is_err());
        let g = s
            .create_goal(GoalInput {
                title: " Run a 10k ".into(),
                due: Some("2027-04-01".into()),
                ..Default::default()
            })
            .unwrap();
        assert_eq!((g.title.as_str(), g.due.as_deref()), ("Run a 10k", Some("2027-04-01")));
        assert_eq!(s.goal_status(&g.id).unwrap().progress, None);

        let m1 = s.add_milestone(&g.id, "5k without stopping", None).unwrap();
        s.add_milestone(&g.id, "8k", Some("2027-03-01".into())).unwrap();
        s.set_milestone_done(&m1.id, true).unwrap();
        let shoes = s.create_task(crate::TaskInput { title: "Buy shoes".into(), ..Default::default() }).unwrap();
        let run = s
            .create_task(crate::TaskInput {
                title: "Long run".into(),
                due: Some("2026-12-20".into()),
                rrule: Some("FREQ=WEEKLY".into()),
                ..Default::default()
            })
            .unwrap();
        s.set_task_goal(&shoes.id, Some(&g.id)).unwrap();
        s.set_task_goal(&run.id, Some(&g.id)).unwrap();
        assert!(s.set_task_goal(&shoes.id, Some("nope")).is_err());
        let st = s.goal_status(&g.id).unwrap();
        assert_eq!((st.milestones.len(), st.tasks.len()), (2, 2));
        assert!(st.tasks.iter().any(|t| t.repeats));
        // 1 of 2 milestones, 0 of 1 one-off task.
        assert_eq!(st.progress, Some(1.0 / 3.0));
        s.complete_task(&shoes.id).unwrap();
        assert_eq!(s.goal_status(&g.id).unwrap().progress, Some(2.0 / 3.0));
        // Editing a task keeps its goal.
        let mut input = crate::TaskInput { title: "Buy running shoes".into(), ..Default::default() };
        input.priority = 2;
        s.update_task(&shoes.id, input).unwrap();
        assert_eq!(s.task(&shoes.id).unwrap().goal_id.as_deref(), Some(g.id.as_str()));

        let h = s.create_habit(crate::HabitInput { name: "Stretch".into(), ..Default::default() }).unwrap();
        s.set_habit_goal(&h.id, Some(&g.id)).unwrap();
        let st = s.goal_status(&g.id).unwrap();
        assert_eq!(st.habits.len(), 1);
        assert_eq!(st.habits[0].rate_30, None, "nothing logged yet");
        s.set_habit_goal(&h.id, None).unwrap();
        assert!(s.goal_status(&g.id).unwrap().habits.is_empty());

        s.delete_milestone(&m1.id).unwrap();
        assert_eq!(s.milestones(&g.id).unwrap().len(), 1);
        s.restore_milestone(&m1.id).unwrap();

        let done = s.set_goal_done(&g.id, true).unwrap();
        assert!(done.completed_at.is_some());
        assert!(s.goal_statuses(false).unwrap().is_empty());
        assert_eq!(s.goal_statuses(true).unwrap().len(), 1);
        s.set_goal_done(&g.id, false).unwrap();
        let other = goal(&s, "Learn Spanish");
        s.update_goal(&other.id, GoalInput { title: "Learn Spanish".into(), archived: true, ..Default::default() })
            .unwrap();
        assert_eq!(s.goals(true, false).unwrap().len(), 1);
        assert_eq!(s.goals(true, true).unwrap().len(), 2);
        s.delete_goal(&g.id).unwrap();
        assert!(s.goal(&g.id).is_err());
        s.restore_goal(&g.id).unwrap();
        assert_eq!(s.goal_status(&g.id).unwrap().tasks.len(), 2, "links come back with it");
    }
}
