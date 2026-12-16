// Addon host. Each enabled addon's script runs in a sandboxed iframe with no
// access to the app; it can only send messages, which are checked here
// against the permissions the open profile granted it.
import { registerCommands } from "./commands";
import { h, toast } from "./dom";

export interface Manifest {
  id: string;
  name: string;
  version: string;
  description: string;
  author: string;
  main: string | null;
  styles: string | null;
  permissions: string[];
}

export interface AddonView {
  manifest: Manifest;
  enabled: boolean;
  granted: string[];
}

export interface AddonsView {
  installed: AddonView[];
  samples: Manifest[];
  permissions: Record<string, string>;
}

export interface AddonCheck {
  manifest: Manifest;
  replaces: Manifest | null;
}

export const addonApi = {
  list: () => invokeT<AddonsView>("addons_list"),
  inspect: (folder: string) => invokeT<AddonCheck>("addon_inspect", { folder }),
  install: (folder: string) => invokeT<Manifest>("addon_install", { folder }),
  installSample: (id: string) => invokeT<Manifest>("addon_install_sample", { id }),
  remove: (id: string) => invokeT<void>("addon_remove", { id }),
  set: (id: string, enabled: boolean, permissions: string[]) => invokeT<void>("addon_set", { id, enabled, permissions }),
};

import { invoke } from "@tauri-apps/api/core";
function invokeT<T>(cmd: string, args?: Record<string, unknown>) {
  return invoke<T>(cmd, args);
}

/** A sidebar entry an addon added. */
export interface AddonViewEntry {
  addonId: string;
  title: string;
}

/** A Dashboard or Today widget an addon added: type "addon:<addon id>:<name>". */
export interface AddonWidgetEntry {
  type: string;
  addonId: string;
  name: string;
  title: string;
  description: string;
  size: "s" | "m" | "l";
}

/** A command bar entry an addon added. Running it sends the addon a "command" event. */
export interface AddonCommandEntry {
  addonId: string;
  addonName: string;
  name: string;
  title: string;
}

interface Running {
  key: string;
  /** The addon's script, for its widgets' frames. */
  code: string;
  /** Frames showing its widgets; each runs the same script with `tend.context.kind === "widget"`. */
  widgetFrames: Set<HTMLIFrameElement>;
  /** The profile it was started for. Rust refuses its calls in any other. */
  profile: string;
  frame: HTMLIFrameElement;
  granted: Set<string>;
  name: string;
}

const running = new Map<string, Running>();
const views: AddonViewEntry[] = [];
const widgets: AddonWidgetEntry[] = [];
const commands: AddonCommandEntry[] = [];
const MAX_WIDGETS_EACH = 8;
const MAX_COMMANDS_EACH = 12;
const NAME = /^[a-z0-9][a-z0-9-]{0,31}$/;
const widgetListeners = new Set<() => void>();
let onViewsChanged: () => void = () => {};
let host: HTMLElement | undefined;

/** Names of the addons whose CSS is styling tend in the open profile. */
let styledBy: string[] = [];
export function addonThemeNames(): string[] {
  return styledBy;
}

export function addonViews(): AddonViewEntry[] {
  return views;
}

export function addonWidgets(): AddonWidgetEntry[] {
  return widgets;
}

export function addonCommands(): AddonCommandEntry[] {
  return commands;
}

/** Run `fn` whenever addons add or lose widgets. */
export function onAddonWidgets(fn: () => void) {
  widgetListeners.add(fn);
}

/** Whether an addon's script is running in the open profile (its widgets may still be on their way). */
export function addonRunning(id: string): boolean {
  return running.has(id);
}

registerCommands("addons", () => commands.map((c) => ({
  id: `addon:${c.addonId}:${c.name}`, title: c.title, group: c.addonName, keywords: "addon", run: () => runAddonCommand(c),
})));

/** Tell an addon one of its commands was chosen in the command bar. */
export function runAddonCommand(c: AddonCommandEntry) {
  running.get(c.addonId)?.frame.contentWindow?.postMessage({ event: "command", data: c.name }, "*");
}

/**
 * A frame that shows one of an addon's widgets. It is sandboxed like the
 * addon's main frame, runs the same script with the same permissions, and is
 * told which widget it is through `tend.context`.
 */
export function addonWidgetFrame(type: string, title: string): HTMLElement {
  const w = widgets.find((x) => x.type === type);
  const r = w && running.get(w.addonId);
  if (!w || !r) return h("p", { class: "hint" }, "Starting the addon…");
  for (const f of r.widgetFrames) if (!f.isConnected) r.widgetFrames.delete(f);
  const frame = h("iframe", { sandbox: "allow-scripts allow-forms", title, class: "addon-widget-frame" });
  frame.srcdoc = framePage(r.code, { kind: "widget", name: w.name }, WIDGET_STYLES);
  r.widgetFrames.add(frame);
  // Its insides are the addon's, not tend's: say so, so a widget can't pass as part of tend.
  return h("div", { class: "addon-widget" }, frame, h("p", { class: "addon-widget-source" }, `From the addon "${r.name}"`));
}

/** Show one addon's page in the main area, or none. */
export function showAddon(id: string | null) {
  // No addon has started yet (or none can, in safe mode).
  if (!host) return;
  host.hidden = id === null;
  for (const [aid, r] of running) r.frame.hidden = aid !== id;
}

// The API every addon script gets, as `tend`. It runs inside the sandbox,
// before the addon's own code.
const PRELUDE = `
((CONTEXT) => {
  // The frame's Content-Security-Policy blocks fetch, WebSocket, images and
  // the like, but not WebRTC, which could send data out without the
  // "network" permission. So: remove WebRTC here, before the addon's code
  // runs, and remove any frame the addon creates inside itself, since a new
  // frame would start with WebRTC intact. This narrows the gap; it is not a
  // proof, so docs/ADDONS.md says to treat any addon you turn on as able to
  // send out what it can read.
  for (const name of ["RTCPeerConnection", "webkitRTCPeerConnection", "RTCDataChannel", "RTCRtpSender",
    "RTCRtpReceiver", "RTCRtpTransceiver", "RTCIceTransport", "RTCDtlsTransport", "RTCSctpTransport"]) {
    try { Object.defineProperty(window, name, { value: undefined, writable: false, configurable: false }); } catch {}
  }
  const FRAMES = /^(IFRAME|FRAME|FRAMESET|OBJECT|EMBED|PORTAL|FENCEDFRAME)$/;
  const purge = (root) => {
    if (root.nodeType === 1 && FRAMES.test(root.nodeName)) { root.remove(); return; }
    if (root.querySelectorAll) for (const el of root.querySelectorAll("iframe,frame,frameset,object,embed,portal,fencedframe")) el.remove();
  };
  const watch = (root) => new MutationObserver((records) => {
    for (const r of records) for (const n of r.addedNodes) purge(n);
  }).observe(root, { childList: true, subtree: true });
  watch(document);
  const attachShadow = Element.prototype.attachShadow;
  const lock = (obj, name, value) => {
    try { Object.defineProperty(obj, name, { value, writable: false, configurable: false }); } catch {}
  };
  lock(Element.prototype, "attachShadow", function (init) {
    const root = attachShadow.call(this, init);
    watch(root);
    return root;
  });
  // Ways to build shadow roots the observer can't see into, or to replace the page.
  const refuse = () => { throw new Error("not available to addons"); };
  for (const [obj, name] of [[Document.prototype, "write"], [Document.prototype, "writeln"], [Document.prototype, "open"],
    [Element.prototype, "setHTMLUnsafe"], [ShadowRoot.prototype, "setHTMLUnsafe"], [Document, "parseHTMLUnsafe"]]) {
    if (obj && name in obj) lock(obj, name, refuse);
  }
  let seq = 0;
  const waiting = new Map();
  const listeners = {};
  addEventListener("message", (e) => {
    const m = e.data || {};
    if (m.reply !== undefined && waiting.has(m.reply)) {
      const [ok, fail] = waiting.get(m.reply);
      waiting.delete(m.reply);
      m.error ? fail(new Error(m.error)) : ok(m.result);
    } else if (m.event) {
      (listeners[m.event] || []).forEach((f) => { try { f(m.data); } catch (err) { console.error(err); } });
    }
  });
  const call = (method, ...args) => new Promise((ok, fail) => {
    const id = ++seq;
    waiting.set(id, [ok, fail]);
    parent.postMessage({ call: id, method, args }, "*");
  });
  window.tend = Object.freeze({
    tasks: {
      list: (filter) => call("tasks.list", filter || {}),
      dueBetween: (from, to) => call("tasks.dueBetween", from, to),
      create: (input) => call("tasks.create", input),
      update: (id, input) => call("tasks.update", id, input),
      complete: (id) => call("tasks.complete", id),
      lists: () => call("tasks.lists"),
    },
    events: {
      between: (from, to) => call("events.between", from, to),
      create: (input) => call("events.create", input),
      update: (id, input) => call("events.update", id, input),
    },
    notify: (title, body) => call("notify", title, body || ""),
    fetch: (url, options) => call("fetch", url, options || {}),
    ui: {
      addView: (view) => call("ui.addView", view || {}),
      addWidget: (widget) => call("ui.addWidget", widget || {}),
      addCommand: (command) => call("ui.addCommand", command || {}),
      setHeight: (px) => call("ui.setHeight", Number(px)),
    },
    context: Object.freeze(CONTEXT),
    on: (event, f) => { (listeners[event] = listeners[event] || []).push(f); },
  });
})(/*CONTEXT*/);
`;

/** The page in an addon's frame: its CSP, tend's colors, the API, then its own script. */
function framePage(code: string, context: { kind: "main" | "widget"; name?: string }, extraCss = ""): string {
  const ctx = JSON.stringify(context).replace(/</g, "\\u003c");
  // Its own CSP: no network or outside files, so `tend.fetch` (which
  // checks the "network" permission) is the only way out.
  return `<!doctype html><meta charset="utf-8"><meta http-equiv="Content-Security-Policy" content="${FRAME_CSP}"><meta http-equiv="x-dns-prefetch-control" content="off"><style>${frameStyles()}${extraCss}</style><body></body>` +
    `<script>${PRELUDE.replace("/*CONTEXT*/", () => ctx)}</script><script>${code.replace(/<\/script/gi, "<\\/script")}</script>`;
}

const WIDGET_STYLES = " body { padding: 0; background: var(--panel); } h1 { font-size: 16px; margin: 0 0 8px; }";

function frameStyles(): string {
  const cs = getComputedStyle(document.documentElement);
  const vars = ["--accent", "--accent-fill", "--on-accent", "--accent-text", "--bg", "--panel", "--line", "--line-strong",
    "--text", "--muted", "--danger", "--font", "--radius"]
    .map((v) => `${v}: ${cs.getPropertyValue(v)};`).join(" ");
  return `:root { ${vars} color-scheme: light dark; }
    body { margin: 0; padding: 24px 32px; font: 14px/1.45 var(--font); background: var(--bg); color: var(--text); }
    h1 { font-size: 22px; margin: 0 0 16px; }
    button { font: inherit; font-weight: 600; min-height: 32px; padding: 0 12px; border-radius: calc(var(--radius) - 2px); border: 0; background: var(--accent-fill); color: var(--on-accent); cursor: pointer; }
    input, select, textarea { font: inherit; color: inherit; background: var(--bg); border: 1px solid var(--line-strong); border-radius: calc(var(--radius) - 2px); min-height: 32px; padding: 0 8px; }
    :focus-visible { outline: 2px solid var(--accent-text); outline-offset: 2px; }
    a { color: var(--accent-text); }
    label { display: inline-flex; gap: 6px; align-items: center; margin: 0 12px 12px 0; }
    .cards { display: flex; gap: 12px; flex-wrap: wrap; margin-bottom: 16px; }
    .card { background: var(--panel); border: 1px solid var(--line); border-radius: 8px; padding: 14px 18px; display: flex; flex-direction: column; min-width: 140px; }
    .card b { font-size: 28px; }
    .card span { color: var(--muted); font-size: 12.5px; }
    .muted { color: var(--muted); }`;
}

const needs: Record<string, string> = {
  "tasks.list": "tasks:read",
  "tasks.dueBetween": "tasks:read",
  "tasks.lists": "tasks:read",
  "tasks.create": "tasks:write",
  "tasks.update": "tasks:write",
  "tasks.complete": "tasks:write",
  "events.between": "events:read",
  "events.create": "events:write",
  "events.update": "events:write",
  notify: "notifications",
  fetch: "network",
};

const FRAME_CSP = "default-src 'none'; script-src 'unsafe-inline'; style-src 'unsafe-inline'; img-src data:; font-src data:";

const warned = new Set<string>();
const BLOCKED: Record<string, string> = {
  "tasks:read": "see your tasks",
  "tasks:write": "change your tasks",
  "events:read": "see your calendar",
  "events:write": "change your calendar",
  notifications: "show notifications",
  network: "connect to the internet",
};

async function dispatch(id: string, r: Running, method: string, args: any[], from: HTMLIFrameElement): Promise<unknown> {
  if (method === "ui.setHeight") {
    if (from === r.frame) throw new Error("only a widget can set its height");
    const px = Math.round(Number(args[0]));
    from.style.height = `${Math.min(600, Math.max(48, Number.isFinite(px) ? px : 160))}px`;
    return null;
  }
  // Widgets show things; adding to tend's menus is for the addon's main script.
  if (method.startsWith("ui.") && from !== r.frame) throw new Error(`${method} only works in the addon's main script`);
  const perm = needs[method];
  // The real check is in Rust (addon_call and friends); this one only explains
  // a refusal to the person, once per session.
  if (perm && !r.granted.has(perm)) {
    const key = `${id}:${perm}`;
    if (!warned.has(key)) {
      warned.add(key);
      toast(`"${r.name}" was blocked because it isn't allowed to ${BLOCKED[perm] ?? perm}. You can allow it in Settings → Manage addons.`);
    }
    throw new Error(`this addon doesn't have the "${perm}" permission`);
  }
  const profile = r.profile;
  switch (method) {
    case "notify":
      return invoke("addon_notify", { id, profile, title: String(args[0]), body: String(args[1] ?? "") });
    case "fetch": {
      const o = args[1] ?? {};
      return invoke("addon_fetch", { id, profile, url: String(args[0]), method: o.method ?? null, headers: o.headers ?? null, body: o.body ?? null });
    }
    case "ui.addWidget": {
      const a = args[0] ?? {};
      const name = String(a.name ?? "");
      if (!NAME.test(name)) throw new Error("a widget's name is 1 to 32 lowercase letters, digits and dashes");
      const type = `addon:${id}:${name}`;
      if (widgets.some((w) => w.type === type)) return type;
      if (widgets.filter((w) => w.addonId === id).length >= MAX_WIDGETS_EACH) throw new Error(`an addon can add up to ${MAX_WIDGETS_EACH} widgets`);
      widgets.push({
        type, addonId: id, name,
        title: String(a.title ?? name).slice(0, 40) || name,
        description: `${String(a.description ?? "").slice(0, 120)} (from ${r.name})`.trim(),
        size: a.size === "m" || a.size === "l" ? a.size : "s",
      });
      widgetsChanged();
      return type;
    }
    case "ui.addCommand": {
      const a = args[0] ?? {};
      const name = String(a.name ?? "");
      if (!NAME.test(name)) throw new Error("a command's name is 1 to 32 lowercase letters, digits and dashes");
      if (commands.some((c) => c.addonId === id && c.name === name)) return null;
      if (commands.filter((c) => c.addonId === id).length >= MAX_COMMANDS_EACH) throw new Error(`an addon can add up to ${MAX_COMMANDS_EACH} commands`);
      commands.push({ addonId: id, addonName: r.name, name, title: String(a.title ?? name).slice(0, 60) || name });
      return null;
    }
    case "ui.addView": {
      if (!views.some((v) => v.addonId === id)) {
        views.push({ addonId: id, title: String(args[0]?.title ?? id).slice(0, 40) });
        onViewsChanged();
      }
      return null;
    }
    default:
      if (!perm) throw new Error(`unknown call: ${method}`);
      return invoke("addon_call", { id, profile, method, args });
  }
}

/** The addon frame a message came from: its main frame or one of its widgets. */
function sender(source: MessageEventSource | null): [string, Running, HTMLIFrameElement] | null {
  if (!source) return null;
  for (const [id, r] of running) {
    if (r.frame.contentWindow === source) return [id, r, r.frame];
    for (const f of r.widgetFrames) if (f.contentWindow === source) return [id, r, f];
  }
  return null;
}

addEventListener("message", async (e: MessageEvent) => {
  const entry = sender(e.source);
  if (!entry || typeof e.data?.call !== "number") return;
  const [id, r, from] = entry;
  const reply = (msg: object) => from.contentWindow?.postMessage({ reply: e.data.call, ...msg }, "*");
  try {
    const method = String(e.data.method);
    reply({ result: await dispatch(id, r, method, Array.isArray(e.data.args) ? e.data.args : [], from) });
    // An addon changed tasks or events: redraw tend (and tell every addon).
    if (needs[method]?.endsWith(":write")) dispatchEvent(new Event("tend-data-changed"));
  } catch (err) {
    reply({ error: String((err as Error)?.message ?? err) });
  }
});

/** Stop every running addon, e.g. just before switching profiles. */
export function stopAllAddons() {
  for (const id of [...running.keys()]) stop(id);
  onViewsChanged();
}

/**
 * Take theme addons' CSS out while `fn` runs (the addon and permission
 * dialogs), so a theme can't hide or reword what the person is agreeing to.
 */
export async function withoutThemes<T>(fn: () => Promise<T>): Promise<T> {
  const styles = [...document.querySelectorAll("style[data-addon]")];
  styles.forEach((el) => el.remove());
  try {
    return await fn();
  } finally {
    // Unless the addons were reloaded meanwhile, put the same styles back.
    if (!document.querySelector("style[data-addon]")) document.head.append(...styles);
  }
}

function stop(id: string) {
  const r = running.get(id);
  r?.frame.remove();
  for (const f of r?.widgetFrames ?? []) f.remove();
  running.delete(id);
  const i = views.findIndex((v) => v.addonId === id);
  if (i >= 0) views.splice(i, 1);
  for (let j = commands.length - 1; j >= 0; j--) if (commands[j].addonId === id) commands.splice(j, 1);
  const before = widgets.length;
  for (let j = widgets.length - 1; j >= 0; j--) if (widgets[j].addonId === id) widgets.splice(j, 1);
  if (widgets.length !== before) widgetsChanged();
}

function widgetsChanged() {
  for (const fn of widgetListeners) fn();
  onViewsChanged();
}

/** Start, stop and restyle addons to match the open profile. */
export async function syncAddons(profile: string, changed: () => void) {
  onViewsChanged = changed;
  host ??= document.body.appendChild(h("div", { id: "addon-host", hidden: true }));
  const list = await addonApi.list();
  const on = list.installed.filter((a) => a.enabled);

  // Themes
  document.querySelectorAll("style[data-addon]").forEach((el) => el.remove());
  styledBy = on.filter((a) => a.manifest.styles).map((a) => a.manifest.name);
  for (const a of on.filter((a) => a.manifest.styles)) {
    const css = await invoke<string>("addon_file", { id: a.manifest.id, profile, which: "styles" }).catch(() => "");
    document.head.append(h("style", { "data-addon": a.manifest.id }, css));
  }

  // Scripts
  const wanted = new Map(on.filter((a) => a.manifest.main).map((a) => [a.manifest.id, a]));
  for (const id of [...running.keys()]) {
    const a = wanted.get(id);
    const r = running.get(id)!;
    if (!a || r.profile !== profile || r.key !== a.manifest.version + a.granted.join()) stop(id);
  }
  for (const [id, a] of wanted) {
    if (running.has(id)) continue;
    const code = await invoke<string>("addon_file", { id, profile, which: "main" }).catch(() => null);
    if (code === null) continue;
    const frame = h("iframe", { sandbox: "allow-scripts allow-forms", title: a.manifest.name, hidden: true });
    frame.srcdoc = framePage(code, { kind: "main" });
    running.set(id, {
      key: a.manifest.version + a.granted.join(), code, widgetFrames: new Set(), profile, frame,
      granted: new Set(a.granted), name: a.manifest.name,
    });
    host.append(frame);
  }
  changed();
}

/** Tell running addons that tend's data changed. */
export function notifyAddons() {
  for (const r of running.values()) {
    r.frame.contentWindow?.postMessage({ event: "data-changed" }, "*");
    for (const f of r.widgetFrames) f.contentWindow?.postMessage({ event: "data-changed" }, "*");
  }
}
