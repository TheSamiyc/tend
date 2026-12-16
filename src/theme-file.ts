// tend's theme files: what they may contain, how they're checked, and how a
// theme becomes CSS. See docs/THEMES.md for the format.
//
// Everything here is pure (no DOM, no backend), so a theme can be checked
// anywhere: when it is imported, read from the themes folder, or changed on
// the Appearance page. Nothing a theme says can make tend unreadable: values
// out of range are clamped or dropped, and colors that would be hard to read
// are moved until they meet WCAG AA.

import { AA, contrast, hex, mix, parseColor, Rgb } from "./theme";

/** The theme format version this tend writes. Newer ones load what they can. */
export const THEME_VERSION = 1;

export type Mode = "light" | "dark" | "system";
export type Density = "compact" | "comfortable" | "roomy";
export type SidebarSide = "left" | "right";

/** The six public colors. Everything else is drawn from them. */
export interface Palette {
  bg: string;
  panel: string;
  line: string;
  text: string;
  muted: string;
  danger: string;
}
export const PALETTE_KEYS: (keyof Palette)[] = ["bg", "panel", "line", "text", "muted", "danger"];
export const PALETTE_LABELS: Record<keyof Palette, string> = {
  bg: "Background", panel: "Sidebar and panels", line: "Dividers", text: "Text", muted: "Secondary text", danger: "Warnings and delete",
};

/** Views tend can open to. */
export const START_PAGES = [
  ["dashboard", "Dashboard"], ["today", "Today"], ["upcoming", "Upcoming"], ["all", "All tasks"], ["calendar", "Calendar"], ["habits", "Habits"],
  ["goals", "Goals"], ["notes", "Notes"], ["time", "Time"], ["insights", "Insights"], ["assistant", "Assistant"],
] as const;
export type StartPage = typeof START_PAGES[number][0];

/** Font choices that need no font file: each is a list of fonts most systems have. */
export const FONTS = {
  system: { label: "System", stack: 'system-ui, -apple-system, "Segoe UI", Roboto, sans-serif' },
  legible: { label: "Wide and legible", stack: '"Atkinson Hyperlegible", Verdana, Tahoma, "DejaVu Sans", sans-serif' },
  serif: { label: "Serif", stack: '"Iowan Old Style", "Palatino Linotype", Palatino, Georgia, "Noto Serif", serif' },
  rounded: { label: "Rounded", stack: 'ui-rounded, "SF Pro Rounded", Nunito, "Varela Round", system-ui, sans-serif' },
  mono: { label: "Monospace", stack: 'ui-monospace, "Cascadia Mono", Consolas, "Roboto Mono", monospace' },
} as const;
export type FontKey = keyof typeof FONTS;

export const LIMITS = {
  fontSize: { min: 12, max: 22, default: 14 },
  radius: { min: 0, max: 20, default: 8 },
  /** An element kind's text size, in percent of the base size. */
  scale: { min: 80, max: 160, default: 100 },
};

/**
 * Kinds of element whose look can be changed on their own (from Edit mode, or
 * a theme's "elements"): a change applies to every element of that kind.
 */
export const ELEMENTS = {
  headings: { label: "Headings", selector: "main h1, main h2, main h3, .widget-head h2", color: true, radius: false },
  sidebar: { label: "Sidebar", selector: ".sidebar, .bottom-bar", color: true, radius: true },
  tasks: { label: "Task and habit rows", selector: ".task-list, .widget-list, .habit-list", color: true, radius: true },
  widgets: { label: "Widgets and cards", selector: ".widget, .chart-card, .tile, .today-block", color: true, radius: true },
  buttons: { label: "Buttons", selector: "button.primary, button.ghost", color: false, radius: true },
} as const;
export type ElementKind = keyof typeof ELEMENTS;
export const ELEMENT_KINDS = Object.keys(ELEMENTS) as ElementKind[];

/** How one kind of element differs from the rest. Every part is optional. */
export interface ElementStyle {
  font?: string;
  /** Text size in percent of the base size. */
  size?: number;
  /** Text color; moved until it reads on the background and panels, in each mode. */
  color?: string;
  radius?: number;
}

/**
 * A theme as written in a file, or the person's own changes on top of one.
 * Every part is optional; what's missing comes from the theme underneath and,
 * in the end, from tend's defaults.
 */
export interface ThemeDoc {
  tend_theme?: number;
  name?: string;
  author?: string;
  description?: string;
  mode?: Mode;
  colors?: { light?: Partial<Palette>; dark?: Partial<Palette> };
  /** A color for buttons and highlights, instead of the open profile's color. */
  accent?: string | null;
  font?: { family?: string; size?: number };
  shape?: { radius?: number };
  density?: Density;
  layout?: { sidebar?: SidebarSide; start?: StartPage };
  elements?: Partial<Record<ElementKind, ElementStyle>>;
  /** Where things are, per kind of device, as in a profile's layout file. Used where the profile hasn't arranged that part itself. */
  layouts?: ThemeLayouts;
}

export type LayoutPart = "dashboard" | "today" | "nav" | "bottom" | "details";
export const LAYOUT_PARTS: LayoutPart[] = ["dashboard", "today", "nav", "bottom", "details"];
export type ThemeLayouts = Partial<Record<"desktop" | "phone", Partial<Record<LayoutPart, unknown>>>>;
/** A theme's layouts can't be bigger than this (as JSON). */
const MAX_LAYOUTS = 64 * 1024;

/** A theme with every part filled in, ready to show. */
export interface Resolved {
  name: string;
  mode: Mode;
  palettes: { light: Palette; dark: Palette };
  accent: string | null;
  font: { family: string; size: number };
  radius: number;
  density: Density;
  layout: { sidebar: SidebarSide; start: StartPage };
  /** Per kind of element; colors already readable, per mode. */
  elements: Partial<Record<ElementKind, { font?: string; size?: number; radius?: number; color?: { light: string; dark: string } }>>;
  /** Parts are checked when used (src/layout.ts), like a profile's own. */
  layouts: ThemeLayouts;
  /** Colors that were changed so they stay readable, in plain words. */
  fixes: string[];
}

// ---- built-in themes ----

const MINIMAL: Required<Pick<ThemeDoc, "colors">>["colors"] = {
  light: { bg: "#fbfbfa", panel: "#f3f3f1", line: "#e4e4e0", text: "#1d1d1b", muted: "#696963", danger: "#c8372d" },
  dark: { bg: "#18181a", panel: "#202023", line: "#2f2f33", text: "#ececea", muted: "#9a9a94", danger: "#ff6b5e" },
};

export const BUILT_IN: Record<string, ThemeDoc> = {
  minimal: {
    tend_theme: 1, name: "Minimal", description: "tend's own look: calm, plain and quiet.",
    colors: MINIMAL,
  },
  paper: {
    tend_theme: 1, name: "Paper", description: "Warm off-white, like a notebook.",
    colors: {
      light: { bg: "#fbf8f1", panel: "#f2ede1", line: "#e5ddcc", text: "#2a2620", muted: "#685f52", danger: "#b3361f" },
      dark: { bg: "#1d1b17", panel: "#25221d", line: "#37332b", text: "#eee7da", muted: "#a59c8c", danger: "#ff7a5c" },
    },
    font: { family: "serif" },
  },
  slate: {
    tend_theme: 1, name: "Slate", description: "Cool blue-grays with a little more structure.",
    colors: {
      light: { bg: "#f8fafc", panel: "#edf1f6", line: "#dbe2ea", text: "#151e29", muted: "#576474", danger: "#c42f3a" },
      dark: { bg: "#11161e", panel: "#171e28", line: "#263040", text: "#e5eaf1", muted: "#94a1b3", danger: "#ff6b72" },
    },
    shape: { radius: 6 },
  },
  contrast: {
    tend_theme: 1, name: "High contrast", description: "Black and white, strong edges, larger text.",
    colors: {
      light: { bg: "#ffffff", panel: "#f0f0f0", line: "#6e6e6e", text: "#000000", muted: "#333333", danger: "#a8001c" },
      dark: { bg: "#000000", panel: "#0f0f0f", line: "#9a9a9a", text: "#ffffff", muted: "#d6d6d6", danger: "#ff8f85" },
    },
    font: { size: 16, family: "legible" },
  },
};
export const DEFAULT_THEME = "minimal";

/** The colors tend draws for each mode that themes don't set. */
const MODE_EXTRAS: Record<"light" | "dark", Record<string, string>> = {
  light: {
    "--series-1": "#257de0", "--series-2": "#f47230", "--priority-1": "#2f8a52", "--priority-2": "#b07714",
    "--scrim": "#0006", "--shadow-sm": "0 1px 2px #0000000f, 0 2px 8px #0000000d", "--shadow-lg": "0 20px 60px #0004",
  },
  dark: {
    "--series-1": "#338ced", "--series-2": "#e76624", "--priority-1": "#4aa36c", "--priority-2": "#e5a92b",
    "--scrim": "#0009", "--shadow-sm": "0 1px 2px #0006", "--shadow-lg": "0 20px 60px #000a",
  },
};

// ---- checking ----

export interface Checked {
  /** Only the parts that could be used. */
  theme: ThemeDoc;
  /** What was left out or changed, in plain words. */
  notes: string[];
}

const isObj = (v: unknown): v is Record<string, unknown> => typeof v === "object" && v !== null && !Array.isArray(v);

/** `#rrggbb`, or null. Only hex is accepted, so a theme can't smuggle other CSS in. */
export function cleanColor(v: unknown): string | null {
  if (typeof v !== "string" || !/^#([0-9a-f]{3}|[0-9a-f]{6})$/i.test(v.trim())) return null;
  return hex(parseColor(v.trim())!);
}

/** A font key, or a font's own name (letters, digits, spaces, dots, dashes). */
export function cleanFont(v: unknown): string | null {
  if (typeof v !== "string") return null;
  const s = v.trim();
  if (s in FONTS) return s;
  return /^[\p{L}\p{N} ._'-]{1,60}$/u.test(s) ? s : null;
}

function cleanText(v: unknown, max: number): string | undefined {
  return typeof v === "string" && v.trim() ? v.trim().slice(0, max) : undefined;
}

/**
 * Check a theme (parsed JSON). `whole` is true for a theme file, which must
 * say it is one; the person's changes on top of a theme are checked with
 * `whole` false. Throws only when nothing in it can be used.
 */
export function checkTheme(input: unknown, whole = true): Checked {
  if (!isObj(input)) throw new Error("A theme must be a JSON object, like { \"tend_theme\": 1, ... }.");
  const notes: string[] = [];
  const out: ThemeDoc = {};
  const known = new Set(["tend_theme", "name", "author", "description", "mode", "colors", "accent", "font", "shape", "density", "layout", "elements", "layouts", "$schema"]);

  if (whole) {
    const v = input.tend_theme;
    if (typeof v !== "number" || !Number.isInteger(v) || v < 1) {
      throw new Error("This isn't a tend theme: it needs \"tend_theme\": 1 at the top.");
    }
    if (v > THEME_VERSION) notes.push(`It was made for a newer tend (format ${v}); parts this version doesn't know are left out.`);
    out.tend_theme = THEME_VERSION;
  }
  const name = cleanText(input.name, 60);
  if (name) out.name = name;
  const author = cleanText(input.author, 80);
  if (author) out.author = author;
  const description = cleanText(input.description, 300);
  if (description) out.description = description;

  if (input.mode !== undefined) {
    if (input.mode === "light" || input.mode === "dark" || input.mode === "system") out.mode = input.mode;
    else notes.push(`"mode" must be "light", "dark" or "system".`);
  }

  if (input.colors !== undefined) {
    if (!isObj(input.colors)) notes.push(`"colors" must be an object with "light" and/or "dark".`);
    else {
      for (const [mode, pal] of Object.entries(input.colors)) {
        if (mode !== "light" && mode !== "dark") { notes.push(`"colors.${mode}" isn't a mode; use "light" or "dark".`); continue; }
        if (!isObj(pal)) { notes.push(`"colors.${mode}" must be an object of colors.`); continue; }
        const p: Partial<Palette> = {};
        for (const [k, c] of Object.entries(pal)) {
          if (!PALETTE_KEYS.includes(k as keyof Palette)) { notes.push(`"colors.${mode}.${k}" isn't a color tend uses.`); continue; }
          const clean = cleanColor(c);
          if (clean) p[k as keyof Palette] = clean;
          else notes.push(`"colors.${mode}.${k}" must be a hex color like "#1d1d1b".`);
        }
        if (Object.keys(p).length) (out.colors ??= {})[mode] = p;
      }
    }
  }

  if (input.accent !== undefined) {
    if (input.accent === null) out.accent = null;
    else {
      const c = cleanColor(input.accent);
      if (c) out.accent = c;
      else notes.push(`"accent" must be a hex color, or null for the profile's color.`);
    }
  }

  if (input.font !== undefined) {
    if (!isObj(input.font)) notes.push(`"font" must be an object.`);
    else {
      const f: ThemeDoc["font"] = {};
      if (input.font.family !== undefined) {
        const fam = cleanFont(input.font.family);
        if (fam) f.family = fam;
        else notes.push(`"font.family" must be one of ${Object.keys(FONTS).join(", ")} or a font's name.`);
      }
      if (input.font.size !== undefined) {
        const n = Number(input.font.size);
        if (typeof input.font.size !== "number" || !Number.isFinite(n)) notes.push(`"font.size" must be a number.`);
        else {
          f.size = clamp(Math.round(n), LIMITS.fontSize.min, LIMITS.fontSize.max);
          if (f.size !== n) notes.push(`Text size ${n} was changed to ${f.size} (tend allows ${LIMITS.fontSize.min} to ${LIMITS.fontSize.max}).`);
        }
      }
      if (Object.keys(f).length) out.font = f;
    }
  }

  if (input.shape !== undefined) {
    const r = isObj(input.shape) ? input.shape.radius : undefined;
    if (typeof r === "number" && Number.isFinite(r)) {
      out.shape = { radius: clamp(Math.round(r), LIMITS.radius.min, LIMITS.radius.max) };
      if (out.shape.radius !== r) notes.push(`Roundness ${r} was changed to ${out.shape.radius} (tend allows ${LIMITS.radius.min} to ${LIMITS.radius.max}).`);
    } else notes.push(`"shape.radius" must be a number of pixels.`);
  }

  if (input.density !== undefined) {
    if (input.density === "compact" || input.density === "comfortable" || input.density === "roomy") out.density = input.density;
    else notes.push(`"density" must be "compact", "comfortable" or "roomy".`);
  }

  if (input.layout !== undefined) {
    if (!isObj(input.layout)) notes.push(`"layout" must be an object.`);
    else {
      const l: ThemeDoc["layout"] = {};
      for (const k of Object.keys(input.layout)) {
        if (k !== "sidebar" && k !== "start") notes.push(`"layout.${k}" isn't something this tend can arrange yet.`);
      }
      const side = input.layout.sidebar;
      if (side === "left" || side === "right") l.sidebar = side;
      else if (side !== undefined) notes.push(`"layout.sidebar" must be "left" or "right".`);
      const start = input.layout.start;
      if (START_PAGES.some(([id]) => id === start)) l.start = start as StartPage;
      else if (start !== undefined) notes.push(`"layout.start" must be one of ${START_PAGES.map(([id]) => id).join(", ")}.`);
      if (Object.keys(l).length) out.layout = l;
    }
  }

  if (input.elements !== undefined) {
    if (!isObj(input.elements)) notes.push(`"elements" must be an object.`);
    else {
      const els: NonNullable<ThemeDoc["elements"]> = {};
      for (const [kind, raw] of Object.entries(input.elements)) {
        if (!(kind in ELEMENTS)) { notes.push(`"elements.${kind}" isn't a kind of element; use ${ELEMENT_KINDS.join(", ")}.`); continue; }
        const k = kind as ElementKind;
        if (!isObj(raw)) { notes.push(`"elements.${k}" must be an object.`); continue; }
        const e: ElementStyle = {};
        for (const key of Object.keys(raw)) {
          if (!["font", "size", "color", "radius"].includes(key)) notes.push(`"elements.${k}.${key}" isn't something tend can change.`);
        }
        if (raw.font !== undefined) {
          const f = cleanFont(raw.font);
          if (f) e.font = f; else notes.push(`"elements.${k}.font" must be one of ${Object.keys(FONTS).join(", ")} or a font's name.`);
        }
        if (raw.size !== undefined) {
          if (typeof raw.size !== "number" || !Number.isFinite(raw.size)) notes.push(`"elements.${k}.size" must be a percent, like 120.`);
          else {
            e.size = clamp(Math.round(raw.size), LIMITS.scale.min, LIMITS.scale.max);
            if (e.size !== raw.size) notes.push(`"elements.${k}.size" ${raw.size} was changed to ${e.size} (tend allows ${LIMITS.scale.min} to ${LIMITS.scale.max}).`);
          }
        }
        if (raw.color !== undefined) {
          const c = ELEMENTS[k].color ? cleanColor(raw.color) : null;
          if (c) e.color = c;
          else notes.push(ELEMENTS[k].color ? `"elements.${k}.color" must be a hex color like "#1d1d1b".` : `"elements.${k}" can't have its own color.`);
        }
        if (raw.radius !== undefined) {
          if (!ELEMENTS[k].radius) notes.push(`"elements.${k}" can't have its own roundness.`);
          else if (typeof raw.radius !== "number" || !Number.isFinite(raw.radius)) notes.push(`"elements.${k}.radius" must be a number of pixels.`);
          else e.radius = clamp(Math.round(raw.radius), LIMITS.radius.min, LIMITS.radius.max);
        }
        if (Object.keys(e).length) els[k] = e;
      }
      if (Object.keys(els).length) out.elements = els;
    }
  }

  if (input.layouts !== undefined) {
    const layouts = checkLayouts(input.layouts, notes);
    if (layouts) out.layouts = layouts;
  }

  for (const k of Object.keys(input)) if (!known.has(k)) notes.push(`"${k}" isn't part of a tend theme, so it was left out.`);
  return { theme: out, notes };
}

/** The outline of a theme's "layouts"; what's inside each part is checked when it is used. */
function checkLayouts(raw: unknown, notes: string[]): ThemeLayouts | null {
  if (!isObj(raw)) { notes.push(`"layouts" must be an object with "desktop" and/or "phone".`); return null; }
  let size = 0;
  try { size = JSON.stringify(raw).length; } catch { size = Infinity; }
  if (size > MAX_LAYOUTS) { notes.push(`"layouts" is too big (over ${MAX_LAYOUTS / 1024} KB), so it was left out.`); return null; }
  const out: ThemeLayouts = {};
  for (const [dev, parts] of Object.entries(raw)) {
    if (dev !== "desktop" && dev !== "phone") { notes.push(`"layouts.${dev}" isn't a kind of device; use "desktop" or "phone".`); continue; }
    if (!isObj(parts)) { notes.push(`"layouts.${dev}" must be an object.`); continue; }
    const d: Partial<Record<LayoutPart, unknown>> = {};
    for (const [part, value] of Object.entries(parts)) {
      if (!LAYOUT_PARTS.includes(part as LayoutPart)) { notes.push(`"layouts.${dev}.${part}" isn't something a theme can arrange; use ${LAYOUT_PARTS.join(", ")}.`); continue; }
      d[part as LayoutPart] = JSON.parse(JSON.stringify(value));
    }
    if (Object.keys(d).length) out[dev] = d;
  }
  return Object.keys(out).length ? out : null;
}

const clamp = (n: number, lo: number, hi: number) => Math.min(hi, Math.max(lo, n));

// ---- combining and resolving ----

/** `over` on top of `under`: each part of `over` that is set wins. */
export function layer(under: ThemeDoc, over: ThemeDoc): ThemeDoc {
  const out: ThemeDoc = { ...under, ...over };
  if (under.colors || over.colors) {
    out.colors = {
      light: { ...under.colors?.light, ...over.colors?.light },
      dark: { ...under.colors?.dark, ...over.colors?.dark },
    };
  }
  if (under.font || over.font) out.font = { ...under.font, ...over.font };
  if (under.shape || over.shape) out.shape = { ...under.shape, ...over.shape };
  if (under.layout || over.layout) out.layout = { ...under.layout, ...over.layout };
  if (under.layouts || over.layouts) {
    out.layouts = {};
    for (const dev of ["desktop", "phone"] as const) {
      const d = { ...under.layouts?.[dev], ...over.layouts?.[dev] };
      if (Object.keys(d).length) out.layouts[dev] = d;
    }
  }
  if (under.elements || over.elements) {
    const els: NonNullable<ThemeDoc["elements"]> = {};
    for (const k of ELEMENT_KINDS) {
      const e = { ...under.elements?.[k], ...over.elements?.[k] };
      if (Object.keys(e).length) els[k] = e;
    }
    out.elements = els;
  }
  return out;
}

/**
 * Fill in every part of a theme and make its colors readable. A theme that
 * gives only one mode's colors looks the same in both modes.
 */
export function resolve(doc: ThemeDoc): Resolved {
  const fixes: string[] = [];
  const light = doc.colors?.light ?? {};
  const dark = doc.colors?.dark ?? {};
  const hasLight = Object.keys(light).length > 0;
  const hasDark = Object.keys(dark).length > 0;
  const fill = (mode: "light" | "dark" | null): Palette => {
    const from = mode ?? (hasLight ? "light" : "dark");
    return readable({ ...(MINIMAL[from] as Palette), ...(from === "light" ? light : dark) }, mode, fixes);
  };
  // A theme that only gives one mode's colors uses them in both modes.
  const single = hasLight !== hasDark ? fill(null) : null;
  const palettes = { light: single ?? fill("light"), dark: single ?? fill("dark") };
  const family = doc.font?.family && cleanFont(doc.font.family) ? doc.font.family : "system";
  const elements: Resolved["elements"] = {};
  for (const k of ELEMENT_KINDS) {
    const e = doc.elements?.[k];
    if (!e) continue;
    const r: Resolved["elements"][ElementKind] = {};
    if (e.font && cleanFont(e.font)) r.font = e.font;
    if (typeof e.size === "number") r.size = clamp(e.size, LIMITS.scale.min, LIMITS.scale.max);
    if (typeof e.radius === "number" && ELEMENTS[k].radius) r.radius = clamp(e.radius, LIMITS.radius.min, LIMITS.radius.max);
    const c = e.color && ELEMENTS[k].color ? parseColor(e.color) : null;
    if (c) {
      const fix = (m: "light" | "dark") => {
        const p = palettes[m];
        const bgs = [parseColor(p.bg)!, parseColor(p.panel)!];
        if (bgs.every((b) => contrast(c, b) >= AA)) return hex(c);
        const fixed = hex(strengthen(c, bgs, AA));
        fixes.push(`${ELEMENTS[k].label} text in ${m} mode was ${isDark(p) ? "lightened" : "darkened"} (${hex(c)} → ${fixed}) so it reads on the background.`);
        return fixed;
      };
      r.color = { light: fix("light"), dark: fix("dark") };
    }
    if (Object.keys(r).length) elements[k] = r;
  }
  return {
    name: doc.name ?? "Untitled theme",
    mode: doc.mode ?? "system",
    palettes,
    accent: doc.accent ?? null,
    font: { family, size: clamp(doc.font?.size ?? LIMITS.fontSize.default, LIMITS.fontSize.min, LIMITS.fontSize.max) },
    radius: clamp(doc.shape?.radius ?? LIMITS.radius.default, LIMITS.radius.min, LIMITS.radius.max),
    density: doc.density ?? "comfortable",
    layout: { sidebar: doc.layout?.sidebar ?? "left", start: doc.layout?.start ?? "dashboard" },
    elements,
    layouts: doc.layouts ?? {},
    fixes: [...new Set(fixes)],
  };
}

const BLACK: Rgb = [0, 0, 0];
const WHITE: Rgb = [255, 255, 255];

/** Move `fg` toward black or white, whichever reads on `bgs`, until it meets `ratio` on all of them. */
function strengthen(fg: Rgb, bgs: Rgb[], ratio: number): Rgb {
  const darkBg = bgs.reduce((s, b) => s + contrast(b, BLACK) - contrast(b, WHITE), 0) < 0;
  const toward = darkBg ? WHITE : BLACK;
  for (let t = 0; t <= 1.0001; t += 0.02) {
    // Rounded to a hex color first, so the color as written still meets the ratio.
    const c = parseColor(hex(mix(fg, toward, t)))!;
    if (bgs.every((b) => contrast(c, b) >= ratio)) return c;
  }
  return toward;
}

const WORDS: Record<keyof Palette, string> = {
  bg: "background", panel: "panel", line: "divider", text: "Text", muted: "Secondary text", danger: "Warning color",
};

/** The palette with text, secondary text and warnings readable (4.5:1) on the background and panels. */
function readable(p: Palette, mode: "light" | "dark" | null, fixes: string[]): Palette {
  const bg = parseColor(p.bg)!;
  const panel = parseColor(p.panel)!;
  const out = { ...p };
  for (const k of ["text", "muted", "danger"] as const) {
    const fg = parseColor(p[k])!;
    if (contrast(fg, bg) >= AA && contrast(fg, panel) >= AA) continue;
    out[k] = hex(strengthen(fg, [bg, panel], AA));
    fixes.push(`${WORDS[k]}${mode ? ` in ${mode} mode` : ""} was ${isDark(p) ? "lightened" : "darkened"} (${p[k]} → ${out[k]}) so it reads on the background.`);
  }
  return out;
}

/** How much of the text color field borders need so they stand out 3:1 from the background. */
export function borderMix(p: Palette): number {
  const text = parseColor(p.text)!;
  const bg = parseColor(p.bg)!;
  for (let pct = 42; pct <= 100; pct += 2) {
    if (contrast(mix(bg, text, pct / 100), bg) >= 3) return pct;
  }
  return 100;
}

/** The CSS font list for a font key or name. */
export function fontStack(family: string): string {
  if (family in FONTS) return FONTS[family as FontKey].stack;
  return `"${family.replace(/["\\]/g, "")}", ${FONTS.system.stack}`;
}

/** Spacing and control sizes for each density. Controls never go under 32px (44px on touch). */
const DENSITY: Record<Density, { space: number; control: number }> = {
  compact: { space: 0.75, control: 1 },
  comfortable: { space: 1, control: 1 },
  roomy: { space: 1.25, control: 1.25 },
};

/** The light or dark mode actually shown, given the system's. */
export function shownMode(r: Resolved, systemDark: boolean): "light" | "dark" {
  return r.mode === "system" ? (systemDark ? "dark" : "light") : r.mode;
}

/** Whether a palette is light text on a dark background. */
export function isDark(p: Palette): boolean {
  const bg = parseColor(p.bg)!;
  return contrast(bg, WHITE) > contrast(bg, BLACK);
}

/** The CSS variables for a resolved theme in one mode. */
export function themeVars(r: Resolved, mode: "light" | "dark"): Record<string, string> {
  const p = r.palettes[mode];
  const d = DENSITY[r.density];
  const vars: Record<string, string> = {
    "--bg": p.bg, "--panel": p.panel, "--line": p.line, "--text": p.text, "--muted": p.muted, "--danger": p.danger,
    "--border-mix": `${borderMix(p)}%`,
    ...MODE_EXTRAS[isDark(p) ? "dark" : "light"],
    "--font": fontStack(r.font.family),
    "--font-size": `${r.font.size}px`,
    "--radius": `${r.radius}px`,
    "--density": String(d.space),
    "--control-size": `${Math.round((r.font.size * 32) / 14 * d.control)}px`,
    "color-scheme": isDark(p) ? "dark" : "light",
  };
  return vars;
}

/** Sizes that follow the text size, set again inside an element kind with its own size. */
const TEXT_VARS = "--text-2xs: calc(var(--font-size) * 11 / 14); --text-xs: calc(var(--font-size) * 12 / 14); " +
  "--text-sm: calc(var(--font-size) * 13 / 14); --text-base: var(--font-size); --text-lg: calc(var(--font-size) * 16 / 14); " +
  "--text-xl: calc(var(--font-size) * 18 / 14); --text-2xl: calc(var(--font-size) * 22 / 14); " +
  "--icon: max(var(--icon-min), calc(var(--font-size) * 18 / 14));";

/** The rules for element kinds with their own look. */
export function elementCss(r: Resolved, mode: "light" | "dark"): string {
  const out: string[] = [];
  for (const k of ELEMENT_KINDS) {
    const e = r.elements[k];
    if (!e) continue;
    const decl: string[] = [];
    if (e.font) decl.push(`--font: ${fontStack(e.font)}; font-family: var(--font);`);
    if (e.size && e.size !== 100) decl.push(`--font-size: ${Math.round(r.font.size * e.size) / 100}px; ${TEXT_VARS} font-size: var(--font-size);`);
    if (e.color) decl.push(`--text: ${e.color[mode]}; color: var(--text);`);
    if (e.radius !== undefined) decl.push(`--radius: ${e.radius}px; --radius-sm: max(0px, calc(var(--radius) - 2px)); --radius-lg: calc(var(--radius) + 4px);`);
    if (decl.length) out.push(`${ELEMENTS[k].selector} { ${decl.join(" ")} }`);
  }
  return out.join("\n");
}

/** The style sheet for a resolved theme in one mode. */
export function themeCss(r: Resolved, mode: "light" | "dark"): string {
  const els = elementCss(r, mode);
  return `:root {\n${Object.entries(themeVars(r, mode)).map(([k, v]) => `  ${k}: ${v};`).join("\n")}\n}\n${els ? `${els}\n` : ""}`;
}

/** The theme as a file: every part written out, so it looks the same anywhere. */
export function toFile(r: Resolved, meta: { name: string; author?: string; description?: string }, layouts?: ThemeLayouts): ThemeDoc {
  return {
    tend_theme: THEME_VERSION,
    name: meta.name,
    ...(meta.author ? { author: meta.author } : {}),
    ...(meta.description ? { description: meta.description } : {}),
    mode: r.mode,
    colors: { light: { ...r.palettes.light }, dark: { ...r.palettes.dark } },
    accent: r.accent,
    font: { ...r.font },
    shape: { radius: r.radius },
    density: r.density,
    layout: { ...r.layout },
    ...(Object.keys(r.elements).length ? { elements: fileElements(r) } : {}),
    ...(layouts && Object.keys(layouts).length ? { layouts } : {}),
  };
}

/** Element styles as written in a file: one color (the light one, as the person chose it, is fixed again on load). */
function fileElements(r: Resolved): NonNullable<ThemeDoc["elements"]> {
  const out: NonNullable<ThemeDoc["elements"]> = {};
  for (const k of ELEMENT_KINDS) {
    const e = r.elements[k];
    if (!e) continue;
    out[k] = { ...(e.font ? { font: e.font } : {}), ...(e.size ? { size: e.size } : {}), ...(e.radius !== undefined ? { radius: e.radius } : {}), ...(e.color ? { color: e.color.light } : {}) };
  }
  return out;
}

/** A file name for a theme called `name`, not already in `taken`. */
export function themeId(name: string, taken: string[]): string {
  const base = name.toLowerCase().normalize("NFKD").replace(/[^a-z0-9]+/g, "-").replace(/^-+|-+$/g, "").slice(0, 50) || "theme";
  let id = base;
  for (let i = 2; taken.includes(id); i++) id = `${base}-${i}`;
  return id;
}
