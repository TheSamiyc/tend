// The Habits view: today's habits to check off or count, with streaks and
// the last week, and the dialog to add or change one.
import { api, Habit, HabitDay, HabitInput, HabitKind, HabitStatus } from "./api";
import { attempt, closeDialogOf, dialog, field, formatDuration, h, parseDuration, parseLocal, toast } from "./dom";
import { refresh } from "./main";
import { icon } from "./icons";
import { goalField, saveGoalChoice } from "./goals";

const DAYS = ["MO", "TU", "WE", "TH", "FR", "SA", "SU"];
const DAY_NAMES = ["Mon", "Tue", "Wed", "Thu", "Fri", "Sat", "Sun"];

/** "Every day", "Mon, Wed, Fri", "Every 2 days"... */
export function scheduleLabel(rule: string): string {
  if (rule === "FREQ=DAILY") return "Every day";
  const every = /^FREQ=DAILY;INTERVAL=(\d+)$/.exec(rule);
  if (every) return `Every ${every[1]} days`;
  const days = /^FREQ=WEEKLY;BYDAY=([A-Z,]+)$/.exec(rule);
  if (days) {
    const list = days[1].split(",");
    if (list.join() === "MO,TU,WE,TH,FR") return "Weekdays";
    return DAYS.filter((d) => list.includes(d)).map((d) => DAY_NAMES[DAYS.indexOf(d)]).join(", ");
  }
  return "Custom schedule";
}

/** "5 of 8 glasses", "20m of 30m", "Done". */
function progress(hb: Habit, value: number | null): string {
  if (hb.kind === "check") return value ? "Done" : "Not yet";
  const v = value ?? 0;
  if (hb.kind === "duration") return `${formatDuration(v)} of ${formatDuration(hb.target)}`;
  return `${v} of ${hb.target}${hb.unit ? ` ${hb.unit}` : ""}`;
}

const dayLabel = (date: string) =>
  parseLocal(date).toLocaleDateString([], { weekday: "short", day: "numeric" });

async function log(hb: Habit, date: string, value: number | null) {
  if ((await attempt(() => api.habitLog(hb.id, date, value))) !== undefined) await refresh();
}

/** A count or minutes for one day, typed in. */
async function enterValue(hb: Habit, day: HabitDay) {
  const input = hb.kind === "duration"
    ? h("input", { name: "value", value: day.value ? formatDuration(day.value) : "", placeholder: "e.g. 20m or 1h" })
    : h("input", { name: "value", type: "number", min: 0, step: "any", value: day.value === null ? "" : String(day.value) });
  const data = await dialog(`${hb.name}, ${dayLabel(day.date)}`, [
    field(hb.kind === "duration" ? "Time spent" : hb.unit ? `How many ${hb.unit}` : "How many", input),
    h("p", { class: "hint" }, "Leave it empty to clear the day."),
  ], "Save");
  if (!data) return;
  const text = String(data.get("value") ?? "").trim();
  if (!text) return log(hb, day.date, null);
  const v = hb.kind === "duration" ? parseDuration(text) : Number(text);
  if (v === null || Number.isNaN(v) || v < 0) {
    toast(hb.kind === "duration" ? "Write the time like 20m, 1h or 1h 30m." : "Write a number.");
    return;
  }
  return log(hb, day.date, v);
}

function dayCell(hb: Habit, day: HabitDay, isToday: boolean): HTMLElement {
  const state = day.done ? "done" : day.value ? "partial" : day.scheduled ? (isToday ? "open" : "missed") : "off";
  const words = { done: "done", partial: "part done", open: "not done yet", missed: "missed", off: "not due" }[state];
  const label = `${hb.name}, ${dayLabel(day.date)}: ${words}`;
  return h("button", {
    type: "button", class: `habit-day ${state}${isToday ? " today" : ""}`, "aria-label": label, title: label,
    onclick: () => (hb.kind === "check" ? log(hb, day.date, day.done ? null : 1) : enterValue(hb, day)),
  }, parseLocal(day.date).toLocaleDateString([], { weekday: "narrow" }));
}

function habitRow(s: HabitStatus): HTMLElement {
  const hb = s.habit;
  const today = s.today;
  const step = hb.kind === "duration" ? 5 : 1;
  const control = hb.kind === "check"
    ? h("input", { type: "checkbox", class: "habit-check", checked: today.done, "aria-label": `Done today: ${hb.name}`,
        onchange: () => log(hb, today.date, today.done ? null : 1) })
    : h("div", { class: "habit-count" },
        h("button", { type: "button", class: "icon", "aria-label": `Less ${hb.name}`, disabled: !today.value,
          onclick: () => log(hb, today.date, Math.max(0, (today.value ?? 0) - step) || null) }, icon("minus")),
        h("button", { type: "button", class: "icon", "aria-label": `More ${hb.name}`,
          onclick: () => log(hb, today.date, (today.value ?? 0) + step) }, icon("plus")));
  const facts = [
    scheduleLabel(hb.rrule),
    today.scheduled || today.value ? progress(hb, today.value) : "Not due today",
    s.streak ? `${s.streak}-day streak` : null,
    s.best_streak > s.streak ? `best ${s.best_streak}` : null,
    s.rate_30 !== null ? `${Math.round(s.rate_30 * 100)}% in 30 days` : null,
  ].filter(Boolean).join(" · ");
  return h("li", { class: `habit${today.done ? " done" : ""}` },
    h("div", { class: "habit-main" },
      control,
      h("button", { class: "habit-body", onclick: () => editHabit(hb) },
        h("span", { class: "habit-name" }, hb.name),
        h("span", { class: "habit-meta" }, facts)),
      h("div", { class: "habit-week", role: "group", "aria-label": `${hb.name}, last 7 days` },
        ...s.week.map((d, i) => dayCell(hb, d, i === s.week.length - 1)))));
}

export async function renderHabits(main: HTMLElement) {
  const statuses = await api.habitStatuses();
  const header = h("header", { class: "view-header" },
    h("h1", {}, "Habits"),
    h("div", { class: "header-actions" },
      h("button", { class: "ghost", onclick: () => archivedDialog() }, "Archived…"),
      h("button", { class: "primary", onclick: () => editHabit(null) }, "New habit")));
  const due = statuses.filter((s) => s.today.scheduled || s.today.value);
  const other = statuses.filter((s) => !(s.today.scheduled || s.today.value));
  main.replaceChildren(header,
    statuses.length
      ? h("div", { class: "habits" },
          due.length ? h("ul", { class: "habit-list", "aria-label": "Due today" }, ...due.map(habitRow)) : null,
          other.length ? h("h2", { class: "section-title" }, "Not due today") : null,
          other.length ? h("ul", { class: "habit-list", "aria-label": "Not due today" }, ...other.map(habitRow)) : null)
      : h("p", { class: "empty" }, "No habits yet. Add one to start a streak."));
}

/** The Schedule field: every day, some days of the week, or every N days. */
function scheduleField(rule: string) {
  const days = /^FREQ=WEEKLY;BYDAY=([A-Z,]+)$/.exec(rule)?.[1].split(",") ?? [];
  const every = Number(/^FREQ=DAILY;INTERVAL=(\d+)$/.exec(rule)?.[1] ?? 0);
  const mode = rule === "FREQ=DAILY" ? "daily" : days.length ? "days" : every ? "every" : "custom";
  const select = h("select", { name: "schedule_mode", "aria-label": "Schedule" },
    h("option", { value: "daily", selected: mode === "daily" }, "Every day"),
    h("option", { value: "days", selected: mode === "days" }, "Some days of the week"),
    h("option", { value: "every", selected: mode === "every" }, "Every few days"),
    mode === "custom" ? h("option", { value: "custom", selected: true }, `Custom (${rule})`) : null);
  const boxes = DAYS.map((d, i) => h("label", { class: "day-toggle" },
    h("input", { type: "checkbox", name: `day_${d}`, checked: mode === "days" ? days.includes(d) : i < 5 }),
    h("span", {}, DAY_NAMES[i])));
  const dayRow = h("fieldset", { class: "day-toggles" }, h("legend", { class: "visually-hidden" }, "Days"), ...boxes);
  const n = h("input", { name: "every_n", type: "number", min: 2, max: 30, value: String(every || 2), "aria-label": "Every how many days" });
  const nRow = h("div", { class: "row every-n" }, h("span", {}, "Every"), n, h("span", {}, "days"));
  const sync = () => {
    dayRow.hidden = select.value !== "days";
    nRow.hidden = select.value !== "every";
  };
  select.addEventListener("change", sync);
  sync();
  return {
    el: h("div", { class: "field" }, h("span", {}, "Schedule"), select, dayRow, nRow),
    read(data: FormData): string | null {
      switch (data.get("schedule_mode")) {
        case "daily": return "FREQ=DAILY";
        case "every": {
          const k = Math.round(Number(data.get("every_n")));
          return k >= 2 && k <= 30 ? `FREQ=DAILY;INTERVAL=${k}` : null;
        }
        case "days": {
          const chosen = DAYS.filter((d) => data.get(`day_${d}`) === "on");
          return chosen.length ? `FREQ=WEEKLY;BYDAY=${chosen.join(",")}` : null;
        }
        default: return rule;
      }
    },
  };
}

export async function editHabit(existing: Habit | null) {
  const hb = existing;
  const kind = h("select", { name: "kind" },
    ...([["check", "Done or not"], ["count", "A number (glasses, pages…)"], ["duration", "Time (minutes)"]] as [HabitKind, string][])
      .map(([v, label]) => h("option", { value: v, selected: (hb?.kind ?? "check") === v }, label)));
  const target = h("input", { name: "target", value: hb && hb.kind !== "check" ? (hb.kind === "duration" ? formatDuration(hb.target) : String(hb.target)) : "" });
  const unit = h("input", { name: "unit", value: hb?.unit ?? "", placeholder: "e.g. glasses" });
  const targetField = field("Goal for the day", target);
  const unitField = field("Unit", unit);
  const syncKind = () => {
    targetField.hidden = kind.value === "check";
    unitField.hidden = kind.value !== "count";
    target.placeholder = kind.value === "duration" ? "e.g. 30m" : "e.g. 8";
  };
  kind.addEventListener("change", syncKind);
  syncKind();
  const schedule = scheduleField(hb?.rrule ?? "FREQ=DAILY");
  const remind = h("input", { name: "remind_at", type: "time", value: hb?.remind_at ?? "" });
  const archived = h("input", { type: "checkbox", name: "archived", checked: hb?.archived ?? false });
  let removed = false;
  const del = hb ? h("button", { type: "button", class: "danger", onclick: (e: Event) => {
    removed = true;
    closeDialogOf(e.currentTarget);
  } }, "Delete") : undefined;
  const data = await dialog(hb ? "Edit habit" : "New habit", [
    field("Name", h("input", { name: "name", required: true, value: hb?.name ?? "", placeholder: "e.g. Read" })),
    field("Kind", kind),
    h("div", { class: "row" }, targetField, unitField),
    schedule.el,
    hb ? h("p", { class: "hint" }, "A new schedule counts from today. Past days keep the one they had.") : null,
    field("Remind me at (optional)", remind),
    goalField(hb?.goal_id),
    hb ? h("label", { class: "check" }, archived, h("span", {}, "Archived (hidden, history kept)")) : null,
  ].filter((n): n is HTMLElement => n !== null), hb ? "Save" : "Add", del);
  if (removed && hb) {
    if (!(await attempt(async () => { await api.habitDelete(hb.id); return true; }))) return;
    toast(`Deleted "${hb.name}".`, { label: "Undo", run: () => attempt(() => api.habitRestore(hb.id)).then(refresh) });
    return refresh();
  }
  if (!data) return;
  const k = String(data.get("kind")) as HabitKind;
  const rawTarget = String(data.get("target") ?? "").trim();
  let goal: number | null = null;
  if (k !== "check") {
    goal = k === "duration" ? parseDuration(rawTarget) : Number(rawTarget);
    if (goal === null || Number.isNaN(goal) || goal <= 0) {
      toast(k === "duration" ? "Write the goal like 30m or 1h." : "Write the goal as a number above 0.");
      return;
    }
  }
  const rrule = schedule.read(data);
  if (!rrule) {
    toast("Choose at least one day, or a number of days from 2 to 30.");
    return;
  }
  const input: HabitInput = {
    name: String(data.get("name")),
    kind: k,
    target: goal,
    unit: String(data.get("unit") ?? ""),
    color: hb?.color ?? null,
    remind_at: String(data.get("remind_at") ?? "") || null,
    archived: data.get("archived") === "on",
    rrule,
  };
  const ok = await attempt(() => (hb ? api.habitUpdate(hb.id, input) : api.habitCreate(input)));
  if (ok) await saveGoalChoice("habit", ok.id, hb?.goal_id, data);
  if (ok) await refresh();
}

async function archivedDialog() {
  const all = await attempt(() => api.habitsAll());
  if (!all) return;
  const archived = all.filter((x) => x.archived);
  const list = h("ul", { class: "reminder-list" }, ...archived.map((x) =>
    h("li", { class: "reminder-row" },
      h("div", { class: "reminder-text" }, h("strong", {}, x.name), h("small", {}, scheduleLabel(x.rrule))),
      h("button", { type: "button", class: "ghost", onclick: async (e: Event) => {
        const b = e.currentTarget;
        closeDialogOf(b);
        await editHabit(x);
      } }, "Edit…"))));
  await dialog("Archived habits", [
    archived.length ? list : h("p", { class: "hint" }, "No archived habits. Archive a habit from its settings to hide it and keep its history."),
  ], "Close", undefined, false);
}
