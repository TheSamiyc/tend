// Edit mode: the pencil (Ctrl+E, or a long press on a phone) turns on free
// arranging and restyling; pressing it again (or Done) turns it off and tend
// behaves normally. While it is on, every editable part has an outline and
// its own controls, which all work from the keyboard as well as by dragging.
// Changes are saved as they happen; Undo steps back through them.

import { announce, chooseDialog, dialog, field, h, rangeField, toast } from "./dom";
import {
  currentAppearance, currentLook, endGesture, restoreAppearance, updateAppearance,
} from "./appearance";
import { layoutSnapshot, restoreLayout } from "./layout";
import { ELEMENTS, ELEMENT_KINDS, FONTS, LIMITS, cleanColor, type ElementKind, type ElementStyle } from "./theme-file";
import { refresh } from "./main";

let editing = false;
/** Layout and look before each change, newest last. */
const undoStack: { layout: string; look: string }[] = [];
const listeners = new Set<() => void>();

export const isEditing = () => editing;

export function onEditChange(fn: () => void) {
  listeners.add(fn);
}

export async function setEditing(on: boolean) {
  if (on === editing) return;
  editing = on;
  undoStack.length = 0;
  document.documentElement.toggleAttribute("data-editing", on);
  for (const fn of listeners) fn();
  announce(on ? "Editing the layout. Move, resize, hide and restyle things, then choose Done." : "Done editing. Changes are saved.");
  await refresh();
}

export const toggleEditing = () => setEditing(!editing);

/** Call before a change, so Undo can put things back. */
export function remember() {
  undoStack.push({ layout: layoutSnapshot(), look: JSON.stringify(currentAppearance()) });
  if (undoStack.length > 50) undoStack.shift();
}

export const canUndoEdit = () => undoStack.length > 0;

export async function undoEdit() {
  const prev = undoStack.pop();
  if (!prev) return;
  restoreAppearance(prev.look);
  await restoreLayout(prev.layout);
  announce("Undone.");
  await refresh();
}

// ---- styles per kind of element ----

/** Change how one kind of element looks, everywhere. */
export async function styleDialog(kind: ElementKind) {
  const info = ELEMENTS[kind];
  remember();
  const before = JSON.stringify(currentAppearance());
  const style = (): ElementStyle => ({ ...currentAppearance().changes.elements?.[kind] });
  const set = (fn: (e: ElementStyle) => void) => updateAppearance((a) => {
    const els = (a.changes.elements ??= {});
    const e = { ...els[kind] };
    fn(e);
    if (Object.keys(e).length) els[kind] = e; else delete els[kind];
    if (!Object.keys(els).length) delete a.changes.elements;
  });
  const now = style();
  const base = currentLook();

  const font = h("select", { name: "font", onchange: () => { set((e) => { if (font.value) e.font = font.value; else delete e.font; }); endGesture(); } },
    h("option", { value: "", selected: !now.font }, "Same as the rest"),
    ...Object.entries(FONTS).map(([k, f]) => h("option", { value: k, selected: now.font === k }, f.label)),
    now.font && !(now.font in FONTS) ? h("option", { value: now.font, selected: true }, now.font) : null);
  const size = rangeField("Text size", { min: LIMITS.scale.min, max: LIMITS.scale.max, step: 5, value: now.size ?? 100, unit: "%", name: "size" },
    (v) => set((e) => { if (v === 100) delete e.size; else e.size = v; }), endGesture);
  const colorOn = h("input", { type: "checkbox", name: "color_on", checked: !!now.color });
  const color = h("input", { type: "color", name: "color", "aria-label": `${info.label} text color`,
    value: now.color ?? base.palettes[document.documentElement.dataset.mode === "dark" ? "dark" : "light"].text });
  const syncColor = () => {
    color.disabled = !colorOn.checked;
    set((e) => { if (colorOn.checked) { const c = cleanColor(color.value); if (c) e.color = c; } else delete e.color; });
  };
  colorOn.addEventListener("change", () => { syncColor(); endGesture(); });
  color.addEventListener("input", syncColor);
  color.addEventListener("change", endGesture);
  color.disabled = !colorOn.checked;
  const radius = rangeField("Roundness", { min: LIMITS.radius.min, max: LIMITS.radius.max, value: now.radius ?? base.radius, unit: "px", name: "radius" },
    (v) => set((e) => { e.radius = v; }), endGesture);
  const resetBtn = h("button", { type: "button", class: "ghost", onclick: (ev: Event) => {
    set((e) => { for (const k of Object.keys(e)) delete e[k as keyof ElementStyle]; });
    endGesture();
    (ev.currentTarget as HTMLElement).closest("dialog")?.querySelector<HTMLFormElement>("form")?.requestSubmit();
  } }, "Back to the theme's");

  const pending = dialog(`Style: ${info.label}`, [
    h("p", { class: "hint" }, "This changes every one of these, everywhere in tend. You see each change as you make it."),
    field("Font", font),
    size,
    info.color ? h("div", { class: "row style-color" },
      h("label", { class: "check" }, colorOn, h("span", {}, "Own text color")), color) : null,
    info.color ? h("p", { class: "hint" }, "If a color would be hard to read, tend adjusts it.") : null,
    info.radius ? radius : null,
  ].filter((n): n is HTMLElement => !!n), "Done", resetBtn);
  // Off to the side, without dimming, so the change shows on the page behind.
  [...document.querySelectorAll("dialog[open]")].pop()?.classList.add("style-dialog");
  const data = await pending;
  if (!data) {
    // Cancel puts back how it was.
    restoreAppearance(before);
    undoStack.pop();
  }
  await refresh();
}

/** Choose a kind of element to restyle (the keyboard way in). */
export async function chooseStyle() {
  const kind = await chooseDialog("Restyle", ELEMENT_KINDS.map((k) => ({ value: k, label: ELEMENTS[k].label })), "Next");
  if (kind) await styleDialog(kind as ElementKind);
}

/** In Edit mode, a click on a part of the page opens the style of its kind. */
export function kindAt(target: Element): ElementKind | null {
  if (target.closest(".edit-tools, .edit-bar, .nav-edit, dialog")) return null;
  if (target.closest("main h1, main h2, main h3")) return "headings";
  if (target.closest(".sidebar, .bottom-bar")) return "sidebar";
  if (target.closest(".task-list, .widget-list, .habit-list, [data-widget='today:tasks']")) return "tasks";
  if (target.closest(".widget, .today-block, .chart-card, .tile")) return "widgets";
  if (target.closest("button.primary, button.ghost")) return "buttons";
  return null;
}

// ---- the bar at the bottom, and starting by keyboard or long press ----

export function editBar(onReset: () => void): HTMLElement | null {
  if (!editing) return null;
  return h("div", { class: "edit-bar", role: "toolbar", "aria-label": "Editing the layout" },
    h("span", { class: "edit-bar-label" }, "Editing layout"),
    h("button", { type: "button", class: "ghost", onclick: () => chooseStyle() }, "Restyle…"),
    h("button", { type: "button", class: "ghost", disabled: !canUndoEdit(), onclick: () => undoEdit() }, "Undo"),
    h("button", { type: "button", class: "ghost", onclick: onReset }, "Reset…"),
    h("button", { type: "button", class: "primary", "aria-keyshortcuts": "Control+E", onclick: () => setEditing(false) }, "Done"));
}

/** A long press (touch) on the page starts Edit mode, as on a phone's home screen. */
export function watchLongPress(root: HTMLElement) {
  let timer = 0;
  let start: [number, number] | null = null;
  const cancel = () => { clearTimeout(timer); start = null; };
  root.addEventListener("pointerdown", (e) => {
    if (e.pointerType !== "touch" || editing) return;
    if ((e.target as Element).closest("input, textarea, select, [contenteditable], dialog")) return;
    start = [e.clientX, e.clientY];
    timer = window.setTimeout(() => {
      start = null;
      navigator.vibrate?.(20);
      setEditing(true);
      toast("Editing the layout. Tap Done when you're finished.");
    }, 600);
  });
  root.addEventListener("pointermove", (e) => {
    if (start && Math.hypot(e.clientX - start[0], e.clientY - start[1]) > 10) cancel();
  });
  root.addEventListener("pointerup", cancel);
  root.addEventListener("pointercancel", cancel);
}
