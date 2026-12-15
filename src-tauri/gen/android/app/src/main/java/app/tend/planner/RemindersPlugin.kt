package app.tend.planner

import android.app.Activity
import app.tauri.annotation.Command
import app.tauri.annotation.TauriPlugin
import app.tauri.plugin.Invoke
import app.tauri.plugin.Plugin

/** Hands the reminder plan to [ReminderAlarms]. Called from src/android_alarms.rs. */
@TauriPlugin
class RemindersPlugin(private val activity: Activity) : Plugin(activity) {
  @Command
  fun setPlan(invoke: Invoke) {
    try {
      val items = invoke.getArgs().getJSONArray("items")
      ReminderAlarms.save(activity.applicationContext, items.toString())
      invoke.resolve()
    } catch (e: Exception) {
      invoke.reject("could not schedule reminders: ${e.message}")
    }
  }
}
