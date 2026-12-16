// Colors that follow the profile's color and still read well.
//
// Each profile has its own color, used as tend's accent. Any color can be
// picked, so the colors drawn from it are worked out here: a fill that text
// can sit on (with white or dark text, whichever reads), and a version for
// text on the background. Both meet WCAG AA (4.5:1) against the current
// background, in light and dark mode and under a theme.

/** A new profile's color, until the person picks one. */
export const DEFAULT_COLOR = "#6b8afd";

export type Rgb = [number, number, number];

const WHITE: Rgb = [255, 255, 255];
const DARK: Rgb = [17, 17, 17];
/** WCAG AA for normal text. */
export const AA = 4.5;

/** `#rgb`, `#rrggbb` or `rgb(r, g, b)` / `rgba(...)`. */
export function parseColor(s: string): Rgb | null {
  s = s.trim();
  let m = /^#([0-9a-f]{3})$/i.exec(s);
  if (m) return [...m[1]].map((c) => parseInt(c + c, 16)) as Rgb;
  m = /^#([0-9a-f]{6})$/i.exec(s);
  if (m) return [0, 2, 4].map((i) => parseInt(m![1].slice(i, i + 2), 16)) as Rgb;
  m = /^rgba?\(\s*([\d.]+)[,\s]+([\d.]+)[,\s]+([\d.]+)/i.exec(s);
  if (m) return [Number(m[1]), Number(m[2]), Number(m[3])];
  return null;
}

export function hex([r, g, b]: Rgb): string {
  return "#" + [r, g, b].map((v) => Math.round(Math.min(255, Math.max(0, v))).toString(16).padStart(2, "0")).join("");
}

function luminance([r, g, b]: Rgb): number {
  const lin = (v: number) => {
    v /= 255;
    return v <= 0.03928 ? v / 12.92 : ((v + 0.055) / 1.055) ** 2.4;
  };
  return 0.2126 * lin(r) + 0.7152 * lin(g) + 0.0722 * lin(b);
}

export function contrast(a: Rgb, b: Rgb): number {
  const [hi, lo] = [luminance(a), luminance(b)].sort((x, y) => y - x);
  return (hi + 0.05) / (lo + 0.05);
}

/** `a` moved `t` (0..1) of the way to `b`. */
export function mix(a: Rgb, b: Rgb, t: number): Rgb {
  return [0, 1, 2].map((i) => a[i] + (b[i] - a[i]) * t) as Rgb;
}

/** The least change of `color` toward `toward` that reads on `bg` (or the end of the road). */
function nudge(color: Rgb, toward: Rgb, bg: Rgb): Rgb {
  for (let t = 0; t <= 1.0001; t += 0.05) {
    const c = mix(color, toward, t);
    if (contrast(c, bg) >= AA) return c;
  }
  return toward;
}

export interface AccentColors {
  /** Background for selected items and main buttons. */
  fill: string;
  /** Text on `fill`. */
  onFill: string;
  /** `fill` under the pointer: moved away from `onFill`, so it reads at least as well. */
  hover: string;
  /** The accent as text (tags, links, focus rings) on the background. */
  text: string;
}

/** Colors drawn from `accent` for a page with background `bg` and text color `text`. */
export function accentColors(accent: Rgb, bg: Rgb, text: Rgb): AccentColors {
  let fill = accent;
  let onFill = WHITE;
  if (contrast(WHITE, accent) < AA) {
    // A light color (yellow, mint) keeps its look with dark text on it;
    // a middle one (periwinkle) is darkened a little for white text.
    if (luminance(accent) > 0.4 && contrast(DARK, accent) >= AA) onFill = DARK;
    else fill = nudge(accent, [0, 0, 0], WHITE);
  }
  const hover = mix(fill, onFill === WHITE ? [0, 0, 0] : WHITE, 0.12);
  return { fill: hex(fill), onFill: hex(onFill), hover: hex(hover), text: hex(nudge(accent, text, bg)) };
}

/** A CSS color as the browser resolves it, e.g. `var(--bg)`. */
function resolve(css: string): Rgb | null {
  const probe = document.createElement("span");
  probe.style.color = css;
  probe.style.display = "none";
  document.body.append(probe);
  const c = parseColor(getComputedStyle(probe).color);
  probe.remove();
  return c;
}

/** Sets `--accent` and the colors drawn from it. Call again when the theme or light/dark mode changes. */
export function applyAccent(color: string) {
  const root = document.documentElement.style;
  root.setProperty("--accent", color);
  const accent = parseColor(color) ?? resolve(color);
  const bg = resolve("var(--bg)");
  const text = resolve("var(--text)");
  if (!accent || !bg || !text) return;
  const c = accentColors(accent, bg, text);
  root.setProperty("--accent-fill", c.fill);
  root.setProperty("--on-accent", c.onFill);
  root.setProperty("--accent-hover", c.hover);
  root.setProperty("--accent-text", c.text);
}
