//! The desktop and mobile shell. It only forwards calls to `tend-core`, so
//! the same logic can be reused by the MCP server and by tests.

use std::sync::Mutex;

use serde::Serialize;
use tauri::{Manager, State};
use tend_core::{
    Event, EventInput, ImportSummary, List, Occurrence, Profile, ProfileManager, Store, SyncMode,
    Task, TaskInput,
};

type Res<T> = Result<T, tend_core::Error>;

struct AppState {
    profiles: Mutex<ProfileManager>,
    /// The active profile's database.
    store: Mutex<Store>,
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
    state.profiles.lock().unwrap().update(profile)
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
    state.store.lock().unwrap().create_list(&name)
}

#[tauri::command]
fn list_rename(state: State<AppState>, id: String, name: String) -> Res<()> {
    state.store.lock().unwrap().rename_list(&id, &name)
}

#[tauri::command]
fn list_delete(state: State<AppState>, id: String) -> Res<()> {
    state.store.lock().unwrap().delete_list(&id)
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
fn tasks_due_between(state: State<AppState>, from: String, to: String) -> Res<Vec<Task>> {
    state.store.lock().unwrap().tasks_due_between(&from, &to)
}

#[tauri::command]
fn tags(state: State<AppState>) -> Res<Vec<String>> {
    state.store.lock().unwrap().all_tags()
}

#[tauri::command]
fn task_create(state: State<AppState>, input: TaskInput) -> Res<Task> {
    state.store.lock().unwrap().create_task(input)
}

#[tauri::command]
fn task_update(state: State<AppState>, id: String, input: TaskInput) -> Res<Task> {
    state.store.lock().unwrap().update_task(&id, input)
}

#[tauri::command]
fn task_complete(state: State<AppState>, id: String) -> Res<Task> {
    state.store.lock().unwrap().complete_task(&id)
}

#[tauri::command]
fn task_reopen(state: State<AppState>, id: String) -> Res<Task> {
    state.store.lock().unwrap().reopen_task(&id)
}

#[tauri::command]
fn task_delete(state: State<AppState>, id: String) -> Res<()> {
    state.store.lock().unwrap().delete_task(&id)
}

// ---- events ----

#[tauri::command]
fn events_between(state: State<AppState>, from: String, to: String) -> Res<Vec<Occurrence>> {
    state.store.lock().unwrap().events_between(&from, &to)
}

#[tauri::command]
fn event_create(state: State<AppState>, input: EventInput) -> Res<Event> {
    state.store.lock().unwrap().create_event(input)
}

#[tauri::command]
fn event_update(state: State<AppState>, id: String, input: EventInput) -> Res<Event> {
    state.store.lock().unwrap().update_event(&id, input)
}

#[tauri::command]
fn event_delete(state: State<AppState>, id: String) -> Res<()> {
    state.store.lock().unwrap().delete_event(&id)
}

#[tauri::command]
fn import_ics(state: State<AppState>, text: String) -> Res<ImportSummary> {
    state.store.lock().unwrap().import_ics(&text)
}

#[cfg_attr(mobile, tauri::mobile_entry_point)]
pub fn run() {
    tauri::Builder::default()
        .setup(|app| {
            let dir = app.path().app_data_dir()?;
            let mgr = ProfileManager::open(&dir)?;
            let store = mgr.open_store(&mgr.active()?.id)?;
            app.manage(AppState { profiles: Mutex::new(mgr), store: Mutex::new(store) });
            Ok(())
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
            tags,
            task_create,
            task_update,
            task_complete,
            task_reopen,
            task_delete,
            events_between,
            event_create,
            event_update,
            event_delete,
            import_ics,
        ])
        .run(tauri::generate_context!())
        .expect("error while running tend");
}
