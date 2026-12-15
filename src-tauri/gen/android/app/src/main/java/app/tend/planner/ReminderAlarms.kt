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
import java.io.File
import java.util.TimeZone

/**
 * Shows tend's reminders on Android without tend running.
 *
 * tend saves a plan of the coming weeks' reminders ([save], from [RemindersPlugin]). One alarm
 * is kept set for the next reminder; when it goes off, [ReminderReceiver] shows what is due and
 * sets the alarm for the one after. After a restart, an update or a time zone change the alarm
 * is set again from the plan.
 */
object ReminderAlarms {
  private const val PLAN_FILE = "reminder-plan.json"
  private const val PREFS = "tend-reminders"
  private const val SHOWN_UP_TO = "shownUpTo"
  private const val CHANNEL = "reminders"
  const val ACTION = "app.tend.planner.REMINDER"
  private const val MISSED_ID = 0x7e4d0001

  /** Replaces the plan (a JSON array of items) and sets the alarm for it. */
  @Synchronized
  fun save(context: Context, itemsJson: String) {
    val dir = context.filesDir
    val tmp = File(dir, "$PLAN_FILE.tmp")
    tmp.writeText(itemsJson)
    if (!tmp.renameTo(File(dir, PLAN_FILE))) throw Exception("could not save the reminder plan")
    // The plan only holds reminders still to come.
    prefs(context).edit().putLong(SHOWN_UP_TO, System.currentTimeMillis()).apply()
    arm(context)
  }

  /** Shows what is due and sets the alarm for the next reminder. */
  @Synchronized
  fun arm(context: Context) {
    val items = load(context)
    val prefs = prefs(context)
    val step = ReminderPlan.step(
      items, prefs.getLong(SHOWN_UP_TO, 0L), System.currentTimeMillis(), TimeZone.getDefault()
    )
    for (item in step.show) notify(context, item.id, item.title, item.body)
    if (step.missed.isNotEmpty()) {
      val (title, body) = ReminderPlan.missedNotice(step.missed)
      notify(context, MISSED_ID, title, body)
    }
    prefs.edit().putLong(SHOWN_UP_TO, step.shownUpTo).apply()
    setAlarm(context, step.next)
  }

  private fun prefs(context: Context) = context.getSharedPreferences(PREFS, Context.MODE_PRIVATE)

  private fun load(context: Context): List<PlanItem> {
    val file = File(context.filesDir, PLAN_FILE)
    if (!file.exists()) return emptyList()
    return try {
      val arr = JSONArray(file.readText())
      (0 until arr.length()).map { i ->
        val o = arr.getJSONObject(i)
        PlanItem(o.getInt("id"), o.getString("at"), o.getString("title"), o.optString("body"))
      }
    } catch (e: Exception) {
      emptyList()
    }
  }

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

  private fun notify(context: Context, id: Int, title: String, body: String) {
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
    val n = NotificationCompat.Builder(context, CHANNEL)
      .setSmallIcon(R.drawable.ic_stat_reminder)
      .setContentTitle(title)
      .setContentText(body)
      .setPriority(NotificationCompat.PRIORITY_HIGH)
      .setCategory(NotificationCompat.CATEGORY_REMINDER)
      .setAutoCancel(true)
      .setContentIntent(tap)
      .build()
    try {
      nm.notify(id, n)
    } catch (e: SecurityException) {
      // Notifications not allowed (Android 13+ asks); nothing to show.
    }
  }
}

/** The reminder alarm, and the system events after which the alarm must be set again. */
class ReminderReceiver : BroadcastReceiver() {
  override fun onReceive(context: Context, intent: Intent) {
    ReminderAlarms.arm(context)
  }
}
