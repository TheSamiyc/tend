import { api, List, Profile, ProfilesView, SyncMode } from "./api";
import { attempt, dialog, field, h } from "./dom";
import { renderTasks, TaskFilter } from "./tasks";
import { renderCalendar } from "./calendar";

export type View = { kind: "tasks"; filter: TaskFilter } | { kind: "calendar" };

const state: { profiles: ProfilesView | null; lists: List[]; tags: string[]; view: View; navOpen: boolean } = {
  profiles: null,
  lists: [],
  tags: [],
  view: { kind: "tasks", filter: { kind: "today" } },
  navOpen: false,
};

const app = document.getElementById("app")!;

export function lists() {
  return state.lists;
}

/** Reload everything from the active profile and redraw. */
export async function refresh() {
  const [profiles, lists, tags] = await Promise.all([api.profiles(), api.lists(), api.tags()]);
  state.profiles = profiles;
  state.lists = lists;
  state.tags = tags;
  // A list or tag view whose list or tag is gone falls back to Today.
  if (state.view.kind === "tasks") {
    const f = state.view.filter;
    if ((f.kind === "list" && !lists.some((l) => l.id === f.id)) || (f.kind === "tag" && !tags.includes(f.tag))) {
      state.view = { kind: "tasks", filter: { kind: "today" } };
    }
  }
  await render();
}

function go(view: View) {
  state.view = view;
  state.navOpen = false;
  render();
}

function activeProfile(): Profile | undefined {
  return state.profiles?.profiles.find((p) => p.id === state.profiles?.active);
}

async function settingsDialog() {
  const s = await attempt(() => api.settingsGet());
  if (!s) return;
  const check = (name: string, on: boolean, label: string) =>
    h("label", { class: "check" }, h("input", { type: "checkbox", name, checked: on }), h("span", {}, label));
  const data = await dialog("Settings", [
    h("h3", {}, "Reminders"),
    check("enabled", s.reminders.enabled, "Show reminders as notifications"),
    h("div", { class: "row" },
      field("Remind before events (minutes)", h("input", { name: "lead", type: "number", min: 0, max: 1440, value: String(s.reminders.event_lead_minutes) })),
      field("Remind about all-day items at", h("input", { name: "day_start", type: "time", value: s.reminders.day_start })),
    ),
    h("button", { type: "button", class: "ghost", onclick: () => attempt(() => api.notificationTest()) }, "Send a test notification"),
    h("h3", {}, "App"),
    check("tray", s.close_to_tray, "Keep running in the tray when the window is closed, so reminders still arrive"),
    check("autostart", s.autostart, "Start tend when you sign in"),
  ]);
  if (!data) return;
  await attempt(() => api.settingsSet({
    reminders: {
      enabled: data.get("enabled") === "on",
      event_lead_minutes: Math.max(0, Number(data.get("lead") ?? 10)),
      day_start: String(data.get("day_start") || "09:00"),
    },
    close_to_tray: data.get("tray") === "on",
    autostart: data.get("autostart") === "on",
  }));
}

async function profileDialog(existing?: Profile) {
  const name = h("input", { name: "name", required: true, value: existing?.name ?? "", placeholder: "e.g. Work" });
  const color = h("input", { name: "color", type: "color", value: existing?.color ?? "#6b8afd" });
  const sync = (v: SyncMode, label: string, hint: string) =>
    h("label", { class: "radio" },
      h("input", { type: "radio", name: "sync", value: v, checked: (existing?.sync ?? "local") === v }),
      h("span", {}, h("strong", {}, label), h("small", {}, hint)));
  const claude = h("input", { type: "checkbox", name: "claude", checked: existing?.claude_access ?? false });
  const notify = h("input", { type: "checkbox", name: "notify", checked: existing?.notify ?? true });
  let deleted = false;
  const del = existing && state.profiles!.profiles.length > 1
    ? h("button", { type: "button", class: "danger", onclick: async () => {
        if (!confirm(`Delete "${existing.name}" and everything in it? This can't be undone.`)) return;
        deleted = true;
        (document.querySelector("dialog .ghost") as HTMLButtonElement).click();
      } }, "Delete profile")
    : undefined;
  const data = await dialog(existing ? "Profile settings" : "New profile", [
    field("Name", name),
    field("Color", color),
    h("fieldset", { class: "field" }, h("legend", {}, "Where this profile's data lives"),
      sync("local", "Local only", "Never leaves this device."),
      sync("synced", "Synced", "Shared with your other devices through a folder you choose (sync arrives in a later update)."),
    ),
    h("label", { class: "check" }, notify, h("span", {}, "Show reminders from this profile")),
    h("label", { class: "check" }, claude, h("span", {}, "Let Claude see this profile")),
  ], existing ? "Save" : "Create", del);
  if (deleted && existing) {
    await attempt(() => api.profileDelete(existing.id));
    return refresh();
  }
  if (!data) return;
  const syncMode = data.get("sync") as SyncMode;
  if (existing) {
    await attempt(() => api.profileUpdate({
      ...existing,
      name: String(data.get("name")),
      color: String(data.get("color")),
      sync: syncMode,
      claude_access: data.get("claude") === "on",
      notify: data.get("notify") === "on",
    }));
  } else {
    const p = await attempt(() => api.profileCreate(String(data.get("name")), syncMode));
    if (!p) return;
    await api.profileUpdate({
      ...p,
      color: String(data.get("color")),
      claude_access: data.get("claude") === "on",
      notify: data.get("notify") === "on",
    });
    await api.profileSwitch(p.id);
  }
  await refresh();
}

function sidebar(): HTMLElement {
  const profile = activeProfile();
  const v = state.view;
  const isTasks = (kind: string, id?: string) =>
    v.kind === "tasks" && v.filter.kind === kind &&
    (id === undefined || (v.filter.kind === "list" && v.filter.id === id) || (v.filter.kind === "tag" && v.filter.tag === id));
  const nav = (label: string, active: boolean, onclick: () => void, extra?: Node) =>
    h("button", { class: `nav-item${active ? " active" : ""}`, onclick }, h("span", {}, label), extra ?? null);

  const switcher = h("select", {
    class: "profile-select",
    "aria-label": "Profile",
    onchange: async (e: Event) => {
      const id = (e.target as HTMLSelectElement).value;
      if (id === "__new") return profileDialog();
      await attempt(() => api.profileSwitch(id));
      await refresh();
    },
  },
    ...state.profiles!.profiles.map((p) =>
      h("option", { value: p.id, selected: p.id === state.profiles!.active },
        `${p.name}${p.sync === "local" ? "  · local" : "  · synced"}`)),
    h("option", { value: "__new" }, "+ New profile…"),
  );

  return h("aside", { class: `sidebar${state.navOpen ? " open" : ""}` },
    h("div", { class: "profile-row" },
      h("span", { class: "dot", style: `background:${profile?.color ?? "#888"}` }),
      switcher,
      h("button", { class: "icon", title: "Profile settings", "aria-label": "Profile settings", onclick: () => profileDialog(profile) }, "⚙"),
    ),
    h("nav", {},
      nav("Today", isTasks("today"), () => go({ kind: "tasks", filter: { kind: "today" } })),
      nav("Upcoming", isTasks("upcoming"), () => go({ kind: "tasks", filter: { kind: "upcoming" } })),
      nav("All tasks", isTasks("all"), () => go({ kind: "tasks", filter: { kind: "all" } })),
      nav("Calendar", v.kind === "calendar", () => go({ kind: "calendar" })),
    ),
    h("div", { class: "nav-heading" },
      h("span", {}, "Lists"),
      h("button", { class: "icon", title: "New list", "aria-label": "New list", onclick: async () => {
        const name = h("input", { name: "name", required: true, placeholder: "e.g. Groceries" });
        const data = await dialog("New list", [field("Name", name)], "Create");
        if (!data) return;
        const l = await attempt(() => api.listCreate(String(data.get("name"))));
        if (l) {
          state.view = { kind: "tasks", filter: { kind: "list", id: l.id } };
          await refresh();
        }
      } }, "+"),
    ),
    h("nav", {}, ...state.lists.map((l) => nav(l.name, isTasks("list", l.id), () => go({ kind: "tasks", filter: { kind: "list", id: l.id } })))),
    state.tags.length ? h("div", { class: "nav-heading" }, h("span", {}, "Tags")) : null,
    h("nav", { class: "tags" }, ...state.tags.map((t) => nav(`#${t}`, isTasks("tag", t), () => go({ kind: "tasks", filter: { kind: "tag", tag: t } })))),
    h("div", { class: "spacer" }),
    nav("Settings", false, settingsDialog),
  );
}

async function render() {
  if (!state.profiles) return;
  const main = h("main", {});
  const menu = h("button", { class: "icon menu-toggle", "aria-label": "Menu", onclick: () => { state.navOpen = !state.navOpen; render(); } }, "☰");
  const scrim = state.navOpen ? h("div", { class: "scrim", onclick: () => { state.navOpen = false; render(); } }) : null;
  app.replaceChildren(sidebar(), scrim ?? "", h("div", { class: "content" }, h("div", { class: "topbar" }, menu), main));
  document.documentElement.style.setProperty("--accent", activeProfile()?.color ?? "#6b8afd");
  if (state.view.kind === "calendar") await renderCalendar(main);
  else await renderTasks(main, state.view.filter);
}

attempt(refresh);
