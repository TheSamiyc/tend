// Reminders in the window: an item's own reminder times, and the list of
// recent reminders to snooze, finish or put away.
import { api, Offsets, Reminder, ReminderSettings, SnoozeChoice } from "./api";
import { attempt, closeDialogOf, dialog, field, formatDuration, h, parseLocal, toast } from "./dom";
import { icon } from "./icons";

/** Most reminders one item can have (as in the core). */
export const MAX_REMINDERS = 5;
/** The times offered, in minutes before. */
const PRESETS = [0, 5, 10, 15, 30, 60, 120, 1440, 2 * 1440, 10080];

/** "At the time", "30 min before", "2 days before"... */
export function offsetLabel(m: number, dateOnly: boolean): string {
  const n = (k: number, unit: string) => `${k} ${unit}${k === 1 ? "" : "s"} before`;
  if (m === 0) return dateOnly ? "On the day" : "At the time";
  if (m % 10080 === 0) return n(m / 10080, "week");
  if (m % 1440 === 0) return n(m / 1440, "day");
  if (m % 60 === 0) return n(m / 60, "hour");
  if (m > 60) return `${formatDuration(m)} before`;
  return `${m} min before`;
}

let defaults: ReminderSettings | null = null;

/** The open profile's reminder times; call again after settings change. */
export async function loadReminderDefaults(): Promise<ReminderSettings> {
  defaults = (await attempt(() => api.reminderDefaults())) ?? { enabled: true, event_lead_minutes: 10, day_start: "09:00" };
  return defaults;
}

function defaultLabel(kind: "task" | "event", dateOnly: boolean): string {
  const d = defaults ?? { enabled: true, event_lead_minutes: 10, day_start: "09:00" };
  if (!d.enabled) return "reminders are off";
  if (dateOnly) return `on the day at ${timeOfDay(d.day_start)}`;
  return kind === "task" ? "at the time" : offsetLabel(d.event_lead_minutes, false).toLowerCase();
}

function timeOfDay(hm: string): string {
  return parseLocal(`2000-01-01T${hm}`).toLocaleTimeString([], { hour: "numeric", minute: "2-digit" });
}

/**
 * The Reminders field of a task or event dialog: the profile's default, none,
 * or up to five times of its own. `dateOnly` says whether the item has no
 * time now (labels change with it).
 */
export function reminderField(current: Offsets | undefined, kind: "task" | "event", dateOnly: () => boolean) {
  let mode: "default" | "none" | "custom" = current == null ? "default" : current.length ? "custom" : "none";
  let chosen = [...(current ?? [])].sort((a, b) => a - b);
  const modeSelect = h("select", { name: "remind_mode", "aria-label": "Reminders" });
  const chips = h("div", { class: "reminder-chips" });
  const wrap = h("div", { class: "reminder-field" }, modeSelect, chips);

  const draw = () => {
    const only = dateOnly();
    modeSelect.replaceChildren(
      h("option", { value: "default", selected: mode === "default" }, `Default (${defaultLabel(kind, only)})`),
      h("option", { value: "none", selected: mode === "none" }, "None"),
      h("option", { value: "custom", selected: mode === "custom" }, "Choose times"),
    );
    chips.hidden = mode !== "custom";
    if (mode !== "custom") return chips.replaceChildren();
    const add = h("select", { "aria-label": "Add a reminder", disabled: chosen.length >= MAX_REMINDERS,
      onchange: (e: Event) => {
        const v = Number((e.target as HTMLSelectElement).value);
        if (!Number.isNaN(v) && !chosen.includes(v)) chosen = [...chosen, v].sort((a, b) => a - b);
        draw();
      } },
      h("option", { value: "" }, chosen.length >= MAX_REMINDERS ? `At most ${MAX_REMINDERS}` : "Add a time…"),
      ...PRESETS.filter((m) => !chosen.includes(m)).map((m) => h("option", { value: String(m) }, offsetLabel(m, only))));
    chips.replaceChildren(
      ...chosen.map((m) => h("span", { class: "chip reminder-chip" }, offsetLabel(m, only),
        h("button", { type: "button", class: "icon", "aria-label": `Remove reminder: ${offsetLabel(m, only)}`,
          onclick: () => { chosen = chosen.filter((x) => x !== m); draw(); } }, icon("close")))),
      add,
    );
  };
  modeSelect.addEventListener("change", () => {
    mode = modeSelect.value as typeof mode;
    if (mode === "custom" && !chosen.length) chosen = [kind === "event" && !dateOnly() ? (defaults?.event_lead_minutes ?? 10) : 0];
    draw();
  });
  draw();
  return {
    el: field("Reminders", wrap),
    /** Redraw the labels (after the item's time changes). */
    refresh: draw,
    value(): Offsets {
      if (mode === "default") return null;
      if (mode === "none") return [];
      return chosen;
    },
  };
}

// ---- recent reminders ----

let recent: Reminder[] = [];

/** The open profile's reminders of the last day still to deal with. */
export async function loadRecentReminders(): Promise<Reminder[]> {
  recent = (await attempt(() => api.remindersRecent())) ?? [];
  return recent;
}

export const recentReminders = () => recent;

const SNOOZES: [SnoozeChoice, string][] = [["10m", "10 minutes"], ["1h", "1 hour"], ["3h", "3 hours"], ["tomorrow", "Tomorrow"]];

function when(r: Reminder): string {
  const d = parseLocal(r.at);
  const today = new Date().toDateString() === d.toDateString();
  const t = d.toLocaleTimeString([], { hour: "numeric", minute: "2-digit" });
  return today ? t : `${d.toLocaleDateString([], { weekday: "short" })} ${t}`;
}

/**
 * The list of recent reminders. `changed` runs after each action, so the
 * window can redraw (a finished task, the count in the sidebar).
 */
export async function remindersDialog(changed: () => unknown) {
  await loadRecentReminders();
  const list = h("ul", { class: "reminder-list", "aria-label": "Recent reminders" });
  const empty = h("p", { class: "hint" }, "Nothing to deal with. Reminders from the last day show here until you snooze them, finish them or put them away.");
  const draw = () => {
    empty.hidden = recent.length > 0;
    list.replaceChildren(...recent.map(row));
  };
  const done = async (r: Reminder, action: () => Promise<unknown>, message?: string) => {
    // attempt() gives undefined on failure, so say true on success.
    if (!(await attempt(async () => { await action(); return true; }))) return;
    recent = recent.filter((x) => x.key !== r.key);
    draw();
    if (message) toast(message);
    await changed();
  };
  const row = (r: Reminder) => {
    const snooze = h("select", { "aria-label": `Snooze "${r.title}"`, class: "snooze-select",
      onchange: async (e: Event) => {
        const choice = (e.target as HTMLSelectElement).value as SnoozeChoice;
        if (!choice) return;
        let until = "";
        await done(r, async () => { until = await api.reminderSnooze(r, choice); });
        if (until) toast(`"${r.title}" will remind you again ${when({ ...r, at: until })}.`);
      } },
      h("option", { value: "" }, "Snooze…"),
      ...SNOOZES.map(([v, label]) => h("option", { value: v }, label)));
    return h("li", { class: "reminder-row" },
      h("div", { class: "reminder-text" },
        h("strong", {}, r.title),
        h("small", {}, `${r.body} · reminded ${when(r)}`)),
      h("div", { class: "reminder-actions" },
        r.kind === "task" || r.kind === "habit"
          ? h("button", { type: "button", class: "ghost", onclick: () => done(r, async () => {
              if (r.kind === "task") await api.taskComplete(r.item_id);
              else {
                // Done: the day's goal.
                const hb = (await api.habitsAll()).find((x) => x.id === r.item_id);
                if (hb) await api.habitLog(hb.id, r.item_when, hb.target);
              }
              await api.reminderDismiss(r.key);
            }, `Finished "${r.title}".`) }, "Done")
          : null,
        snooze,
        h("button", { type: "button", class: "icon", "aria-label": `Put away "${r.title}"`, title: "Put away",
          onclick: () => done(r, () => api.reminderDismiss(r.key)) }, icon("close"))));
  };
  draw();
  const clear = h("button", { type: "button", class: "ghost", onclick: async (e: Event) => {
    const button = e.currentTarget;
    for (const r of [...recent]) await attempt(() => api.reminderDismiss(r.key));
    recent = [];
    await changed();
    closeDialogOf(button);
  } }, "Put all away");
  await dialog("Reminders", [list, empty], "Close", recent.length ? clear : undefined, false);
  await changed();
}
