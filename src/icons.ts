// tend's icons: small line drawings on a 24px grid that take the text color.
// Kept here as path data so the app needs no icon font or image files.

const PATHS = {
  menu: "M4 7h16M4 12h16M4 17h16",
  plus: "M12 5v14M5 12h14",
  minus: "M5 12h14",
  play: "M8 5.5v13l10.5-6.5z",
  stop: "M7 7h10v10H7z",
  left: "M15 6l-6 6 6 6",
  right: "M9 6l6 6-6 6",
  close: "M6 6l12 12M18 6L6 18",
  // Settings: three sliders.
  settings: "M4 7h9M17 7h3M4 12h3M11 12h9M4 17h11M19 17h1M15 5v4M9 10v4M17 15v4",
  warning: "M12 4l9 16H3zM12 10v4M12 17v.5",
  // Undo: a curved arrow back to the left.
  undo: "M9 14L4 9l5-5M4 9h11a5 5 0 0 1 0 10h-4",
  // Commands: a prompt in a box.
  command: "M4 5h16v14H4zM8 10l2 2-2 2M13 14h3",
  // Pencil: Edit mode.
  pencil: "M4 20h4L19 9l-4-4L4 16zM14 6l4 4",
  // Shown and hidden.
  eye: "M2 12s4-7 10-7 10 7 10 7-4 7-10 7S2 12 2 12zM12 9a3 3 0 1 0 0 6 3 3 0 0 0 0-6",
  eyeOff: "M3 3l18 18M10.6 5.1A10 10 0 0 1 12 5c6 0 10 7 10 7a17 17 0 0 1-3 3.8M6.6 6.6C3.9 8.3 2 12 2 12s4 7 10 7a9.6 9.6 0 0 0 5.4-1.6M9.9 9.9a3 3 0 0 0 4.2 4.2",
  // More: three dots.
  more: "M5 12h.01M12 12h.01M19 12h.01",
  trash: "M4 7h16M10 11v6M14 11v6M6 7l1 13h10l1-13M9 7V4h6v3",
  // Appearance: a palette-like circle split in half.
  palette: "M12 3a9 9 0 1 0 0 18zM12 3a9 9 0 0 1 0 18",
  // The views, for the sidebar and the phone's bottom bar.
  dashboard: "M4 4h7v7H4zM13 4h7v4h-7zM13 10h7v10h-7zM4 13h7v7H4z",
  today: "M12 3a9 9 0 1 0 0 18 9 9 0 0 0 0-18zM8.5 12l2.5 2.5 4.5-5",
  upcoming: "M12 3a9 9 0 1 0 0 18 9 9 0 0 0 0-18zM10.5 8l4 4-4 4",
  all: "M9 6h11M9 12h11M9 18h11M4.5 6h.01M4.5 12h.01M4.5 18h.01",
  calendar: "M4 6h16v14H4zM4 10h16M8 3v5M16 3v5",
  habits: "M5 12a7 7 0 0 1 12.5-4.3M19 4v4h-4M19 12a7 7 0 0 1-12.5 4.3M5 20v-4h4",
  goals: "M12 3a9 9 0 1 0 0 18 9 9 0 0 0 0-18zM12 8a4 4 0 1 0 0 8 4 4 0 0 0 0-8zM12 12h.01",
  notes: "M6 3h9l4 4v14H6zM14 3v5h5M9 13h7M9 17h5",
  time: "M12 3a9 9 0 1 0 0 18 9 9 0 0 0 0-18zM12 7v5l3 2",
  insights: "M5 20v-8M12 20V5M19 20v-5",
  assistant: "M11 3l1.8 5.2L18 10l-5.2 1.8L11 17l-1.8-5.2L4 10l5.2-1.8zM18 15v5M15.5 17.5h5",
  reminders: "M6 16v-5a6 6 0 0 1 12 0v5l2 2H4zM10 20.5a2 2 0 0 0 4 0",
} as const;

export type IconName = keyof typeof PATHS;

const NS = "http://www.w3.org/2000/svg";

/** Whether `name` is one of tend's icons (a view id, say). */
export function hasIcon(name: string): name is IconName {
  return Object.hasOwn(PATHS, name);
}

/** An icon. Decorative: label the button around it. */
export function icon(name: IconName): SVGSVGElement {
  const svg = document.createElementNS(NS, "svg");
  svg.setAttribute("viewBox", "0 0 24 24");
  svg.setAttribute("aria-hidden", "true");
  svg.setAttribute("class", `glyph glyph-${name}`);
  const path = document.createElementNS(NS, "path");
  path.setAttribute("d", PATHS[name]);
  svg.append(path);
  return svg;
}
