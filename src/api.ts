// Typed wrappers around the Rust commands in src-tauri/src/lib.rs.
import { invoke } from "@tauri-apps/api/core";

export type SyncMode = "local" | "synced";

export interface SyncRun {
  at: string;
  pulled: number;
  devices: number;
  published: boolean;
  conflicts: number;
  problems: string[];
  error: string | null;
}

export interface SyncDevice {
  id: string;
  name: string;
  written_at: string;
  merged_at: string;
  format: number;
}

export interface SyncConflict {
  at: string;
  kind: "list" | "task" | "event";
  item_id: string;
  title: string;
  field: string;
  kept: string;
  lost: string;
}

export interface SyncInfo {
  key_store: string;
  this_device: string;
  history: SyncRun[];
  devices: SyncDevice[];
  conflicts: SyncConflict[];
}

export interface Profile {
  id: string;
  name: string;
  color: string;
  sync: SyncMode;
  sync_folder: string | null;
  claude_access: boolean;
  /** The assistant inside tend (the person's own API key) may see this profile. */
  in_app_claude: boolean;
  notify: boolean;
  sync_id: string | null;
  last_synced: string | null;
  /** This profile's own reminder times; null or missing: the app's. */
  reminders?: ReminderSettings | null;
}

export interface ReminderSettings {
  enabled: boolean;
  event_lead_minutes: number;
  /** When date-only tasks and all-day events remind, HH:MM. */
  day_start: string;
}

/**
 * An item's own reminders: minutes before it is due or starts (before the
 * start of its day, for date-only items). null: the profile's default. []: none.
 */
export type Offsets = number[] | null;

export interface Reminder {
  key: string;
  title: string;
  body: string;
  /** When it reminded, local time. */
  at: string;
  kind: "task" | "event" | "habit" | "focus";
  item_id: string;
  item_when: string;
}

export type SnoozeChoice = "10m" | "1h" | "3h" | "tomorrow";

export interface ProfilesView {
  active: string;
  profiles: Profile[];
}

export interface List {
  id: string;
  name: string;
  color: string | null;
}

export type HabitKind = "check" | "count" | "duration";

export interface Habit {
  id: string;
  name: string;
  kind: HabitKind;
  /** The day's goal: 1 for a check, else the count or minutes. */
  target: number;
  unit: string;
  color: string | null;
  remind_at: string | null;
  archived: boolean;
  /** The repeat rule in use from today on. */
  rrule: string;
  created_at: string;
  goal_id?: string | null;
}

export interface HabitInput {
  name: string;
  kind: HabitKind;
  target: number | null;
  unit: string;
  color: string | null;
  remind_at: string | null;
  archived: boolean;
  rrule: string | null;
}

export interface HabitDay {
  date: string;
  scheduled: boolean;
  value: number | null;
  done: boolean;
}

export interface HabitStatus {
  habit: Habit;
  today: HabitDay;
  streak: number;
  best_streak: number;
  /** The last 7 days, today last. */
  week: HabitDay[];
  rate_30: number | null;
}

export interface Goal {
  id: string;
  title: string;
  notes: string;
  /** Target date, YYYY-MM-DD. */
  due: string | null;
  color: string | null;
  completed_at: string | null;
  archived: boolean;
  created_at: string;
}

export interface GoalInput {
  title: string;
  notes: string;
  due: string | null;
  color: string | null;
  archived: boolean;
}

export interface Milestone {
  id: string;
  goal_id: string;
  title: string;
  due: string | null;
  done_at: string | null;
}

export interface GoalStatus {
  goal: Goal;
  milestones: Milestone[];
  tasks: { id: string; title: string; due: string | null; done: boolean; repeats: boolean }[];
  habits: { id: string; name: string; rate_30: number | null; streak: number }[];
  /** 0 to 1, or null when nothing counts toward it yet. */
  progress: number | null;
}

export interface Note {
  id: string;
  title: string;
  /** Markdown. */
  body: string;
  pinned: boolean;
  goal_id: string | null;
  task_id: string | null;
  created_at: string;
  updated_at: string;
}

export interface NoteInput {
  title: string;
  body: string;
  pinned: boolean;
  goal_id: string | null;
  task_id: string | null;
}

export type TimeKind = "track" | "focus" | "break";

export interface TimeEntry {
  id: string;
  task_id: string | null;
  task_title: string | null;
  note: string;
  kind: TimeKind;
  /** UTC, "2026-12-16T03:00:00Z". */
  start: string;
  /** Null while running. */
  end: string | null;
  /** Planned minutes, for focus sessions and breaks. */
  planned: number | null;
  /** Seconds so far, when it was read. */
  seconds: number;
}

export interface TimerStart {
  task_id: string | null;
  note: string;
  kind: TimeKind;
  planned: number | null;
}

/** start and end: local "YYYY-MM-DDTHH:MM" or UTC. */
export interface TimeEntryInput {
  task_id: string | null;
  note: string;
  start: string;
  end: string;
}

export interface Task {
  id: string;
  list_id: string | null;
  parent_id: string | null;
  title: string;
  notes: string;
  due: string | null;
  priority: number;
  rrule: string | null;
  completed_at: string | null;
  tags: string[];
  created_at: string;
  /** When work can start; it shows in Today from then. */
  start?: string | null;
  /** A hard deadline, besides the planned due date. */
  deadline?: string | null;
  estimate_minutes?: number | null;
  reminders?: Offsets;
  /** The goal it counts toward (set with taskSetGoal). */
  goal_id?: string | null;
}

export type DueFilter = "any" | "overdue" | "today" | "week" | "dated" | "undated";
export type TaskSort = "due" | "priority" | "deadline" | "title" | "created";

/** Which tasks to show and in what order. Empty parts match everything. */
export interface TaskQuery {
  /** List ids; "" is tasks in no list. */
  lists: string[];
  /** Any of these tags. */
  tags: string[];
  min_priority: number;
  due: DueFilter;
  text: string;
  include_completed: boolean;
  sort: TaskSort;
}

export const emptyQuery = (): TaskQuery =>
  ({ lists: [], tags: [], min_priority: 0, due: "any", text: "", include_completed: false, sort: "due" });

export interface SavedFilter {
  id: string;
  name: string;
  filter: TaskQuery;
}

/** A change to many tasks. Leave a part out to keep it; null clears it. */
export interface BulkTaskChange {
  list_id?: string | null;
  due?: string | null;
  priority?: number;
  add_tags?: string[];
  remove_tags?: string[];
}

export interface TemplateSpec {
  title: string;
  notes: string;
  priority: number;
  tags: string[];
  rrule: string | null;
  estimate_minutes: number | null;
  /** Due this many days after the day it's used. */
  due_in_days: number | null;
  due_time: string | null;
  subtasks: string[];
  reminders?: Offsets;
}

export interface Template {
  id: string;
  name: string;
  spec: TemplateSpec;
}

export interface TaskInput {
  title: string;
  notes?: string;
  list_id?: string | null;
  parent_id?: string | null;
  due?: string | null;
  priority?: number;
  rrule?: string | null;
  tags?: string[];
  start?: string | null;
  deadline?: string | null;
  estimate_minutes?: number | null;
  /** Always send it: left out, it means the profile's default. */
  reminders: Offsets;
}

export interface CalEvent {
  id: string;
  title: string;
  notes: string;
  location: string;
  start: string;
  end: string | null;
  all_day: boolean;
  rrule: string | null;
  ics_uid: string | null;
  /** Set on one occurrence of a repeating event that was changed on its own. */
  series_id?: string | null;
  recurrence_id?: string | null;
  /** IANA time zone of start and end; null means the device's own time. */
  tz?: string | null;
  reminders?: Offsets;
}

export interface EventInput {
  title: string;
  notes?: string;
  location?: string;
  start: string;
  end?: string | null;
  all_day?: boolean;
  rrule?: string | null;
  tz?: string | null;
  /** Always send it: left out, it means the profile's default. */
  reminders: Offsets;
}

export interface Occurrence {
  event: CalEvent;
  /** In the device's own time. */
  start: string;
  end: string;
  /** For an occurrence of a repeating event: what the single-occurrence calls take. */
  recurrence_id?: string | null;
}

export interface CancelledOccurrence {
  id: string;
  created: boolean;
}

export interface ImportSummary {
  added: number;
  updated: number;
  skipped: number;
}

export interface Settings {
  reminders: ReminderSettings;
  close_to_tray: boolean;
  autostart: boolean;
}

export interface SyncError {
  profile: string;
  message: string;
}

/** One local day of the dashboard's range. Seconds for time. */
export interface DayStats {
  date: string;
  tasks_done: number;
  tracked: number;
  focus: number;
  habits_due: number;
  habits_done: number;
}

export interface Stats {
  from: string;
  to: string;
  days: DayStats[];
  tasks_done: number;
  tracked: number;
  focus: number;
  focus_sessions: number;
  top_tasks: { task_id: string | null; title: string; seconds: number }[];
  tags: { tag: string; done: number }[];
  habits: { habit_id: string; name: string; color: string | null; due: number; done: number }[];
}

export type AiProviderId = "anthropic" | "openai" | "openrouter" | "custom";

/** A saved AI connection: never its key, only whether one is saved. */
export interface AiConnection {
  id: string;
  provider: AiProviderId;
  name: string;
  model: string;
  base_url?: string;
  /** Set when it syncs, with its key, through this profile's encrypted sync folder. */
  sync?: { profile: string };
  key_saved: boolean;
}

export interface AiProvider {
  id: AiProviderId;
  label: string;
  short_name: string;
  api_name: string;
  models: [string, string][];
  key_url: string | null;
  key_hint: string;
  key_optional: boolean;
  needs_base_url: boolean;
}

/** The assistant in tend: what the app knows, never a key itself. */
export interface AiStatus {
  connections: AiConnection[];
  active: string | null;
  key_store: string;
  providers: AiProvider[];
  /** Synced profiles, whose folders can carry keys: [id, name]. */
  sync_profiles: [string, string][];
  waiting: boolean;
}

export interface AiConnectionInput {
  id: string | null; provider: AiProviderId; name: string; model: string; base_url: string | null;
  /** The synced profile whose folder carries it and its key, or null for this device only. */
  sync_profile: string | null;
}

export interface AiPending { id: string; tool: string; title: string; summary: string; destructive: boolean }
export interface AiAction { title: string; summary: string; status: "done" | "declined" | "failed"; error: string | null }
export type AiOutcome =
  | { kind: "reply"; text: string; actions: AiAction[]; note: string | null }
  | { kind: "needs_approval"; text: string; pending: AiPending[]; actions: AiAction[] };

export const api = {
  syncEnable: (id: string, parent: string, password: string) => invoke<Profile>("sync_enable", { id, parent, password }),
  syncJoin: (folder: string, password: string) => invoke<ProfilesView>("sync_join", { folder, password }),
  syncDisable: (id: string, removeCopy: boolean) => invoke<Profile>("sync_disable", { id, removeCopy }),
  syncNow: () => invoke<SyncError[]>("sync_now"),
  syncInfo: (id: string) => invoke<SyncInfo>("sync_info", { id }),
  /** Android only: the system folder picker. */
  syncPickFolder: () => invoke<{ uri: string; name: string }>("sync_pick_folder"),

  settingsGet: () => invoke<Settings>("settings_get"),
  appearanceGet: () => invoke<string>("appearance_get"),
  appearanceSet: (text: string) => invoke<void>("appearance_set", { text }),
  layoutGet: () => invoke<string>("layout_get"),
  layoutSet: (text: string) => invoke<void>("layout_set", { text }),
  themesList: () => invoke<{ id: string; text: string }[]>("themes_list"),
  themeWrite: (id: string, text: string) => invoke<void>("theme_write", { id, text }),
  themeDelete: (id: string) => invoke<void>("theme_delete", { id }),
  themesOpenFolder: () => invoke<void>("themes_open_folder"),
  themeExport: (path: string | null, name: string, text: string) => invoke<boolean>("theme_export", { path, name, text }),
  settingsSet: (settings: Settings) => invoke<Settings>("settings_set", { settings }),
  notificationTest: () => invoke<void>("notification_test"),
  reminderDefaults: () => invoke<ReminderSettings>("reminder_defaults"),
  remindersRecent: () => invoke<Reminder[]>("reminders_recent"),
  /** Returns when it comes back, local time. */
  reminderSnooze: (reminder: Reminder, choice: SnoozeChoice) => invoke<string>("reminder_snooze", { reminder, choice }),
  reminderDismiss: (key: string) => invoke<void>("reminder_dismiss", { key }),
  mcpConfig: () => invoke<string>("mcp_config"),

  profiles: () => invoke<ProfilesView>("profiles"),
  profileCreate: (name: string, sync: SyncMode) => invoke<Profile>("profile_create", { name, sync }),
  profileUpdate: (profile: Profile) => invoke<Profile>("profile_update", { profile }),
  profileSwitch: (id: string) => invoke<ProfilesView>("profile_switch", { id }),
  profileDelete: (id: string) => invoke<ProfilesView>("profile_delete", { id }),

  lists: () => invoke<List[]>("lists"),
  listCreate: (name: string) => invoke<List>("list_create", { name }),
  listRename: (id: string, name: string) => invoke<void>("list_rename", { id, name }),
  listDelete: (id: string) => invoke<void>("list_delete", { id }),

  tasks: (listId: string | null, includeCompleted: boolean) =>
    invoke<Task[]>("tasks", { listId, includeCompleted }),
  tasksWithTag: (tag: string) => invoke<Task[]>("tasks_with_tag", { tag }),
  search: (query: string) => invoke<{ tasks: Task[]; events: CalEvent[]; notes?: Note[] }>("search", { query }),
  tasksToday: (until: string) => invoke<Task[]>("tasks_today", { until }),
  tasksDueBetween: (from: string, to: string) => invoke<Task[]>("tasks_due_between", { from, to }),
  tasksBulkUpdate: (ids: string[], change: BulkTaskChange) => invoke<Task[]>("tasks_bulk_update", { ids, change }),
  tasksBulkComplete: (ids: string[]) => invoke<Task[]>("tasks_bulk_complete", { ids }),
  tasksBulkDelete: (ids: string[]) => invoke<void>("tasks_bulk_delete", { ids }),
  tasksBulkRestore: (ids: string[]) => invoke<Task[]>("tasks_bulk_restore", { ids }),
  habitStatuses: () => invoke<HabitStatus[]>("habit_statuses"),
  habitsAll: () => invoke<Habit[]>("habits_all"),
  habitCreate: (input: HabitInput) => invoke<Habit>("habit_create", { input }),
  habitUpdate: (id: string, input: HabitInput) => invoke<Habit>("habit_update", { id, input }),
  habitDelete: (id: string) => invoke<void>("habit_delete", { id }),
  habitRestore: (id: string) => invoke<void>("habit_restore", { id }),
  goalStatuses: (includeDone: boolean) => invoke<GoalStatus[]>("goal_statuses", { includeDone }),
  goalStatus: (id: string) => invoke<GoalStatus>("goal_status", { id }),
  goalsAll: () => invoke<Goal[]>("goals_all"),
  goalCreate: (input: GoalInput) => invoke<Goal>("goal_create", { input }),
  goalUpdate: (id: string, input: GoalInput) => invoke<Goal>("goal_update", { id, input }),
  goalSetDone: (id: string, done: boolean) => invoke<Goal>("goal_set_done", { id, done }),
  goalDelete: (id: string) => invoke<void>("goal_delete", { id }),
  goalRestore: (id: string) => invoke<void>("goal_restore", { id }),
  milestoneAdd: (goalId: string, title: string, due: string | null) => invoke<Milestone>("milestone_add", { goalId, title, due }),
  milestoneUpdate: (id: string, title: string, due: string | null) => invoke<Milestone>("milestone_update", { id, title, due }),
  milestoneSetDone: (id: string, done: boolean) => invoke<Milestone>("milestone_set_done", { id, done }),
  milestoneDelete: (id: string) => invoke<void>("milestone_delete", { id }),
  milestoneRestore: (id: string) => invoke<void>("milestone_restore", { id }),
  taskSetGoal: (taskId: string, goalId: string | null) => invoke<void>("task_set_goal", { taskId, goalId }),
  habitSetGoal: (habitId: string, goalId: string | null) => invoke<void>("habit_set_goal", { habitId, goalId }),
  notesList: (query: string | null) => invoke<Note[]>("notes_list", { query }),
  notesAbout: (goalId: string | null, taskId: string | null) => invoke<Note[]>("notes_about", { goalId, taskId }),
  noteGet: (id: string) => invoke<Note>("note_get", { id }),
  noteCreate: (input: NoteInput) => invoke<Note>("note_create", { input }),
  noteUpdate: (id: string, input: NoteInput) => invoke<Note>("note_update", { id, input }),
  noteDelete: (id: string) => invoke<void>("note_delete", { id }),
  noteRestore: (id: string) => invoke<void>("note_restore", { id }),
  /** Opens an http(s) or mailto link in the system's browser or mail app. */
  openLink: (url: string) => invoke<void>("open_link", { url }),
  aiStatus: () => invoke<AiStatus>("ai_status"),
  aiConnectionSave: (connection: AiConnectionInput, key: string | null) => invoke<string>("ai_connection_save", { connection, key }),
  aiConnectionRemove: (id: string) => invoke<void>("ai_connection_remove", { id }),
  aiConnectionUse: (id: string) => invoke<void>("ai_connection_use", { id }),
  aiModels: (id: string) => invoke<[string, string][]>("ai_models", { id }),
  aiReset: () => invoke<void>("ai_reset"),
  aiSend: (text: string) => invoke<AiOutcome>("ai_send", { text }),
  aiDecide: (allowed: string[]) => invoke<AiOutcome>("ai_decide", { allowed }),
  timerRunning: () => invoke<TimeEntry | null>("timer_running"),
  timerStart: (input: TimerStart) => invoke<TimeEntry>("timer_start", { input }),
  timerStop: () => invoke<TimeEntry | null>("timer_stop"),
  /** Counts over local days [from, to), at most 400 days. */
  stats: (from: string, to: string) => invoke<Stats>("stats", { from, to }),
  timeEntries: (from: string, to: string) => invoke<TimeEntry[]>("time_entries", { from, to }),
  timeEntryAdd: (input: TimeEntryInput) => invoke<TimeEntry>("time_entry_add", { input }),
  timeEntryUpdate: (id: string, input: TimeEntryInput) => invoke<TimeEntry>("time_entry_update", { id, input }),
  timeEntryDelete: (id: string) => invoke<void>("time_entry_delete", { id }),
  timeEntryRestore: (id: string) => invoke<void>("time_entry_restore", { id }),
  timeOnTask: (id: string) => invoke<number>("time_on_task", { id }),
  /** null clears the day. */
  habitLog: (id: string, date: string, value: number | null) => invoke<HabitDay>("habit_log", { id, date, value }),
  templates: () => invoke<Template[]>("templates"),
  templateFromTask: (taskId: string, name: string) => invoke<Template>("template_from_task", { taskId, name }),
  templateUse: (id: string, listId: string | null) => invoke<Task>("template_use", { id, listId }),
  templateDelete: (id: string) => invoke<void>("template_delete", { id }),
  templateRestore: (id: string) => invoke<void>("template_restore", { id }),
  filterTasks: (filter: TaskQuery) => invoke<Task[]>("filter_tasks", { filter }),
  filters: () => invoke<SavedFilter[]>("filters"),
  filterCreate: (name: string, filter: TaskQuery) => invoke<SavedFilter>("filter_create", { name, filter }),
  filterUpdate: (id: string, name: string, filter: TaskQuery) => invoke<SavedFilter>("filter_update", { id, name, filter }),
  filterDelete: (id: string) => invoke<void>("filter_delete", { id }),
  filterRestore: (id: string) => invoke<void>("filter_restore", { id }),
  /** Due in the range, or with a start time in it. */
  tasksOnCalendar: (from: string, to: string) => invoke<Task[]>("tasks_on_calendar", { from, to }),
  tags: () => invoke<string[]>("tags"),
  taskCreate: (input: TaskInput) => invoke<Task>("task_create", { input }),
  taskUpdate: (id: string, input: TaskInput) => invoke<Task>("task_update", { id, input }),
  taskComplete: (id: string) => invoke<Task>("task_complete", { id }),
  taskReopen: (id: string) => invoke<Task>("task_reopen", { id }),
  taskDelete: (id: string) => invoke<void>("task_delete", { id }),
  taskRestore: (id: string) => invoke<Task>("task_restore", { id }),
  listRestore: (id: string) => invoke<List>("list_restore", { id }),
  eventRestore: (id: string) => invoke<CalEvent>("event_restore", { id }),

  eventsBetween: (from: string, to: string) => invoke<Occurrence[]>("events_between", { from, to }),
  eventCreate: (input: EventInput) => invoke<CalEvent>("event_create", { input }),
  eventUpdate: (id: string, input: EventInput) => invoke<CalEvent>("event_update", { id, input }),
  eventDelete: (id: string) => invoke<void>("event_delete", { id }),
  eventEditOccurrence: (seriesId: string, start: string, input: EventInput) =>
    invoke<CalEvent>("event_edit_occurrence", { seriesId, start, input }),
  eventCancelOccurrence: (seriesId: string, start: string) =>
    invoke<CancelledOccurrence>("event_cancel_occurrence", { seriesId, start }),
  eventUndoCancelOccurrence: (cancelled: CancelledOccurrence) =>
    invoke<void>("event_undo_cancel_occurrence", { cancelled }),
  importIcs: (text: string) => invoke<ImportSummary>("import_ics", { text }),
  /** Desktop: `path` from the save dialog. Android: the system save screen opens. */
  exportIcs: (path: string | null, name: string) => invoke<boolean>("export_ics", { path, name }),
};

export function taskToInput(t: Task): TaskInput {
  return {
    title: t.title,
    notes: t.notes,
    list_id: t.list_id,
    parent_id: t.parent_id,
    due: t.due,
    priority: t.priority,
    rrule: t.rrule,
    tags: t.tags,
    start: t.start ?? null,
    deadline: t.deadline ?? null,
    estimate_minutes: t.estimate_minutes ?? null,
    reminders: t.reminders ?? null,
  };
}

export function eventToInput(e: CalEvent): EventInput {
  return {
    title: e.title, notes: e.notes, location: e.location, start: e.start, end: e.end, all_day: e.all_day,
    rrule: e.rrule, tz: e.tz ?? null, reminders: e.reminders ?? null,
  };
}
