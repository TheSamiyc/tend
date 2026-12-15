package app.tend.planner

import java.text.ParseException
import java.text.SimpleDateFormat
import java.util.Locale
import java.util.TimeZone

/** One planned reminder. [at] is local wall-clock time, `yyyy-MM-ddTHH:mm`. */
data class PlanItem(val id: Int, val at: String, val title: String, val body: String)

/**
 * Which reminders are due, and when the next alarm should go off. Plain Kotlin with no Android
 * calls, so it is tested on its own (see `scripts/test-android-logic.sh`).
 */
object ReminderPlan {
  /** Reminders up to this late still show one by one; older ones are summed up in one notice. */
  const val CATCH_UP_MS = 10 * 60_000L

  /** Alarms may go off a little early; show what is due within this margin. */
  const val EARLY_MS = 30_000L

  /** [at] in milliseconds since the epoch, read in [tz]. Null if [at] can't be read. */
  fun timeOf(at: String, tz: TimeZone): Long? {
    val f = SimpleDateFormat("yyyy-MM-dd'T'HH:mm", Locale.ROOT)
    f.timeZone = tz
    return try {
      f.parse(at)?.time
    } catch (e: ParseException) {
      null
    }
  }

  class Step(
    /** Due now: show each. */
    val show: List<PlanItem>,
    /** Due long ago (the phone was off): show one notice for all of them. */
    val missed: List<PlanItem>,
    /** When to wake up next, or null when the plan has nothing left. */
    val next: Long?,
    /** Store as the new "shown up to" mark. */
    val shownUpTo: Long,
  )

  /** Everything after [shownUpTo] and due by [now] is shown once; the rest waits. */
  fun step(items: List<PlanItem>, shownUpTo: Long, now: Long, tz: TimeZone): Step {
    val show = ArrayList<PlanItem>()
    val missed = ArrayList<PlanItem>()
    var next: Long? = null
    val upTo = now + EARLY_MS
    for (item in items) {
      val t = timeOf(item.at, tz) ?: continue
      when {
        t <= shownUpTo -> {}
        t <= upTo -> if (now - t > CATCH_UP_MS) missed.add(item) else show.add(item)
        next == null || t < next!! -> next = t
      }
    }
    return Step(show, missed, next, maxOf(shownUpTo, upTo))
  }

  /** How long the notification's Snooze button puts a reminder off. */
  const val SNOOZE_MINUTES = 10

  /** [at] as local wall-clock time in [tz], `yyyy-MM-ddTHH:mm`. */
  fun format(at: Long, tz: TimeZone): String {
    val f = SimpleDateFormat("yyyy-MM-dd'T'HH:mm", Locale.ROOT)
    f.timeZone = tz
    return f.format(java.util.Date(at))
  }

  /**
   * [item] again [minutes] from [now], rounded up to the next whole minute (plan times have no
   * seconds), so it never comes back early.
   */
  fun snooze(item: PlanItem, now: Long, minutes: Int, tz: TimeZone): PlanItem {
    val at = now + minutes * 60_000L
    val up = (at + 59_999L) / 60_000L * 60_000L
    return item.copy(at = format(up, tz))
  }

  /**
   * Adds [snoozed] to [snoozes]: one per notification id, so snoozing again moves it. Drops the
   * ones already shown (at or before [shownUpTo]) and any that can't be read.
   */
  fun keepSnoozes(snoozes: List<PlanItem>, snoozed: PlanItem?, shownUpTo: Long, tz: TimeZone): List<PlanItem> {
    val all = snoozes.filter { it.id != snoozed?.id } + listOfNotNull(snoozed)
    return all.filter { (timeOf(it.at, tz) ?: return@filter false) > shownUpTo }
  }

  /** The title and text of the notice for reminders missed while the phone was off. */
  fun missedNotice(missed: List<PlanItem>): Pair<String, String> {
    val title = if (missed.size == 1) "1 reminder while your phone was off"
    else "${missed.size} reminders while your phone was off"
    var body = missed.take(3).joinToString(", ") { it.title }
    if (missed.size > 3) body += " and ${missed.size - 3} more"
    return Pair(title, body)
  }
}
