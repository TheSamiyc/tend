// Where things are: the open profile's layouts, one set per kind of device.
//
// Kept in the profile's layout file (`layouts/<profile id>.json`, see
// src-tauri/src/appearance.rs) as `{ tend_layout: 1, desktop: {...}, phone: {...} }`.
// Each part is checked when read, so a damaged or hand-edited file only loses
// the parts that make no sense; anything missing falls back to the default.

import { api } from "./api";
import { attempt, isPhone } from "./dom";
import { safeMode } from "./safemode";

export type Device = "desktop" | "phone";
export const device: Device = isPhone ? "phone" : "desktop";

export type WidgetSize = "s" | "m" | "l";
export type WidgetConfig = Record<string, unknown>;
export interface WidgetItem { id: string; type: string; size: WidgetSize; config: WidgetConfig }

/** Surfaces made of blocks: the Dashboard's grid and Today's column. */
export type Surface = "dashboard" | "today";

export interface NavLayout {
  /** Sidebar views in this order; views not listed follow in tend's order. */
  order: string[];
  hidden: string[];
  /** The person's own names, by view id. */
  names: Record<string, string>;
}

export type DetailsMode = "popup" | "panel";

export interface DeviceLayout {
  dashboard?: WidgetItem[];
  today?: WidgetItem[];
  nav?: NavLayout;
  /** Views in the phone's bottom bar. */
  bottom?: string[];
  /** Task details open in a popup (the default) or a side panel. */
  details?: DetailsMode;
}

export interface LayoutDoc {
  tend_layout: 1;
  desktop?: DeviceLayout;
  phone?: DeviceLayout;
  /** The profile's own look, if it has one (`{ base, changes }`, like appearance.json). */
  look?: unknown;
  /** When each part last changed ("desktop.dashboard", "look"), so sync keeps the newest of each. */
  stamps?: Record<string, string>;
  [key: string]: unknown;
}

const LAYOUT_VERSION = 1;
export const MAX_WIDGETS = 40;
export const MAX_BOTTOM = 5;

let doc: LayoutDoc = { tend_layout: LAYOUT_VERSION };
let docProfile: string | null = null;
const listeners = new Set<() => void>();

/** Run `fn` whenever another profile's layouts are loaded, or they are put back by Undo. */
export function onLayoutReplaced(fn: () => void) {
  listeners.add(fn);
}

/** Read the open profile's layouts (once per profile; `force` reads again). */
export async function loadLayouts(profile: string, force = false) {
  if (!force && docProfile === profile) return;
  // Safe mode: tend's own layouts; the file is left as it is.
  const text = safeMode ? "" : await api.layoutGet().catch(() => "");
  let parsed: unknown = null;
  try { parsed = text ? JSON.parse(text) : null; } catch { parsed = null; }
  doc = parsed && typeof parsed === "object" && !Array.isArray(parsed)
    ? { ...(parsed as LayoutDoc), tend_layout: LAYOUT_VERSION } : { tend_layout: LAYOUT_VERSION };
  docProfile = profile;
  for (const fn of listeners) fn();
}

/** The look's theme layouts for this device: used for each part the profile hasn't arranged. */
let themeParts: DeviceLayout = {};

/** Called when the look changes (src/appearance.ts). */
export function setThemeLayouts(layouts: { desktop?: Record<string, unknown>; phone?: Record<string, unknown> }) {
  const next = layouts[device] ?? {};
  if (JSON.stringify(next) === JSON.stringify(themeParts)) return;
  themeParts = next as DeviceLayout;
  for (const fn of listeners) fn();
}

/** What the profile itself arranged on this device. */
function ownLayout(): DeviceLayout {
  const d = doc[device];
  return d && typeof d === "object" && !Array.isArray(d) ? d : {};
}

/** This device's layouts: the profile's own parts over the theme's. Parts are checked by the functions below. */
export function deviceLayout(): DeviceLayout {
  return { ...themeParts, ...ownLayout() };
}

/** Change this device's layouts and save them. A part still the same as the theme's stays the theme's. */
export async function changeLayout(fn: (d: DeviceLayout) => DeviceLayout) {
  const own = ownLayout();
  const next = fn({ ...deviceLayout() });
  const keep: DeviceLayout = {};
  for (const [k, v] of Object.entries(next) as [keyof DeviceLayout, unknown][]) {
    if (v === undefined) continue;
    if (k in own || JSON.stringify(v) !== JSON.stringify(themeParts[k])) (keep as Record<string, unknown>)[k] = v;
  }
  await save({ ...doc, [device]: keep });
}

/** The profile's own look, or null for the app's. */
export function profileLook(): unknown {
  return doc.look ?? null;
}

export async function setProfileLook(look: unknown) {
  const next = { ...doc };
  if (look) next.look = look; else delete next.look;
  await save(next);
}

/** This profile's layouts as a theme file holds them ("Save as theme" with the layout). */
export function layoutsForTheme(): Record<string, Record<string, unknown>> {
  const out: Record<string, Record<string, unknown>> = {};
  for (const dev of ["desktop", "phone"] as const) {
    const d = dev === device ? deviceLayout() : (doc[dev] ?? {});
    const parts = Object.fromEntries(Object.entries(d).filter(([k, v]) =>
      ["dashboard", "today", "nav", "bottom", "details"].includes(k) && v !== undefined));
    if (Object.keys(parts).length) out[dev] = JSON.parse(JSON.stringify(parts));
  }
  return out;
}

/** The other kind of device's layout, if it has one (to copy to this one). */
export function otherDeviceLayout(): DeviceLayout | null {
  const d = doc[device === "phone" ? "desktop" : "phone"];
  return d && typeof d === "object" && Object.keys(d).length ? d : null;
}

/** Save `next`, stamping each part that changed with the time. */
async function save(next: LayoutDoc) {
  next.stamps = stampChanges(doc, next);
  doc = next;
  if (safeMode) return;
  await attempt(() => api.layoutSet(JSON.stringify(doc, null, 2)));
}

export function stampChanges(before: LayoutDoc, after: LayoutDoc, now = new Date().toISOString()): Record<string, string> {
  const stamps = { ...(before.stamps ?? {}), ...(after.stamps ?? {}) };
  const same = (a: unknown, b: unknown) => JSON.stringify(a) === JSON.stringify(b);
  for (const dev of ["desktop", "phone"] as const) {
    const a = (before[dev] ?? {}) as Record<string, unknown>;
    const b = (after[dev] ?? {}) as Record<string, unknown>;
    for (const part of new Set([...Object.keys(a), ...Object.keys(b)])) {
      if (/^[a-z]{1,24}$/.test(part) && !same(a[part], b[part])) stamps[`${dev}.${part}`] = now;
    }
  }
  if (!same(before.look, after.look)) stamps.look = now;
  return stamps;
}

/** The whole file as text, for Undo. */
export function layoutSnapshot(): string {
  return JSON.stringify(doc);
}

export async function restoreLayout(snapshot: string) {
  const back: LayoutDoc = JSON.parse(snapshot);
  // Going back is a change too: it must win over the undone state on other devices.
  back.stamps = { ...doc.stamps };
  await save(back);
  for (const fn of listeners) fn();
}

// ---- checking each part ----

/**
 * Keep the blocks that make sense: a known size, a unique id, settings that
 * are an object. Unknown types are kept (an addon may be off for now) and
 * shown as such, so turning an addon off never loses where its widget was.
 */
export function checkItems(input: unknown): WidgetItem[] | null {
  if (!Array.isArray(input)) return null;
  const seen = new Set<string>();
  const out: WidgetItem[] = [];
  for (const w of input.slice(0, MAX_WIDGETS)) {
    if (!w || typeof w !== "object") continue;
    const { id, type, size, config } = w as Record<string, unknown>;
    if (typeof id !== "string" || !id || id.length > 64 || seen.has(id) || typeof type !== "string" || !type || type.length > 120) continue;
    seen.add(id);
    out.push({
      id, type,
      size: size === "s" || size === "m" || size === "l" ? size : "s",
      config: config && typeof config === "object" && !Array.isArray(config) ? config as WidgetConfig : {},
    });
  }
  return out;
}

const strings = (v: unknown, max: number): string[] =>
  Array.isArray(v) ? [...new Set(v.filter((x): x is string => typeof x === "string" && x.length > 0 && x.length <= 80))].slice(0, max) : [];

export function navLayout(): NavLayout {
  const n = deviceLayout().nav as Partial<NavLayout> | undefined;
  const names: Record<string, string> = {};
  if (n?.names && typeof n.names === "object" && !Array.isArray(n.names)) {
    for (const [k, v] of Object.entries(n.names)) {
      if (typeof v === "string" && v.trim()) names[k] = v.trim().slice(0, 40);
    }
  }
  return { order: strings(n?.order, 50), hidden: strings(n?.hidden, 50), names };
}

export function bottomBar(fallback: string[]): string[] {
  const b = deviceLayout().bottom;
  return Array.isArray(b) ? strings(b, MAX_BOTTOM) : fallback;
}

export function detailsMode(): DetailsMode {
  return deviceLayout().details === "panel" ? "panel" : "popup";
}
