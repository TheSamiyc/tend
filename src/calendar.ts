import { api, Occurrence, Task } from "./api";
import {
  addDays, attempt, chooseDialog, closeDialogOf, dialog, field, h, parseLocal, repeatSelect, startOfDay, startOfWeek,
  isPhone, toast, ymd, ymdhm,
} from "./dom";
import { save } from "@tauri-apps/plugin-dialog";
import { refresh } from "./main";
import { icon } from "./icons";
import { editTask } from "./tasks";

type Mode = "month" | "week" | "day";
let mode: Mode = "month";
let cursor = startOfDay(new Date());

const HOUR_PX = 48;

function range(): [Date, Date] {
  if (mode === "day") return [cursor, addDays(cursor, 1)];
  if (mode === "week") {
    const s = startOfWeek(cursor);
    return [s, addDays(s, 7)];
  }
  const first = new Date(cursor.getFullYear(), cursor.getMonth(), 1);
  const s = startOfWeek(first);
  return [s, addDays(s, 42)];
}

function title(): string {
  if (mode === "month") return cursor.toLocaleDateString(undefined, { month: "long", year: "numeric" });
  if (mode === "day") return cursor.toLocaleDateString(undefined, { weekday: "long", month: "long", day: "numeric" });
  const [s, e] = range();
  const end = addDays(e, -1);
  const fmt = (d: Date) => d.toLocaleDateString(undefined, { month: "short", day: "numeric" });
  return `${fmt(s)} – ${fmt(end)}, ${end.getFullYear()}`;
}

function step(dir: number) {
  if (mode === "month") cursor = new Date(cursor.getFullYear(), cursor.getMonth() + dir, 1);
  else cursor = addDays(cursor, dir * (mode === "week" ? 7 : 1));
  refresh();
}

/** Does an occurrence touch the given day? All-day ends are exclusive. */
function onDay(o: Occurrence, day: Date): boolean {
  const s = parseLocal(o.start);
  const e = parseLocal(o.end);
  const next = addDays(day, 1);
  return s < next && (e > day || (e.getTime() === s.getTime() && s >= day));
}

const timeLabel = (s: string) =>
  parseLocal(s).toLocaleTimeString(undefined, { hour: "numeric", minute: "2-digit" });

/** The device's own time zone, e.g. America/Bogota. */
const HERE = Intl.DateTimeFormat().resolvedOptions().timeZone;

/** Every time zone the system knows, for the time zone field. */
function zoneList(): HTMLDataListElement {
  const zones: string[] = (Intl as unknown as { supportedValuesOf?: (k: string) => string[] }).supportedValuesOf?.("timeZone") ?? [];
  return h("datalist", { id: "tz-list" }, ...zones.map((z) => h("option", { value: z })));
}

function isZone(z: string): boolean {
  try {
    new Intl.DateTimeFormat(undefined, { timeZone: z });
    return true;
  } catch {
    return false;
  }
}

const ms = (s: string) => parseLocal(s).getTime();
const shift = (s: string, by: number, allDay: boolean) => {
  const d = new Date(ms(s) + by);
  return allDay ? ymd(d) : ymdhm(d);
};

/**
 * Add an event, or change the one behind an occurrence. For a repeating
 * event, the times shown are this occurrence's, and saving or deleting asks
 * whether it is for this occurrence only or the whole series.
 */
export async function editEvent(occ: Occurrence | null, day?: Date, hour?: number) {
  const ev = occ?.event ?? null;
  const own = !!ev?.series_id; // one occurrence, already changed on its own
  const inSeries = !!(ev?.rrule && occ?.recurrence_id); // an occurrence of a series
  // Times in the event's own zone: the occurrence's original start for a series.
  const seriesLen = ev && ev.end ? ms(ev.end) - ms(ev.start) : null;
  const evStart = inSeries ? occ!.recurrence_id! : ev?.start;
  const evEnd = inSeries ? (seriesLen === null ? null : shift(evStart!, seriesLen, ev!.all_day)) : ev?.end;

  const allDay = ev?.all_day ?? hour === undefined;
  const base = day ?? cursor;
  const startDt = evStart ? parseLocal(evStart) : new Date(base.getFullYear(), base.getMonth(), base.getDate(), hour ?? 9);
  let endDt = evEnd ? parseLocal(evEnd) : new Date(startDt.getTime() + (allDay ? 86400000 : 3600000));
  if (allDay) endDt = addDays(endDt, -1); // show the inclusive last day
  const hm = (d: Date) => `${String(d.getHours()).padStart(2, "0")}:${String(d.getMinutes()).padStart(2, "0")}`;

  const allDayBox = h("input", { type: "checkbox", name: "all_day", checked: allDay });
  const startTime = h("input", { name: "start_time", type: "time", value: hm(startDt), "aria-label": "Start time" });
  const endTime = h("input", { name: "end_time", type: "time", value: hm(endDt), "aria-label": "End time" });
  const tz = h("input", {
    name: "tz", list: "tz-list", value: ev?.tz ?? "", placeholder: `Device time (${HERE})`, autocomplete: "off",
  });
  const tzField = field("Time zone", tz);
  const syncTimes = () => {
    startTime.disabled = endTime.disabled = allDayBox.checked;
    tzField.hidden = allDayBox.checked;
  };
  allDayBox.addEventListener("change", syncTimes);
  syncTimes();

  let removed = false;
  const del = ev
    ? h("button", { type: "button", class: "danger", onclick: (e: Event) => {
        removed = true;
        closeDialogOf(e.currentTarget);
      } }, "Delete")
    : undefined;

  const where = ev?.tz && ev.tz !== HERE && occ && !ev.all_day
    ? h("p", { class: "hint" }, `In your time: ${timeLabel(occ.start)} – ${timeLabel(occ.end)}`)
    : null;
  const data = await dialog(ev ? "Edit event" : "New event", [
    field("Title", h("input", { name: "title", required: true, value: ev?.title ?? "" })),
    h("label", { class: "check" }, allDayBox, h("span", {}, "All day")),
    h("div", { class: "row" },
      field("Starts", h("input", { name: "start_date", type: "date", required: true, value: ymd(startDt) })), field("", startTime)),
    h("div", { class: "row" },
      field("Ends", h("input", { name: "end_date", type: "date", required: true, value: ymd(endDt) })), field("", endTime)),
    tzField, zoneList(), where,
    own ? h("p", { class: "hint" }, "This occurrence was changed on its own, so it doesn't repeat.")
      : field("Repeat", repeatSelect("rrule", ev?.rrule ?? null)),
    field("Location", h("input", { name: "location", value: ev?.location ?? "" })),
    field("Notes", h("textarea", { name: "notes", rows: 3 }, ev?.notes ?? "")),
  ].filter((n): n is HTMLElement => n !== null), ev ? "Save" : "Add", del);

  if (removed && ev) return deleteEvent(occ!, inSeries);
  if (!data) return;
  const isAllDay = data.get("all_day") === "on";
  const sd = String(data.get("start_date"));
  const ed = String(data.get("end_date"));
  const zone = isAllDay ? "" : String(data.get("tz") ?? "").trim();
  if (zone && !isZone(zone)) {
    toast(`"${zone}" isn't a time zone tend knows. Pick one from the list, or leave it empty.`);
    return;
  }
  const input = {
    title: String(data.get("title")),
    notes: String(data.get("notes") ?? ""),
    location: String(data.get("location") ?? ""),
    all_day: isAllDay,
    start: isAllDay ? sd : `${sd}T${startTime.value || "09:00"}`,
    end: isAllDay ? ymd(addDays(parseLocal(ed), 1)) : `${ed}T${endTime.value || "10:00"}`,
    rrule: own ? null : String(data.get("rrule") ?? "") || null,
    tz: zone || null,
  };
  let save: () => Promise<unknown>;
  if (!ev) {
    save = () => api.eventCreate(input);
  } else if (inSeries) {
    const which = await chooseDialog("Change which events?", [
      { value: "one", label: "Only this event" },
      { value: "all", label: "Every event in the series", hint: "Moves them by as much as this one moved." },
    ], "Save");
    if (!which) return;
    if (which === "one") {
      save = () => api.eventEditOccurrence(ev.id, occ!.recurrence_id!, { ...input, rrule: null });
    } else {
      // Shift the series' own start by as much as this occurrence moved,
      // so earlier occurrences stay where they are.
      const moved = ms(input.start) - ms(evStart!);
      const len = ms(input.end) - ms(input.start);
      const start = shift(ev.start, moved, isAllDay);
      save = () => api.eventUpdate(ev.id, { ...input, start, end: shift(start, len, isAllDay) });
    }
  } else {
    save = () => api.eventUpdate(ev.id, input);
  }
  if ((await attempt(save)) !== undefined) await refresh();
}

async function deleteEvent(occ: Occurrence, inSeries: boolean) {
  const ev = occ.event;
  if (inSeries) {
    const which = await chooseDialog(`Delete "${ev.title}"?`, [
      { value: "one", label: "Only this event" },
      { value: "all", label: "Every event in the series" },
    ], "Delete");
    if (!which) return;
    if (which === "one") {
      const c = await attempt(() => api.eventCancelOccurrence(ev.id, occ.recurrence_id!));
      if (!c) return;
      toast(`Deleted "${ev.title}" on ${parseLocal(occ.start).toLocaleDateString()}.`,
        { label: "Undo", run: () => attempt(() => api.eventUndoCancelOccurrence(c)).then(refresh) });
      return refresh();
    }
  }
  if ((await attempt(() => api.eventDelete(ev.id))) === undefined) return;
  toast(`Deleted "${ev.title}".`, { label: "Undo", run: () => attempt(() => api.eventRestore(ev.id)).then(refresh) });
  return refresh();
}

function chip(o: Occurrence): HTMLElement {
  return h("button", {
    class: `cal-item${o.event.all_day ? " all-day" : ""}`,
    title: o.event.tz && !o.event.all_day ? `${o.event.title} (${o.event.tz})` : o.event.title,
    onclick: (e: Event) => { e.stopPropagation(); editEvent(o); },
  }, o.event.all_day ? "" : h("time", {}, timeLabel(o.start)), o.event.title);
}

function taskChip(t: Task, at?: string): HTMLElement {
  return h("button", {
    class: "cal-item task-item",
    title: t.title,
    onclick: (e: Event) => { e.stopPropagation(); editTask(t); },
  }, "☐ ", at ? h("time", {}, timeLabel(at)) : "", t.title);
}

/** Where a task goes on `day`: at its start time (a time set aside for it,
 *  as long as its estimate), else on its due date (at the due time, if any). */
function taskSlot(t: Task, day: Date): { start: string; end: string } | "all-day" | null {
  const key = ymd(day);
  const block = (start: string, minutes: number) =>
    ({ start, end: ymdhm(new Date(parseLocal(start).getTime() + minutes * 60000)) });
  if (t.start?.includes("T") && t.start.slice(0, 10) === key) return block(t.start, t.estimate_minutes ?? 30);
  if (t.due?.slice(0, 10) !== key) return null;
  return t.due.includes("T") ? block(t.due, 30) : "all-day";
}

function monthView(occ: Occurrence[], tasks: Task[]): HTMLElement {
  const [start] = range();
  const today = ymd(new Date());
  const days = Array.from({ length: 42 }, (_, i) => addDays(start, i));
  const MAX = 3;
  return h("div", { class: "month" },
    ...["Mon", "Tue", "Wed", "Thu", "Fri", "Sat", "Sun"].map((d) => h("div", { class: "dow" }, d)),
    ...days.map((day) => {
      const key = ymd(day);
      const items = [
        ...occ.filter((o) => onDay(o, day)).map(chip),
        ...tasks.flatMap((t) => {
          const slot = taskSlot(t, day);
          return slot === null ? [] : [taskChip(t, slot === "all-day" ? undefined : slot.start)];
        }),
      ];
      return h("div", {
        class: `cell${day.getMonth() !== cursor.getMonth() ? " other" : ""}${key === today ? " today" : ""}`,
        onclick: () => editEvent(null, day),
      },
        h("button", { class: "daynum", onclick: (e: Event) => { e.stopPropagation(); cursor = day; mode = "day"; refresh(); } }, String(day.getDate())),
        ...items.slice(0, MAX),
        items.length > MAX
          ? h("button", { class: "more", onclick: (e: Event) => { e.stopPropagation(); cursor = day; mode = "day"; refresh(); } }, `+${items.length - MAX} more`)
          : null,
      );
    }),
  );
}

/** Place timed events (and tasks) side by side when they overlap. */
function layout<T extends { start: string; end: string }>(items: T[], day: Date) {
  const placed: { o: T; top: number; height: number; lane: number; lanes: number }[] = [];
  const sorted = [...items].sort((a, b) => a.start.localeCompare(b.start));
  let group: typeof placed = [];
  let groupEnd = -1;
  const flush = () => {
    const lanes = Math.max(1, ...group.map((g) => g.lane + 1));
    group.forEach((g) => (g.lanes = lanes));
    group = [];
  };
  for (const o of sorted) {
    const s = Math.max(0, (parseLocal(o.start).getTime() - day.getTime()) / 60000);
    const e = Math.min(1440, (parseLocal(o.end).getTime() - day.getTime()) / 60000);
    if (s >= groupEnd) { flush(); groupEnd = -1; }
    const used = new Set(group.filter((g) => g.top + g.height > (s / 60) * HOUR_PX).map((g) => g.lane));
    let lane = 0;
    while (used.has(lane)) lane++;
    const p = { o, top: (s / 60) * HOUR_PX, height: Math.max(20, ((e - s) / 60) * HOUR_PX), lane, lanes: 1 };
    placed.push(p);
    group.push(p);
    groupEnd = Math.max(groupEnd, e);
  }
  flush();
  return placed;
}

function timeGrid(occ: Occurrence[], tasks: Task[], days: Date[]): HTMLElement {
  const today = ymd(new Date());
  const head = h("div", { class: "grid-head", style: `--days:${days.length}` },
    h("div", {}),
    ...days.map((d) => h("button", {
      class: `grid-day${ymd(d) === today ? " today" : ""}`,
      onclick: () => { cursor = d; mode = "day"; refresh(); },
    }, d.toLocaleDateString(undefined, { weekday: "short", day: "numeric" }))),
  );
  const allDay = h("div", { class: "grid-allday", style: `--days:${days.length}` },
    h("div", { class: "gutter-label" }, "all day"),
    ...days.map((d) => h("div", { class: "allday-cell", onclick: () => editEvent(null, d) },
      ...occ.filter((o) => o.event.all_day && onDay(o, d)).map(chip),
      ...tasks.filter((t) => taskSlot(t, d) === "all-day").map((t) => taskChip(t)),
    )),
  );
  const hours = Array.from({ length: 24 }, (_, i) => i);
  const body = h("div", { class: "grid-body", style: `--days:${days.length}; --hour:${HOUR_PX}px` },
    h("div", { class: "gutter" }, ...hours.map((hr) =>
      h("div", { class: "hour-label" }, hr === 0 ? "" : new Date(2000, 0, 1, hr).toLocaleTimeString(undefined, { hour: "numeric" })))),
    ...days.map((d) => {
      const col = h("div", { class: "day-col", onclick: (e: Event) => {
        const y = (e as MouseEvent).offsetY;
        editEvent(null, d, Math.floor(y / HOUR_PX));
      } });
      const timed = [
        ...occ.filter((o) => !o.event.all_day && onDay(o, d)).map((o) => ({ start: o.start, end: o.end, el: () => chip(o) })),
        ...tasks.flatMap((t) => {
          const slot = taskSlot(t, d);
          return slot && slot !== "all-day" ? [{ ...slot, el: () => taskChip(t, slot.start) }] : [];
        }),
      ];
      for (const p of layout(timed, d)) {
        const el = p.o.el();
        el.classList.add("timed");
        el.style.top = `${p.top}px`;
        el.style.height = `${p.height}px`;
        el.style.left = `calc(${(p.lane / p.lanes) * 100}% + 2px)`;
        el.style.width = `calc(${100 / p.lanes}% - 4px)`;
        col.append(el);
      }
      if (ymd(d) === today) {
        const now = new Date();
        col.append(h("div", { class: "now-line", style: `top:${((now.getHours() * 60 + now.getMinutes()) / 60) * HOUR_PX}px` }));
      }
      return col;
    }),
  );
  const scroller = h("div", { class: "grid-scroll", tabindex: 0, role: "region", "aria-label": "Hours" }, body);
  // Start scrolled to 7 AM.
  requestAnimationFrame(() => (scroller.scrollTop = 7 * HOUR_PX));
  return h("div", { class: "time-grid" }, head, allDay, scroller);
}

const EXPORT_NAME = "tend-calendar.ics";

async function exportIcs() {
  let path: string | null = null;
  if (!isPhone) {
    path = await save({ defaultPath: EXPORT_NAME, filters: [{ name: "Calendar", extensions: ["ics"] }] });
    if (!path) return;
  }
  const saved = await attempt(() => api.exportIcs(path, EXPORT_NAME));
  if (saved) toast("Events exported.");
}

async function icsFile() {
  const choice = await chooseDialog("Calendar file (.ics)", [
    { value: "import", label: "Import a file", hint: "Add events from Google, Outlook or Apple Calendar." },
    { value: "export", label: "Export all events", hint: "Save them in a file other calendar apps can open." },
  ], "Continue");
  if (choice === "import") await importIcs();
  if (choice === "export") await exportIcs();
}

async function importIcs() {
  const input = h("input", { type: "file", accept: ".ics,text/calendar" });
  input.addEventListener("change", async () => {
    const file = input.files?.[0];
    if (!file) return;
    const r = await attempt(async () => api.importIcs(await file.text()));
    if (r) {
      toast(`Imported ${r.added} new, updated ${r.updated}${r.skipped ? `, skipped ${r.skipped}` : ""}.`);
      await refresh();
    }
  });
  input.click();
}

export async function renderCalendar(main: HTMLElement) {
  const [from, to] = range();
  const [occ, tasks] = await Promise.all([
    api.eventsBetween(ymd(from), ymd(to)),
    api.tasksOnCalendar(ymd(from), ymd(to)),
  ]);
  const modeBtn = (m: Mode, label: string) =>
    h("button", { class: mode === m ? "active" : "", onclick: () => { mode = m; refresh(); } }, label);

  const header = h("header", { class: "view-header cal-header" },
    h("h1", {}, title()),
    h("div", { class: "header-actions" },
      h("button", { class: "ghost square", "aria-label": "Previous", onclick: () => step(-1) }, icon("left")),
      h("button", { class: "ghost", onclick: () => { cursor = startOfDay(new Date()); refresh(); } }, "Today"),
      h("button", { class: "ghost square", "aria-label": "Next", onclick: () => step(1) }, icon("right")),
      h("div", { class: "segmented" }, modeBtn("day", "Day"), modeBtn("week", "Week"), modeBtn("month", "Month")),
      h("button", { class: "ghost", onclick: icsFile }, "Import / export"),
      h("button", { class: "primary", onclick: () => editEvent(null, cursor, 9) }, "New event"),
    ),
  );
  const days = mode === "day" ? [cursor] : Array.from({ length: 7 }, (_, i) => addDays(range()[0], i));
  main.replaceChildren(header, mode === "month" ? monthView(occ, tasks) : timeGrid(occ, tasks, days));
}
