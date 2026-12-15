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

/** Show a message at the bottom of the window for a few seconds. */
export function toast(message: string) {
  const el = h("div", { class: "toast", role: "status" }, message);
  // Inside the topmost open dialog, if any, so it isn't hidden behind it.
  const dialogs = document.querySelectorAll("dialog[open]");
  (dialogs[dialogs.length - 1] ?? document.body).append(el);
  setTimeout(() => el.remove(), 3500);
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

/** A modal dialog with a form. Resolves with the form data, or null if cancelled. */
export function dialog(title: string, body: Node[], submitLabel = "Save", extra?: Node): Promise<FormData | null> {
  return new Promise((resolve) => {
    const form = h("form", { method: "dialog", class: "dialog-form" },
      h("h2", {}, title),
      ...body,
      h("div", { class: "dialog-actions" },
        extra ?? null,
        h("span", { class: "spacer" }),
        h("button", { type: "button", class: "ghost", onclick: () => close(null) }, "Cancel"),
        h("button", { type: "submit", class: "primary" }, submitLabel),
      ),
    );
    const dlg = h("dialog", {}, form);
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
    document.body.append(dlg);
    dlg.showModal();
    (form.querySelector("input, textarea, select") as HTMLElement | null)?.focus();
  });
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
