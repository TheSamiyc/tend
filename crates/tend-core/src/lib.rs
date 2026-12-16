//! Data layer for tend.
//!
//! Every profile is its own SQLite file, so a local-only profile and a synced
//! profile never share storage. The app and the MCP server both go through
//! this crate, so they always agree on the data format.

pub mod addons;
pub mod bulk;
pub mod error;
pub mod events;
pub mod filters;
pub mod goals;
pub mod habits;
pub mod ics;
mod merge;
pub mod notes;
pub mod profiles;
pub mod recurrence;
pub mod reminders;
pub mod search;
pub mod stats;
pub mod store;
pub mod sync;
pub mod tasks;
pub mod templates;
mod time;
pub mod timer;

/// Parse a stored date or date-time (`YYYY-MM-DD` or `YYYY-MM-DDTHH:MM`).
pub fn time_parse(s: &str) -> Result<chrono::NaiveDateTime> {
    time::parse(s)
}

/// Format a date-time the way it is stored: `YYYY-MM-DDTHH:MM`, or
/// `YYYY-MM-DD` when `date_only`.
pub fn time_format(dt: chrono::NaiveDateTime, date_only: bool) -> String {
    time::format(dt, date_only)
}

pub use bulk::BulkTaskChange;
pub use error::{Error, Result};
pub use events::{CancelledOccurrence, Event, EventInput, Occurrence};
pub use filters::{DueFilter, SavedFilter, TaskFilter, TaskSort};
pub use goals::{Goal, GoalHabit, GoalInput, GoalStatus, GoalTask, Milestone};
pub use habits::{Habit, HabitDay, HabitInput, HabitKind, HabitStatus};
pub use ics::ImportSummary;
pub use notes::{Note, NoteInput, MAX_NOTE_BYTES};
pub use profiles::{KeyStore, Profile, ProfileManager, SyncJob, SyncMode, SyncRemote};
pub use reminders::{snooze_time, split_gap, Reminder, ReminderSettings, MAX_ITEM_REMINDERS, MAX_REMINDER_LEAD};
pub use search::SearchResults;
pub use stats::{DayStats, HabitCount, Stats, TagCount, TaskTime};
pub use store::Store;
pub use sync::{SyncConflict, SyncDevice, SyncReport, SyncRun};
pub use tasks::{Completion, List, Task, TaskInput};
pub use templates::{Template, TemplateSpec};
pub use timer::{TimeEntry, TimeEntryInput, TimeKind, TimerStart, MAX_PLANNED_MINUTES};
