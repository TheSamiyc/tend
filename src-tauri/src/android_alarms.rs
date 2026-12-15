//! Reminders on Android, through `RemindersPlugin.kt`.
//!
//! tend hands Android the coming weeks' reminders as a plan; Android keeps
//! one alarm set for the next one and shows them without tend running, also
//! after a restart of the phone. See `reminders::plan`.

use tauri::plugin::{Builder, PluginHandle, TauriPlugin};
use tauri::{AppHandle, Manager, Wry};

use crate::reminders::plan::Item;

pub struct Alarms(PluginHandle<Wry>);

pub fn init() -> TauriPlugin<Wry> {
    Builder::new("alarms")
        .setup(|app, api| {
            let handle = api.register_android_plugin("app.tend.planner", "RemindersPlugin")?;
            app.manage(Alarms(handle));
            Ok(())
        })
        .build()
}

/// Replaces the plan Android shows reminders from.
pub fn set_plan(app: &AppHandle, items: &[Item]) -> Result<(), String> {
    let alarms = app.state::<Alarms>();
    alarms.0.run_mobile_plugin::<()>("setPlan", serde_json::json!({ "items": items })).map_err(|e| e.to_string())
}
