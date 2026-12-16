// The person's appearance: which theme, plus their own changes on top of it.
//
// This is the one place tend's look comes from. The Appearance page (and,
// later, Edit mode) change it through `updateAppearance`; it is saved as
// `appearance.json` and shown by writing a style sheet of CSS variables.
// Theme addons' CSS still loads after it, so it can override it as before.

import { api } from "./api";
import { onLayoutReplaced, profileLook, setProfileLook, setThemeLayouts } from "./layout";
import { safeMode } from "./safemode";
import { applyAccent } from "./theme";
import {
  BUILT_IN, checkTheme, DEFAULT_THEME, layer, resolve, Resolved, shownMode, themeCss, ThemeDoc,
} from "./theme-file";

/** What `appearance.json` holds. */
export interface Appearance {
  /** A built-in theme's id ("minimal") or a theme file's ("file:my-theme"). */
  base: string;
  /** The person's own changes on top of the theme. */
  changes: ThemeDoc;
}

export interface ThemeEntry {
  id: string;
  doc: ThemeDoc;
  builtIn: boolean;
  /** Parts of the file that were left out or changed. */
  notes: string[];
}

/** A file in the themes folder that couldn't be used at all. */
export interface BrokenTheme {
  file: string;
  error: string;
}

const APPEARANCE_VERSION = 1;
const BOOT_KEY = "tend.boot";

/** The look for the whole app (`appearance.json`). */
let appearance: Appearance = { base: DEFAULT_THEME, changes: {} };
/** The open profile's own look, if it has one (kept in its layout file). */
let own: Appearance | null = null;
/** The look in use: the profile's own, or the app's. */
const get = (): Appearance => own ?? appearance;
const set = (a: Appearance) => { if (own) own = a; else appearance = a; };
let themes: ThemeEntry[] = builtIns();
let broken: BrokenTheme[] = [];
let resolved: Resolved = resolve(BUILT_IN[DEFAULT_THEME]);
let profileColor = "#6b8afd";
/** Earlier states, for Undo. */
const undoStack: string[] = [];
let gesture = false;
let saveTimer: ReturnType<typeof setTimeout> | undefined;
let loadProblem: string | null = null;
const listeners = new Set<() => void>();

function builtIns(): ThemeEntry[] {
  return Object.entries(BUILT_IN).map(([id, doc]) => ({ id, doc, builtIn: true, notes: [] }));
}

/** The look as it is now, every part filled in. */
export function currentLook(): Resolved {
  return resolved;
}

export function currentAppearance(): Readonly<Appearance> {
  return get();
}

/** Whether the open profile has a look of its own. */
export const hasOwnLook = () => own !== null;

/** The open profile's own look from its layout file (null: the app's). Call when layouts load. */
export function useProfileLook(look: unknown) {
  const next = safeMode ? null : cleanAppearance(look);
  // Undo puts the layout file back with the look it already shows: nothing to do.
  if (JSON.stringify(next) === JSON.stringify(own)) return;
  clearTimeout(saveTimer);
  saveTimer = undefined;
  own = next;
  undoStack.length = 0;
  recompute();
}

/** Give the open profile its own look (starting as the app's), or go back to the app's. */
export async function setOwnLook(on: boolean) {
  own = on ? JSON.parse(JSON.stringify(appearance)) : null;
  undoStack.length = 0;
  recompute();
  await setProfileLook(own);
}

function cleanAppearance(raw: unknown): Appearance | null {
  if (!raw || typeof raw !== "object" || Array.isArray(raw)) return null;
  const r = raw as { base?: unknown; changes?: unknown };
  const base = typeof r.base === "string" && themes.some((t) => t.id === r.base) ? r.base : DEFAULT_THEME;
  try {
    return { base, changes: r.changes === undefined ? {} : checkTheme(r.changes, false).theme };
  } catch {
    return { base, changes: {} };
  }
}

export function installedThemes(): { themes: ThemeEntry[]; broken: BrokenTheme[] } {
  return { themes, broken };
}

/** A problem reading `appearance.json`, if there was one. */
export function appearanceLoadProblem(): string | null {
  return loadProblem;
}

export function canUndo(): boolean {
  return undoStack.length > 0;
}

/** Called after every change, e.g. to redraw the Appearance page. */
export function onAppearanceChange(fn: () => void): () => void {
  listeners.add(fn);
  return () => listeners.delete(fn);
}

function themeDoc(id: string): ThemeDoc {
  return themes.find((t) => t.id === id)?.doc ?? BUILT_IN[DEFAULT_THEME];
}

/** Read the appearance and the themes folder, and show them. */
export async function loadAppearance() {
  const [text, files] = await Promise.all([
    api.appearanceGet().catch(() => ""),
    api.themesList().catch(() => [] as { id: string; text: string }[]),
  ]);
  themes = builtIns();
  broken = [];
  for (const f of files) {
    try {
      const { theme, notes } = checkTheme(JSON.parse(f.text));
      themes.push({ id: `file:${f.id}`, doc: { ...theme, name: theme.name ?? f.id }, builtIn: false, notes });
    } catch (e) {
      broken.push({ file: `${f.id}.json`, error: e instanceof SyntaxError ? `It isn't valid JSON (${e.message}).` : String((e as Error).message ?? e) });
    }
  }
  loadProblem = null;
  appearance = { base: DEFAULT_THEME, changes: {} };
  // Safe mode: the default look; appearance.json is left as it is.
  if (text.trim() && !safeMode) {
    try {
      const raw = JSON.parse(text);
      const base = typeof raw.base === "string" ? raw.base : DEFAULT_THEME;
      appearance.base = themes.some((t) => t.id === base) ? base : DEFAULT_THEME;
      if (appearance.base !== base) loadProblem = `The theme you used ("${base}") is gone, so tend is using Minimal.`;
      appearance.changes = raw.changes === undefined ? {} : checkTheme(raw.changes, false).theme;
    } catch {
      loadProblem = "Your appearance settings couldn't be read, so tend is using its default look.";
    }
  }
  recompute();
}

function recompute() {
  const a = get();
  resolved = resolve(layer(themeDoc(a.base), a.changes));
  setThemeLayouts(resolved.layouts);
  apply();
  for (const fn of listeners) fn();
}

/** The open profile's color, used as the accent unless the look sets its own. */
export function setProfileColor(color: string) {
  profileColor = color;
  applyAccent(resolved.accent ?? profileColor);
}

const systemDark = () => matchMedia("(prefers-color-scheme: dark)").matches;

/** Show the current look: its style sheet, mode and layout. Call again when the system's mode changes. */
export function apply() {
  const root = document.documentElement;
  const mode = shownMode(resolved, systemDark());
  root.dataset.mode = mode;
  root.dataset.sidebar = resolved.layout.sidebar;
  root.dataset.density = resolved.density;
  let style = document.getElementById("tend-theme") as HTMLStyleElement | null;
  if (!style) {
    style = document.createElement("style");
    style.id = "tend-theme";
  }
  // Before any theme addon's CSS, so addons still override tend's colors.
  const firstAddon = document.head.querySelector("style[data-addon]");
  if (firstAddon) document.head.insertBefore(style, firstAddon);
  else if (style.parentNode !== document.head || style.nextElementSibling) document.head.append(style);
  style.textContent = themeCss(resolved, mode);
  applyAccent(resolved.accent ?? profileColor);
  // So the next start shows this look from the first frame (see index.html).
  if (!safeMode) try {
    localStorage.setItem(BOOT_KEY, JSON.stringify({
      mode: resolved.mode, light: themeCss(resolved, "light"), dark: themeCss(resolved, "dark"),
      attrs: { "data-sidebar": resolved.layout.sidebar, "data-density": resolved.density },
    }));
  } catch { /* storage full or off: the look still applies once tend has started */ }
}

/**
 * Change the appearance and show it at once; it's saved a moment later.
 * Several calls in one gesture (dragging a slider) make one Undo step: call
 * `endGesture` when the gesture ends.
 */
export function updateAppearance(change: (a: Appearance) => void) {
  if (!gesture) undoStack.push(JSON.stringify(get()));
  if (undoStack.length > 50) undoStack.shift();
  gesture = true;
  const next: Appearance = JSON.parse(JSON.stringify(get()));
  change(next);
  set({
    base: themes.some((t) => t.id === next.base) ? next.base : DEFAULT_THEME,
    changes: checkTheme(next.changes, false).theme,
  });
  recompute();
  scheduleSave();
}

/** End a gesture, so the next change is a new Undo step. */
export function endGesture() {
  gesture = false;
}

export function undoAppearance() {
  const prev = undoStack.pop();
  if (!prev) return;
  gesture = false;
  set(JSON.parse(prev));
  recompute();
  scheduleSave();
}

/** Put back an appearance from `JSON.stringify(currentAppearance())` (Edit mode's Undo). */
export function restoreAppearance(json: string) {
  gesture = false;
  const a = JSON.parse(json) as Appearance;
  set({ base: themes.some((t) => t.id === a.base) ? a.base : DEFAULT_THEME, changes: checkTheme(a.changes, false).theme });
  recompute();
  scheduleSave();
}

/** Use another theme. Its colors replace any colors you changed; your other changes stay. */
export function chooseTheme(id: string) {
  updateAppearance((a) => {
    a.base = id;
    delete a.changes.colors;
  });
  endGesture();
}

function scheduleSave() {
  clearTimeout(saveTimer);
  saveTimer = setTimeout(saveNow, 250);
}

/** Save now (e.g. before the window closes). */
export async function saveNow() {
  clearTimeout(saveTimer);
  saveTimer = undefined;
  // Safe mode changes nothing on disk.
  if (safeMode) return;
  try {
    if (own) {
      await setProfileLook(own);
      return;
    }
    // When it changed, so the newest look wins on the person's other devices.
    const text = JSON.stringify({ tend_appearance: APPEARANCE_VERSION, ...appearance, updated: new Date().toISOString() }, null, 2);
    await api.appearanceSet(text);
  } catch (e) {
    // The look still shows; say why it wasn't kept.
    const { toast } = await import("./dom");
    toast(`Couldn't save your appearance: ${e}`);
  }
}

/** Save a change that is still waiting (before another profile's layouts load). */
export async function flushAppearance() {
  if (saveTimer) await saveNow();
}

// Each profile's layout file says whether it has a look of its own.
onLayoutReplaced(() => useProfileLook(profileLook()));

addEventListener("pagehide", () => { if (saveTimer) saveNow(); });

/** Add a theme file to the themes folder and reload the list. Returns its id. */
export async function addThemeFile(fileId: string, doc: ThemeDoc): Promise<string> {
  await api.themeWrite(fileId, JSON.stringify(doc, null, 2));
  const keep = JSON.stringify(appearance);
  const keepOwn = JSON.stringify(own);
  await loadAppearance();
  appearance = JSON.parse(keep);
  own = JSON.parse(keepOwn);
  recompute();
  return `file:${fileId}`;
}

/** Remove a theme file. If it was in use, Minimal takes its place. */
export async function removeThemeFile(id: string) {
  await api.themeDelete(id.replace(/^file:/, ""));
  const keep: Appearance = JSON.parse(JSON.stringify(appearance));
  if (keep.base === id) keep.base = DEFAULT_THEME;
  const keepOwn: Appearance | null = own && { ...own, base: own.base === id ? DEFAULT_THEME : own.base };
  await loadAppearance();
  appearance = keep;
  own = keepOwn;
  recompute();
  scheduleSave();
}

/** Back to tend's default look. Nothing else (tasks, profiles, settings) changes. */
export function resetAppearance() {
  updateAppearance((a) => {
    a.base = DEFAULT_THEME;
    a.changes = {};
  });
  endGesture();
}
