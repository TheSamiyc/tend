//! The desktop and mobile shell. It only forwards calls to `tend-core`, so
//! the same logic can be reused by the MCP server and by tests.

mod addons;
mod ai;
#[cfg(target_os = "android")]
mod android_alarms;
#[cfg(target_os = "android")]
mod android_sync;
mod appearance;
mod keys;
mod reminders;
mod settings;
mod sync;
mod updates;

use std::path::PathBuf;
use std::sync::mpsc::Sender;
use std::sync::Mutex;

use serde::Serialize;
use settings::Settings;
use std::path::Path;
use tauri::{Manager, State};
use tauri_plugin_notification::NotificationExt;
use tend_core::{
    BulkTaskChange, CancelledOccurrence, Event, EventInput, ImportSummary, List, Occurrence, Profile, ProfileManager,
    SavedFilter, Store, SyncMode, Task, TaskFilter, TaskInput, Template,
};

type Res<T> = Result<T, tend_core::Error>;

pub(crate) struct AppState {
    pub(crate) profiles: Mutex<ProfileManager>,
    /// The active profile's database.
    pub(crate) store: Mutex<Store>,
    pub(crate) settings: Mutex<Settings>,
    pub(crate) data_dir: PathBuf,
    /// Tells background sync (and phone reminder scheduling) that something changed.
    changes: Mutex<Vec<Sender<()>>>,
}

impl AppState {
    fn changed(&self) {
        for tx in self.changes.lock().unwrap().iter() {
            let _ = tx.send(());
        }
    }
}

/// Run a change against the open profile and let sync know about it.
pub(crate) fn write<T>(state: &State<AppState>, f: impl FnOnce(&Store) -> Res<T>) -> Res<T> {
    let out = f(&state.store.lock().unwrap())?;
    state.changed();
    Ok(out)
}

#[derive(Serialize)]
struct ProfilesView {
    active: String,
    profiles: Vec<Profile>,
}

fn profiles_view(mgr: &ProfileManager) -> Res<ProfilesView> {
    Ok(ProfilesView { active: mgr.active()?.id.clone(), profiles: mgr.list().to_vec() })
}

// ---- profiles ----

#[tauri::command]
fn profiles(state: State<AppState>) -> Res<ProfilesView> {
    profiles_view(&state.profiles.lock().unwrap())
}

#[tauri::command]
fn profile_create(state: State<AppState>, name: String, sync: SyncMode) -> Res<Profile> {
    state.profiles.lock().unwrap().create(&name, sync)
}

#[tauri::command]
fn profile_update(state: State<AppState>, profile: Profile) -> Res<Profile> {
    let p = state.profiles.lock().unwrap().update(profile)?;
    state.changed();
    Ok(p)
}

#[tauri::command]
fn profile_switch(state: State<AppState>, id: String) -> Res<ProfilesView> {
    let mut mgr = state.profiles.lock().unwrap();
    let store = mgr.open_store(&id)?;
    mgr.set_active(&id)?;
    *state.store.lock().unwrap() = store;
    profiles_view(&mgr)
}

#[tauri::command]
fn profile_delete(state: State<AppState>, id: String) -> Res<ProfilesView> {
    // Not while a sync has the profile's database open.
    let _no_sync = sync::RUNNING.lock().unwrap_or_else(|e| e.into_inner());
    let mut mgr = state.profiles.lock().unwrap();
    let was_active = mgr.active()?.id == id;
    if was_active {
        // Release the file before deleting it.
        *state.store.lock().unwrap() = Store::open_in_memory()?;
    }
    let result = mgr.delete(&id);
    let active = mgr.active()?.id.clone();
    *state.store.lock().unwrap() = mgr.open_store(&active)?;
    result?;
    profiles_view(&mgr)
}

// ---- lists and tasks ----

#[tauri::command]
fn lists(state: State<AppState>) -> Res<Vec<List>> {
    state.store.lock().unwrap().lists()
}

#[tauri::command]
fn list_create(state: State<AppState>, name: String) -> Res<List> {
    write(&state, |s| s.create_list(&name))
}

#[tauri::command]
fn list_rename(state: State<AppState>, id: String, name: String) -> Res<()> {
    write(&state, |s| s.rename_list(&id, &name))
}

#[tauri::command]
fn list_delete(state: State<AppState>, id: String) -> Res<()> {
    write(&state, |s| s.delete_list(&id))
}

#[tauri::command]
fn tasks(state: State<AppState>, list_id: Option<String>, include_completed: bool) -> Res<Vec<Task>> {
    state.store.lock().unwrap().tasks(list_id.as_deref(), include_completed)
}

#[tauri::command]
fn tasks_with_tag(state: State<AppState>, tag: String) -> Res<Vec<Task>> {
    state.store.lock().unwrap().tasks_with_tag(&tag)
}

#[tauri::command]
fn search(state: State<AppState>, query: String) -> Res<tend_core::SearchResults> {
    state.store.lock().unwrap().search(&query, 100)
}

#[tauri::command]
fn tasks_today(state: State<AppState>, until: String) -> Res<Vec<Task>> {
    state.store.lock().unwrap().tasks_today(&until)
}

#[tauri::command]
fn tasks_bulk_update(state: State<AppState>, ids: Vec<String>, change: BulkTaskChange) -> Res<Vec<Task>> {
    write(&state, |s| s.bulk_update_tasks(&ids, &change))
}

#[tauri::command]
fn tasks_bulk_complete(state: State<AppState>, ids: Vec<String>) -> Res<Vec<Task>> {
    write(&state, |s| s.bulk_complete_tasks(&ids))
}

#[tauri::command]
fn tasks_bulk_delete(state: State<AppState>, ids: Vec<String>) -> Res<()> {
    write(&state, |s| s.bulk_delete_tasks(&ids))
}

#[tauri::command]
fn tasks_bulk_restore(state: State<AppState>, ids: Vec<String>) -> Res<Vec<Task>> {
    write(&state, |s| s.bulk_restore_tasks(&ids))
}

// ---- habits ----

#[tauri::command]
fn habit_statuses(state: State<AppState>) -> Res<Vec<tend_core::HabitStatus>> {
    state.store.lock().unwrap().habit_statuses()
}

#[tauri::command]
fn habits_all(state: State<AppState>) -> Res<Vec<tend_core::Habit>> {
    state.store.lock().unwrap().habits(true)
}

#[tauri::command]
fn habit_create(state: State<AppState>, input: tend_core::HabitInput) -> Res<tend_core::Habit> {
    write(&state, |s| s.create_habit(input))
}

#[tauri::command]
fn habit_update(state: State<AppState>, id: String, input: tend_core::HabitInput) -> Res<tend_core::Habit> {
    write(&state, |s| s.update_habit(&id, input))
}

#[tauri::command]
fn habit_delete(state: State<AppState>, id: String) -> Res<()> {
    write(&state, |s| s.delete_habit(&id))
}

#[tauri::command]
fn habit_restore(state: State<AppState>, id: String) -> Res<()> {
    write(&state, |s| s.restore_habit(&id))
}

#[tauri::command]
fn habit_log(state: State<AppState>, id: String, date: String, value: Option<f64>) -> Res<tend_core::HabitDay> {
    write(&state, |s| s.log_habit(&id, &date, value))
}

#[tauri::command]
fn habit_days(state: State<AppState>, id: String, from: String, to: String) -> Res<Vec<tend_core::HabitDay>> {
    state.store.lock().unwrap().habit_days(&id, &from, &to)
}

#[tauri::command]
fn goal_statuses(state: State<AppState>, include_done: bool) -> Res<Vec<tend_core::GoalStatus>> {
    state.store.lock().unwrap().goal_statuses(include_done)
}

/// Counts for the dashboard over local days `[from, to)`.
#[tauri::command]
fn stats(state: State<AppState>, from: String, to: String) -> Res<tend_core::Stats> {
    state.store.lock().unwrap().stats(&from, &to)
}

#[tauri::command]
fn goal_status(state: State<AppState>, id: String) -> Res<tend_core::GoalStatus> {
    state.store.lock().unwrap().goal_status(&id)
}

#[tauri::command]
fn goals_all(state: State<AppState>) -> Res<Vec<tend_core::Goal>> {
    state.store.lock().unwrap().goals(true, true)
}

#[tauri::command]
fn goal_create(state: State<AppState>, input: tend_core::GoalInput) -> Res<tend_core::Goal> {
    write(&state, |s| s.create_goal(input))
}

#[tauri::command]
fn goal_update(state: State<AppState>, id: String, input: tend_core::GoalInput) -> Res<tend_core::Goal> {
    write(&state, |s| s.update_goal(&id, input))
}

#[tauri::command]
fn goal_set_done(state: State<AppState>, id: String, done: bool) -> Res<tend_core::Goal> {
    write(&state, |s| s.set_goal_done(&id, done))
}

#[tauri::command]
fn goal_delete(state: State<AppState>, id: String) -> Res<()> {
    write(&state, |s| s.delete_goal(&id))
}

#[tauri::command]
fn goal_restore(state: State<AppState>, id: String) -> Res<()> {
    write(&state, |s| s.restore_goal(&id))
}

#[tauri::command]
fn milestone_add(
    state: State<AppState>,
    goal_id: String,
    title: String,
    due: Option<String>,
) -> Res<tend_core::Milestone> {
    write(&state, |s| s.add_milestone(&goal_id, &title, due))
}

#[tauri::command]
fn milestone_update(
    state: State<AppState>,
    id: String,
    title: String,
    due: Option<String>,
) -> Res<tend_core::Milestone> {
    write(&state, |s| s.update_milestone(&id, &title, due))
}

#[tauri::command]
fn milestone_set_done(state: State<AppState>, id: String, done: bool) -> Res<tend_core::Milestone> {
    write(&state, |s| s.set_milestone_done(&id, done))
}

#[tauri::command]
fn milestone_delete(state: State<AppState>, id: String) -> Res<()> {
    write(&state, |s| s.delete_milestone(&id))
}

#[tauri::command]
fn milestone_restore(state: State<AppState>, id: String) -> Res<()> {
    write(&state, |s| s.restore_milestone(&id))
}

#[tauri::command]
fn task_set_goal(state: State<AppState>, task_id: String, goal_id: Option<String>) -> Res<()> {
    write(&state, |s| s.set_task_goal(&task_id, goal_id.as_deref()))
}

#[tauri::command]
fn habit_set_goal(state: State<AppState>, habit_id: String, goal_id: Option<String>) -> Res<()> {
    write(&state, |s| s.set_habit_goal(&habit_id, goal_id.as_deref()))
}

/// Opens a web or mail link from a note in the system's browser or mail app.
/// Nothing else (no files, no custom schemes).
#[tauri::command]
fn open_link(app: tauri::AppHandle, url: String) -> Res<()> {
    use tauri_plugin_opener::OpenerExt;
    let lower = url.trim().to_ascii_lowercase();
    if !(lower.starts_with("https://") || lower.starts_with("http://") || lower.starts_with("mailto:")) {
        return Err(tend_core::Error::Invalid("only web and mail links open".into()));
    }
    app.opener().open_url(url.trim(), None::<&str>).map_err(|e| tend_core::Error::Invalid(e.to_string()))
}

#[tauri::command]
fn notes_list(state: State<AppState>, query: Option<String>) -> Res<Vec<tend_core::Note>> {
    state.store.lock().unwrap().notes(query.as_deref(), 500)
}

#[tauri::command]
fn notes_about(state: State<AppState>, goal_id: Option<String>, task_id: Option<String>) -> Res<Vec<tend_core::Note>> {
    state.store.lock().unwrap().notes_about(goal_id.as_deref(), task_id.as_deref())
}

#[tauri::command]
fn note_get(state: State<AppState>, id: String) -> Res<tend_core::Note> {
    state.store.lock().unwrap().note(&id)
}

#[tauri::command]
fn note_create(state: State<AppState>, input: tend_core::NoteInput) -> Res<tend_core::Note> {
    write(&state, |s| s.create_note(input))
}

#[tauri::command]
fn note_update(state: State<AppState>, id: String, input: tend_core::NoteInput) -> Res<tend_core::Note> {
    write(&state, |s| s.update_note(&id, input))
}

#[tauri::command]
fn note_delete(state: State<AppState>, id: String) -> Res<()> {
    write(&state, |s| s.delete_note(&id))
}

#[tauri::command]
fn note_restore(state: State<AppState>, id: String) -> Res<()> {
    write(&state, |s| s.restore_note(&id))
}

#[tauri::command]
fn timer_running(state: State<AppState>) -> Res<Option<tend_core::TimeEntry>> {
    state.store.lock().unwrap().running_timer()
}

#[tauri::command]
fn timer_start(state: State<AppState>, input: tend_core::TimerStart) -> Res<tend_core::TimeEntry> {
    write(&state, |s| s.start_timer(input))
}

#[tauri::command]
fn timer_stop(state: State<AppState>) -> Res<Option<tend_core::TimeEntry>> {
    write(&state, |s| s.stop_timer())
}

#[tauri::command]
fn time_entries(state: State<AppState>, from: String, to: String) -> Res<Vec<tend_core::TimeEntry>> {
    state.store.lock().unwrap().time_entries_between(&from, &to)
}

#[tauri::command]
fn time_entry_add(state: State<AppState>, input: tend_core::TimeEntryInput) -> Res<tend_core::TimeEntry> {
    write(&state, |s| s.add_time_entry(input))
}

#[tauri::command]
fn time_entry_update(
    state: State<AppState>,
    id: String,
    input: tend_core::TimeEntryInput,
) -> Res<tend_core::TimeEntry> {
    write(&state, |s| s.update_time_entry(&id, input))
}

#[tauri::command]
fn time_entry_delete(state: State<AppState>, id: String) -> Res<()> {
    write(&state, |s| s.delete_time_entry(&id))
}

#[tauri::command]
fn time_entry_restore(state: State<AppState>, id: String) -> Res<()> {
    write(&state, |s| s.restore_time_entry(&id))
}

#[tauri::command]
fn time_on_task(state: State<AppState>, id: String) -> Res<i64> {
    state.store.lock().unwrap().time_on_task(&id)
}

#[tauri::command]
fn templates(state: State<AppState>) -> Res<Vec<Template>> {
    state.store.lock().unwrap().templates()
}

#[tauri::command]
fn template_from_task(state: State<AppState>, task_id: String, name: String) -> Res<Template> {
    write(&state, |s| s.template_from_task(&task_id, &name))
}

#[tauri::command]
fn template_use(state: State<AppState>, id: String, list_id: Option<String>) -> Res<Task> {
    write(&state, |s| s.use_template(&id, list_id))
}

#[tauri::command]
fn template_delete(state: State<AppState>, id: String) -> Res<()> {
    write(&state, |s| s.delete_template(&id))
}

#[tauri::command]
fn template_restore(state: State<AppState>, id: String) -> Res<()> {
    write(&state, |s| s.restore_template(&id))
}

#[tauri::command]
fn filter_tasks(state: State<AppState>, filter: TaskFilter) -> Res<Vec<Task>> {
    state.store.lock().unwrap().filter_tasks(&filter)
}

#[tauri::command]
fn filters(state: State<AppState>) -> Res<Vec<SavedFilter>> {
    state.store.lock().unwrap().saved_filters()
}

#[tauri::command]
fn filter_create(state: State<AppState>, name: String, filter: TaskFilter) -> Res<SavedFilter> {
    write(&state, |s| s.create_filter(&name, filter))
}

#[tauri::command]
fn filter_update(state: State<AppState>, id: String, name: String, filter: TaskFilter) -> Res<SavedFilter> {
    write(&state, |s| s.update_filter(&id, &name, filter))
}

#[tauri::command]
fn filter_delete(state: State<AppState>, id: String) -> Res<()> {
    write(&state, |s| s.delete_filter(&id))
}

#[tauri::command]
fn filter_restore(state: State<AppState>, id: String) -> Res<()> {
    write(&state, |s| s.restore_filter(&id))
}

#[tauri::command]
fn tasks_on_calendar(state: State<AppState>, from: String, to: String) -> Res<Vec<Task>> {
    state.store.lock().unwrap().tasks_on_calendar(&from, &to)
}

#[tauri::command]
fn tasks_due_between(state: State<AppState>, from: String, to: String) -> Res<Vec<Task>> {
    state.store.lock().unwrap().tasks_due_between(&from, &to)
}

#[tauri::command]
fn tags(state: State<AppState>) -> Res<Vec<String>> {
    state.store.lock().unwrap().all_tags()
}

#[tauri::command]
fn task_create(state: State<AppState>, input: TaskInput) -> Res<Task> {
    write(&state, |s| s.create_task(input))
}

#[tauri::command]
fn task_update(state: State<AppState>, id: String, input: TaskInput) -> Res<Task> {
    write(&state, |s| s.update_task(&id, input))
}

#[tauri::command]
fn task_complete(state: State<AppState>, id: String) -> Res<Task> {
    write(&state, |s| s.complete_task(&id))
}

#[tauri::command]
fn task_reopen(state: State<AppState>, id: String) -> Res<Task> {
    write(&state, |s| s.reopen_task(&id))
}

#[tauri::command]
fn task_restore(state: State<AppState>, id: String) -> Res<Task> {
    write(&state, |s| s.restore_task(&id))
}

#[tauri::command]
fn list_restore(state: State<AppState>, id: String) -> Res<List> {
    write(&state, |s| s.restore_list(&id))
}

#[tauri::command]
fn event_restore(state: State<AppState>, id: String) -> Res<Event> {
    write(&state, |s| s.restore_event(&id))
}

#[tauri::command]
fn task_delete(state: State<AppState>, id: String) -> Res<()> {
    write(&state, |s| s.delete_task(&id))
}

// ---- events ----

#[tauri::command]
fn events_between(state: State<AppState>, from: String, to: String) -> Res<Vec<Occurrence>> {
    state.store.lock().unwrap().events_between(&from, &to)
}

#[tauri::command]
fn event_create(state: State<AppState>, input: EventInput) -> Res<Event> {
    write(&state, |s| s.create_event(input))
}

#[tauri::command]
fn event_update(state: State<AppState>, id: String, input: EventInput) -> Res<Event> {
    write(&state, |s| s.update_event(&id, input))
}

#[tauri::command]
fn event_delete(state: State<AppState>, id: String) -> Res<()> {
    write(&state, |s| s.delete_event(&id))
}

/// Change one occurrence of a repeating event (`start` is its `recurrence_id`).
#[tauri::command]
fn event_edit_occurrence(state: State<AppState>, series_id: String, start: String, input: EventInput) -> Res<Event> {
    write(&state, |s| s.edit_occurrence(&series_id, &start, input))
}

#[tauri::command]
fn event_cancel_occurrence(state: State<AppState>, series_id: String, start: String) -> Res<CancelledOccurrence> {
    write(&state, |s| s.cancel_occurrence(&series_id, &start))
}

#[tauri::command]
fn event_undo_cancel_occurrence(state: State<AppState>, cancelled: CancelledOccurrence) -> Res<()> {
    write(&state, |s| s.undo_cancel_occurrence(&cancelled))
}

#[tauri::command]
fn import_ics(state: State<AppState>, text: String) -> Res<ImportSummary> {
    write(&state, |s| s.import_ics(&text))
}

/// Save every event as an .ics file. On the desktop it goes to `path`, which
/// the person chose in the save dialog; on Android the system's save screen
/// opens, suggesting `name`. False when the person cancelled.
#[tauri::command]
async fn export_ics(app: tauri::AppHandle, path: Option<String>, name: String) -> Res<bool> {
    let text = app.state::<AppState>().store.lock().unwrap().export_ics()?;
    blocking(move || {
        #[cfg(target_os = "android")]
        {
            let _ = path;
            android_sync::save_file(&app, &name, "text/calendar", &text).map_err(tend_core::Error::Invalid)
        }
        #[cfg(not(target_os = "android"))]
        {
            let _ = (app, name);
            let Some(path) = path else { return Ok(false) };
            let mut path = PathBuf::from(path);
            if !path.extension().is_some_and(|e| e.eq_ignore_ascii_case("ics")) {
                path.as_mut_os_string().push(".ics");
            }
            std::fs::write(&path, text)?;
            Ok(true)
        }
    })
    .await
}

// ---- sync ----

/// Run blocking sync work off the main thread (on Android it waits for the
/// system's folder access, which needs the main thread free).
async fn blocking<T: Send + 'static>(f: impl FnOnce() -> Res<T> + Send + 'static) -> Res<T> {
    tauri::async_runtime::spawn_blocking(f).await.map_err(|e| tend_core::Error::Invalid(e.to_string()))?
}

#[tauri::command]
async fn sync_enable(app: tauri::AppHandle, id: String, parent: String, password: String) -> Res<Profile> {
    blocking(move || {
        #[cfg(target_os = "android")]
        let p = if parent.starts_with("content://") {
            android_sync::enable(&app, &id, &parent, &password)?
        } else {
            app.state::<AppState>().profiles.lock().unwrap().enable_sync(&id, Path::new(&parent), &password)?
        };
        #[cfg(not(target_os = "android"))]
        let p = app.state::<AppState>().profiles.lock().unwrap().enable_sync(&id, Path::new(&parent), &password)?;
        sync::sync_all(&app);
        Ok(p)
    })
    .await
}

/// Add a profile that's already synced from another device, and open it.
#[tauri::command]
async fn sync_join(app: tauri::AppHandle, folder: String, password: String) -> Res<ProfilesView> {
    blocking(move || {
        let state = app.state::<AppState>();
        #[cfg(target_os = "android")]
        let p = if folder.starts_with("content://") {
            android_sync::join(&app, &folder, &password)?
        } else {
            state.profiles.lock().unwrap().join_sync(Path::new(&folder), &password)?
        };
        #[cfg(not(target_os = "android"))]
        let p = state.profiles.lock().unwrap().join_sync(Path::new(&folder), &password)?;
        sync::sync_all(&app);
        let mut mgr = state.profiles.lock().unwrap();
        let store = mgr.open_store(&p.id)?;
        mgr.set_active(&p.id)?;
        *state.store.lock().unwrap() = store;
        profiles_view(&mgr)
    })
    .await
}

#[tauri::command]
async fn sync_disable(app: tauri::AppHandle, id: String, remove_copy: bool) -> Res<Profile> {
    blocking(move || {
        #[cfg(target_os = "android")]
        return android_sync::disable(&app, &id, remove_copy);
        #[cfg(not(target_os = "android"))]
        app.state::<AppState>().profiles.lock().unwrap().disable_sync(&id, remove_copy)
    })
    .await
}

/// A sync folder chosen with Android's folder picker. Desktop uses the file dialog instead.
#[derive(Serialize)]
struct PickedFolder {
    uri: String,
    name: String,
}

#[tauri::command]
async fn sync_pick_folder(app: tauri::AppHandle) -> Result<PickedFolder, String> {
    #[cfg(target_os = "android")]
    {
        let picked = tauri::async_runtime::spawn_blocking(move || android_sync::pick(&app))
            .await
            .map_err(|e| e.to_string())??;
        Ok(PickedFolder { uri: picked.uri, name: picked.name })
    }
    #[cfg(not(target_os = "android"))]
    {
        let _ = app;
        Err("the folder picker is for Android; use the file dialog".into())
    }
}

#[derive(Serialize)]
struct SyncInfo {
    /// Where this device keeps the profile's sync key.
    key_store: String,
    this_device: String,
    history: Vec<tend_core::SyncRun>,
    devices: Vec<tend_core::SyncDevice>,
    conflicts: Vec<tend_core::SyncConflict>,
}

/// Sync history, other devices and recent conflicts for a profile.
#[tauri::command]
fn sync_info(state: State<AppState>, id: String) -> Res<SyncInfo> {
    let mgr = state.profiles.lock().unwrap();
    let store = mgr.open_store(&id)?;
    Ok(SyncInfo {
        key_store: mgr.key_store_name().to_string(),
        this_device: sync::device_name(),
        history: store.sync_history(10)?,
        devices: store.sync_devices()?,
        conflicts: store.sync_conflicts(20)?,
    })
}

#[tauri::command]
async fn sync_now(app: tauri::AppHandle) -> Vec<sync::SyncError> {
    tauri::async_runtime::spawn_blocking(move || sync::sync_all(&app)).await.unwrap_or_default()
}

// ---- settings ----

#[tauri::command]
fn settings_get(state: State<AppState>) -> Settings {
    state.settings.lock().unwrap().clone()
}

#[tauri::command]
fn settings_set(app: tauri::AppHandle, state: State<AppState>, settings: Settings) -> Result<Settings, String> {
    #[cfg(desktop)]
    desktop::apply_autostart(&app, settings.autostart)?;
    #[cfg(not(desktop))]
    let _ = &app;
    let mut settings = settings;
    settings.reminders = settings.reminders.clean().map_err(|e| e.to_string())?;
    settings::save(&state.data_dir, &settings).map_err(|e| e.to_string())?;
    *state.settings.lock().unwrap() = settings.clone();
    state.changed();
    Ok(settings)
}

// ---- appearance ----

#[tauri::command]
fn appearance_get(state: State<AppState>) -> String {
    appearance::load(&state.data_dir)
}

#[tauri::command]
fn appearance_set(state: State<AppState>, text: String) -> Result<(), String> {
    appearance::save(&state.data_dir, &text)
}

#[tauri::command]
fn themes_list(state: State<AppState>) -> Vec<appearance::ThemeFile> {
    appearance::list(&state.data_dir)
}

#[tauri::command]
fn theme_write(state: State<AppState>, id: String, text: String) -> Result<(), String> {
    appearance::write(&state.data_dir, &id, &text)
}

#[tauri::command]
fn theme_delete(state: State<AppState>, id: String) -> Result<(), String> {
    appearance::delete(&state.data_dir, &id)
}

/// The open profile's layouts, as text ("" when there are none).
#[tauri::command]
fn layout_get(state: State<AppState>) -> Res<String> {
    let id = state.profiles.lock().unwrap().active()?.id.clone();
    Ok(appearance::load_layout(&state.data_dir, &id))
}

/// Save the open profile's layouts.
#[tauri::command]
fn layout_set(state: State<AppState>, text: String) -> Result<(), String> {
    let id = state.profiles.lock().unwrap().active().map_err(|e| e.to_string())?.id.clone();
    appearance::save_layout(&state.data_dir, &id, &text)
}

/// Open the themes folder in the file manager (desktop only).
#[tauri::command]
fn themes_open_folder(app: tauri::AppHandle, state: State<AppState>) -> Result<(), String> {
    let folder = appearance::themes_dir(&state.data_dir);
    std::fs::create_dir_all(&folder).map_err(|e| e.to_string())?;
    #[cfg(desktop)]
    {
        use tauri_plugin_opener::OpenerExt;
        app.opener().open_path(folder.to_string_lossy(), None::<&str>).map_err(|e| e.to_string())
    }
    #[cfg(not(desktop))]
    {
        let _ = app;
        Err("Phones have no themes folder to open.".into())
    }
}

/// Save a theme somewhere the person chose: on the desktop `path` from the
/// save dialog, on Android the system's save screen, suggesting `name`.
/// False when the person cancelled.
#[tauri::command]
async fn theme_export(app: tauri::AppHandle, path: Option<String>, name: String, text: String) -> Result<bool, String> {
    if text.len() > appearance::MAX_BYTES {
        return Err("That theme is too big to save.".into());
    }
    tauri::async_runtime::spawn_blocking(move || {
        #[cfg(target_os = "android")]
        {
            let _ = path;
            android_sync::save_file(&app, &name, "application/json", &text)
        }
        #[cfg(not(target_os = "android"))]
        {
            let _ = (app, name);
            let Some(path) = path else { return Ok(false) };
            let mut path = PathBuf::from(path);
            if !path.extension().is_some_and(|e| e.eq_ignore_ascii_case("json")) {
                path.as_mut_os_string().push(".json");
            }
            std::fs::write(&path, text).map_err(|e| e.to_string())?;
            Ok(true)
        }
    })
    .await
    .map_err(|e| e.to_string())?
}

// ---- reminders ----

/// The open profile's reminder settings.
fn active_reminder_settings(state: &State<AppState>) -> Res<tend_core::ReminderSettings> {
    let app = state.settings.lock().unwrap().reminders.clone();
    Ok(state.profiles.lock().unwrap().active()?.reminder_settings(&app))
}

/// The reminder times that apply to the open profile.
#[tauri::command]
fn reminder_defaults(state: State<AppState>) -> Res<tend_core::ReminderSettings> {
    active_reminder_settings(&state)
}

/// The open profile's reminders of the last day, newest first, to act on.
#[tauri::command]
fn reminders_recent(state: State<AppState>) -> Res<Vec<tend_core::Reminder>> {
    let settings = active_reminder_settings(&state)?;
    let now = chrono::Local::now().naive_local();
    state.store.lock().unwrap().recent_reminders(&settings, now, 24)
}

/// Put a reminder off: `choice` is 10m, 1h, 3h or tomorrow. Returns when it
/// comes back.
#[tauri::command]
fn reminder_snooze(state: State<AppState>, reminder: tend_core::Reminder, choice: String) -> Res<String> {
    let settings = active_reminder_settings(&state)?;
    let until = tend_core::snooze_time(&choice, chrono::Local::now().naive_local(), &settings)
        .ok_or_else(|| tend_core::Error::Invalid(format!("unknown snooze: {choice}")))?;
    let until = tend_core::time_format(until, false);
    write(&state, |s| s.snooze_reminder(&reminder, &until))?;
    Ok(until)
}

#[tauri::command]
fn reminder_dismiss(state: State<AppState>, key: String) -> Res<()> {
    state.store.lock().unwrap().dismiss_reminder(&key)
}

/// This build's version, e.g. "0.1.0".
#[tauri::command]
fn app_version(app: tauri::AppHandle) -> String {
    app.package_info().version.to_string()
}

/// The snippet to paste into Claude Desktop's config to connect tend.
#[tauri::command]
fn mcp_config() -> Result<String, String> {
    let exe = std::env::current_exe().map_err(|e| e.to_string())?;
    let cfg = serde_json::json!({
        "mcpServers": { "tend": { "command": exe.to_string_lossy(), "args": ["--mcp"] } }
    });
    serde_json::to_string_pretty(&cfg).map_err(|e| e.to_string())
}

/// Notice edits made outside the app (by Claude through MCP, or by sync) and
/// refresh the window; also let sync and reminders know.
fn watch_external_changes(app: tauri::AppHandle) {
    use tauri::Emitter;
    std::thread::spawn(move || {
        let mut last = None;
        loop {
            std::thread::sleep(std::time::Duration::from_secs(2));
            let state = app.state::<AppState>();
            let Ok(v) = state.store.lock().unwrap().data_version() else { continue };
            if last.is_some_and(|l| l != v) {
                let _ = app.emit("data-changed", ());
                state.changed();
            }
            last = Some(v);
        }
    });
}

/// Show a sample notification, so you can check they work.
#[tauri::command]
fn notification_test(app: tauri::AppHandle) -> Result<(), String> {
    app.notification().builder().title("tend").body("Notifications are working.").show().map_err(|e| e.to_string())
}

#[cfg(desktop)]
mod desktop {
    use tauri::menu::{Menu, MenuItem};
    use tauri::tray::{MouseButton, MouseButtonState, TrayIconBuilder, TrayIconEvent};
    use tauri::{App, AppHandle, Manager};
    use tauri_plugin_autostart::ManagerExt;

    pub const HIDDEN_ARG: &str = "--hidden";

    pub fn show_main(app: &AppHandle) {
        if let Some(w) = app.get_webview_window("main") {
            let _ = w.unminimize();
            let _ = w.show();
            let _ = w.set_focus();
        }
    }

    pub fn apply_autostart(app: &AppHandle, on: bool) -> Result<(), String> {
        let al = app.autolaunch();
        let res = if on {
            al.enable()
        } else if al.is_enabled().unwrap_or(false) {
            al.disable()
        } else {
            Ok(())
        };
        res.map_err(|e| format!("could not change start-up setting: {e}"))
    }

    /// Tray icon with Open and Quit, so tend can keep running for reminders.
    pub fn setup_tray(app: &App) -> tauri::Result<()> {
        let open = MenuItem::with_id(app, "open", "Open tend", true, None::<&str>)?;
        let quit = MenuItem::with_id(app, "quit", "Quit", true, None::<&str>)?;
        let menu = Menu::with_items(app, &[&open, &quit])?;
        TrayIconBuilder::with_id("main")
            .icon(app.default_window_icon().unwrap().clone())
            .tooltip("tend")
            .menu(&menu)
            .show_menu_on_left_click(false)
            .on_menu_event(|app, e| match e.id.as_ref() {
                "open" => show_main(app),
                "quit" => app.exit(0),
                _ => {}
            })
            .on_tray_icon_event(|tray, e| {
                if let TrayIconEvent::Click { button: MouseButton::Left, button_state: MouseButtonState::Up, .. } = e {
                    show_main(tray.app_handle());
                }
            })
            .build(app)?;
        Ok(())
    }
}

#[cfg_attr(mobile, tauri::mobile_entry_point)]
pub fn run() {
    let mut builder = tauri::Builder::default();
    #[cfg(desktop)]
    {
        builder = builder
            // A second launch just brings the open window forward.
            .plugin(tauri_plugin_single_instance::init(|app, _args, _cwd| desktop::show_main(app)))
            .plugin(tauri_plugin_autostart::init(
                tauri_plugin_autostart::MacosLauncher::LaunchAgent,
                Some(vec![desktop::HIDDEN_ARG]),
            ))
            .plugin(tauri_plugin_updater::Builder::new().build());
    }
    let (sync_tx, sync_rx) = std::sync::mpsc::channel();
    let (remind_tx, remind_rx) = std::sync::mpsc::channel();
    builder = builder.plugin(tauri_plugin_opener::init());
    #[cfg(target_os = "android")]
    {
        builder = builder.plugin(android_sync::init()).plugin(android_alarms::init());
    }
    builder
        .plugin(tauri_plugin_notification::init())
        .plugin(tauri_plugin_dialog::init())
        .setup(|app| {
            let dir = app.path().app_data_dir()?;
            let mut mgr = ProfileManager::open(&dir)?;
            keys::attach(&mut mgr);
            let store = mgr.open_store(&mgr.active()?.id)?;
            let settings = settings::load(&dir);
            app.manage(AppState {
                profiles: Mutex::new(mgr),
                store: Mutex::new(store),
                settings: Mutex::new(settings),
                data_dir: dir,
                changes: Mutex::new(vec![sync_tx, remind_tx]),
            });
            app.manage(ai::AiState::default());
            if app.notification().permission_state()? != tauri_plugin_notification::PermissionState::Granted {
                let _ = app.notification().request_permission();
            }
            #[cfg(desktop)]
            {
                desktop::setup_tray(app)?;
                // Started at sign-in: stay in the tray.
                if !std::env::args().any(|a| a == desktop::HIDDEN_ARG) {
                    desktop::show_main(app.handle());
                }
            }
            #[cfg(mobile)]
            if let Some(w) = app.get_webview_window("main") {
                let _ = w.show();
            }
            reminders::start(app.handle().clone(), remind_rx);
            sync::start(app.handle().clone(), sync_rx);
            watch_external_changes(app.handle().clone());
            Ok(())
        })
        .on_window_event(|window, event| {
            if let tauri::WindowEvent::CloseRequested { api, .. } = event {
                let keep = window.state::<AppState>().settings.lock().unwrap().close_to_tray;
                if keep && cfg!(desktop) {
                    api.prevent_close();
                    let _ = window.hide();
                }
            }
        })
        .invoke_handler(tauri::generate_handler![
            profiles,
            profile_create,
            profile_update,
            profile_switch,
            profile_delete,
            lists,
            list_create,
            list_rename,
            list_delete,
            tasks,
            tasks_with_tag,
            tasks_due_between,
            tasks_on_calendar,
            filter_tasks,
            templates,
            template_from_task,
            template_use,
            template_delete,
            template_restore,
            tasks_bulk_update,
            tasks_bulk_complete,
            tasks_bulk_delete,
            tasks_bulk_restore,
            filters,
            filter_create,
            filter_update,
            filter_delete,
            filter_restore,
            tasks_today,
            search,
            tags,
            task_create,
            task_update,
            task_complete,
            task_reopen,
            task_delete,
            task_restore,
            list_restore,
            event_restore,
            events_between,
            event_create,
            event_update,
            event_delete,
            event_edit_occurrence,
            event_cancel_occurrence,
            event_undo_cancel_occurrence,
            import_ics,
            export_ics,
            sync_enable,
            sync_join,
            sync_disable,
            sync_info,
            sync_pick_folder,
            sync_now,
            settings_get,
            settings_set,
            appearance_get,
            appearance_set,
            layout_get,
            layout_set,
            themes_list,
            theme_write,
            theme_delete,
            themes_open_folder,
            theme_export,
            notification_test,
            reminder_defaults,
            habit_statuses,
            habits_all,
            habit_create,
            habit_update,
            habit_delete,
            habit_restore,
            habit_log,
            habit_days,
            goal_statuses,
            goal_status,
            goals_all,
            goal_create,
            goal_update,
            goal_set_done,
            goal_delete,
            goal_restore,
            milestone_add,
            milestone_update,
            milestone_set_done,
            milestone_delete,
            milestone_restore,
            task_set_goal,
            habit_set_goal,
            open_link,
            ai::ai_status,
            ai::ai_connection_save,
            ai::ai_connection_remove,
            ai::ai_connection_use,
            ai::ai_models,
            ai::ai_reset,
            ai::ai_send,
            ai::ai_decide,
            notes_list,
            notes_about,
            note_get,
            note_create,
            note_update,
            note_delete,
            note_restore,
            stats,
            timer_running,
            timer_start,
            timer_stop,
            time_entries,
            time_entry_add,
            time_entry_update,
            time_entry_delete,
            time_entry_restore,
            time_on_task,
            reminders_recent,
            reminder_snooze,
            reminder_dismiss,
            mcp_config,
            app_version,
            updates::update_check,
            updates::update_install,
            addons::addons_list,
            addons::addon_install,
            addons::addon_inspect,
            addons::addon_call,
            addons::addon_install_sample,
            addons::addon_remove,
            addons::addon_set,
            addons::addon_file,
            addons::addon_notify,
            addons::addon_fetch,
        ])
        .run(tauri::generate_context!())
        .expect("error while running tend");
}
