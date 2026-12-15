//! Task templates: a task (with its subtasks) to add again and again, such as
//! a packing list or a weekly report. They belong to the profile and sync.

use chrono::{Duration, NaiveTime};
use rusqlite::params;
use serde::{Deserialize, Serialize};

use crate::time::{format, now_stamp, today};
use crate::{Error, Result, Store, Task, TaskInput};

/// What a template makes. The due date is relative, so a template used next
/// month is due next month.
#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq)]
#[serde(default)]
pub struct TemplateSpec {
    pub title: String,
    pub notes: String,
    pub priority: u8,
    pub tags: Vec<String>,
    pub rrule: Option<String>,
    pub estimate_minutes: Option<u32>,
    /// Due this many days after the day it's used (0: that day). None: no due date.
    pub due_in_days: Option<u32>,
    /// `HH:MM`, with `due_in_days`.
    pub due_time: Option<String>,
    /// Titles of its subtasks, in order.
    pub subtasks: Vec<String>,
    /// Its task's own reminders. None: the profile's default.
    pub reminders: Option<Vec<u32>>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct Template {
    pub id: String,
    pub name: String,
    pub spec: TemplateSpec,
}

const MAX_SUBTASKS: usize = 200;
/// Furthest ahead a template's due date can be: ten years.
const MAX_DAYS: u32 = 3660;

impl TemplateSpec {
    fn clean(mut self) -> Result<Self> {
        self.title = self.title.trim().to_string();
        if self.title.is_empty() {
            return Err(Error::Invalid("the template's task needs a title".into()));
        }
        self.subtasks = self.subtasks.iter().map(|s| s.trim().to_string()).filter(|s| !s.is_empty()).collect();
        if self.subtasks.len() > MAX_SUBTASKS {
            return Err(Error::Invalid(format!("a template holds at most {MAX_SUBTASKS} subtasks")));
        }
        if self.due_in_days.is_some_and(|d| d > MAX_DAYS) {
            return Err(Error::Invalid("a template's due date can be at most ten years ahead".into()));
        }
        self.due_time = match self.due_time.as_deref().map(str::trim).filter(|t| !t.is_empty()) {
            Some(t) if self.due_in_days.is_some() => Some(
                NaiveTime::parse_from_str(t, "%H:%M")
                    .map_err(|_| Error::Invalid(format!("not a time: {t}")))?
                    .format("%H:%M")
                    .to_string(),
            ),
            _ => None,
        };
        self.reminders = crate::reminders::clean_offsets(self.reminders)?;
        // The rest (tags, priority, repeat rule) is checked like any task's.
        self.input(None).clean()?;
        Ok(self)
    }

    /// The task it makes today, in `list_id`.
    fn input(&self, list_id: Option<String>) -> TaskInput {
        let due = self.due_in_days.map(|n| {
            let day = format((today() + Duration::days(n.into())).and_time(NaiveTime::MIN), true);
            match &self.due_time {
                Some(t) => format!("{day}T{t}"),
                None => day,
            }
        });
        TaskInput {
            title: self.title.clone(),
            notes: self.notes.clone(),
            list_id,
            parent_id: None,
            due,
            priority: self.priority,
            rrule: self.rrule.clone(),
            tags: self.tags.clone(),
            start: None,
            deadline: None,
            estimate_minutes: self.estimate_minutes,
            reminders: self.reminders.clone(),
        }
    }
}

fn clean_name(name: &str) -> Result<String> {
    let name = name.trim();
    if name.is_empty() {
        return Err(Error::Invalid("template name is empty".into()));
    }
    Ok(name.chars().take(200).collect())
}

impl Store {
    pub fn templates(&self) -> Result<Vec<Template>> {
        let mut st = self
            .conn
            .prepare("SELECT id, name, spec FROM templates WHERE deleted = 0 ORDER BY lower(name), created_at")?;
        let rows =
            st.query_map([], |r| Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?, r.get::<_, String>(2)?)))?;
        let mut out = Vec::new();
        for row in rows {
            let (id, name, spec) = row?;
            // One another device wrote in a form this one can't read is left out.
            if let Ok(spec) = serde_json::from_str(&spec) {
                out.push(Template { id, name, spec });
            }
        }
        Ok(out)
    }

    pub fn create_template(&self, name: &str, spec: TemplateSpec) -> Result<Template> {
        let name = clean_name(name)?;
        let spec = spec.clean()?;
        let id = uuid::Uuid::new_v4().to_string();
        self.conn.execute(
            "INSERT INTO templates (id, name, spec, created_at, updated_at) VALUES (?1, ?2, ?3, ?4, ?4)",
            params![id, name, serde_json::to_string(&spec)?, now_stamp()],
        )?;
        Ok(Template { id, name, spec })
    }

    /// A template made from a task and its open subtasks. A due date becomes
    /// "this many days after the day it's used", counted from today.
    pub fn template_from_task(&self, task_id: &str, name: &str) -> Result<Template> {
        let t = self.task(task_id)?;
        let subtasks = self.query_tasks("parent_id = ?1 AND completed_at IS NULL", &[&task_id])?;
        let (due_in_days, due_time) = match t.due.as_deref().map(crate::time::parse).transpose()? {
            Some(due) => {
                let days = (due.date() - today()).num_days().clamp(0, MAX_DAYS.into()) as u32;
                let time = t.due.as_deref().is_some_and(|d| d.contains('T')).then(|| due.format("%H:%M").to_string());
                (Some(days), time)
            }
            None => (None, None),
        };
        let spec = TemplateSpec {
            title: t.title,
            notes: t.notes,
            priority: t.priority,
            tags: t.tags,
            rrule: t.rrule,
            estimate_minutes: t.estimate_minutes,
            due_in_days,
            due_time,
            subtasks: subtasks.into_iter().map(|s| s.title).collect(),
            reminders: t.reminders,
        };
        self.create_template(name, spec)
    }

    pub fn delete_template(&self, id: &str) -> Result<()> {
        self.set_template_deleted(id, true)
    }

    pub fn restore_template(&self, id: &str) -> Result<()> {
        self.set_template_deleted(id, false)
    }

    fn set_template_deleted(&self, id: &str, deleted: bool) -> Result<()> {
        let n = self.conn.execute(
            "UPDATE templates SET deleted = ?2, updated_at = ?3 WHERE id = ?1 AND deleted = ?4",
            params![id, deleted, now_stamp(), !deleted],
        )?;
        if n == 0 {
            return Err(Error::NotFound(format!("template {id}")));
        }
        Ok(())
    }

    /// Add the template's task (and subtasks) to `list_id`.
    pub fn use_template(&self, id: &str, list_id: Option<String>) -> Result<Task> {
        let t = self
            .templates()?
            .into_iter()
            .find(|t| t.id == id)
            .ok_or_else(|| Error::NotFound(format!("template {id}")))?;
        self.atomic(|| {
            let task = self.create_task(t.spec.input(list_id))?;
            for title in &t.spec.subtasks {
                self.create_task(TaskInput {
                    title: title.clone(),
                    parent_id: Some(task.id.clone()),
                    ..Default::default()
                })?;
            }
            Ok(task)
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn templates_make_tasks_with_subtasks() {
        let s = Store::open_in_memory().unwrap();
        let trips = s.create_list("Trips").unwrap();
        let in_3 = format((today() + Duration::days(3)).and_time(NaiveTime::MIN), true);
        let t = s
            .create_task(TaskInput {
                title: "Pack".into(),
                due: Some(format!("{in_3}T08:30")),
                priority: 2,
                tags: vec!["travel".into()],
                estimate_minutes: Some(45),
                ..Default::default()
            })
            .unwrap();
        for sub in ["Passport", "Charger", "Done already"] {
            let st =
                s.create_task(TaskInput { title: sub.into(), parent_id: Some(t.id.clone()), ..Default::default() });
            if sub == "Done already" {
                s.complete_task(&st.unwrap().id).unwrap();
            }
        }
        let tpl = s.template_from_task(&t.id, " Packing ").unwrap();
        assert_eq!(tpl.name, "Packing");
        assert_eq!(tpl.spec.due_in_days, Some(3));
        assert_eq!(tpl.spec.due_time.as_deref(), Some("08:30"));
        assert_eq!(tpl.spec.subtasks, ["Passport", "Charger"]);
        assert_eq!(s.templates().unwrap(), vec![tpl.clone()]);

        let made = s.use_template(&tpl.id, Some(trips.id.clone())).unwrap();
        assert_eq!(made.due, Some(format!("{in_3}T08:30")));
        assert_eq!(made.list_id.as_deref(), Some(trips.id.as_str()));
        assert_eq!(
            (made.priority, made.estimate_minutes, made.tags.clone()),
            (2, Some(45), vec!["travel".to_string()])
        );
        let subs: Vec<_> =
            s.tasks(Some(&trips.id), false).unwrap().into_iter().filter(|x| x.parent_id.is_some()).collect();
        assert_eq!(subs.len(), 2);
        assert!(subs.iter().all(|x| x.parent_id.as_deref() == Some(made.id.as_str())));

        s.delete_template(&tpl.id).unwrap();
        assert!(s.templates().unwrap().is_empty());
        assert!(s.use_template(&tpl.id, None).is_err());
        s.restore_template(&tpl.id).unwrap();
        assert_eq!(s.templates().unwrap().len(), 1);
    }

    #[test]
    fn bad_templates_are_refused() {
        let s = Store::open_in_memory().unwrap();
        let ok = TemplateSpec { title: "Report".into(), ..Default::default() };
        assert!(s.create_template("", ok.clone()).is_err());
        assert!(s.create_template("x", TemplateSpec { title: " ".into(), ..Default::default() }).is_err());
        let bad_time = TemplateSpec { due_in_days: Some(1), due_time: Some("25:00".into()), ..ok.clone() };
        assert!(s.create_template("x", bad_time).is_err());
        let bad_rule = TemplateSpec { rrule: Some("FREQ=SOMETIMES".into()), ..ok.clone() };
        assert!(s.create_template("x", bad_rule).is_err());
        // A time without a due day is dropped.
        let t = s.create_template("x", TemplateSpec { due_time: Some("09:00".into()), ..ok }).unwrap();
        assert_eq!(t.spec.due_time, None);
        assert_eq!(s.use_template(&t.id, None).unwrap().due, None);
    }
}
