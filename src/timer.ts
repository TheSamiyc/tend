// Time tracking and focus sessions: the running-timer bar shown above every
// view, the Time view (focus, timer and the week's log), and the dialog to
// type in or correct an entry. Times come from the Rust side as UTC instants.
import { api, Task, TimeEntry, TimeEntryInput, TimeKind } from "./api";
import { addDays, attempt, closeDialogOf, dialog, field, formatDuration, h, startOfWeek, toast, ymd, ymdhm } from "./dom";
import { refresh } from "./main";
import { icon } from "./icons";

let running: TimeEntry | null = null;

export const runningTimer = () => running;

/** Read the running timer; refresh() calls this before drawing. */
export async function loadRunning() {
  running = await api.timerRunning();
}

// ---- focus settings: lengths are a matter of habit on each device ----

interface FocusSettings { focus: number; short: number; long: number; rounds: number }
const FOCUS_KEY = "tend.focus";
const FOCUS_DEFAULTS: FocusSettings = { focus: 25, short: 5, long: 15, rounds: 4 };

export function focusSettings(): FocusSettings {
  try {
    const s = { ...FOCUS_DEFAULTS, ...JSON.parse(localStorage.getItem(FOCUS_KEY) ?? "{}") };
    const ok = (n: unknown, lo: number, hi: number) => typeof n === "number" && Number.isInteger(n) && n >= lo && n <= hi;
    return ok(s.focus, 1, 240) && ok(s.short, 1, 240) && ok(s.long, 1, 240) && ok(s.rounds, 1, 12) ? s : FOCUS_DEFAULTS;
  } catch {
    return FOCUS_DEFAULTS;
  }
}

// ---- time arithmetic ----

const since = (e: TimeEntry) => Math.max(0, Math.floor((Date.now() - Date.parse(e.start)) / 1000));
/** Seconds spent: up to now while running. */
export const secondsOf = (e: TimeEntry) => (e.end ? e.seconds : since(e));
/** Seconds left of a focus session or break, or null for a plain timer. */
const left = (e: TimeEntry) => (e.planned ? Math.max(0, e.planned * 60 - since(e)) : null);

/** 75 → "1:15", 3725 → "1:02:05". */
export function clock(seconds: number): string {
  const s = Math.max(0, Math.floor(seconds));
  const p = (n: number) => String(n).padStart(2, "0");
  const hh = Math.floor(s / 3600);
  return hh ? `${hh}:${p(Math.floor(s / 60) % 60)}:${p(s % 60)}` : `${Math.floor(s / 60)}:${p(s % 60)}`;
}

/** Spoken and shown sums: 4500 → "1h 15m"; under a minute "0m". */
const spent = (seconds: number) => formatDuration(Math.floor(seconds / 60));

const timeOfDay = (iso: string) => new Date(iso).toLocaleTimeString([], { hour: "numeric", minute: "2-digit" });

const KIND_LABEL: Record<TimeKind, string> = { track: "Timer", focus: "Focus", break: "Break" };

function what(e: TimeEntry): string {
  return e.task_title ?? (e.note || (e.kind === "break" ? "Break" : "No task"));
}

// ---- starting and stopping ----

/** Focus sessions that ran their full length today. */
async function focusSessionsToday(): Promise<number> {
  const today = new Date();
  const list = await api.timeEntries(ymd(today), ymd(addDays(today, 1)));
  return countFocus(list);
}

const countFocus = (list: TimeEntry[]) =>
  list.filter((e) => e.kind === "focus" && e.end && e.planned && e.seconds >= e.planned * 60 - 1).length;

export async function startTimer(kind: TimeKind, taskId: string | null, note = "") {
  const s = focusSettings();
  // Every `rounds`-th break is a long one.
  const done = kind === "break" ? await focusSessionsToday() : 0;
  const planned = kind === "focus" ? s.focus : kind === "break" ? (done && done % s.rounds === 0 ? s.long : s.short) : null;
  const e = await attempt(() => api.timerStart({ kind, task_id: taskId, note, planned }));
  if (e) await refresh();
}

export async function stopTimer() {
  const e = await attempt(() => api.timerStop());
  if (e) toast(`Stopped: ${what(e)}, ${spent(e.seconds)}.`);
  await refresh();
}

/** The play or stop button on a task row. */
export function taskTimerButton(t: Task): HTMLElement {
  const on = running?.task_id === t.id && running.kind !== "break";
  return h("button", {
    class: `icon subtle${on ? " timing" : ""}`,
    title: on ? "Stop timer" : "Start timer",
    "aria-label": on ? `Stop timer on ${t.title}` : `Start timer on ${t.title}`,
    onclick: () => (on ? stopTimer() : startTimer("track", t.id)),
  }, icon(on ? "stop" : "play"));
}

// ---- the bar above every view, and its clock ----

let focusDoneToday = 0;
let ended: string | null = null;

/** Shown above the view while a timer runs. */
export function timerBar(): HTMLElement | null {
  const e = running;
  if (!e) return null;
  return h("div", { class: `timer-bar ${e.kind}`, role: "region", "aria-label": "Running timer" },
    h("span", { class: "timer-kind" }, KIND_LABEL[e.kind]),
    h("span", { class: "timer-what" }, what(e)),
    h("span", { class: "timer-time", "data-timer": e.id }, clockText(e)),
    h("button", { type: "button", class: "ghost", onclick: stopTimer }, e.kind === "break" ? "Skip break" : "Stop"));
}

/** Counting down for focus and breaks, up for plain timers. */
function clockText(e: TimeEntry): string {
  const l = left(e);
  return l === null ? clock(since(e)) : clock(l);
}

function tick() {
  const e = running;
  if (!e) return;
  for (const el of document.querySelectorAll<HTMLElement>(`[data-timer="${e.id}"]`)) el.textContent = clockText(e);
  // A focus session or break ran out: the Rust side ends it at its planned
  // time; read it again and offer what comes next.
  if (left(e) === 0 && ended !== e.id) {
    ended = e.id;
    phaseEnded(e);
  }
}
setInterval(tick, 1000);

async function phaseEnded(e: TimeEntry) {
  await attempt(refresh);
  if (running) return;
  if (e.kind === "focus") {
    toast("Focus session done. Time for a break.", { label: "Start break", run: () => startTimer("break", e.task_id) });
  } else if (e.kind === "break") {
    toast("Break's over.", { label: "Focus again", run: () => startTimer("focus", e.task_id) });
  }
}

// ---- the Time view ----

let weekOf = startOfWeek(new Date());

export async function renderTime(main: HTMLElement) {
  const from = weekOf;
  const to = addDays(from, 7);
  const today = new Date();
  const todayKey = ymd(today);
  const [entries, todays, tasks] = await Promise.all([
    api.timeEntries(ymd(from), ymd(to)),
    api.timeEntries(todayKey, ymd(addDays(today, 1))),
    api.tasks(null, false),
  ]);
  focusDoneToday = countFocus(todays);

  const header = h("header", { class: "view-header" },
    h("h1", {}, "Time"),
    h("div", { class: "header-actions" },
      h("button", { class: "ghost", onclick: () => focusSettingsDialog() }, "Focus settings…"),
      h("button", { class: "ghost", onclick: () => editEntry(null, tasks) }, "Add time…")));

  main.replaceChildren(header, focusCard(tasks, todays), weekLog(entries, tasks, from, to));
}

function focusCard(tasks: Task[], todays: TimeEntry[]): HTMLElement {
  const s = focusSettings();
  const e = running;
  const worked = todays.filter((x) => x.kind !== "break").reduce((n, x) => n + secondsOf(x), 0);
  const summary = h("p", { class: "hint" },
    `Today: ${spent(worked)} tracked · ${focusDoneToday} focus session${focusDoneToday === 1 ? "" : "s"}`);
  if (e) {
    return h("section", { class: `focus-card ${e.kind}`, "aria-label": "Running timer" },
      h("p", { class: "focus-label" }, `${KIND_LABEL[e.kind]}${e.planned ? ` · ${e.planned} min` : ""}`),
      h("p", { class: "focus-clock", "data-timer": e.id }, clockText(e)),
      h("p", { class: "focus-what" }, what(e)),
      h("div", { class: "row focus-actions" },
        e.kind === "focus"
          ? h("button", { type: "button", class: "ghost", onclick: () => startTimer("break", e.task_id) }, "Break now")
          : null,
        h("button", { type: "button", class: "primary", onclick: stopTimer }, e.kind === "break" ? "Skip break" : "Stop")),
      summary);
  }
  const pick = taskSelect(tasks, null, "focus_task");
  return h("section", { class: "focus-card", "aria-label": "Start a timer" },
    field("Task (optional)", pick),
    h("div", { class: "row focus-actions" },
      h("button", { type: "button", class: "primary", onclick: () => startTimer("focus", pick.value || null) },
        icon("play"), `Focus ${s.focus} min`),
      h("button", { type: "button", class: "ghost", onclick: () => startTimer("track", pick.value || null) }, "Start timer")),
    summary);
}

function taskSelect(tasks: Task[], selected: string | null, name: string): HTMLSelectElement {
  const open = tasks.filter((t) => !t.completed_at || t.id === selected);
  const known = !selected || open.some((t) => t.id === selected);
  return h("select", { name },
    h("option", { value: "" }, "No task"),
    known ? null : h("option", { value: selected!, selected: true }, "(a finished or deleted task)"),
    ...open.map((t) => h("option", { value: t.id, selected: t.id === selected }, t.title)));
}

function weekLog(entries: TimeEntry[], tasks: Task[], from: Date, to: Date): HTMLElement {
  const days = new Map<string, TimeEntry[]>();
  for (const e of entries) {
    const key = ymd(new Date(e.start));
    if (key < ymd(from) || key >= ymd(to)) continue;
    days.set(key, [...(days.get(key) ?? []), e]);
  }
  const counted = (list: TimeEntry[]) => list.filter((e) => e.kind !== "break").reduce((n, e) => n + secondsOf(e), 0);
  const total = counted([...days.values()].flat());
  const range = `${from.toLocaleDateString([], { month: "short", day: "numeric" })} – ${addDays(to, -1).toLocaleDateString([], { month: "short", day: "numeric" })}`;
  const nav = h("div", { class: "week-nav" },
    h("button", { class: "icon", "aria-label": "Previous week", onclick: () => { weekOf = addDays(weekOf, -7); refresh(); } }, icon("left")),
    h("h2", { class: "section-title" }, `${range} · ${spent(total)}`),
    h("button", { class: "icon", "aria-label": "Next week", onclick: () => { weekOf = addDays(weekOf, 7); refresh(); } }, icon("right")),
    ymd(from) !== ymd(startOfWeek(new Date()))
      ? h("button", { class: "ghost", onclick: () => { weekOf = startOfWeek(new Date()); refresh(); } }, "This week")
      : null);
  const sorted = [...days.keys()].sort().reverse();
  return h("section", { class: "time-log", "aria-label": "Time this week" },
    nav,
    sorted.length
      ? h("div", {}, ...sorted.map((key) => {
          const list = days.get(key)!;
          const label = new Date(`${key}T12:00`).toLocaleDateString([], { weekday: "long", month: "short", day: "numeric" });
          return h("div", { class: "time-day" },
            h("h3", { class: "time-day-title" }, h("span", {}, label), h("span", {}, spent(counted(list)))),
            h("ul", { class: "time-list" }, ...list.map((e) => entryRow(e, tasks))));
        }))
      : h("p", { class: "empty" }, "No time tracked this week."));
}

function entryRow(e: TimeEntry, tasks: Task[]): HTMLElement {
  const span = `${timeOfDay(e.start)} – ${e.end ? timeOfDay(e.end) : "now"}`;
  return h("li", { class: `time-entry ${e.kind}` },
    h("button", { class: "time-entry-body", onclick: () => editEntry(e, tasks) },
      h("span", { class: "time-entry-what" }, what(e)),
      h("span", { class: "time-entry-meta" }, [span, e.kind !== "track" ? KIND_LABEL[e.kind] : null, e.task_title && e.note ? e.note : null]
        .filter(Boolean).join(" · "))),
    e.end
      ? h("span", { class: "time-entry-len" }, spent(e.seconds))
      : h("span", { class: "time-entry-len", "data-timer": e.id }, clockText(e)));
}

/** Type in time spent, or change an entry. */
export async function editEntry(e: TimeEntry | null, tasks: Task[]) {
  const now = new Date();
  const startAt = e ? new Date(e.start) : new Date(now.getTime() - 30 * 60_000);
  const endAt = e?.end ? new Date(e.end) : now;
  const start = h("input", { name: "start", type: "datetime-local", required: true, value: ymdhm(startAt) });
  const end = h("input", { name: "end", type: "datetime-local", required: true, value: ymdhm(endAt) });
  const isRunning = !!e && !e.end;
  let removed = false;
  const del = e ? h("button", { type: "button", class: "danger", onclick: (ev: Event) => {
    removed = true;
    closeDialogOf(ev.currentTarget);
  } }, "Delete") : undefined;
  const data = await dialog(e ? "Edit time" : "Add time", [
    field("Task", taskSelect(tasks, e?.task_id ?? null, "task")),
    field("Note", h("input", { name: "note", value: e?.note ?? "", placeholder: "What you did (optional)" })),
    h("div", { class: "row" }, field("Start", start), isRunning ? h("p", { class: "hint" }, "Still running.") : field("End", end)),
    e && e.kind !== "track" ? h("p", { class: "hint" }, `${KIND_LABEL[e.kind]} of ${e.planned} minutes.`) : null,
  ].filter((n): n is HTMLElement => n !== null), e ? "Save" : "Add", del);
  if (removed && e) {
    if (!(await attempt(async () => { await api.timeEntryDelete(e.id); return true; }))) return;
    toast("Deleted the entry.", { label: "Undo", run: () => attempt(() => api.timeEntryRestore(e.id)).then(refresh) });
    return refresh();
  }
  if (!data) return;
  const input: TimeEntryInput = {
    task_id: String(data.get("task") ?? "") || null,
    note: String(data.get("note") ?? ""),
    start: String(data.get("start")),
    end: isRunning ? "" : String(data.get("end")),
  };
  const ok = await attempt(() => (e ? api.timeEntryUpdate(e.id, input) : api.timeEntryAdd(input)));
  if (ok) await refresh();
}

async function focusSettingsDialog() {
  const s = focusSettings();
  const num = (name: string, value: number, max: number) =>
    h("input", { name, type: "number", min: 1, max, step: 1, required: true, value: String(value) });
  const data = await dialog("Focus settings", [
    h("div", { class: "row" },
      field("Focus (minutes)", num("focus", s.focus, 240)),
      field("Short break", num("short", s.short, 240)),
      field("Long break", num("long", s.long, 240))),
    field("Long break after this many sessions", num("rounds", s.rounds, 12)),
    h("p", { class: "hint" }, "Kept on this device. A notification says when each session or break ends."),
  ], "Save");
  if (!data) return;
  const read = (k: string) => Math.round(Number(data.get(k)));
  const next = { focus: read("focus"), short: read("short"), long: read("long"), rounds: read("rounds") };
  localStorage.setItem(FOCUS_KEY, JSON.stringify(next));
  // focusSettings() falls back to the defaults object itself when a value is out of range.
  if (focusSettings() !== FOCUS_DEFAULTS) {
    await refresh();
  } else {
    localStorage.removeItem(FOCUS_KEY);
    toast("Lengths go from 1 to 240 minutes, and 1 to 12 sessions.");
  }
}
