package app.tend.planner

import android.Manifest
import android.app.AlarmManager
import android.app.NotificationChannel
import android.app.NotificationManager
import android.app.PendingIntent
import android.content.BroadcastReceiver
import android.content.Context
import android.content.Intent
import android.content.pm.PackageManager
import android.os.Build
import androidx.core.app.NotificationCompat
import androidx.core.app.NotificationManagerCompat
import androidx.core.content.ContextCompat
import org.json.JSONArray
import org.json.JSONObject
import java.io.File
import java.util.TimeZone

/**
 * Shows tend's reminders on Android without tend running.
 *
 * tend saves a plan of the coming weeks' reminders ([save], from [RemindersPlugin]). One alarm
 * is kept set for the next reminder; when it goes off, [ReminderReceiver] shows what is due and
 * sets the alarm for the one after. After a restart, an update or a time zone change the alarm
 * is set again from the plan.
 *
 * A reminder's Snooze button puts it off for [ReminderPlan.SNOOZE_MINUTES]: it is kept in a
 * second file on this phone ([SNOOZE_FILE]), which a new plan doesn't replace.
 */
object ReminderAlarms {
  private const val PLAN_FILE = "reminder-plan.json"
  private const val SNOOZE_FILE = "reminder-snoozes.json"
  const val SNOOZE_ACTION = "app.tend.planner.SNOOZE"
  const val EXTRA_ITEM = "item"
  private const val PREFS = "tend-reminders"
  private const val SHOWN_UP_TO = "shownUpTo"
  private const val CHANNEL = "reminders"
  const val ACTION = "app.tend.planner.REMINDER"
  private const val MISSED_ID = 0x7e4d0001

  /** Replaces the plan (a JSON array of items) and sets the alarm for it. */
  @Synchronized
  fun save(context: Context, itemsJson: String) {
    write(context, PLAN_FILE, itemsJson)
    // The plan only holds reminders still to come.
    prefs(context).edit().putLong(SHOWN_UP_TO, System.currentTimeMillis()).apply()
    arm(context)
  }

  /** Shows what is due and sets the alarm for the next reminder. */
  @Synchronized
  fun arm(context: Context) {
    val tz = TimeZone.getDefault()
    val snoozes = load(context, SNOOZE_FILE)
    val items = load(context, PLAN_FILE) + snoozes
    val prefs = prefs(context)
    val step = ReminderPlan.step(items, prefs.getLong(SHOWN_UP_TO, 0L), System.currentTimeMillis(), tz)
    for (item in step.show) notify(context, item.id, item.title, item.body, item)
    if (step.missed.isNotEmpty()) {
      val (title, body) = ReminderPlan.missedNotice(step.missed)
      notify(context, MISSED_ID, title, body, null)
    }
    prefs.edit().putLong(SHOWN_UP_TO, step.shownUpTo).apply()
    if (snoozes.isNotEmpty()) saveSnoozes(context, ReminderPlan.keepSnoozes(snoozes, null, step.shownUpTo, tz))
    setAlarm(context, step.next)
  }

  /** The Snooze button: hide the notification and show it again in a few minutes. */
  @Synchronized
  fun snooze(context: Context, itemJson: String) {
    val item = try {
      parse(JSONObject(itemJson))
    } catch (e: Exception) {
      return
    }
    NotificationManagerCompat.from(context).cancel(item.id)
    val tz = TimeZone.getDefault()
    val again = ReminderPlan.snooze(item, System.currentTimeMillis(), ReminderPlan.SNOOZE_MINUTES, tz)
    val shownUpTo = prefs(context).getLong(SHOWN_UP_TO, 0L)
    saveSnoozes(context, ReminderPlan.keepSnoozes(load(context, SNOOZE_FILE), again, shownUpTo, tz))
    arm(context)
  }

  private fun saveSnoozes(context: Context, items: List<PlanItem>) {
    val arr = JSONArray()
    for (i in items) arr.put(toJson(i))
    write(context, SNOOZE_FILE, arr.toString())
  }

  private fun write(context: Context, name: String, text: String) {
    val dir = context.filesDir
    val tmp = File(dir, "$name.tmp")
    tmp.writeText(text)
    if (!tmp.renameTo(File(dir, name))) throw Exception("could not save $name")
  }

  private fun prefs(context: Context) = context.getSharedPreferences(PREFS, Context.MODE_PRIVATE)

  private fun load(context: Context, name: String): List<PlanItem> {
    val file = File(context.filesDir, name)
    if (!file.exists()) return emptyList()
    return try {
      val arr = JSONArray(file.readText())
      (0 until arr.length()).map { i -> parse(arr.getJSONObject(i)) }
    } catch (e: Exception) {
      emptyList()
    }
  }

  private fun parse(o: JSONObject) = PlanItem(o.getInt("id"), o.getString("at"), o.getString("title"), o.optString("body"))

  private fun toJson(i: PlanItem) =
    JSONObject().put("id", i.id).put("at", i.at).put("title", i.title).put("body", i.body)

  private fun alarmIntent(context: Context): PendingIntent {
    val intent = Intent(context, ReminderReceiver::class.java).setAction(ACTION)
    return PendingIntent.getBroadcast(
      context, 0, intent, PendingIntent.FLAG_UPDATE_CURRENT or PendingIntent.FLAG_IMMUTABLE
    )
  }

  private fun setAlarm(context: Context, at: Long?) {
    val am = context.getSystemService(Context.ALARM_SERVICE) as AlarmManager
    val pi = alarmIntent(context)
    if (at == null) {
      am.cancel(pi)
      return
    }
    // tend declares USE_EXACT_ALARM (and SCHEDULE_EXACT_ALARM up to Android 12), so exact alarms
    // are normally allowed; if the person turned them off, fall back to an inexact one.
    if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.S && !am.canScheduleExactAlarms()) {
      am.setAndAllowWhileIdle(AlarmManager.RTC_WAKEUP, at, pi)
    } else {
      am.setExactAndAllowWhileIdle(AlarmManager.RTC_WAKEUP, at, pi)
    }
  }

  /** [snoozable]: the reminder its Snooze button puts off; null for no button. */
  private fun notify(context: Context, id: Int, title: String, body: String, snoozable: PlanItem?) {
    val nm = NotificationManagerCompat.from(context)
    if (!nm.areNotificationsEnabled()) return
    if (Build.VERSION.SDK_INT >= 33 &&
      ContextCompat.checkSelfPermission(context, Manifest.permission.POST_NOTIFICATIONS) !=
      PackageManager.PERMISSION_GRANTED
    ) return
    if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.O) {
      val channel = NotificationChannel(CHANNEL, "Reminders", NotificationManager.IMPORTANCE_HIGH)
      channel.description = "Tasks that are due and events that are about to start"
      (context.getSystemService(Context.NOTIFICATION_SERVICE) as NotificationManager)
        .createNotificationChannel(channel)
    }
    val open = context.packageManager.getLaunchIntentForPackage(context.packageName)
    val tap = open?.let {
      PendingIntent.getActivity(context, 0, it, PendingIntent.FLAG_UPDATE_CURRENT or PendingIntent.FLAG_IMMUTABLE)
    }
    val b = NotificationCompat.Builder(context, CHANNEL)
      .setSmallIcon(R.drawable.ic_stat_reminder)
      .setContentTitle(title)
      .setContentText(body)
      .setPriority(NotificationCompat.PRIORITY_HIGH)
      .setCategory(NotificationCompat.CATEGORY_REMINDER)
      .setAutoCancel(true)
      .setContentIntent(tap)
    if (snoozable != null) {
      val intent = Intent(context, ReminderReceiver::class.java)
        .setAction(SNOOZE_ACTION)
        .putExtra(EXTRA_ITEM, toJson(snoozable).toString())
      // One PendingIntent per reminder (request code = its id), so each button snoozes its own.
      val pi = PendingIntent.getBroadcast(
        context, id, intent, PendingIntent.FLAG_UPDATE_CURRENT or PendingIntent.FLAG_IMMUTABLE
      )
      b.addAction(0, "Snooze ${ReminderPlan.SNOOZE_MINUTES} min", pi)
    }
    try {
      nm.notify(id, b.build())
    } catch (e: SecurityException) {
      // Notifications not allowed (Android 13+ asks); nothing to show.
    }
  }
}

/** The reminder alarm, and the system events after which the alarm must be set again. */
class ReminderReceiver : BroadcastReceiver() {
  override fun onReceive(context: Context, intent: Intent) {
    if (intent.action == ReminderAlarms.SNOOZE_ACTION) {
      intent.getStringExtra(ReminderAlarms.EXTRA_ITEM)?.let { ReminderAlarms.snooze(context, it) }
      return
    }
    ReminderAlarms.arm(context)
  }
}
