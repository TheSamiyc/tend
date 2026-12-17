// Tiny DOM helpers, so the app needs no UI framework.

type Attrs = Record<string, string | number | boolean | EventListener | null | undefined>;
type Child = Node | string | null | undefined | false;

export function h<K extends keyof HTMLElementTagNameMap>(
  tag: K,
  attrs: Attrs = {},
  ...children: (Child | Child[])[]
): HTMLElementTagNameMap[K] {
  const el = document.createElement(tag);
  for (const [k, v] of Object.entries(attrs)) {
    if (v === null || v === undefined || v === false) continue;
    if (k.startsWith("on") && typeof v === "function") {
      el.addEventListener(k.slice(2).toLowerCase(), v as EventListener);
    } else if (k === "class") {
      el.className = String(v);
    } else if (k in el && typeof v !== "string") {
      (el as unknown as Record<string, unknown>)[k] = v;
    } else {
      el.setAttribute(k, v === true ? "" : String(v));
    }
  }
  for (const c of children.flat()) {
    if (c === null || c === undefined || c === false) continue;
    el.append(c);
  }
  return el;
}

/**
 * Show a message at the bottom of the window for a few seconds, optionally
 * with one action button such as Undo (shown longer, so there's time to use it).
 */
export function toast(message: string, action?: { label: string; run: () => unknown }) {
  const el = h("div", { class: "toast", role: "status" }, h("span", {}, message));
  if (action) {
    el.append(h("button", { type: "button", onclick: () => { el.remove(); action.run(); } }, action.label));
  }
  // Inside the topmost open dialog, if any, so it isn't hidden behind it.
  const dialogs = document.querySelectorAll("dialog[open]");
  (dialogs[dialogs.length - 1] ?? document.body).append(el);
  setTimeout(() => el.remove(), action ? 8000 : 3500);
}

/** Run an async action and show its error, if any, instead of failing silently. */
export async function attempt<T>(fn: () => Promise<T>): Promise<T | undefined> {
  try {
    return await fn();
  } catch (e) {
    toast(String(e));
    return undefined;
  }
}

/**
 * A modal dialog with a form. Resolves with the form data, or null if
 * cancelled. `cancel: false` leaves out the Cancel button, for a dialog that
 * only shows things (Escape still closes it).
 */
export function dialog(
  title: string, body: Node[], submitLabel = "Save", extra?: Node, cancel = true, opts: { panel?: boolean } = {},
): Promise<FormData | null> {
  return new Promise((resolve) => {
    const form = h("form", { method: "dialog", class: "dialog-form" },
      h("h2", {}, title),
      ...body,
      h("div", { class: "dialog-actions" },
        extra ?? null,
        h("span", { class: "spacer" }),
        cancel ? h("button", { type: "button", class: "ghost", onclick: () => close(null) }, "Cancel") : null,
        h("button", { type: "submit", class: "primary" }, submitLabel),
      ),
    );
    // A side panel: the same dialog, docked to the side (task details, if the person chose it).
    const dlg = h("dialog", { class: opts.panel ? "side-panel" : null }, form);
    const close = (v: FormData | null) => {
      dlg.close();
      dlg.remove();
      resolve(v);
    };
    form.addEventListener("submit", (e) => {
      e.preventDefault();
      close(new FormData(form));
    });
    dlg.addEventListener("cancel", (e) => {
      e.preventDefault();
      close(null);
    });
    // closeDialogOf(): a button inside the dialog cancels it.
    dlg.addEventListener(CLOSE_EVENT, () => close(null));
    document.body.append(dlg);
    dlg.showModal();
    (form.querySelector("input, textarea, select") as HTMLElement | null)?.focus();
  });
}

const CLOSE_EVENT = "tend-close-dialog";

/** Cancel the dialog that contains `el` (e.g. after a "Delete" button inside it). */
export function closeDialogOf(el: EventTarget | null) {
  (el as Element | null)?.closest("dialog")?.dispatchEvent(new Event(CLOSE_EVENT));
}

/**
 * Ask which of a few options to use. Resolves with the chosen value, or null
 * if cancelled. The first option is chosen to start with.
 */
export async function chooseDialog(
  title: string, options: { value: string; label: string; hint?: string }[], confirmLabel: string,
): Promise<string | null> {
  const data = await dialog(title, [
    h("fieldset", { class: "field" }, ...options.map((o, i) =>
      h("label", { class: "radio" },
        h("input", { type: "radio", name: "choice", value: o.value, checked: i === 0 }),
        h("span", {}, o.label, o.hint ? h("small", {}, o.hint) : null)))),
  ], confirmLabel);
  return data ? String(data.get("choice")) : null;
}

/** Ask a yes/no question in the app's own dialog. */
export async function confirmDialog(title: string, message: string, confirmLabel: string): Promise<boolean> {
  const data = await dialog(title, [h("p", {}, message)], confirmLabel);
  return data !== null;
}

export function field(label: string, input: HTMLElement): HTMLElement {
  return h("label", { class: "field" }, h("span", {}, label), input);
}

// ---- dates (local wall-clock, matching the Rust side) ----

export const pad = (n: number) => String(n).padStart(2, "0");
export const ymd = (d: Date) => `${d.getFullYear()}-${pad(d.getMonth() + 1)}-${pad(d.getDate())}`;
export const ymdhm = (d: Date) => `${ymd(d)}T${pad(d.getHours())}:${pad(d.getMinutes())}`;

export function parseLocal(s: string): Date {
  const [date, time] = s.split("T");
  const [y, m, d] = date.split("-").map(Number);
  const [hh, mm] = (time ?? "00:00").split(":").map(Number);
  return new Date(y, m - 1, d, hh, mm);
}

export function addDays(d: Date, n: number): Date {
  const r = new Date(d);
  r.setDate(r.getDate() + n);
  return r;
}

export function startOfDay(d: Date): Date {
  return new Date(d.getFullYear(), d.getMonth(), d.getDate());
}

/** Monday-based week start. */
export function startOfWeek(d: Date): Date {
  const s = startOfDay(d);
  return addDays(s, -((s.getDay() + 6) % 7));
}

export function friendlyDue(due: string): string {
  const d = parseLocal(due);
  const today = startOfDay(new Date());
  const diff = Math.round((startOfDay(d).getTime() - today.getTime()) / 86400000);
  const day =
    diff === 0 ? "Today" :
    diff === 1 ? "Tomorrow" :
    diff === -1 ? "Yesterday" :
    diff > 1 && diff < 7 ? d.toLocaleDateString(undefined, { weekday: "long" }) :
    d.toLocaleDateString(undefined, { month: "short", day: "numeric", year: d.getFullYear() === today.getFullYear() ? undefined : "numeric" });
  return due.includes("T") ? `${day} ${d.toLocaleTimeString(undefined, { hour: "numeric", minute: "2-digit" })}` : day;
}

export function isOverdue(due: string): boolean {
  const d = parseLocal(due);
  return due.includes("T") ? d < new Date() : d < startOfDay(new Date());
}

/** Choices for the repeat picker. Values are iCalendar RRULEs. */
export const REPEATS: [string, string][] = [
  ["", "Doesn't repeat"],
  ["FREQ=DAILY", "Every day"],
  ["FREQ=WEEKLY;BYDAY=MO,TU,WE,TH,FR", "Every weekday"],
  ["FREQ=WEEKLY", "Every week"],
  ["FREQ=WEEKLY;INTERVAL=2", "Every 2 weeks"],
  ["FREQ=MONTHLY", "Every month"],
  ["FREQ=YEARLY", "Every year"],
];

export function repeatSelect(name: string, value: string | null): HTMLSelectElement {
  const known = REPEATS.some(([v]) => v === (value ?? ""));
  const opts = known ? REPEATS : [...REPEATS, [value ?? "", `Custom (${value})`] as [string, string]];
  return h("select", { name },
    ...opts.map(([v, label]) => h("option", { value: v, selected: v === (value ?? "") }, label)));
}

export function repeatLabel(rule: string): string {
  return REPEATS.find(([v]) => v === rule)?.[1] ?? "Repeats";
}

/** Running on a phone (Android) rather than a desktop. */
export const isPhone = /Android/i.test(navigator.userAgent);

/** "1h 30m", "45m", "2h", "90" (minutes) → minutes; empty → null; unreadable → NaN. */
export function parseDuration(text: string): number | null {
  const s = text.trim().toLowerCase().replace(/\s+/g, "");
  if (!s) return null;
  if (/^\d+$/.test(s)) return Number(s);
  const m = /^(?:(\d+(?:[.,]\d+)?)h)?(?:(\d+)m(?:in)?)?$/.exec(s);
  if (!m || (!m[1] && !m[2])) return NaN;
  return Math.round(Number((m[1] ?? "0").replace(",", ".")) * 60 + Number(m[2] ?? 0));
}

/** 90 → "1h 30m". */
export function formatDuration(minutes: number): string {
  const h = Math.floor(minutes / 60);
  const m = minutes % 60;
  return [h ? `${h}h` : "", m ? `${m}m` : ""].filter(Boolean).join(" ") || "0m";
}

// ---- settings controls ----

let controlSeq = 0;
/** A unique id for a control, so a label or description can point at it. */
export const uid = (prefix = "c") => `${prefix}-${++controlSeq}`;

/**
 * A choice between a few options, shown as a row of joined buttons. It is a
 * group of radio buttons, so arrow keys move between options and screen
 * readers announce "1 of 3".
 */
export function choiceGroup<T extends string>(
  legend: string, name: string, options: [T, string][], value: T, onChange: (v: T) => void,
): HTMLFieldSetElement {
  return h("fieldset", { class: "field choice" },
    h("legend", {}, legend),
    h("div", { class: "choice-options" }, ...options.map(([v, label]) =>
      h("label", { class: "choice-option" },
        h("input", { type: "radio", name, value: v, checked: v === value,
          onchange: (e: Event) => { if ((e.target as HTMLInputElement).checked) onChange(v); } }),
        h("span", {}, label)))));
}

/**
 * A slider with its value shown beside it. `onInput` runs while it moves;
 * `onDone` once it is let go (or a key changed it).
 */
export function rangeField(
  label: string, opts: { min: number; max: number; step?: number; value: number; unit?: string; name?: string },
  onInput: (v: number) => void, onDone?: () => void,
): HTMLElement {
  const id = uid("range");
  const out = h("output", { for: id, class: "range-value" }, `${opts.value}${opts.unit ?? ""}`);
  const input = h("input", {
    type: "range", id, name: opts.name ?? id, min: opts.min, max: opts.max, step: opts.step ?? 1, value: String(opts.value),
    "aria-valuetext": `${opts.value}${opts.unit ? ` ${opts.unit.trim()}` : ""}`,
  });
  input.addEventListener("input", () => {
    const v = Number(input.value);
    out.textContent = `${v}${opts.unit ?? ""}`;
    input.setAttribute("aria-valuetext", `${v}${opts.unit ? ` ${opts.unit.trim()}` : ""}`);
    onInput(v);
  });
  input.addEventListener("change", () => onDone?.());
  return h("div", { class: "field range-field" },
    h("label", { for: id }, label),
    h("div", { class: "range-row" }, input, out));
}

// ---- keyboard focus across redraws ----

/** What a control is, as far as a person can tell: its kind and its name. */
function focusSignature(el: HTMLElement): { selector: string; label: string } {
  const cls = el.classList[0];
  const selector = el.tagName.toLowerCase() + (cls ? `.${CSS.escape(cls)}` : "");
  return { selector, label: focusLabel(el) };
}

function focusLabel(el: HTMLElement): string {
  return (el.dataset.key ?? el.getAttribute("aria-label") ?? el.getAttribute("name") ?? el.textContent ?? "").trim().slice(0, 80);
}

/**
 * Remember which control has the keyboard before a redraw replaces it, and
 * put the keyboard on the same control afterwards (same kind, same name).
 * If it is gone (a completed task left the list), `fallback` gets it, so the
 * keyboard never drops back to the start of the page.
 */
export function keepFocus(): (fallback?: () => HTMLElement | null | undefined) => void {
  const el = document.activeElement as HTMLElement | null;
  if (!el || el === document.body || el.closest("dialog")) return () => {};
  const sig = focusSignature(el);
  const matches = () => [...document.querySelectorAll<HTMLElement>(sig.selector)].filter((e) => focusLabel(e) === sig.label);
  const index = Math.max(0, matches().indexOf(el));
  const caret = el instanceof HTMLInputElement || el instanceof HTMLTextAreaElement ? [el.selectionStart, el.selectionEnd] : null;
  return (fallback) => {
    const now = document.activeElement;
    if (now && now !== document.body && now.isConnected) return;
    const found = matches();
    const target = found[Math.min(index, found.length - 1)] ?? fallback?.();
    if (!target) return;
    target.focus({ preventScroll: true });
    if (caret && (target instanceof HTMLInputElement || target instanceof HTMLTextAreaElement) && target.value) {
      try { target.setSelectionRange(caret[0], caret[1]); } catch { /* not a text field */ }
    }
  };
}

let announcer: HTMLElement | null = null;
/** Say something to screen readers without showing it (a polite live region). */
export function announce(text: string) {
  announcer ??= document.body.appendChild(h("div", { class: "visually-hidden", role: "status", "aria-live": "polite" }));
  // Cleared first, so the same words twice are still read.
  announcer.textContent = "";
  setTimeout(() => { if (announcer) announcer.textContent = text; }, 50);
}

/** False when the system asks for reduced motion: then nothing animates. */
export function motionOK(): boolean {
  return !matchMedia("(prefers-reduced-motion: reduce)").matches;
}

/**
 * Add the classes in `cls` to `el` and wait while its CSS animation plays (`ms`, about
 * --duration). Resolves at once without motion or without an element.
 */
export function play(el: Element | null | undefined, cls: string, ms = 220): Promise<void> {
  if (!el || !motionOK()) return Promise.resolve();
  el.classList.add(...cls.split(" "));
  return new Promise((ok) => setTimeout(ok, ms));
}
