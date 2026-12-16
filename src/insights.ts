// Insights: a dashboard of what got done, counted from history.
//
// Plain counts and sums (tasks done, time, habits kept), never a score. One
// dashboard per profile; which widgets show, their order and the range are
// kept on this device (localStorage), per profile.

import { api, type GoalStatus, type Stats } from "./api";
import { addDays, attempt, dialog, formatDuration, h, parseLocal, startOfDay, ymd } from "./dom";
import { openView, profileId } from "./main";

export type RangeId = "week" | "month" | "quarter" | "year";
const RANGES: { id: RangeId; label: string; before: string }[] = [
  { id: "week", label: "7 days", before: "the 7 days before" },
  { id: "month", label: "30 days", before: "the 30 days before" },
  { id: "quarter", label: "12 weeks", before: "the 12 weeks before" },
  { id: "year", label: "12 months", before: "the 12 months before" },
];

type WidgetId = "summary" | "tasks" | "time" | "habits" | "where" | "tags" | "goals";
const WIDGETS: { id: WidgetId; title: string }[] = [
  { id: "summary", title: "Totals" },
  { id: "tasks", title: "Tasks done" },
  { id: "time", title: "Time" },
  { id: "habits", title: "Habits" },
  { id: "where", title: "Where the time went" },
  { id: "tags", title: "Done by tag" },
  { id: "goals", title: "Goals" },
];

interface Layout {
  range: RangeId;
  widgets: { id: WidgetId; on: boolean }[];
}

const layoutKey = () => `tend.dashboard.${profileId()}`;

export function loadLayout(): Layout {
  let saved: Partial<Layout> = {};
  try {
    saved = JSON.parse(localStorage.getItem(layoutKey()) ?? "{}");
  } catch {
    saved = {};
  }
  const range = RANGES.some((r) => r.id === saved.range) ? saved.range! : "week";
  const known = (saved.widgets ?? []).filter((w) => WIDGETS.some((x) => x.id === w.id));
  // Widgets added in a later version show up at the end, turned on.
  const added = WIDGETS.filter((w) => !known.some((k) => k.id === w.id)).map((w) => ({ id: w.id, on: true }));
  return { range, widgets: [...known.map((w) => ({ id: w.id, on: w.on !== false })), ...added] };
}

function saveLayout(l: Layout) {
  localStorage.setItem(layoutKey(), JSON.stringify(l));
}

/** The range ending today, and the one just before it, as local dates. */
export function rangeDates(id: RangeId, now: Date): { from: Date; to: Date; prevFrom: Date } {
  const to = addDays(startOfDay(now), 1);
  if (id === "year") {
    const from = new Date(now.getFullYear(), now.getMonth() - 11, 1);
    return { from, to, prevFrom: new Date(now.getFullYear(), now.getMonth() - 23, 1) };
  }
  const n = id === "week" ? 7 : id === "month" ? 30 : 84;
  const from = addDays(to, -n);
  return { from, to, prevFrom: addDays(from, -n) };
}

interface Bucket {
  /** On the axis. */
  label: string;
  /** In the tooltip and table. */
  long: string;
  tasks: number;
  tracked: number;
  focus: number;
}

const fmtDay = (d: Date, opts: Intl.DateTimeFormatOptions) => d.toLocaleDateString(undefined, opts);

/** Days grouped for the chart: by day up to a month, by week for 12 weeks, by month for a year. */
export function buckets(stats: Stats, range: RangeId): Bucket[] {
  const out: Bucket[] = [];
  const keyOf = (date: Date, i: number) => range === "year" ? `${date.getFullYear()}-${date.getMonth()}` : range === "quarter" ? String(Math.floor(i / 7)) : String(i);
  let last = "";
  stats.days.forEach((d, i) => {
    const date = parseLocal(d.date);
    const key = keyOf(date, i);
    if (key !== last) {
      last = key;
      out.push(range === "year"
        ? { label: fmtDay(date, { month: "short" }), long: fmtDay(date, { month: "long", year: "numeric" }), tasks: 0, tracked: 0, focus: 0 }
        : range === "quarter"
          ? { label: fmtDay(date, { month: "short", day: "numeric" }), long: `Week of ${fmtDay(date, { month: "short", day: "numeric" })}`, tasks: 0, tracked: 0, focus: 0 }
          : { label: range === "week" ? fmtDay(date, { weekday: "short" }) : fmtDay(date, { month: "short", day: "numeric" }),
            long: fmtDay(date, { weekday: "long", month: "short", day: "numeric" }), tasks: 0, tracked: 0, focus: 0 });
    }
    const b = out[out.length - 1];
    b.tasks += d.tasks_done;
    b.tracked += d.tracked;
    b.focus += d.focus;
  });
  return out;
}

/** A round top for the axis, and the step between its two gridlines. */
export function niceTop(max: number, steps: number[]): number {
  const half = max / 2;
  const step = steps.find((s) => s >= half) ?? steps[steps.length - 1] * Math.ceil(half / steps[steps.length - 1]);
  return Math.max(step * 2, steps[0] * 2);
}

export const COUNT_STEPS = [1, 2, 5, 10, 20, 25, 50, 100, 200, 250, 500, 1000, 2000, 5000];
export const TIME_STEPS = [5, 10, 15, 30, 60, 120, 180, 300, 600, 1200, 1800, 3000, 6000].map((m) => m * 60);

const plural = (n: number, one: string, many = `${one}s`) => `${n.toLocaleString()} ${n === 1 ? one : many}`;
export const dur = (seconds: number) => formatDuration(Math.round(seconds / 60));

let generation = 0;

export async function renderInsights(main: HTMLElement) {
  const run = ++generation;
  const layout = loadLayout();
  const range = RANGES.find((r) => r.id === layout.range)!;
  const { from, to, prevFrom } = rangeDates(layout.range, new Date());
  // Keep the last frame while the new range loads, so nothing jumps.
  main.querySelector(".insights")?.classList.add("loading");
  const loaded = await attempt(() => Promise.all([
    api.stats(ymd(from), ymd(to)),
    api.stats(ymd(prevFrom), ymd(from)),
    layout.widgets.some((w) => w.id === "goals" && w.on) ? api.goalStatuses(false) : Promise.resolve([] as GoalStatus[]),
  ]));
  if (run !== generation || !loaded) return;
  const [stats, prev, goalList] = loaded;

  const choose = (id: RangeId) => {
    saveLayout({ ...loadLayout(), range: id });
    void renderInsights(main);
  };
  const header = h("header", { class: "view-header" },
    h("h1", {}, "Insights"),
    h("div", { class: "header-actions" },
      h("button", { type: "button", class: "ghost", onclick: () => customize(main) }, "Customize…")));
  const ranges = h("div", { class: "segmented range-picker", role: "group", "aria-label": "Range" },
    ...RANGES.map((r) => h("button", {
      type: "button", class: r.id === range.id ? "active" : "", "aria-pressed": String(r.id === range.id),
      onclick: () => choose(r.id),
    }, r.label)));

  const bs = buckets(stats, range.id);
  const unit = range.id === "year" ? "month" : range.id === "quarter" ? "week" : "day";
  const empty = !stats.tasks_done && !stats.tracked && !stats.focus && !stats.habits.length;
  const habitsDue = stats.habits.reduce((n, x) => n + x.due, 0);
  const habitsDone = stats.habits.reduce((n, x) => n + x.done, 0);
  const prevDue = prev.habits.reduce((n, x) => n + x.due, 0);
  const prevDone = prev.habits.reduce((n, x) => n + x.done, 0);

  const build: Record<WidgetId, () => HTMLElement | null> = {
    summary: () => h("section", { class: "tiles", "aria-label": "Totals" },
      tile("Tasks done", stats.tasks_done.toLocaleString(), `${prev.tasks_done.toLocaleString()} in ${range.before}`),
      tile("Time tracked", dur(stats.tracked + stats.focus), `${dur(prev.tracked + prev.focus)} in ${range.before}`),
      tile("Focus sessions", stats.focus_sessions.toLocaleString(), `${prev.focus_sessions.toLocaleString()} in ${range.before}`),
      tile("Habits kept", habitsDue ? `${Math.round((habitsDone / habitsDue) * 100)}%` : "–",
        habitsDue ? `${habitsDone} of ${plural(habitsDue, "due day")}` + (prevDue ? ` · ${Math.round((prevDone / prevDue) * 100)}% before` : "")
          : "No habits were due")),
    tasks: () => card("Tasks done", `Per ${unit}`,
      columns(`Tasks done per ${unit}`, bs, [{ name: "Tasks done", cls: "s1", values: bs.map((b) => b.tasks) }],
        (n) => n.toLocaleString(), COUNT_STEPS)),
    time: () => card("Time", `Per ${unit}, breaks left out`,
      columns(`Time per ${unit}`, bs, [
        { name: "Tracked", cls: "s1", values: bs.map((b) => b.tracked) },
        { name: "Focus", cls: "s2", values: bs.map((b) => b.focus) },
      ], dur, TIME_STEPS)),
    habits: () => card("Habits", "Due days kept",
      stats.habits.length
        ? rows(stats.habits.map((x) => ({ name: x.name, share: x.done / x.due, value: `${x.done} of ${x.due}` })), true)
        : h("p", { class: "hint" }, "No habits were due in this range.")),
    where: () => card("Where the time went", "Tracked and focus time",
      stats.top_tasks.length
        ? rows(stats.top_tasks.map((t) => ({ name: t.task_id ? t.title : "No task", share: t.seconds / stats.top_tasks[0].seconds, value: dur(t.seconds) })), false)
        : h("p", { class: "hint" }, "No time was tracked in this range.")),
    tags: () => card("Done by tag", "Tasks done, by their tags",
      stats.tags.length
        ? rows(stats.tags.slice(0, 10).map((t) => ({ name: `#${t.tag}`, share: t.done / stats.tags[0].done, value: t.done.toLocaleString() })), false)
        : h("p", { class: "hint" }, "No tagged tasks were done in this range.")),
    goals: () => card("Goals", "Progress so far",
      goalList.length
        ? rows(goalList.map((g) => ({
          name: g.goal.title, share: g.progress ?? 0,
          value: g.progress === null ? "No parts yet" : `${Math.round(g.progress * 100)}%`,
          open: () => openView({ kind: "goal", id: g.goal.id }),
        })), true)
        : h("p", { class: "hint" }, "No goals yet.")),
  };

  const shown = layout.widgets.filter((w) => w.on).map((w) => build[w.id]()).filter((x): x is HTMLElement => !!x);
  main.replaceChildren(header, h("div", { class: "insights" },
    ranges,
    empty ? h("p", { class: "hint insights-empty" },
      "Nothing to count in this range yet. As you finish tasks, track time and check off habits, they show up here.") : null,
    shown.length ? h("div", { class: "insights-grid" }, ...shown) : h("p", { class: "hint" }, "Every widget is hidden. Use Customize to show some.")));
}

function tile(label: string, value: string, sub: string): HTMLElement {
  return h("div", { class: "tile" },
    h("p", { class: "tile-label" }, label),
    h("p", { class: "tile-value" }, value),
    h("p", { class: "tile-sub" }, sub));
}

function card(title: string, sub: string, body: Node): HTMLElement {
  return h("section", { class: "chart-card", "aria-label": title },
    h("h2", {}, title), h("p", { class: "hint chart-sub" }, sub), body);
}

/** Labelled bars: shares (with a track, like a meter) or amounts scaled to the largest. */
export function rows(items: { name: string; share: number; value: string; open?: () => void }[], meter: boolean): HTMLElement {
  return h("ul", { class: `bar-rows${meter ? " meter" : ""}` }, ...items.map((it) =>
    h("li", {},
      it.open ? h("button", { type: "button", class: "link bar-name", onclick: it.open }, it.name) : h("span", { class: "bar-name" }, it.name),
      h("span", { class: "bar-track", "aria-hidden": "true" },
        h("span", { class: "bar-fill", style: `width: ${Math.max(0, Math.min(1, it.share)) * 100}%` })),
      h("span", { class: "bar-value" }, it.value))));
}

interface Series { name: string; cls: string; values: number[] }

/** Columns, stacked when there's more than one series, with a tooltip, arrow keys and a table view. */
export function columns(title: string, bs: Bucket[], series: Series[], fmt: (n: number) => string, steps: number[]): HTMLElement {
  const totals = bs.map((_, i) => series.reduce((n, s) => n + s.values[i], 0));
  const top = niceTop(Math.max(0, ...totals), steps);
  const readout = (i: number) => [bs[i].long, ...series.map((s) => `${s.name}: ${fmt(s.values[i])}`)];

  const tip = h("div", { class: "chart-tip", role: "status", hidden: true });
  const cols = bs.map((_, i) => h("div", { class: "col", "data-i": i },
    h("div", { class: "stack", style: `height: ${(totals[i] / top) * 100}%` },
      ...series.map((s) => s.values[i] > 0
        ? h("span", { class: `seg ${s.cls}`, style: `flex-grow: ${s.values[i]}` }) : null))));
  // Label at most about 8 columns, evenly, always the first and last.
  const every = Math.max(1, Math.ceil(bs.length / 8));
  const labels = bs.map((b, i) => h("span", { class: "x-label" }, i % every === 0 ? b.label : ""));

  let at = -1;
  const show = (i: number) => {
    cols[at]?.classList.remove("hover");
    at = Math.max(0, Math.min(bs.length - 1, i));
    cols[at].classList.add("hover");
    const [head, ...lines] = readout(at);
    tip.replaceChildren(h("strong", {}, head), ...lines.map((l) => h("span", {}, l)));
    tip.hidden = false;
    const x = ((at + 0.5) / bs.length) * 100;
    tip.style.left = `${x}%`;
    tip.classList.toggle("flip", x > 60);
  };
  const hide = () => {
    cols[at]?.classList.remove("hover");
    tip.hidden = true;
  };
  const plot = h("div", {
    class: "plot", tabindex: 0, role: "img",
    "aria-label": `${title}. Total ${fmt(totals.reduce((a, b) => a + b, 0))}. Arrow keys read each ${bs.length > 1 ? "column" : "value"}; the table below lists them all.`,
    onpointermove: (e: Event) => {
      const pe = e as PointerEvent;
      const r = (pe.currentTarget as HTMLElement).getBoundingClientRect();
      show(Math.floor(((pe.clientX - r.left) / r.width) * bs.length));
    },
    onpointerleave: hide,
    onfocus: () => show(at < 0 ? bs.length - 1 : at),
    onblur: hide,
    onkeydown: (e: Event) => {
      const k = (e as KeyboardEvent).key;
      const next = k === "ArrowLeft" ? at - 1 : k === "ArrowRight" ? at + 1 : k === "Home" ? 0 : k === "End" ? bs.length - 1 : null;
      if (next === null) return;
      e.preventDefault();
      show(next);
    },
  },
  h("div", { class: "grid", "aria-hidden": "true" },
    ...[top, top / 2].map((t) => h("span", { class: "gridline", style: `bottom: ${(t / top) * 100}%` }, h("span", {}, fmt(t))))),
  h("div", { class: "cols", "aria-hidden": "true" }, ...cols),
  tip);

  const legend = series.length > 1
    ? h("ul", { class: "legend" }, ...series.map((s) => h("li", {}, h("span", { class: `key ${s.cls}` }), s.name)))
    : null;
  const table = h("details", { class: "table-view" },
    h("summary", {}, "Show as table"),
    h("table", {},
      h("thead", {}, h("tr", {}, h("th", { scope: "col" }, ""), ...series.map((s) => h("th", { scope: "col" }, s.name)))),
      h("tbody", {}, ...bs.map((b, i) => h("tr", {},
        h("th", { scope: "row" }, b.long), ...series.map((s) => h("td", {}, fmt(s.values[i]))))))));
  return h("div", { class: "chart" }, legend, plot, h("div", { class: "x-axis", "aria-hidden": "true" }, ...labels), table);
}

async function customize(main: HTMLElement) {
  const layout = loadLayout();
  const list = h("ul", { class: "widget-order" });
  const move = (li: HTMLElement, by: number) => {
    const sib = by < 0 ? li.previousElementSibling : li.nextElementSibling;
    if (!sib) return;
    if (by < 0) sib.before(li);
    else sib.after(li);
    (li.querySelector(by < 0 ? ".up" : ".down") as HTMLElement | null)?.focus();
  };
  for (const w of layout.widgets) {
    const title = WIDGETS.find((x) => x.id === w.id)!.title;
    const li: HTMLElement = h("li", { "data-id": w.id },
      h("label", { class: "check" }, h("input", { type: "checkbox", name: w.id, checked: w.on }), h("span", {}, title)),
      h("button", { type: "button", class: "ghost icon up", "aria-label": `Move ${title} up`, onclick: () => move(li, -1) }, "↑"),
      h("button", { type: "button", class: "ghost icon down", "aria-label": `Move ${title} down`, onclick: () => move(li, 1) }, "↓"));
    list.append(li);
  }
  const data = await dialog("Customize Insights", [
    h("p", { class: "hint" }, "Choose what shows here and in what order. This is kept on this device, for this profile."),
    list,
  ]);
  if (!data) return;
  const widgets = [...list.querySelectorAll("li")].map((li) => {
    const id = (li as HTMLElement).dataset.id as WidgetId;
    return { id, on: data.get(id) !== null };
  });
  saveLayout({ ...loadLayout(), widgets });
  await renderInsights(main);
}
