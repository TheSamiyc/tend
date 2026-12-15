import app.tend.planner.PlanItem
import app.tend.planner.ReminderPlan
import java.util.TimeZone
import kotlin.test.Test
import kotlin.test.assertEquals
import kotlin.test.assertNull

class ReminderPlanTest {
  private val bogota = TimeZone.getTimeZone("America/Bogota") // UTC-5, no DST
  private fun item(id: Int, at: String) = PlanItem(id, at, "t$id", "")
  private fun t(at: String, tz: TimeZone = bogota) = ReminderPlan.timeOf(at, tz)!!

  @Test fun readsLocalTime() {
    // 09:00 in Bogota is 14:00 UTC.
    assertEquals(1_797_429_600_000L, t("2026-12-16T09:00"))
    assertEquals(1_797_411_600_000L, t("2026-12-16T09:00", TimeZone.getTimeZone("UTC")))
    assertNull(ReminderPlan.timeOf("tomorrow", bogota))
  }

  @Test fun nextAlarmIsTheEarliestReminderStillToCome() {
    val items = listOf(item(1, "2026-12-17T10:00"), item(2, "2026-12-16T09:00"), item(3, "bad"))
    val now = t("2026-12-15T15:37")
    val s = ReminderPlan.step(items, now, now, bogota)
    assertEquals(emptyList(), s.show)
    assertEquals(t("2026-12-16T09:00"), s.next)
  }

  @Test fun showsWhatIsDueOnceThenMovesOn() {
    val items = listOf(item(1, "2026-12-16T09:00"), item(2, "2026-12-16T09:00"), item(3, "2026-12-16T09:05"))
    val start = t("2026-12-15T15:37")
    // The alarm goes off a few seconds early.
    val now = t("2026-12-16T09:00") - 5_000
    val s = ReminderPlan.step(items, start, now, bogota)
    assertEquals(listOf(1, 2), s.show.map { it.id })
    assertEquals(t("2026-12-16T09:05"), s.next)
    // The same alarm again (or a restart) shows nothing twice.
    val again = ReminderPlan.step(items, s.shownUpTo, now + 1_000, bogota)
    assertEquals(emptyList(), again.show)
    assertEquals(t("2026-12-16T09:05"), again.next)
  }

  @Test fun longMissedRemindersAreSummedUp() {
    val items = (1..5).map { item(it, "2026-12-16T0$it:00") } + item(9, "2026-12-16T09:58")
    val start = t("2026-12-15T15:37")
    val now = t("2026-12-16T10:00") // the phone was off overnight
    val s = ReminderPlan.step(items, start, now, bogota)
    assertEquals(listOf(9), s.show.map { it.id })
    assertEquals(listOf(1, 2, 3, 4, 5), s.missed.map { it.id })
    assertNull(s.next)
    val (title, body) = ReminderPlan.missedNotice(s.missed)
    assertEquals("5 reminders while your phone was off", title)
    assertEquals("t1, t2, t3 and 2 more", body)
    assertEquals("1 reminder while your phone was off", ReminderPlan.missedNotice(s.missed.take(1)).first)
  }

  @Test fun remindersFromBeforeThePlanWasSavedAreNotShown() {
    val items = listOf(item(1, "2026-12-15T15:30"))
    val saved = t("2026-12-15T15:37")
    val s = ReminderPlan.step(items, saved, saved + 1_000, bogota)
    assertEquals(emptyList(), s.show)
    assertEquals(emptyList(), s.missed)
  }

  @Test fun aNewTimeZoneMovesRemindersToTheNewLocalTime() {
    val items = listOf(item(1, "2026-12-16T09:00"))
    val madrid = TimeZone.getTimeZone("Europe/Madrid")
    val now = t("2026-12-15T15:37")
    assertEquals(t("2026-12-16T09:00", madrid), ReminderPlan.step(items, now, now, madrid).next)
  }

  @Test fun snoozedRemindersComeBackOnce() {
    val now = t("2026-12-16T09:00") + 12_000 // 09:00:12
    val first = ReminderPlan.snooze(item(1, "2026-12-16T09:00"), now, ReminderPlan.SNOOZE_MINUTES, bogota)
    assertEquals("2026-12-16T09:11", first.at, "rounded up, never early")
    assertEquals(1, first.id)
    var snoozes = ReminderPlan.keepSnoozes(emptyList(), first, now, bogota)
    // Snoozing it again moves it instead of adding a second one.
    val moved = first.copy(at = "2026-12-16T09:30")
    snoozes = ReminderPlan.keepSnoozes(snoozes, moved, now, bogota)
    assertEquals(listOf("2026-12-16T09:30"), snoozes.map { it.at })
    // It is due with the plan's own reminders, then dropped.
    val plan = listOf(item(2, "2026-12-16T09:30"))
    val s = ReminderPlan.step(plan + snoozes, now, t("2026-12-16T09:30"), bogota)
    assertEquals(listOf(2, 1), s.show.map { it.id })
    assertEquals(emptyList(), ReminderPlan.keepSnoozes(snoozes, null, s.shownUpTo, bogota))
    assertEquals(emptyList(), ReminderPlan.keepSnoozes(listOf(item(3, "bad")), null, 0, bogota))
  }
}
