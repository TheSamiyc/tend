use std::path::PathBuf;

use serde_json::{json, Value};
use tend_core::{EventInput, Profile, ProfileManager, Store, Task, TaskFilter, TaskInput};

pub struct Server {
    dir: PathBuf,
    /// Serving Claude inside tend: profiles are visible by their own switch
    /// (`in_app_claude`) instead of the one for Claude Desktop.
    in_app: bool,
}

type R<T> = Result<T, String>;

fn s(e: impl std::fmt::Display) -> String {
    e.to_string()
}

fn str_arg<'a>(args: &'a Value, key: &str) -> Option<&'a str> {
    args.get(key).and_then(Value::as_str).map(str::trim).filter(|v| !v.is_empty())
}

fn req<'a>(args: &'a Value, key: &str) -> R<&'a str> {
    str_arg(args, key).ok_or_else(|| format!("missing required argument: {key}"))
}

/// `Some(Some(v))` set, `Some(None)` clear (null or ""), `None` leave as is.
fn opt_field(args: &Value, key: &str) -> Option<Option<String>> {
    match args.get(key) {
        None => None,
        Some(Value::Null) => Some(None),
        Some(Value::String(v)) if v.trim().is_empty() => Some(None),
        Some(v) => Some(Some(v.as_str().map(str::to_string).unwrap_or_else(|| v.to_string()))),
    }
}

/// `reminders`: a list of minutes before the item, `null` for the profile's
/// default. `None` when left out.
fn reminders_arg(args: &Value) -> R<Option<Option<Vec<u32>>>> {
    match args.get("reminders") {
        None => Ok(None),
        Some(Value::Null) => Ok(Some(None)),
        Some(Value::Array(a)) => a
            .iter()
            .map(|v| {
                v.as_u64()
                    .filter(|m| *m <= u32::MAX as u64)
                    .map(|m| m as u32)
                    .ok_or_else(|| format!("bad reminder: {v} (use minutes before, e.g. 0 or 30)"))
            })
            .collect::<R<Vec<u32>>>()
            .map(|v| Some(Some(v))),
        Some(other) => Err(format!("bad reminders: {other} (use a list of minutes, or null)")),
    }
}

fn tags_arg(args: &Value) -> Option<Vec<String>> {
    args.get("tags").and_then(Value::as_array).map(|a| a.iter().filter_map(Value::as_str).map(str::to_string).collect())
}

fn profile_json(p: &Profile, active: &str) -> Value {
    json!({
        "id": p.id,
        "name": p.name,
        "open_in_app": p.id == active,
        "synced": p.sync == tend_core::SyncMode::Synced,
    })
}

fn task_json(t: &Task, lists: &[tend_core::List]) -> Value {
    let list = t.list_id.as_ref().and_then(|id| lists.iter().find(|l| &l.id == id)).map(|l| l.name.clone());
    let priority = ["none", "low", "medium", "high"][t.priority.min(3) as usize];
    json!({
        "id": t.id,
        "title": t.title,
        "notes": t.notes,
        "due": t.due,
        "start": t.start,
        "deadline": t.deadline,
        "estimate_minutes": t.estimate_minutes,
        "reminders": t.reminders,
        "priority": priority,
        "repeat": t.rrule,
        "tags": t.tags,
        "list": list,
        "parent_id": t.parent_id,
        "completed": t.completed_at.is_some(),
    })
}

fn priority_arg(args: &Value) -> R<Option<u8>> {
    match args.get("priority") {
        None | Some(Value::Null) => Ok(None),
        Some(Value::Number(n)) => Ok(Some(n.as_u64().unwrap_or(0).min(3) as u8)),
        Some(Value::String(v)) => match v.to_lowercase().as_str() {
            "none" | "0" => Ok(Some(0)),
            "low" | "1" => Ok(Some(1)),
            "medium" | "2" => Ok(Some(2)),
            "high" | "3" => Ok(Some(3)),
            other => Err(format!("unknown priority: {other} (use none, low, medium or high)")),
        },
        Some(other) => Err(format!("bad priority: {other}")),
    }
}

impl Server {
    pub fn new(dir: PathBuf) -> Self {
        Self { dir, in_app: false }
    }

    /// For the assistant inside the app: sees only profiles with "Let the
    /// assistant in tend see this profile" turned on.
    pub fn in_app(dir: PathBuf) -> Self {
        Self { dir, in_app: true }
    }

    fn visible(&self, p: &Profile) -> bool {
        if self.in_app {
            p.in_app_claude
        } else {
            p.claude_access
        }
    }

    fn manager(&self) -> R<ProfileManager> {
        // Never `open`: that may write profiles.json while the app is using it.
        ProfileManager::open_existing(&self.dir).map_err(s)
    }

    /// The profile named in `args.profile` (name or id), else the one open in
    /// the app. Profiles hidden from Claude are treated as not existing.
    fn profile(&self, args: &Value) -> R<(Profile, Store)> {
        let mgr = self.manager()?;
        let visible: Vec<&Profile> = mgr.list().iter().filter(|p| self.visible(p)).collect();
        if visible.is_empty() {
            return Err(if self.in_app {
                "No profiles are shared with the assistant in tend. Turn it on for a profile in Settings → AI assistant.".into()
            } else {
                "No profiles are shared with Claude. In tend, open a profile's settings and turn on \"Let Claude see this profile\".".into()
            });
        }
        let names = || visible.iter().map(|p| p.name.as_str()).collect::<Vec<_>>().join(", ");
        let p = match str_arg(args, "profile") {
            Some(want) => {
                visible.iter().find(|p| p.id == want || p.name.eq_ignore_ascii_case(want)).copied().ok_or_else(
                    || format!("No profile called \"{want}\" is shared with Claude. Shared profiles: {}", names()),
                )?
            }
            None => {
                let active = mgr.active().map_err(s)?;
                if self.visible(active) {
                    visible.iter().find(|p| p.id == active.id).copied().unwrap()
                } else if visible.len() == 1 {
                    visible[0]
                } else {
                    return Err(format!("Say which profile to use. Shared profiles: {}", names()));
                }
            }
        };
        let store = mgr.open_store(&p.id).map_err(s)?;
        Ok((p.clone(), store))
    }

    fn list_id(store: &Store, args: &Value, create: bool) -> R<Option<Option<String>>> {
        let Some(field) = opt_field(args, "list") else { return Ok(None) };
        let Some(want) = field else { return Ok(Some(None)) };
        let lists = store.lists().map_err(s)?;
        if let Some(l) = lists.iter().find(|l| l.id == want || l.name.eq_ignore_ascii_case(&want)) {
            return Ok(Some(Some(l.id.clone())));
        }
        if create {
            return Ok(Some(Some(store.create_list(&want).map_err(s)?.id)));
        }
        Err(format!(
            "No list called \"{want}\". Lists: {}",
            lists.iter().map(|l| l.name.as_str()).collect::<Vec<_>>().join(", ")
        ))
    }

    pub fn call(&self, name: &str, args: &Value) -> R<Value> {
        match name {
            "list_profiles" => {
                let mgr = self.manager()?;
                let active = mgr.active().map_err(s)?.id.clone();
                Ok(json!(mgr
                    .list()
                    .iter()
                    .filter(|p| self.visible(p))
                    .map(|p| profile_json(p, &active))
                    .collect::<Vec<_>>()))
            }
            "list_filters" => {
                let (_, st) = self.profile(args)?;
                Ok(json!(st
                    .saved_filters()
                    .map_err(s)?
                    .iter()
                    .map(|f| json!({ "id": f.id, "name": f.name, "filter": f.filter }))
                    .collect::<Vec<_>>()))
            }
            "list_lists" => {
                let (_, st) = self.profile(args)?;
                Ok(json!(st
                    .lists()
                    .map_err(s)?
                    .iter()
                    .map(|l| json!({"id": l.id, "name": l.name}))
                    .collect::<Vec<_>>()))
            }
            "create_list" => {
                let (_, st) = self.profile(args)?;
                let l = st.create_list(req(args, "name")?).map_err(s)?;
                Ok(json!({"id": l.id, "name": l.name}))
            }
            "search" => {
                let (_, st) = self.profile(args)?;
                let r = st.search(req(args, "query")?, 50).map_err(s)?;
                let lists = st.lists().map_err(s)?;
                Ok(json!({
                    "tasks": r.tasks.iter().map(|t| task_json(t, &lists)).collect::<Vec<_>>(),
                    "events": r.events.iter().map(|e| json!({
                        "id": e.id, "title": e.title, "start": e.start, "end": e.end, "all_day": e.all_day,
                        "location": e.location, "notes": e.notes, "repeat": e.rrule, "time_zone": e.tz,
                        "reminders": e.reminders,
                    })).collect::<Vec<_>>(),
                }))
            }
            "list_tasks" => {
                let (_, st) = self.profile(args)?;
                // A saved filter, narrowed by the other arguments.
                let mut spec = match str_arg(args, "filter") {
                    Some(name) => {
                        let all = st.saved_filters().map_err(s)?;
                        let found = all.iter().find(|f| f.id == name || f.name.eq_ignore_ascii_case(name.trim()));
                        found.ok_or_else(|| format!("no saved filter named {name}"))?.filter.clone()
                    }
                    None => TaskFilter::default(),
                };
                if args.get("include_completed").and_then(Value::as_bool).unwrap_or(false) {
                    spec.include_completed = true;
                }
                if let Some(Some(id)) = Self::list_id(&st, args, false)? {
                    spec.lists = vec![id];
                }
                if let Some(tag) = str_arg(args, "tag") {
                    spec.tags = vec![tag.to_string()];
                }
                if let Some(sort) = str_arg(args, "sort") {
                    spec.sort = serde_json::from_value(json!(sort)).map_err(|_| format!("unknown sort: {sort}"))?;
                }
                let mut tasks = st.filter_tasks(&spec).map_err(s)?;
                if let Some(before) = str_arg(args, "due_before") {
                    tasks.retain(|t| t.due.as_deref().is_some_and(|d| d < before));
                }
                let lists = st.lists().map_err(s)?;
                Ok(json!(tasks.iter().map(|t| task_json(t, &lists)).collect::<Vec<_>>()))
            }
            "list_habits" => {
                let (_, st) = self.profile(args)?;
                Ok(json!(st
                    .habit_statuses()
                    .map_err(s)?
                    .iter()
                    .map(|h| json!({
                        "id": h.habit.id,
                        "name": h.habit.name,
                        "kind": h.habit.kind,
                        "goal": h.habit.target,
                        "unit": h.habit.unit,
                        "repeat": h.habit.rrule,
                        "due_today": h.today.scheduled,
                        "today": h.today.value,
                        "done_today": h.today.done,
                        "streak": h.streak,
                        "best_streak": h.best_streak,
                        "rate_30_days": h.rate_30,
                    }))
                    .collect::<Vec<_>>()))
            }
            "log_habit" => {
                let (_, st) = self.profile(args)?;
                let want = req(args, "habit")?;
                let all = st.habits(true).map_err(s)?;
                let h = all
                    .iter()
                    .find(|h| h.id == want || h.name.eq_ignore_ascii_case(want.trim()))
                    .ok_or_else(|| format!("no habit named {want}"))?;
                let date = str_arg(args, "date")
                    .map(str::to_string)
                    .unwrap_or_else(|| chrono::Local::now().format("%Y-%m-%d").to_string());
                let value = match args.get("value") {
                    None => Some(h.target),
                    Some(Value::Null) => None,
                    Some(v) => Some(v.as_f64().ok_or_else(|| format!("bad value: {v}"))?),
                };
                Ok(serde_json::to_value(st.log_habit(&h.id, &date, value).map_err(s)?).map_err(s)?)
            }
            "create_habit" => {
                let (_, st) = self.profile(args)?;
                let kind = match str_arg(args, "kind") {
                    Some(k) => serde_json::from_value(json!(k)).map_err(|_| format!("unknown kind: {k}"))?,
                    None => tend_core::HabitKind::Check,
                };
                let h = st
                    .create_habit(tend_core::HabitInput {
                        name: req(args, "name")?.to_string(),
                        kind,
                        target: args.get("goal").and_then(Value::as_f64),
                        unit: str_arg(args, "unit").unwrap_or("").to_string(),
                        remind_at: str_arg(args, "remind_at").map(str::to_string),
                        rrule: str_arg(args, "repeat").map(str::to_string),
                        ..Default::default()
                    })
                    .map_err(s)?;
                Ok(serde_json::to_value(h).map_err(s)?)
            }
            "list_goals" => {
                let (_, st) = self.profile(args)?;
                let done = args.get("include_done").and_then(Value::as_bool).unwrap_or(false);
                Ok(serde_json::to_value(st.goal_statuses(done).map_err(s)?).map_err(s)?)
            }
            "create_goal" => {
                let (_, st) = self.profile(args)?;
                let g = st
                    .create_goal(tend_core::GoalInput {
                        title: req(args, "title")?.to_string(),
                        notes: str_arg(args, "notes").unwrap_or("").to_string(),
                        due: str_arg(args, "due").map(str::to_string),
                        ..Default::default()
                    })
                    .map_err(s)?;
                if let Some(list) = args.get("milestones").and_then(Value::as_array) {
                    for m in list {
                        let title = m.as_str().ok_or_else(|| format!("bad milestone: {m}"))?;
                        st.add_milestone(&g.id, title, None).map_err(s)?;
                    }
                }
                Ok(serde_json::to_value(st.goal_status(&g.id).map_err(s)?).map_err(s)?)
            }
            "link_to_goal" => {
                let (_, st) = self.profile(args)?;
                let goal = match args.get("goal") {
                    None | Some(Value::Null) => None,
                    Some(v) => {
                        let want = v.as_str().ok_or_else(|| format!("bad goal: {v}"))?;
                        let all = st.goals(true, true).map_err(s)?;
                        Some(
                            all.into_iter()
                                .find(|g| g.id == want || g.title.eq_ignore_ascii_case(want.trim()))
                                .ok_or_else(|| format!("no goal named {want}"))?
                                .id,
                        )
                    }
                };
                match (str_arg(args, "task_id"), str_arg(args, "habit_id")) {
                    (Some(t), None) => st.set_task_goal(t, goal.as_deref()).map_err(s)?,
                    (None, Some(h)) => st.set_habit_goal(h, goal.as_deref()).map_err(s)?,
                    _ => return Err("give task_id or habit_id".into()),
                }
                Ok(json!({ "linked": goal }))
            }
            "complete_milestone" => {
                let (_, st) = self.profile(args)?;
                let done = args.get("done").and_then(Value::as_bool).unwrap_or(true);
                Ok(serde_json::to_value(st.set_milestone_done(req(args, "id")?, done).map_err(s)?).map_err(s)?)
            }
            "list_notes" => {
                let (_, st) = self.profile(args)?;
                let notes = st.notes(str_arg(args, "query"), 100).map_err(s)?;
                // Titles and a start of each body; read_note gives the whole.
                Ok(json!(notes
                    .iter()
                    .map(|n| json!({
                        "id": n.id,
                        "title": n.title,
                        "preview": n.body.chars().take(200).collect::<String>(),
                        "pinned": n.pinned,
                        "goal_id": n.goal_id,
                        "task_id": n.task_id,
                    }))
                    .collect::<Vec<_>>()))
            }
            "read_note" => {
                let (_, st) = self.profile(args)?;
                Ok(serde_json::to_value(st.note(req(args, "id")?).map_err(s)?).map_err(s)?)
            }
            "create_note" => {
                let (_, st) = self.profile(args)?;
                let n = st
                    .create_note(tend_core::NoteInput {
                        title: str_arg(args, "title").unwrap_or("").to_string(),
                        body: str_arg(args, "body").unwrap_or("").to_string(),
                        goal_id: str_arg(args, "goal_id").map(str::to_string),
                        task_id: str_arg(args, "task_id").map(str::to_string),
                        ..Default::default()
                    })
                    .map_err(s)?;
                Ok(serde_json::to_value(n).map_err(s)?)
            }
            "update_note" => {
                let (_, st) = self.profile(args)?;
                let id = req(args, "id")?;
                let old = st.note(id).map_err(s)?;
                let mut body = old.body.clone();
                if let Some(b) = str_arg(args, "body") {
                    body = b.to_string();
                }
                if let Some(more) = str_arg(args, "append") {
                    if !body.is_empty() && !body.ends_with('\n') {
                        body.push('\n');
                    }
                    body.push_str(more);
                }
                let n = st
                    .update_note(
                        id,
                        tend_core::NoteInput {
                            title: str_arg(args, "title").map(str::to_string).unwrap_or(old.title),
                            body,
                            pinned: old.pinned,
                            goal_id: old.goal_id,
                            task_id: old.task_id,
                        },
                    )
                    .map_err(s)?;
                Ok(serde_json::to_value(n).map_err(s)?)
            }
            "get_timer" => {
                let (_, st) = self.profile(args)?;
                Ok(serde_json::to_value(st.running_timer().map_err(s)?).map_err(s)?)
            }
            "start_timer" => {
                let (_, st) = self.profile(args)?;
                let focus = match args.get("focus_minutes") {
                    None | Some(Value::Null) => None,
                    Some(v) => Some(
                        v.as_u64().filter(|m| *m <= u32::MAX as u64).ok_or_else(|| format!("bad focus_minutes: {v}"))?
                            as u32,
                    ),
                };
                let e = st
                    .start_timer(tend_core::TimerStart {
                        task_id: str_arg(args, "task_id").map(str::to_string),
                        note: str_arg(args, "note").unwrap_or("").to_string(),
                        kind: if focus.is_some() { tend_core::TimeKind::Focus } else { tend_core::TimeKind::Track },
                        planned: focus,
                    })
                    .map_err(s)?;
                Ok(serde_json::to_value(e).map_err(s)?)
            }
            "stop_timer" => {
                let (_, st) = self.profile(args)?;
                Ok(serde_json::to_value(st.stop_timer().map_err(s)?).map_err(s)?)
            }
            "get_stats" => {
                let (_, st) = self.profile(args)?;
                let today = chrono::Local::now().date_naive();
                let to = match str_arg(args, "to") {
                    Some(t) => t.to_string(),
                    None => (today + chrono::Duration::days(1)).format("%Y-%m-%d").to_string(),
                };
                let from = match str_arg(args, "from") {
                    Some(f) => f.to_string(),
                    None => {
                        let d = chrono::NaiveDate::parse_from_str(&to, "%Y-%m-%d")
                            .map_err(|_| format!("bad date: {to}"))?;
                        (d - chrono::Duration::days(7)).format("%Y-%m-%d").to_string()
                    }
                };
                Ok(serde_json::to_value(st.stats(&from, &to).map_err(s)?).map_err(s)?)
            }
            "list_time_entries" => {
                let (_, st) = self.profile(args)?;
                let from = str_arg(args, "from")
                    .map(str::to_string)
                    .unwrap_or_else(|| chrono::Local::now().format("%Y-%m-%d").to_string());
                let to = match str_arg(args, "to") {
                    Some(t) => t.to_string(),
                    None => {
                        let d = chrono::NaiveDate::parse_from_str(&from, "%Y-%m-%d")
                            .map_err(|_| format!("bad date: {from}"))?;
                        (d + chrono::Duration::days(1)).format("%Y-%m-%d").to_string()
                    }
                };
                let entries = st.time_entries_between(&from, &to).map_err(s)?;
                let worked: i64 =
                    entries.iter().filter(|e| e.kind != tend_core::TimeKind::Break).map(|e| e.seconds).sum();
                Ok(json!({ "entries": entries, "total_minutes": worked / 60 }))
            }
            "log_time" => {
                let (_, st) = self.profile(args)?;
                let e = st
                    .add_time_entry(tend_core::TimeEntryInput {
                        task_id: str_arg(args, "task_id").map(str::to_string),
                        note: str_arg(args, "note").unwrap_or("").to_string(),
                        start: req(args, "start")?.to_string(),
                        end: req(args, "end")?.to_string(),
                    })
                    .map_err(s)?;
                Ok(serde_json::to_value(e).map_err(s)?)
            }
            "list_templates" => {
                let (_, st) = self.profile(args)?;
                Ok(json!(st
                    .templates()
                    .map_err(s)?
                    .iter()
                    .map(|t| json!({ "id": t.id, "name": t.name, "task": t.spec }))
                    .collect::<Vec<_>>()))
            }
            "use_template" => {
                let (_, st) = self.profile(args)?;
                let want = req(args, "template")?;
                let all = st.templates().map_err(s)?;
                let tpl = all
                    .iter()
                    .find(|t| t.id == want || t.name.eq_ignore_ascii_case(want.trim()))
                    .ok_or_else(|| format!("no template named {want}"))?;
                let list_id = Self::list_id(&st, args, true)?.flatten();
                let t = st.use_template(&tpl.id, list_id).map_err(s)?;
                let lists = st.lists().map_err(s)?;
                Ok(task_json(&t, &lists))
            }
            "create_task" => {
                let (_, st) = self.profile(args)?;
                let list_id = Self::list_id(&st, args, true)?.flatten();
                let t = st
                    .create_task(TaskInput {
                        title: req(args, "title")?.to_string(),
                        notes: str_arg(args, "notes").unwrap_or("").to_string(),
                        list_id,
                        parent_id: str_arg(args, "parent_id").map(str::to_string),
                        due: str_arg(args, "due").map(str::to_string),
                        priority: priority_arg(args)?.unwrap_or(0),
                        rrule: str_arg(args, "repeat").map(str::to_string),
                        tags: tags_arg(args).unwrap_or_default(),
                        start: str_arg(args, "start").map(str::to_string),
                        deadline: str_arg(args, "deadline").map(str::to_string),
                        estimate_minutes: args
                            .get("estimate_minutes")
                            .and_then(Value::as_u64)
                            .map(|m| m.min(u32::MAX as u64) as u32),
                        reminders: reminders_arg(args)?.flatten(),
                    })
                    .map_err(s)?;
                Ok(task_json(&t, &st.lists().map_err(s)?))
            }
            "update_task" => {
                let (_, st) = self.profile(args)?;
                let id = req(args, "id")?;
                let cur = st.task(id).map_err(s)?;
                let mut input = TaskInput {
                    title: cur.title.clone(),
                    notes: cur.notes.clone(),
                    list_id: cur.list_id.clone(),
                    parent_id: cur.parent_id.clone(),
                    due: cur.due.clone(),
                    priority: cur.priority,
                    rrule: cur.rrule.clone(),
                    tags: cur.tags.clone(),
                    start: cur.start.clone(),
                    deadline: cur.deadline.clone(),
                    estimate_minutes: cur.estimate_minutes,
                    reminders: cur.reminders.clone(),
                };
                if let Some(v) = reminders_arg(args)? {
                    input.reminders = v;
                }
                if let Some(v) = opt_field(args, "start") {
                    input.start = v;
                }
                if let Some(v) = opt_field(args, "deadline") {
                    input.deadline = v;
                }
                if let Some(v) = args.get("estimate_minutes") {
                    input.estimate_minutes = v.as_u64().map(|m| m.min(u32::MAX as u64) as u32);
                }
                if let Some(v) = str_arg(args, "title") {
                    input.title = v.to_string();
                }
                if let Some(v) = opt_field(args, "notes") {
                    input.notes = v.unwrap_or_default();
                }
                if let Some(v) = opt_field(args, "due") {
                    input.due = v;
                }
                if let Some(v) = opt_field(args, "repeat") {
                    input.rrule = v;
                }
                if let Some(v) = priority_arg(args)? {
                    input.priority = v;
                }
                if let Some(v) = tags_arg(args) {
                    input.tags = v;
                }
                if let Some(v) = Self::list_id(&st, args, true)? {
                    input.list_id = v;
                }
                let t = st.update_task(id, input).map_err(s)?;
                Ok(task_json(&t, &st.lists().map_err(s)?))
            }
            "complete_task" => {
                let (_, st) = self.profile(args)?;
                let t = st.complete_task(req(args, "id")?).map_err(s)?;
                let mut v = task_json(&t, &st.lists().map_err(s)?);
                if !v["completed"].as_bool().unwrap_or(false) {
                    v["note"] =
                        json!("This task repeats, so it moved to its next due date instead of being completed.");
                }
                Ok(v)
            }
            "reopen_task" => {
                let (_, st) = self.profile(args)?;
                let t = st.reopen_task(req(args, "id")?).map_err(s)?;
                Ok(task_json(&t, &st.lists().map_err(s)?))
            }
            "delete_task" => {
                let (_, st) = self.profile(args)?;
                let id = req(args, "id")?;
                let t = st.task(id).map_err(s)?;
                st.delete_task(id).map_err(s)?;
                Ok(json!({ "deleted": t.title }))
            }
            "agenda" => {
                let (p, st) = self.profile(args)?;
                let today = chrono::Local::now().date_naive();
                let from =
                    str_arg(args, "from").map(str::to_string).unwrap_or_else(|| today.format("%Y-%m-%d").to_string());
                let to = match str_arg(args, "to") {
                    Some(t) => t.to_string(),
                    None => {
                        let f = chrono::NaiveDate::parse_from_str(from.get(..10).unwrap_or(&from), "%Y-%m-%d")
                            .map_err(s)?;
                        (f + chrono::Duration::days(1)).format("%Y-%m-%d").to_string()
                    }
                };
                let events = st.events_between(&from, &to).map_err(s)?;
                let lists = st.lists().map_err(s)?;
                // Overdue tasks are included when the range starts today.
                let task_from =
                    if from <= today.format("%Y-%m-%d").to_string() { "1970-01-01".to_string() } else { from.clone() };
                let tasks = st.tasks_due_between(&task_from, &to).map_err(s)?;
                Ok(json!({
                    "profile": p.name,
                    "from": from,
                    "to_exclusive": to,
                    "events": events.iter().map(|o| json!({
                        "id": o.event.id,
                        "title": o.event.title,
                        "start": o.start,
                        "end": o.end,
                        "all_day": o.event.all_day,
                        "location": o.event.location,
                        "notes": o.event.notes,
                        "repeat": o.event.rrule,
                        "time_zone": o.event.tz,
                        "reminders": o.event.reminders,
                    })).collect::<Vec<_>>(),
                    "tasks_due": tasks.iter().map(|t| task_json(t, &lists)).collect::<Vec<_>>(),
                }))
            }
            "create_event" => {
                let (_, st) = self.profile(args)?;
                let start = req(args, "start")?;
                let all_day = args.get("all_day").and_then(Value::as_bool).unwrap_or(start.len() == 10);
                let e = st
                    .create_event(EventInput {
                        title: req(args, "title")?.to_string(),
                        notes: str_arg(args, "notes").unwrap_or("").to_string(),
                        location: str_arg(args, "location").unwrap_or("").to_string(),
                        start: start.to_string(),
                        end: str_arg(args, "end").map(str::to_string),
                        all_day,
                        rrule: str_arg(args, "repeat").map(str::to_string),
                        tz: str_arg(args, "time_zone").map(str::to_string),
                        reminders: reminders_arg(args)?.flatten(),
                    })
                    .map_err(s)?;
                Ok(serde_json::to_value(e).map_err(s)?)
            }
            "update_event" => {
                let (_, st) = self.profile(args)?;
                let id = req(args, "id")?;
                let cur = st.event(id).map_err(s)?;
                let mut input = EventInput {
                    title: cur.title,
                    notes: cur.notes,
                    location: cur.location,
                    start: cur.start,
                    end: cur.end,
                    all_day: cur.all_day,
                    rrule: cur.rrule,
                    tz: cur.tz,
                    reminders: cur.reminders,
                };
                if let Some(v) = reminders_arg(args)? {
                    input.reminders = v;
                }
                if let Some(v) = str_arg(args, "title") {
                    input.title = v.to_string();
                }
                if let Some(v) = str_arg(args, "start") {
                    input.start = v.to_string();
                }
                if let Some(v) = opt_field(args, "end") {
                    input.end = v;
                }
                if let Some(v) = opt_field(args, "notes") {
                    input.notes = v.unwrap_or_default();
                }
                if let Some(v) = opt_field(args, "location") {
                    input.location = v.unwrap_or_default();
                }
                if let Some(v) = opt_field(args, "repeat") {
                    input.rrule = v;
                }
                if let Some(v) = args.get("all_day").and_then(Value::as_bool) {
                    input.all_day = v;
                }
                if let Some(v) = opt_field(args, "time_zone") {
                    input.tz = v;
                }
                Ok(serde_json::to_value(st.update_event(id, input).map_err(s)?).map_err(s)?)
            }
            "delete_event" => {
                let (_, st) = self.profile(args)?;
                let id = req(args, "id")?;
                let e = st.event(id).map_err(s)?;
                st.delete_event(id).map_err(s)?;
                Ok(json!({ "deleted": e.title, "was_repeating": e.rrule.is_some() }))
            }
            _ => Err(format!("unknown tool: {name}")),
        }
    }
}

fn tool(
    name: &str,
    title: &str,
    description: &str,
    props: Value,
    required: &[&str],
    read_only: bool,
    destructive: bool,
) -> Value {
    let mut props = props;
    props["profile"] =
        json!({ "type": "string", "description": "Profile name or id. Defaults to the profile open in the app." });
    json!({
        "name": name,
        "title": title,
        "description": description,
        "inputSchema": { "type": "object", "properties": props, "required": required },
        "annotations": {
            "readOnlyHint": read_only,
            "destructiveHint": destructive,
            "idempotentHint": read_only,
            "openWorldHint": false
        }
    })
}

pub fn definitions() -> Vec<Value> {
    let date = "YYYY-MM-DD, or YYYY-MM-DDTHH:MM for a time (local time)";
    let repeat = "iCalendar RRULE, e.g. FREQ=DAILY, FREQ=WEEKLY;BYDAY=MO,WE, FREQ=MONTHLY. Null to stop repeating.";
    let reminders = json!({
        "type": ["array", "null"],
        "items": { "type": "integer", "minimum": 0 },
        "maxItems": 5,
        "description": "When to remind, in minutes before it is due or starts (for an all-day or date-only item, before the start of its day). [] for none; null for the profile's default."
    });
    let task_fields = json!({
        "title": { "type": "string" },
        "notes": { "type": "string" },
        "due": { "type": ["string", "null"], "description": date },
        "start": { "type": ["string", "null"], "description": "When work can start; the task shows in Today from then. Same format as due." },
        "deadline": { "type": ["string", "null"], "description": "A hard deadline, besides the planned due date. Same format as due." },
        "estimate_minutes": { "type": ["integer", "null"], "description": "How long it should take, in minutes." },
        "priority": { "type": "string", "enum": ["none", "low", "medium", "high"] },
        "tags": { "type": "array", "items": { "type": "string" } },
        "list": { "type": ["string", "null"], "description": "List name or id. A new name creates the list." },
        "repeat": { "type": ["string", "null"], "description": repeat },
        "reminders": reminders,
    });
    let mut create_task = task_fields.clone();
    create_task["parent_id"] = json!({ "type": "string", "description": "Make this a subtask of that task." });
    let mut update_task = task_fields;
    update_task["id"] = json!({ "type": "string" });
    let event_fields = json!({
        "title": { "type": "string" },
        "start": { "type": "string", "description": date },
        "end": { "type": ["string", "null"], "description": "Exclusive end. For all-day events, the day after the last day." },
        "all_day": { "type": "boolean" },
        "location": { "type": "string" },
        "notes": { "type": "string" },
        "repeat": { "type": ["string", "null"], "description": repeat },
        "time_zone": {
            "type": ["string", "null"],
            "description": "IANA time zone the start and end are in, e.g. America/New_York. Leave out for the device's own time."
        },
        "reminders": reminders,
    });
    let mut update_event = event_fields.clone();
    update_event["id"] = json!({ "type": "string" });
    let id = json!({ "id": { "type": "string" } });

    vec![
        tool(
            "list_profiles",
            "List profiles",
            "List the profiles the user shares with Claude, and which is open in the app.",
            json!({}),
            &[],
            true,
            false,
        ),
        tool(
            "agenda",
            "Agenda",
            "Events and due tasks for a date range (default: today, including overdue tasks).",
            json!({ "from": { "type": "string", "description": date }, "to": { "type": "string", "description": "Exclusive end date" } }),
            &[],
            true,
            false,
        ),
        tool(
            "list_tasks",
            "List tasks",
            "List tasks, optionally filtered by a saved filter, list, tag or due date. Subtasks have parent_id set.",
            json!({
                "filter": { "type": "string", "description": "Name of a saved filter (see list_filters)" },
                "list": { "type": "string" },
                "tag": { "type": "string" },
                "due_before": { "type": "string", "description": "Only tasks due before this date" },
                "include_completed": { "type": "boolean" },
                "sort": { "type": "string", "enum": ["due", "priority", "deadline", "title", "created"] }
            }),
            &[],
            true,
            false,
        ),
        tool(
            "search",
            "Search",
            "Find tasks (title, notes, tags) and events (title, notes, location) containing every word of the query.",
            json!({ "query": { "type": "string" } }),
            &["query"],
            true,
            false,
        ),
        tool("list_lists", "List task lists", "List the task lists in a profile.", json!({}), &[], true, false),
        tool(
            "list_filters",
            "List saved filters",
            "List the task filters saved in a profile (smart lists). Pass one's name to list_tasks as filter.",
            json!({}),
            &[],
            true,
            false,
        ),
        tool(
            "create_list",
            "Create list",
            "Create a task list.",
            json!({ "name": { "type": "string" } }),
            &["name"],
            false,
            false,
        ),
        tool("create_task", "Create task", "Add a task.", create_task, &["title"], false, false),
        tool(
            "list_habits",
            "List habits",
            "Habits with today's progress, current and best streak, and how often they were met in the last 30 days.",
            json!({}),
            &[],
            true,
            false,
        ),
        tool(
            "log_habit",
            "Log a habit",
            "Record a habit for a day. Without a value it is marked done (its goal); null clears the day.",
            json!({
                "habit": { "type": "string", "description": "Habit name or id." },
                "date": { "type": "string", "description": "YYYY-MM-DD. Defaults to today." },
                "value": { "type": ["number", "null"], "description": "For count habits the number, for duration habits minutes, for checks 1 or 0." },
            }),
            &["habit"],
            false,
            false,
        ),
        tool(
            "create_habit",
            "Create habit",
            "Add a habit to track.",
            json!({
                "name": { "type": "string" },
                "kind": { "type": "string", "enum": ["check", "count", "duration"], "description": "Done or not, a number, or minutes. Default check." },
                "goal": { "type": "number", "description": "The day's goal for count (e.g. 8) or duration (minutes) habits." },
                "unit": { "type": "string", "description": "What a count habit counts, e.g. glasses." },
                "repeat": { "type": "string", "description": "Which days, as an RRULE: FREQ=DAILY (default), FREQ=WEEKLY;BYDAY=MO,WE,FR..." },
                "remind_at": { "type": "string", "description": "HH:MM to remind on due days not done yet." },
            }),
            &["name"],
            false,
            false,
        ),
        tool(
            "list_goals",
            "List goals",
            "Goals with their milestones, linked tasks and habits, and progress (0-1; milestones and one-off tasks count as done or not, habits by their 30-day rate).",
            json!({ "include_done": { "type": "boolean", "description": "Also goals already reached." } }),
            &[],
            true,
            false,
        ),
        tool(
            "create_goal",
            "Create goal",
            "Add a goal, optionally with milestones.",
            json!({
                "title": { "type": "string" },
                "notes": { "type": "string" },
                "due": { "type": "string", "description": "Target date, YYYY-MM-DD." },
                "milestones": { "type": "array", "items": { "type": "string" } },
            }),
            &["title"],
            false,
            false,
        ),
        tool(
            "link_to_goal",
            "Link to a goal",
            "Make a task or habit count toward a goal, or unlink it with goal null.",
            json!({
                "task_id": { "type": "string" },
                "habit_id": { "type": "string" },
                "goal": { "type": ["string", "null"], "description": "Goal title or id; null unlinks." },
            }),
            &["goal"],
            false,
            false,
        ),
        tool(
            "complete_milestone",
            "Complete a milestone",
            "Tick off a goal's milestone (or untick it with done false).",
            json!({ "id": { "type": "string" }, "done": { "type": "boolean" } }),
            &["id"],
            false,
            false,
        ),
        tool(
            "list_notes",
            "List notes",
            "Notes (pinned first, then latest changed) with a preview; with query, only those containing every word.",
            json!({ "query": { "type": "string" } }),
            &[],
            true,
            false,
        ),
        tool(
            "read_note",
            "Read a note",
            "A note's whole Markdown body.",
            json!({ "id": { "type": "string" } }),
            &["id"],
            true,
            false,
        ),
        tool(
            "create_note",
            "Create note",
            "Add a Markdown note (\"- [ ] item\" lines are checklist items), optionally about a goal or task.",
            json!({
                "title": { "type": "string", "description": "Defaults to the body's first line." },
                "body": { "type": "string" },
                "goal_id": { "type": "string" },
                "task_id": { "type": "string" },
            }),
            &[],
            false,
            false,
        ),
        tool(
            "update_note",
            "Update note",
            "Change a note's title or body, or append lines to it.",
            json!({
                "id": { "type": "string" },
                "title": { "type": "string" },
                "body": { "type": "string", "description": "Replaces the whole body." },
                "append": { "type": "string", "description": "Added at the end on a new line." },
            }),
            &["id"],
            false,
            false,
        ),
        tool(
            "get_timer",
            "Get the running timer",
            "The timer or focus session running now, or null. Times are UTC.",
            json!({}),
            &[],
            true,
            false,
        ),
        tool(
            "start_timer",
            "Start a timer",
            "Start tracking time, optionally on a task, or a focus session of some minutes. Stops the timer running, if any.",
            json!({
                "task_id": { "type": "string", "description": "The task the time is spent on." },
                "note": { "type": "string" },
                "focus_minutes": { "type": "integer", "description": "Make it a focus session that ends by itself after this many minutes (1-240)." },
            }),
            &[],
            false,
            false,
        ),
        tool(
            "stop_timer",
            "Stop the timer",
            "Stop the running timer. Returns the finished entry, or null if none was running.",
            json!({}),
            &[],
            false,
            false,
        ),
        tool(
            "get_stats",
            "Get stats",
            "What got done over local days from (inclusive) to (exclusive): tasks completed, time tracked and in focus (seconds), focus sessions, habits due and done, per day and in total, plus where the time went and completions by tag. Counts only, no score.",
            json!({
                "from": { "type": "string", "description": "YYYY-MM-DD. Defaults to 7 days before to." },
                "to": { "type": "string", "description": "YYYY-MM-DD, not included. Defaults to tomorrow (so today is the last day)." },
            }),
            &[],
            true,
            false,
        ),
        tool(
            "list_time_entries",
            "List time spent",
            "Time entries overlapping local days from (inclusive) to (exclusive), with total minutes (breaks left out). Times are UTC.",
            json!({
                "from": { "type": "string", "description": "YYYY-MM-DD. Defaults to today." },
                "to": { "type": "string", "description": "YYYY-MM-DD, not included. Defaults to the day after from." },
            }),
            &[],
            true,
            false,
        ),
        tool(
            "log_time",
            "Log time spent",
            "Record time already spent, e.g. a meeting that wasn't timed.",
            json!({
                "task_id": { "type": "string" },
                "note": { "type": "string" },
                "start": { "type": "string", "description": "Local YYYY-MM-DDTHH:MM, or a UTC time ending in Z." },
                "end": { "type": "string", "description": "Same form as start; at most 24 hours later and not in the future." },
            }),
            &["start", "end"],
            false,
            false,
        ),
        tool(
            "list_templates",
            "List task templates",
            "List the task templates saved in a profile (a task with subtasks to add again and again).",
            json!({}),
            &[],
            true,
            false,
        ),
        tool(
            "use_template",
            "Add a task from a template",
            "Add a template's task and its subtasks, due relative to today.",
            json!({
                "template": { "type": "string", "description": "The template's name or id" },
                "list": { "type": "string", "description": "List to add it to (made if missing)" }
            }),
            &["template"],
            false,
            false,
        ),
        tool(
            "update_task",
            "Update task",
            "Change a task. Only the fields given change; null clears a field.",
            update_task,
            &["id"],
            false,
            false,
        ),
        tool(
            "complete_task",
            "Complete task",
            "Mark a task done. A repeating task moves to its next date instead.",
            id.clone(),
            &["id"],
            false,
            false,
        ),
        tool("reopen_task", "Reopen task", "Mark a completed task as not done.", id.clone(), &["id"], false, false),
        tool("delete_task", "Delete task", "Delete a task and its subtasks.", id.clone(), &["id"], false, true),
        tool("create_event", "Create event", "Add a calendar event.", event_fields, &["title", "start"], false, false),
        tool(
            "update_event",
            "Update event",
            "Change an event (the whole series if it repeats). Only the fields given change.",
            update_event,
            &["id"],
            false,
            false,
        ),
        tool(
            "delete_event",
            "Delete event",
            "Delete an event (the whole series if it repeats).",
            id,
            &["id"],
            false,
            true,
        ),
    ]
}

#[cfg(test)]
mod tests {
    use super::*;
    use tend_core::SyncMode;

    fn call(srv: &Server, name: &str, args: Value) -> Value {
        let msg =
            json!({"jsonrpc": "2.0", "id": 1, "method": "tools/call", "params": {"name": name, "arguments": args}});
        srv.handle(&msg).unwrap()["result"].clone()
    }

    fn ok(srv: &Server, name: &str, args: Value) -> Value {
        let r = call(srv, name, args);
        assert_eq!(r["isError"], false, "{name} failed: {}", r["content"][0]["text"]);
        r["structuredContent"]["result"].clone()
    }

    #[test]
    fn protocol_handshake() {
        let dir = tempfile::tempdir().unwrap();
        let srv = Server::new(dir.path().into());
        let init = srv
            .handle(&json!({"jsonrpc": "2.0", "id": 0, "method": "initialize", "params": {"protocolVersion": "2025-03-26"}}))
            .unwrap();
        assert_eq!(init["result"]["protocolVersion"], "2025-03-26");
        assert!(srv.handle(&json!({"jsonrpc": "2.0", "method": "notifications/initialized"})).is_none());
        let tools = srv.handle(&json!({"jsonrpc": "2.0", "id": 1, "method": "tools/list"})).unwrap();
        assert_eq!(tools["result"]["tools"].as_array().unwrap().len(), 34);
        let bad = srv.handle(&json!({"jsonrpc": "2.0", "id": 2, "method": "nope"})).unwrap();
        assert_eq!(bad["error"]["code"], -32601);
    }

    #[test]
    fn tasks_and_events_round_trip() {
        let dir = tempfile::tempdir().unwrap();
        ProfileManager::open(dir.path()).unwrap(); // first run: "Personal", shared with Claude
        let srv = Server::new(dir.path().into());

        let t = ok(
            &srv,
            "create_task",
            json!({"title": "Buy milk", "due": "2026-12-20", "priority": "high", "tags": ["errands"], "list": "Groceries"}),
        );
        assert_eq!(t["list"], "Groceries");
        assert_eq!(t["reminders"], Value::Null, "the profile's default");
        let id = t["id"].as_str().unwrap();
        let t = ok(&srv, "update_task", json!({"id": id, "reminders": [60, 0]}));
        assert_eq!(t["reminders"], json!([0, 60]));
        let t = ok(&srv, "update_task", json!({"id": id, "due": null, "notes": "oat"}));
        assert_eq!(t["due"], Value::Null);
        assert_eq!(t["priority"], "high");
        assert_eq!(t["reminders"], json!([0, 60]), "left out: kept");
        assert_eq!(call(&srv, "update_task", json!({"id": id, "reminders": [-5]}))["isError"], true);
        assert_eq!(call(&srv, "update_task", json!({"id": id, "reminders": "soon"}))["isError"], true);
        assert_eq!(ok(&srv, "list_tasks", json!({"tag": "#errands"})).as_array().unwrap().len(), 1);
        assert_eq!(ok(&srv, "list_tasks", json!({"sort": "priority"})).as_array().unwrap().len(), 1);
        assert_eq!(call(&srv, "list_tasks", json!({"sort": "random"}))["isError"], true);
        assert_eq!(call(&srv, "list_tasks", json!({"filter": "Nope"}))["isError"], true);
        assert_eq!(ok(&srv, "list_filters", json!({})), json!([]));
        assert_eq!(ok(&srv, "list_templates", json!({})), json!([]));
        let h = ok(&srv, "create_habit", json!({"name": "Water", "kind": "count", "goal": 8, "unit": "glasses"}));
        assert_eq!(h["target"], 8.0);
        assert_eq!(call(&srv, "create_habit", json!({"name": "X", "kind": "sometimes"}))["isError"], true);
        assert_eq!(ok(&srv, "log_habit", json!({"habit": "water", "value": 3}))["value"], 3.0);
        assert_eq!(ok(&srv, "log_habit", json!({"habit": "Water"}))["done"], true, "no value: the goal");
        let list = ok(&srv, "list_habits", json!({}));
        assert_eq!((list[0]["done_today"].clone(), list[0]["streak"].clone()), (json!(true), json!(1)));
        assert_eq!(call(&srv, "log_habit", json!({"habit": "Nope"}))["isError"], true);
        let g = ok(&srv, "create_goal", json!({"title": "Run a 10k", "due": "2027-04-01", "milestones": ["5k", "8k"]}));
        assert_eq!(g["milestones"].as_array().unwrap().len(), 2);
        assert_eq!(ok(&srv, "link_to_goal", json!({"task_id": id, "goal": "run a 10k"}))["linked"], g["goal"]["id"]);
        assert_eq!(call(&srv, "link_to_goal", json!({"goal": "Run a 10k"}))["isError"], true);
        assert_eq!(call(&srv, "link_to_goal", json!({"task_id": id, "goal": "Nope"}))["isError"], true);
        let m = g["milestones"][0]["id"].as_str().unwrap();
        assert!(ok(&srv, "complete_milestone", json!({"id": m}))["done_at"].is_string());
        let goals = ok(&srv, "list_goals", json!({}));
        assert_eq!(goals[0]["tasks"].as_array().unwrap().len(), 1);
        assert_eq!(goals[0]["progress"], json!(1.0 / 3.0));
        let n = ok(&srv, "create_note", json!({"body": "# Packing\n- [ ] socks"}));
        assert_eq!(n["title"], "Packing");
        let nid = n["id"].as_str().unwrap();
        let n = ok(&srv, "update_note", json!({"id": nid, "append": "- [ ] charger"}));
        assert_eq!(n["body"], "# Packing\n- [ ] socks\n- [ ] charger");
        assert_eq!(ok(&srv, "list_notes", json!({"query": "charger"}))[0]["id"], nid);
        assert_eq!(ok(&srv, "read_note", json!({"id": nid}))["title"], "Packing");
        assert_eq!(call(&srv, "read_note", json!({"id": "nope"}))["isError"], true);
        assert_eq!(ok(&srv, "get_timer", json!({})), Value::Null);
        let tm = ok(&srv, "start_timer", json!({"task_id": id, "focus_minutes": 25}));
        assert_eq!(
            (tm["kind"].clone(), tm["planned"].clone(), tm["task_title"].clone()),
            (json!("focus"), json!(25), json!("Buy milk"))
        );
        assert_eq!(ok(&srv, "get_timer", json!({}))["id"], tm["id"]);
        assert_eq!(call(&srv, "start_timer", json!({"focus_minutes": 0}))["isError"], true);
        assert_eq!(ok(&srv, "stop_timer", json!({}))["id"], tm["id"]);
        assert_eq!(ok(&srv, "stop_timer", json!({})), Value::Null);
        let logged =
            ok(&srv, "log_time", json!({"note": "call", "start": "2026-01-05T09:00", "end": "2026-01-05T09:40"}));
        assert_eq!(logged["seconds"], 2400);
        assert_eq!(
            call(&srv, "log_time", json!({"start": "2026-01-05T10:00", "end": "2026-01-05T09:00"}))["isError"],
            true
        );
        let day = ok(&srv, "list_time_entries", json!({"from": "2026-01-05"}));
        assert_eq!((day["entries"].as_array().unwrap().len(), day["total_minutes"].clone()), (1, json!(40)));
        let stats = ok(&srv, "get_stats", json!({"from": "2026-01-05", "to": "2026-01-06"}));
        assert_eq!((stats["tracked"].clone(), stats["days"].as_array().unwrap().len()), (json!(2400), 1));
        assert_eq!(ok(&srv, "get_stats", json!({}))["days"].as_array().unwrap().len(), 7);
        assert_eq!(call(&srv, "get_stats", json!({"from": "2026-01-06", "to": "2026-01-05"}))["isError"], true);
        assert_eq!(call(&srv, "use_template", json!({"template": "Packing"}))["isError"], true);
        assert_eq!(ok(&srv, "search", json!({"query": "errands"}))["tasks"].as_array().unwrap().len(), 1);
        assert_eq!(ok(&srv, "complete_task", json!({"id": id}))["completed"], true);
        assert_eq!(ok(&srv, "list_tasks", json!({})).as_array().unwrap().len(), 0);

        let e = ok(
            &srv,
            "create_event",
            json!({"title": "Dentist", "start": "2026-12-15T10:00", "end": "2026-12-15T11:00", "reminders": [1440, 30]}),
        );
        let e = ok(&srv, "update_event", json!({"id": e["id"], "reminders": null}));
        assert_eq!(e["reminders"], Value::Null, "null: back to the default");
        let e = ok(&srv, "update_event", json!({"id": e["id"], "reminders": []}));
        let a = ok(&srv, "agenda", json!({"from": "2026-12-15"}));
        assert_eq!(a["events"][0]["title"], "Dentist");
        assert_eq!(a["events"][0]["reminders"], json!([]), "none");
        assert_eq!(e["reminders"], json!([]));
        assert_eq!(call(&srv, "update_task", json!({"id": "missing"}))["isError"], true);
        // Odd input is an error for Claude, not a crash.
        assert_eq!(call(&srv, "agenda", json!({"from": "día 15 de diciembre"}))["isError"], true);
    }

    #[test]
    fn hidden_profiles_stay_hidden() {
        let dir = tempfile::tempdir().unwrap();
        let mut mgr = ProfileManager::open(dir.path()).unwrap();
        let private = mgr.create("Private", SyncMode::Local).unwrap();
        assert!(!private.claude_access); // new local profiles are hidden by default
        mgr.open_store(&private.id)
            .unwrap()
            .create_task(TaskInput { title: "secret".into(), ..Default::default() })
            .unwrap();
        mgr.set_active(&private.id).unwrap();
        let srv = Server::new(dir.path().into());

        let profiles = ok(&srv, "list_profiles", json!({}));
        assert_eq!(profiles.as_array().unwrap().len(), 1);
        assert_eq!(profiles[0]["name"], "Personal");
        // The open profile is hidden, so tools fall back to the only shared one.
        assert_eq!(ok(&srv, "list_tasks", json!({})).as_array().unwrap().len(), 0);
        let r = call(&srv, "list_tasks", json!({"profile": "Private"}));
        assert_eq!(r["isError"], true);
        assert!(!r["content"][0]["text"].as_str().unwrap().contains("secret"));
    }
}
