// The Dashboard: tend's home page, a grid of small widgets chosen per profile.
//
// A widget type says how to load its data and how to draw it (see
// `WidgetType`); the Dashboard keeps the layout (which widgets, their order,
// size and settings) in the profile's layout file, per device type. Each
// widget loads on its own, so one slow or failing widget never holds up or
// breaks the others, and a widget is only redrawn when its data changed.

import { api, type GoalStatus, type HabitStatus, type Note, type Occurrence, type Task, type TimeEntry } from "./api";
import {
  addDays, announce, attempt, chooseDialog, closeDialogOf, dialog, field, friendlyDue, h, isOverdue, parseLocal,
  play, startOfDay, startOfWeek, toast, uid, ymd,
} from "./dom";
import { addonRunning, addonWidgetFrame, addonWidgets, onAddonWidgets } from "./addons";
import { editEvent, showCalendarDay } from "./calendar";
import { editGoal } from "./goals";
import { icon } from "./icons";
import { COUNT_STEPS, TIME_STEPS, buckets, columns, dur, rangeDates, rows, type RangeId } from "./insights";
import { openView, refresh } from "./main";
import {
  MAX_WIDGETS, changeLayout, checkItems, deviceLayout, onLayoutReplaced,
  type Surface, type WidgetConfig, type WidgetItem, type WidgetSize,
} from "./layout";
import { isEditing, remember } from "./editmode";
import type { ElementKind } from "./theme-file";
import { renderMarkdown, toggleLine } from "./markdown";
import { newNote } from "./notes";
import { editTask, parseQuickAdd } from "./tasks";
import { clock, runningTimer, secondsOf, startTimer, stopTimer } from "./timer";

// ---- widget types ----

export type { WidgetConfig, WidgetItem, WidgetSize } from "./layout";
/** Small: one column. Medium: two. Wide: the whole row. On a phone all are the whole row. */
export const SIZE_LABELS: Record<WidgetSize, string> = { s: "Small", m: "Medium", l: "Wide" };
const SIZES: WidgetSize[] = ["s", "m", "l"];

export interface WidgetContext {
  /** This widget's id on its page. */
  id: string;
  config: WidgetConfig;
  size: WidgetSize;
  /** Load and draw this widget again (after a change only it shows). */
  reload: () => void;
  /** Change this widget's settings and save them. */
  configure: (config: WidgetConfig) => void;
}

export interface WidgetType<D = unknown> {
  /** Stable, saved in layouts: "today". Addon widgets are "addon:<id>:<name>". */
  type: string;
  title: string;
  /** One line, in the picker. */
  description: string;
  size: WidgetSize;
  sizes?: WidgetSize[];
  /** Settings a new widget starts with. */
  defaults?: WidgetConfig;
  /** Fields for its settings, in the widget's options. */
  settings?: (config: WidgetConfig) => Promise<{ nodes: Node[]; read: (data: FormData) => WidgetConfig }>;
  /** Fetch what it shows. Rejecting shows the widget's error state with Retry. */
  load: (config: WidgetConfig, id: string) => Promise<D>;
  /** Draw it. Handle "nothing here" yourself, with a line that says what to do. */
  view: (data: D, ctx: WidgetContext) => Node;
  /** The heading, when it depends on the settings. */
  heading?: (config: WidgetConfig) => string;
  /** Pages it can go on; both when left out. */
  surfaces?: Surface[];
}

const types = new Map<string, WidgetType<unknown>>();

// Addons' widgets come and go with their addon. Each is drawn in its own sandboxed frame.
onAddonWidgets(() => {
  for (const t of [...types.keys()]) if (t.startsWith("addon:")) types.delete(t);
  for (const w of addonWidgets()) {
    registerWidget<null>({
      type: w.type, title: w.title, description: w.description, size: w.size,
      load: async () => null,
      view: () => addonWidgetFrame(w.type, w.title),
    });
  }
  cache.clear();
});

/** Add a widget type (built-in ones below; later, addons). */
export function registerWidget<D>(def: WidgetType<D>) {
  types.set(def.type, def as WidgetType<unknown>);
}

export function widgetTypes(surface: Surface = "dashboard"): WidgetType<unknown>[] {
  return [...types.values()].filter((t) => !t.surfaces || t.surfaces.includes(surface));
}

// ---- layouts of the Dashboard and Today ----

export const DEFAULT_DASHBOARD: Omit<WidgetItem, "id">[] = [
  { type: "quick-add", size: "l", config: {} },
  { type: "today", size: "m", config: {} },
  { type: "upcoming", size: "s", config: {} },
  { type: "habits", size: "s", config: {} },
  { type: "timer", size: "s", config: {} },
  { type: "month", size: "s", config: {} },
];

/** Today's own parts, drawn by the Today view itself. */
export const TODAY_PARTS: Record<string, { title: string; description: string; kind: ElementKind }> = {
  "today:quick-add": { title: "Add a task", description: "The box to type a new task.", kind: "widgets" },
  "today:tasks": { title: "Tasks due today", description: "Overdue, due today and started tasks.", kind: "tasks" },
};

const DEFAULTS: Record<Surface, () => WidgetItem[]> = {
  dashboard: () => DEFAULT_DASHBOARD.map((w) => ({ ...w, id: w.type, config: { ...w.config } })),
  today: () => Object.keys(TODAY_PARTS).map((type) => ({ id: type.replace(":", "-"), type, size: "l", config: {} })),
};

const PAGE: Record<Surface, string> = { dashboard: "the Dashboard", today: "Today" };

/** The open profile's blocks for the Dashboard or Today, on this kind of device. */
export function surfaceItems(s: Surface): WidgetItem[] {
  return checkItems(deviceLayout()[s]) ?? DEFAULTS[s]();
}

/** The Dashboard's widgets. */
export async function dashboard(): Promise<WidgetItem[]> {
  return surfaceItems("dashboard");
}

/** Change a page's blocks, save, and draw again. Edit mode's Undo can put it back. */
async function change(s: Surface, fn: (items: WidgetItem[]) => WidgetItem[]) {
  remember();
  await changeLayout((d) => ({ ...d, [s]: fn(surfaceItems(s)) }));
  await refresh();
}

const titleOfType = (type: string) => TODAY_PARTS[type]?.title ?? types.get(type)?.title ?? "Widget";

export async function addWidget(type: string, s: Surface = "dashboard") {
  const def = types.get(type);
  if (!def && !TODAY_PARTS[type]) return;
  const items = surfaceItems(s);
  if (items.length >= MAX_WIDGETS) {
    toast(`A page holds up to ${MAX_WIDGETS} widgets.`);
    return;
  }
  const base = type.replace(/[^a-z0-9-]/gi, "-").slice(0, 40);
  let id = base;
  while (items.some((w) => w.id === id)) id = `${base}-${Math.random().toString(36).slice(2, 7)}`;
  focusAfter = id;
  await change(s, (list) => [...list, { id, type, size: s === "today" ? "l" : def?.size ?? "s", config: { ...def?.defaults } }]);
  announce(`Added ${titleOfType(type)} to ${PAGE[s]}.`);
}

export async function resetSurface(s: Surface) {
  const before = surfaceItems(s);
  await change(s, () => DEFAULTS[s]());
  toast(`${s === "dashboard" ? "The Dashboard" : "Today"} is back to how it started.`, { label: "Undo", run: () => change(s, () => before) });
}

export const resetDashboard = () => resetSurface("dashboard");

/** Pick a widget to add. */
export async function addWidgetDialog(s: Surface = "dashboard") {
  const here = surfaceItems(s);
  const parts = s === "today"
    ? Object.entries(TODAY_PARTS).filter(([type]) => !here.some((w) => w.type === type)).map(([type, p]) => ({ value: type, label: p.title, hint: p.description }))
    : [];
  const list = [...parts, ...widgetTypes(s).map((t) => ({ value: t.type, label: t.title, hint: t.description }))];
  const chosen = await chooseDialog(s === "today" ? "Add to Today" : "Add a widget", list, "Add");
  if (chosen) await addWidget(chosen, s);
}

async function moveBlock(s: Surface, id: string, to: number) {
  await change(s, (list) => {
    const w = list.find((x) => x.id === id);
    if (!w) return list;
    const rest = list.filter((x) => x.id !== id);
    rest.splice(Math.max(0, Math.min(rest.length, to)), 0, w);
    return rest;
  });
}

async function resizeBlock(s: Surface, id: string, size: WidgetSize) {
  const def = types.get(surfaceItems(s).find((x) => x.id === id)?.type ?? "");
  const allowed = def?.sizes ?? SIZES;
  if (!allowed.includes(size)) return;
  await change(s, (list) => list.map((x) => x.id === id ? { ...x, size } : x));
  announce(`${titleOfType(def?.type ?? "")}: ${SIZE_LABELS[size]}.`);
}

async function removeBlock(s: Surface, id: string) {
  const before = surfaceItems(s);
  const w = before.find((x) => x.id === id);
  if (!w) return;
  await change(s, (list) => list.filter((x) => x.id !== id));
  const name = titleOfType(w.type);
  if (isEditing()) announce(`Removed ${name}. Undo puts it back.`);
  else toast(`Removed ${name}.`, { label: "Undo", run: () => change(s, () => before) });
}

// ---- drawing ----

/** Each block's last drawing and what it was drawn from, by page and id. */
const cache = new Map<string, { key: string; el: HTMLElement }>();
const generation: Record<Surface, number> = { dashboard: 0, today: 0 };
/** Put the keyboard on this block once drawn (after adding or moving it). */
let focusAfter: string | null = null;

onLayoutReplaced(() => cache.clear());

export async function renderDashboard(main: HTMLElement) {
  const header = h("header", { class: "view-header" },
    h("h1", {}, "Dashboard"),
    h("div", { class: "header-actions" },
      h("button", { type: "button", class: "ghost", onclick: () => addWidgetDialog() }, icon("plus"), "Add widget")));
  const grid = h("div", { class: "dash-grid" });
  main.replaceChildren(header, grid);
  await drawSurface("dashboard", grid);
}

/**
 * Draw a page's blocks into `container`. Blocks already drawn stay as they
 * are while they reload; new ones show as loading. `parts` draws Today's own
 * parts.
 */
export async function drawSurface(s: Surface, container: HTMLElement, parts: Record<string, () => Node> = {}) {
  const run = ++generation[s];
  const items = surfaceItems(s);
  const editing = isEditing();
  const slots = items.map((w) => parts[w.type] ? partBlock(s, w, parts[w.type](), items) : cache.get(`${s}:${w.id}`)?.el ?? loadingCard(w));
  container.replaceChildren(...slots);
  container.classList.toggle("editing", editing);
  if (editing) {
    container.append(h("button", { type: "button", class: "add-block", onclick: () => addWidgetDialog(s) }, icon("plus"), s === "today" ? "Add to Today" : "Add widget"));
  } else if (!items.length) {
    container.append(h("p", { class: "empty" }, s === "today"
      ? "Today is empty. Choose the pencil to add tasks or widgets here."
      : "Your Dashboard is empty. Add a widget to see what matters at a glance."));
  }
  for (const key of cache.keys()) if (key.startsWith(`${s}:`) && !items.some((w) => key === `${s}:${w.id}`)) cache.delete(key);
  await Promise.all(items.map(async (w, i) => {
    if (parts[w.type]) return;
    const el = await drawWidget(s, w, items);
    if (run !== generation[s]) return;
    if (slots[i] !== el) {
      slots[i].replaceWith(el);
      slots[i] = el;
    }
  }));
  if (run === generation[s] && focusAfter) {
    const el = container.querySelector<HTMLElement>(`[data-widget-id="${CSS.escape(focusAfter)}"]`);
    focusAfter = null;
    el?.focus();
  }
}

async function drawWidget(s: Surface, w: WidgetItem, items: WidgetItem[]): Promise<HTMLElement> {
  const def = types.get(w.type);
  const addon = w.type.startsWith("addon:") ? w.type.split(":")[1] : null;
  if (!def && addon && addonRunning(addon)) {
    return frame(s, w, "Widget", h("p", { class: "hint" }, "Starting the addon…"), items);
  }
  if (!def) {
    return frame(s, w, "Widget not available", h("p", { class: "hint" },
      "This widget comes from an addon that is off or removed. Turn the addon on again, or remove the widget."), items);
  }
  let data: unknown;
  try {
    data = await def.load(w.config, w.id);
  } catch (e) {
    cache.delete(`${s}:${w.id}`);
    return frame(s, w, title(def, w), h("div", { class: "widget-error", role: "alert" },
      h("p", {}, "This widget couldn't load."),
      h("p", { class: "hint" }, String(e)),
      h("button", { type: "button", class: "ghost", onclick: () => refresh() }, "Try again")), items);
  }
  let key: string;
  const editing = isEditing();
  try { key = JSON.stringify([w.type, w.size, w.config, data, editing, editing ? items.map((x) => x.id) : 0]); } catch { key = String(Math.random()); }
  const old = cache.get(`${s}:${w.id}`);
  if (old && old.key === key) return old.el;
  const ctx: WidgetContext = {
    id: w.id, config: w.config, size: w.size,
    reload: () => refresh(),
    configure: (config) => change(s, (list) => list.map((x) => x.id === w.id ? { ...x, config } : x)),
  };
  let body: Node;
  try {
    body = def.view(data, ctx);
  } catch (e) {
    body = h("div", { class: "widget-error", role: "alert" }, h("p", {}, "This widget couldn't be drawn."), h("p", { class: "hint" }, String(e)));
  }
  const el = frame(s, w, title(def, w), body, items);
  cache.set(`${s}:${w.id}`, { key, el });
  return el;
}

const title = (def: WidgetType<unknown>, w: WidgetItem) => def.heading?.(w.config) || def.title;

function frame(s: Surface, w: WidgetItem, name: string, body: Node, items: WidgetItem[]): HTMLElement {
  const headingId = uid("widget");
  const editing = isEditing();
  const bodyEl = h("div", { class: "widget-body" }, body);
  // While editing, a widget's insides don't react: the block itself is what moves.
  if (editing) bodyEl.inert = true;
  const el = h("section", {
    class: `widget size-${s === "today" ? "l" : w.size}`, "data-widget": w.type, "data-widget-id": w.id, "aria-labelledby": headingId,
    tabindex: editing ? 0 : -1,
  },
  h("div", { class: "widget-head" },
    h("h2", { id: headingId }, name),
    editing ? editTools(s, w, name, items) : h("button", { type: "button", class: "icon widget-menu", "aria-label": `Options for ${name}`, "data-key": `options-${w.id}`,
      onclick: () => optionsDialog(s, w.id, name) }, icon("more"))),
  bodyEl);
  if (editing) makeMovable(s, el, w, name, items);
  return el;
}

/** One of Today's own parts, as a block: plain normally, outlined with controls while editing. */
function partBlock(s: Surface, w: WidgetItem, content: Node, items: WidgetItem[]): HTMLElement {
  const name = titleOfType(w.type);
  if (!isEditing()) return h("div", { class: "today-block plain", "data-widget": w.type, "data-widget-id": w.id }, content);
  const body = h("div", { class: "widget-body" }, content);
  body.inert = true;
  const el = h("section", { class: "today-block widget size-l", "data-widget": w.type, "data-widget-id": w.id, "aria-label": name, tabindex: 0 },
    h("div", { class: "widget-head" }, h("h2", {}, name), editTools(s, w, name, items)), body);
  makeMovable(s, el, w, name, items);
  return el;
}

function loadingCard(w: WidgetItem): HTMLElement {
  const def = types.get(w.type);
  return h("section", { class: `widget size-${w.size} loading`, "data-widget": w.type, "aria-busy": "true", "aria-label": `${def?.title ?? "Widget"}, loading` },
    h("div", { class: "widget-head" }, h("h2", {}, def?.title ?? "Widget")),
    h("div", { class: "widget-body" }, h("div", { class: "skeleton" }), h("div", { class: "skeleton short" })));
}

// ---- editing a block: buttons, keys, and dragging ----

function editTools(s: Surface, w: WidgetItem, name: string, items: WidgetItem[]): HTMLElement {
  const at = items.findIndex((x) => x.id === w.id);
  const def = types.get(w.type);
  const sizes = s === "today" ? [] : def?.sizes ?? SIZES;
  const nextSize = sizes[(sizes.indexOf(w.size) + 1) % sizes.length];
  return h("div", { class: "edit-tools" },
    h("button", { type: "button", class: "icon", "aria-label": `Move ${name} earlier`, disabled: at === 0, "data-key": `earlier-${w.id}`,
      onclick: () => { focusAfter = w.id; moveBlock(s, w.id, at - 1); } }, icon("left")),
    h("button", { type: "button", class: "icon", "aria-label": `Move ${name} later`, disabled: at === items.length - 1, "data-key": `later-${w.id}`,
      onclick: () => { focusAfter = w.id; moveBlock(s, w.id, at + 1); } }, icon("right")),
    sizes.length > 1 ? h("button", { type: "button", class: "ghost size-toggle", "aria-label": `Size of ${name}: ${SIZE_LABELS[w.size]}. Change to ${SIZE_LABELS[nextSize]}`,
      "data-key": `size-${w.id}`, onclick: () => { focusAfter = w.id; resizeBlock(s, w.id, nextSize); } }, SIZE_LABELS[w.size]) : null,
    def?.settings || def ? h("button", { type: "button", class: "icon", "aria-label": `Options for ${name}`, "data-key": `options-${w.id}`,
      onclick: () => optionsDialog(s, w.id, name) }, icon("more")) : null,
    h("button", { type: "button", class: "icon", "aria-label": `Remove ${name}`, "data-key": `remove-${w.id}`,
      onclick: () => removeBlock(s, w.id) }, icon("close")));
}

/** Arrow keys move a focused block; Shift+arrows resize it; Delete removes it. Dragging moves it, its corner resizes it. */
function makeMovable(s: Surface, el: HTMLElement, w: WidgetItem, name: string, items: WidgetItem[]) {
  const at = items.findIndex((x) => x.id === w.id);
  const def = types.get(w.type);
  const sizes = s === "today" ? [] : def?.sizes ?? SIZES;
  el.setAttribute("aria-roledescription", "movable block");
  el.setAttribute("aria-description", `${at + 1} of ${items.length}. Arrow keys move it${sizes.length > 1 ? ", Shift and arrow keys resize it" : ""}, Delete removes it.`);
  el.addEventListener("keydown", (e) => {
    if (e.target !== el) return;
    const k = e.key;
    if ((k === "ArrowLeft" || k === "ArrowUp" || k === "ArrowRight" || k === "ArrowDown") && !e.altKey && !e.ctrlKey && !e.metaKey) {
      e.preventDefault();
      const back = k === "ArrowLeft" || k === "ArrowUp";
      if (e.shiftKey) {
        const i = sizes.indexOf(w.size) + (back ? -1 : 1);
        if (i >= 0 && i < sizes.length) { focusAfter = w.id; resizeBlock(s, w.id, sizes[i]); }
        return;
      }
      const to = at + (back ? -1 : 1);
      if (to < 0 || to >= items.length) return;
      focusAfter = w.id;
      moveBlock(s, w.id, to).then(() => announce(`${name}: ${to + 1} of ${items.length}.`));
    } else if (k === "Delete" || k === "Backspace") {
      e.preventDefault();
      removeBlock(s, w.id);
    }
  });

  // Drag by the heading to move.
  const head = el.querySelector<HTMLElement>(".widget-head h2")!;
  head.classList.add("grip");
  head.addEventListener("pointerdown", (e) => {
    if (e.button !== 0) return;
    e.preventDefault();
    const container = el.parentElement!;
    const blocks = () => [...container.querySelectorAll<HTMLElement>("[data-widget-id]")].filter((b) => b !== el);
    const r = el.getBoundingClientRect();
    const dx = e.clientX - r.left;
    const dy = e.clientY - r.top;
    let target = at;
    el.classList.add("dragging");
    try { el.setPointerCapture(e.pointerId); } catch { /* a pointer the browser no longer tracks */ }
    const move = (ev: PointerEvent) => {
      el.style.translate = `${ev.clientX - dx - r.left}px ${ev.clientY - dy - r.top}px`;
      // The new place: before the first block whose middle comes after the pointer, in reading order.
      const others = blocks();
      let i = others.findIndex((b) => {
        const br = b.getBoundingClientRect();
        return ev.clientY < br.top + br.height / 2 && (ev.clientY < br.top || ev.clientX < br.left + br.width / 2 || br.width > container.clientWidth * 0.7);
      });
      if (i < 0) i = others.length;
      target = i;
      for (const [j, b] of others.entries()) b.classList.toggle("drop-before", j === i);
      container.classList.toggle("drop-end", i === others.length);
    };
    const up = () => {
      el.removeEventListener("pointermove", move);
      if (el.style.translate) swallowClick();
      el.style.translate = "";
      el.classList.remove("dragging");
      for (const b of blocks()) b.classList.remove("drop-before");
      container.classList.remove("drop-end");
      if (target !== at) { focusAfter = w.id; moveBlock(s, w.id, target); }
    };
    el.addEventListener("pointermove", move);
    el.addEventListener("pointerup", up, { once: true });
    el.addEventListener("pointercancel", up, { once: true });
  });

  // Drag the corner to resize: over one column is Small, two Medium, to the row's end Wide.
  if (sizes.length > 1) {
    const handle = h("span", { class: "resize-handle", "aria-hidden": "true", title: "Drag to resize" });
    el.append(handle);
    handle.addEventListener("pointerdown", (e) => {
      e.preventDefault();
      e.stopPropagation();
      const container = el.parentElement!;
      const left = el.getBoundingClientRect().left;
      let size = w.size;
      try { handle.setPointerCapture(e.pointerId); } catch { /* as above */ }
      const columns = Math.max(1, getComputedStyle(container).gridTemplateColumns.split(" ").length);
      const col = container.clientWidth / columns;
      const right = container.getBoundingClientRect().right;
      const move = (ev: PointerEvent) => {
        // Up to the row's end is Wide; otherwise by how many columns it would cover.
        const width = ev.clientX - left;
        const want: WidgetSize = ev.clientX >= right - 24 || width > col * 2.3 ? "l" : width > col * 1.3 ? "m" : "s";
        size = sizes.includes(want) ? want : size;
        el.classList.remove("size-s", "size-m", "size-l");
        el.classList.add(`size-${size}`);
      };
      const up = () => {
        handle.removeEventListener("pointermove", move);
        swallowClick();
        if (size !== w.size) { focusAfter = w.id; resizeBlock(s, w.id, size); }
      };
      handle.addEventListener("pointermove", move);
      handle.addEventListener("pointerup", up, { once: true });
      handle.addEventListener("pointercancel", up, { once: true });
    });
  }
}

/** The click that ends a drag isn't a click on what's under it. */
function swallowClick() {
  const stop = (e: Event) => { e.stopPropagation(); e.preventDefault(); };
  window.addEventListener("click", stop, { capture: true, once: true });
  setTimeout(() => window.removeEventListener("click", stop, { capture: true }), 50);
}

/** A widget's size, settings, place, and Remove. */
async function optionsDialog(s: Surface, id: string, name: string) {
  const items = surfaceItems(s);
  const w = items.find((x) => x.id === id);
  if (!w) return;
  const def = types.get(w.type);
  const sizes = s === "today" ? [] : def?.sizes ?? SIZES;
  const settings = def?.settings ? await def.settings(w.config) : null;
  const at = items.findIndex((x) => x.id === w.id);
  const remove = h("button", { type: "button", class: "ghost danger", onclick: async (e: Event) => {
    closeDialogOf(e.currentTarget);
    await removeBlock(s, w.id);
  } }, "Remove");
  const data = await dialog(`${name} widget`, [
    def && sizes.length > 1 ? h("fieldset", { class: "field" }, h("legend", {}, "Size"),
      ...sizes.map((sz) => h("label", { class: "radio" },
        h("input", { type: "radio", name: "size", value: sz, checked: sz === w.size }), h("span", {}, SIZE_LABELS[sz])))) : null,
    items.length > 1 ? field(`Place on ${PAGE[s]}`, h("select", { name: "place" },
      ...items.map((_, i) => h("option", { value: String(i), selected: i === at }, `${i + 1} of ${items.length}`)))) : null,
    ...(settings?.nodes ?? []),
  ].filter((n): n is HTMLElement => !!n), "Save", remove);
  if (!data) return;
  const size = (String(data.get("size") ?? w.size)) as WidgetSize;
  const config = settings ? settings.read(data) : w.config;
  const place = Number(data.get("place") ?? at);
  await change(s, (list) => {
    const rest = list.filter((x) => x.id !== w.id);
    const updated = { ...w, size: sizes.includes(size) ? size : w.size, config };
    rest.splice(Math.max(0, Math.min(rest.length, place)), 0, updated);
    return rest;
  });
}

// ---- small parts ----

const more = (shown: number, total: number, label: string, open: () => void) =>
  total > shown ? h("button", { type: "button", class: "link widget-more", onclick: open }, `${total - shown} more · ${label}`) : null;

const limit = (size: WidgetSize) => (size === "s" ? 5 : size === "m" ? 8 : 12);

const timeOf = (s: string) => parseLocal(s).toLocaleTimeString([], { hour: "numeric", minute: "2-digit" });

const select = (name: string, value: string, options: [string, string][]) =>
  h("select", { name }, ...options.map(([v, label]) => h("option", { value: v, selected: v === value }, label)));

// ---- the built-in widgets ----

registerWidget<null>({
  type: "quick-add", title: "Quick add", description: "Type a task and press Enter.", size: "l",
  defaults: { due: "today" },
  settings: async (c) => ({
    nodes: [field("New tasks are due", select("due", String(c.due ?? "today"), [["today", "Today"], ["none", "Whenever (no date)"]]))],
    read: (d) => ({ due: d.get("due") === "none" ? "none" : "today" }),
  }),
  load: async () => null,
  view: (_, ctx) => {
    const input = h("input", { class: "quick-add", name: "quick-add", "aria-label": "Add a task", placeholder: "Add a task   (#tag  !1-3 priority  ^tomorrow)" });
    return h("form", { class: "quick-form", onsubmit: async (e: Event) => {
      e.preventDefault();
      const q = parseQuickAdd(input.value.trim());
      if (!q.title) return;
      if (!q.due && ctx.config.due !== "none") q.due = ymd(new Date());
      const made = await attempt(() => api.taskCreate({ ...q, list_id: null, reminders: null }));
      if (!made) return;
      input.value = "";
      announce(`Added "${made.title}".`);
      await refresh();
    } }, input, h("button", { type: "submit", class: "primary" }, "Add"));
  },
});

registerWidget<{ tasks: Task[]; total: number }>({
  type: "today", title: "Today's tasks", description: "What's due today, overdue or started.", size: "m",
  load: async () => {
    const all = await api.tasksToday(ymd(addDays(startOfDay(new Date()), 1)));
    const open = all.filter((t) => !t.completed_at);
    return { tasks: open.slice(0, 12), total: open.length };
  },
  view: ({ tasks, total }, ctx) => {
    if (!total) return h("p", { class: "hint" }, "Nothing due today.");
    const n = limit(ctx.size);
    return h("div", {},
      h("ul", { class: "widget-list" }, ...tasks.slice(0, n).map((t) => h("li", { class: "widget-task" },
        h("label", { class: "widget-check" }, h("input", { type: "checkbox", "aria-label": `Complete ${t.title}`, onchange: async (e: Event) => {
          const row = (e.target as HTMLElement).closest("li");
          const [ok] = await Promise.all([attempt(() => api.taskComplete(t.id)), play(row, "completing leaving", 360)]);
          if (ok === undefined) { row?.classList.remove("completing", "leaving"); return; }
          toast(`Completed "${t.title}".`, { label: "Undo", run: () => attempt(() => api.taskReopen(t.id)).then(refresh) });
          await refresh();
        } })),
        h("button", { type: "button", class: "widget-item-title", onclick: () => editTask(t) }, t.title),
        t.due && isOverdue(t.due) ? h("span", { class: "chip overdue" }, friendlyDue(t.due)) : null))),
      more(Math.min(n, tasks.length), total, "Open Today", () => openView({ kind: "tasks", filter: { kind: "today" } })));
  },
});

registerWidget<{ items: Occurrence[]; days: number }>({
  type: "upcoming", title: "Upcoming events", description: "The next events on your calendar.", size: "s",
  defaults: { days: 7 },
  heading: (c) => `Next ${Number(c.days) === 1 ? "day" : `${Number(c.days) || 7} days`}`,
  settings: async (c) => ({
    nodes: [field("Show events in the next", select("days", String(c.days ?? 7), [["1", "Day"], ["3", "3 days"], ["7", "7 days"], ["14", "14 days"]]))],
    read: (d) => ({ days: Number(d.get("days")) || 7 }),
  }),
  load: async (c) => {
    const days = [1, 3, 7, 14].includes(Number(c.days)) ? Number(c.days) : 7;
    const today = startOfDay(new Date());
    const now = Date.now();
    const list = await api.eventsBetween(ymd(today), ymd(addDays(today, days)));
    return { days, items: list.filter((o) => parseLocal(o.end).getTime() > now).sort((a, b) => a.start.localeCompare(b.start)).slice(0, 12) };
  },
  view: ({ items, days }, ctx) => {
    if (!items.length) return h("p", { class: "hint" }, days === 1 ? "No more events today." : `No events in the next ${days} days.`);
    const n = limit(ctx.size);
    const dayName = (s: string) => {
      const d = startOfDay(parseLocal(s)).getTime();
      const t = startOfDay(new Date()).getTime();
      return d === t ? "Today" : d === addDays(new Date(t), 1).getTime() ? "Tomorrow" : parseLocal(s).toLocaleDateString([], { weekday: "short", month: "short", day: "numeric" });
    };
    return h("div", {},
      h("ul", { class: "widget-list" }, ...items.slice(0, n).map((o) => h("li", { class: "widget-event" },
        h("span", { class: "widget-when" }, `${dayName(o.start)}${o.event.all_day ? "" : `, ${timeOf(o.start)}`}`),
        h("button", { type: "button", class: "widget-item-title", onclick: () => editEvent(o) }, o.event.title)))),
      more(Math.min(n, items.length), items.length, "Open the calendar", () => openView({ kind: "calendar" })));
  },
});

/** Months away from this one, per widget, while the Dashboard is open. */
const monthShift = new Map<string, number>();

registerWidget<{ month: string; busy: Record<string, number> }>({
  type: "month", title: "Month", description: "A small calendar; days with something on are marked.", size: "s", sizes: ["s", "m"],
  load: async (_, id) => {
    const now = new Date();
    const first = new Date(now.getFullYear(), now.getMonth() + (monthShift.get(id) ?? 0), 1);
    const from = startOfWeek(first);
    const to = addDays(from, 42);
    const [events, tasks] = await Promise.all([api.eventsBetween(ymd(from), ymd(to)), api.tasksOnCalendar(ymd(from), ymd(to))]);
    const busy: Record<string, number> = {};
    for (const o of events) busy[o.start.slice(0, 10)] = (busy[o.start.slice(0, 10)] ?? 0) + 1;
    for (const t of tasks) if (t.due && !t.completed_at) busy[t.due.slice(0, 10)] = (busy[t.due.slice(0, 10)] ?? 0) + 1;
    return { month: ymd(first), busy };
  },
  view: ({ month, busy }, ctx) => monthView(month, busy, ctx),
});

function monthView(month: string, busy: Record<string, number>, ctx: WidgetContext): HTMLElement {
  const first = parseLocal(month);
  const from = startOfWeek(first);
  const today = ymd(new Date());
  const shift = (by: number) => { monthShift.set(ctx.id, (monthShift.get(ctx.id) ?? 0) + by); ctx.reload(); };
  const label = first.toLocaleDateString([], { month: "long", year: "numeric" });
  const weekdays = Array.from({ length: 7 }, (_, i) => addDays(from, i).toLocaleDateString([], { weekday: "narrow" }));
  const weeks = Array.from({ length: 6 }, (_, w) => Array.from({ length: 7 }, (_, d) => addDays(from, w * 7 + d)));
  return h("div", { class: "mini-month" },
    h("div", { class: "mini-month-head" },
      h("button", { type: "button", class: "icon", "aria-label": "Previous month", onclick: () => shift(-1) }, icon("left")),
      h("span", { class: "mini-month-title", "aria-live": "polite" }, label),
      h("button", { type: "button", class: "icon", "aria-label": "Next month", onclick: () => shift(1) }, icon("right"))),
    h("table", {},
      h("thead", {}, h("tr", {}, ...weekdays.map((d) => h("th", { scope: "col", "aria-hidden": "true" }, d)))),
      h("tbody", {}, ...weeks.map((week) => h("tr", {}, ...week.map((day) => {
        const key = ymd(day);
        const n = busy[key] ?? 0;
        const out = day.getMonth() !== first.getMonth();
        return h("td", {}, h("button", {
          type: "button",
          class: `mini-day${out ? " out" : ""}${key === today ? " today" : ""}${n ? " busy" : ""}`,
          "aria-current": key === today ? "date" : null,
          "aria-label": `${day.toLocaleDateString([], { weekday: "long", month: "long", day: "numeric" })}${n ? `, ${n} ${n === 1 ? "item" : "items"}` : ""}`,
          onclick: () => { showCalendarDay(day); openView({ kind: "calendar" }); },
        }, String(day.getDate())));
      }))))));
}

registerWidget<HabitStatus[]>({
  type: "habits", title: "Habits", description: "Check off today's habits.", size: "s",
  load: async () => (await api.habitStatuses()).filter((s) => !s.habit.archived && (s.today.scheduled || s.today.value)),
  view: (list) => {
    if (!list.length) {
      return h("p", { class: "hint" }, "No habits due today. ",
        h("button", { type: "button", class: "link", onclick: () => openView({ kind: "habits" }) }, "Open Habits"));
    }
    const log = async (s: HabitStatus, value: number | null) => {
      if ((await attempt(() => api.habitLog(s.habit.id, s.today.date, value))) !== undefined) await refresh();
    };
    return h("ul", { class: "widget-list" }, ...list.map((s) => {
      const hb = s.habit;
      const step = hb.kind === "duration" ? 5 : 1;
      const v = s.today.value ?? 0;
      const control = hb.kind === "check"
        ? h("label", { class: "widget-check" }, h("input", { type: "checkbox", checked: s.today.done, "aria-label": `Done today: ${hb.name}`, onchange: () => log(s, s.today.done ? null : 1) }))
        : h("button", { type: "button", class: "icon", "aria-label": `More ${hb.name}`, onclick: () => log(s, v + step) }, icon("plus"));
      const progress = hb.kind === "check" ? "" : hb.kind === "duration" ? `${v}m of ${hb.target}m` : `${v} of ${hb.target}${hb.unit ? ` ${hb.unit}` : ""}`;
      return h("li", { class: `widget-habit${s.today.done ? " done" : ""}` }, control,
        h("span", { class: "widget-item-title" }, hb.name,
          progress || s.streak ? h("span", { class: "widget-when" }, [progress, s.streak ? `${s.streak}-day streak` : ""].filter(Boolean).join(" · ")) : null));
    }));
  },
});

registerWidget<TimeEntry | null>({
  type: "timer", title: "Timer", description: "Start a timer or a focus session.", size: "s",
  load: async () => runningTimer(),
  view: (e) => {
    if (!e) {
      return h("div", { class: "widget-timer" },
        h("p", { class: "hint" }, "No timer running."),
        h("div", { class: "row" },
          h("button", { type: "button", class: "primary", onclick: () => startTimer("focus", null) }, "Start focus"),
          h("button", { type: "button", class: "ghost", onclick: () => startTimer("track", null) }, "Start timer")));
    }
    const what = e.task_title ?? (e.note || (e.kind === "break" ? "Break" : "No task"));
    return h("div", { class: "widget-timer" },
      h("p", { class: "widget-clock", "data-timer": e.id, role: "timer", "aria-label": `${what}` }, clock(e.planned ? Math.max(0, e.planned * 60 - secondsOf(e)) : secondsOf(e))),
      h("p", { class: "hint" }, `${e.kind === "focus" ? "Focus" : e.kind === "break" ? "Break" : "Timer"}: ${what}`),
      h("button", { type: "button", class: "ghost", onclick: stopTimer }, e.kind === "break" ? "Skip break" : "Stop"));
  },
});

registerWidget<GoalStatus[]>({
  type: "goals", title: "Goals", description: "How far along your goals are.", size: "s",
  defaults: { goal: "" },
  heading: () => "Goals",
  settings: async (c) => {
    const list = await api.goalStatuses(false);
    return {
      nodes: [field("Show", select("goal", String(c.goal ?? ""), [["", "Every open goal"], ...list.map((g): [string, string] => [g.goal.id, g.goal.title])]))],
      read: (d) => ({ goal: String(d.get("goal") ?? "") }),
    };
  },
  load: async (c) => {
    const list = await api.goalStatuses(false);
    return c.goal ? list.filter((g) => g.goal.id === c.goal) : list;
  },
  view: (list) => list.length
    ? rows(list.slice(0, 8).map((g) => ({
      name: g.goal.title, share: g.progress ?? 0,
      value: g.progress === null ? "No parts yet" : `${Math.round(g.progress * 100)}%`,
      open: () => openView({ kind: "goal", id: g.goal.id }),
    })), true)
    : h("p", { class: "hint" }, "No goals yet. ", h("button", { type: "button", class: "link", onclick: () => editGoal(null) }, "Add a goal")),
});

registerWidget<Note | null>({
  type: "note", title: "Pinned note", description: "One note, kept in view.", size: "m",
  defaults: { note: "" },
  heading: () => "Note",
  settings: async (c) => {
    const notes = await api.notesList(null);
    return {
      nodes: [field("Note", select("note", String(c.note ?? ""), [["", "The first pinned note"], ...notes.map((n): [string, string] => [n.id, n.title])]))],
      read: (d) => ({ note: String(d.get("note") ?? "") }),
    };
  },
  load: async (c) => {
    if (c.note) return api.noteGet(String(c.note)).catch(() => null);
    return (await api.notesList(null)).find((n) => n.pinned) ?? null;
  },
  view: (n) => {
    if (!n) {
      return h("p", { class: "hint" }, "Pin a note, or choose one in this widget's options. ",
        h("button", { type: "button", class: "link", onclick: () => newNote() }, "New note"));
    }
    return h("div", { class: "widget-note" },
      h("button", { type: "button", class: "link widget-note-title", onclick: () => openView({ kind: "note", id: n.id }) }, n.title),
      n.body.trim()
        ? renderMarkdown(n.body, {
          openLink: (url) => attempt(() => api.openLink(url)),
          onToggle: async (line, checked) => {
            const cur = await api.noteGet(n.id);
            await attempt(() => api.noteUpdate(n.id, { title: cur.title, body: toggleLine(cur.body, line, checked), pinned: cur.pinned, goal_id: cur.goal_id, task_id: cur.task_id }));
            await refresh();
          },
        })
        : h("p", { class: "hint" }, "Empty."));
  },
});

type Metric = "tasks" | "time";
registerWidget<{ metric: Metric; range: RangeId; stats: Awaited<ReturnType<typeof api.stats>> }>({
  type: "insights", title: "Insights chart", description: "Tasks done or time spent, by day.", size: "m",
  defaults: { metric: "tasks", range: "week" },
  heading: (c) => `${c.metric === "time" ? "Time" : "Tasks done"}, last ${c.range === "month" ? "30" : "7"} days`,
  settings: async (c) => ({
    nodes: [
      field("Show", select("metric", String(c.metric ?? "tasks"), [["tasks", "Tasks done"], ["time", "Time tracked and focus"]])),
      field("Over", select("range", String(c.range ?? "week"), [["week", "7 days"], ["month", "30 days"]])),
    ],
    read: (d) => ({ metric: d.get("metric") === "time" ? "time" : "tasks", range: d.get("range") === "month" ? "month" : "week" }),
  }),
  load: async (c) => {
    const range: RangeId = c.range === "month" ? "month" : "week";
    const { from, to } = rangeDates(range, new Date());
    return { metric: c.metric === "time" ? "time" : "tasks", range, stats: await api.stats(ymd(from), ymd(to)) };
  },
  view: ({ metric, range, stats }) => {
    const bs = buckets(stats, range);
    return metric === "time"
      ? columns("Time per day", bs, [
        { name: "Tracked", cls: "s1", values: bs.map((b) => b.tracked) },
        { name: "Focus", cls: "s2", values: bs.map((b) => b.focus) },
      ], dur, TIME_STEPS)
      : columns("Tasks done per day", bs, [{ name: "Tasks done", cls: "s1", values: bs.map((b) => b.tasks) }],
        (n) => n.toLocaleString(), COUNT_STEPS);
  },
});
