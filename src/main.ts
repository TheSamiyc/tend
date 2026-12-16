import { listen } from "@tauri-apps/api/event";
import { api, Goal, List, Profile, ProfilesView, SavedFilter, SyncError } from "./api";
import { announce, attempt, closeDialogOf, confirmDialog, dialog, field, h, isPhone, keepFocus, toast } from "./dom";
import { disableSync, enableSync, joinSync, lastSynced, syncDetails } from "./sync";
import { addonViews, notifyAddons, showAddon, stopAllAddons, syncAddons } from "./addons";
import { manageAddons } from "./addon-settings";
import { editTask, renderTasks, TaskFilter } from "./tasks";
import { filterDialog } from "./filters";
import { editEvent, renderCalendar } from "./calendar";
import { editHabit, renderHabits } from "./habits";
import { editGoal, renderGoal, renderGoals } from "./goals";
import { newNote, renderNote, renderNotes } from "./notes";
import { loadRunning, renderTime, runningTimer, startTimer, stopTimer, timerBar } from "./timer";
import { Command, openCommandBar, registerCommands } from "./commands";
import { renderInsights } from "./insights";
import { assistantSetupDialog, renderAssistant } from "./assistant";
import { startUpdateChecks, updatesSection } from "./updates";
import { icon } from "./icons";
import { DEFAULT_COLOR } from "./theme";
import { apply as applyLook, chooseTheme, currentLook, endGesture, installedThemes, loadAppearance, setProfileColor, updateAppearance } from "./appearance";
import { renderAppearance } from "./appearance-page";
import { addWidgetDialog, renderDashboard, resetDashboard } from "./dashboard";
import { LIMITS, StartPage } from "./theme-file";
import { loadRecentReminders, loadReminderDefaults, recentReminders, remindersDialog } from "./reminders";

export type View =
  | { kind: "tasks"; filter: TaskFilter } | { kind: "calendar" } | { kind: "habits" } | { kind: "time" }
  | { kind: "goals" } | { kind: "goal"; id: string } | { kind: "notes" } | { kind: "note"; id: string } | { kind: "insights" } | { kind: "claude" }
  | { kind: "appearance" } | { kind: "dashboard" } | { kind: "addon"; id: string };

/** The view a start page opens. */
function startView(page: StartPage): View {
  switch (page) {
    case "today": case "upcoming": case "all": return { kind: "tasks", filter: { kind: page } };
    case "assistant": return { kind: "claude" };
    default: return { kind: page };
  }
}

const state: {
  profiles: ProfilesView | null; lists: List[]; tags: string[]; filters: SavedFilter[]; view: View; navOpen: boolean;
  syncErrors: SyncError[]; goals: Goal[];
} = {
  goals: [],
  filters: [],
  syncErrors: [],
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

/** Every goal, reached and archived ones too, as of the last refresh. */
export function goals() {
  return state.goals;
}

export function savedFilters() {
  return state.filters;
}

let addonsProfile: string | null = null;

/** Stop addons before another profile opens; the next refresh restarts them. */
function stopAddons() {
  stopAllAddons();
  addonsProfile = null;
}

/** Restart addons for the open profile (after switching, or changing addon settings). */
export async function reloadAddons() {
  addonsProfile = state.profiles?.active ?? null;
  const profile = addonsProfile;
  if (profile) await attempt(() => syncAddons(profile, () => render()));
}

/** Reload everything from the active profile and redraw. */
export async function refresh() {
  const [profiles, lists, tags, filters, goals] =
    await Promise.all([api.profiles(), api.lists(), api.tags(), api.filters(), api.goalsAll()]);
  await Promise.all([loadReminderDefaults(), loadRecentReminders(), loadRunning()]);
  const switched = profiles.active !== addonsProfile;
  state.profiles = profiles;
  state.lists = lists;
  state.tags = tags;
  state.filters = filters;
  state.goals = goals;
  // A list, tag or filter view whose list, tag or filter is gone falls back to Today.
  if (state.view.kind === "tasks") {
    const f = state.view.filter;
    if ((f.kind === "list" && !lists.some((l) => l.id === f.id)) || (f.kind === "tag" && !tags.includes(f.tag)) ||
        (f.kind === "filter" && !filters.some((x) => x.id === f.id))) {
      state.view = { kind: "tasks", filter: { kind: "today" } };
    }
  }
  if (switched) {
    if (state.view.kind === "addon") state.view = { kind: "tasks", filter: { kind: "today" } };
    await reloadAddons();
  }
  notifyAddons();
  await render();
}

/** Show a view (from another module). */
export function openView(view: View) {
  go(view);
}

function go(view: View) {
  state.view = view;
  state.navOpen = false;
  viewChanged = true;
  render();
}

/** The next render shows another view: say its name to screen readers. */
let viewChanged = false;

/** The open profile's id, for settings kept on this device per profile. */
export function profileId(): string {
  return state.profiles?.active ?? "";
}

/** The open profile. */
export function currentProfile(): Profile | undefined {
  return activeProfile();
}

function activeProfile(): Profile | undefined {
  return state.profiles?.profiles.find((p) => p.id === state.profiles?.active);
}

function claudeSection(snippet: string): Node[] {
  return [
    h("h3", {}, "Claude Desktop"),
    h("p", { class: "hint" },
      "Let Claude Desktop read and edit your tasks and calendar. In Claude Desktop, open Settings → Developer → Edit Config, " +
      "paste this into the file (merge it with anything already there), save, and restart Claude Desktop. " +
      "Claude Desktop only sees profiles with \"Let Claude Desktop see this profile\" turned on."),
    h("pre", { class: "snippet" }, snippet),
    h("button", { type: "button", class: "ghost", onclick: async () => {
      await navigator.clipboard.writeText(snippet);
      toast("Copied.");
    } }, "Copy"),
  ];
}

async function settingsDialog() {
  const s = await attempt(() => api.settingsGet());
  if (!s) return;
  const snippet = isPhone ? null : await attempt(() => api.mcpConfig());
  const updates = await updatesSection();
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
    isPhone ? h("p", { class: "hint" }, "Reminders for the coming week are scheduled with your phone, so they arrive on time even when tend is closed.") : null,
    isPhone ? null : h("h3", {}, "App"),
    isPhone ? null : check("tray", s.close_to_tray, "Keep running in the tray when the window is closed, so reminders still arrive"),
    isPhone ? null : check("autostart", s.autostart, "Start tend when you sign in"),
    h("h3", {}, "Appearance"),
    h("p", { class: "hint" }, "Theme, light or dark, font, text size, colors, roundness, spacing and layout."),
    h("button", { type: "button", class: "ghost", onclick: (e: Event) => { closeDialogOf(e.currentTarget); go({ kind: "appearance" }); } }, "Change the appearance…"),
    h("h3", {}, "Addons"),
    h("p", { class: "hint" }, "Add features, themes and connections to other apps. Each profile chooses its own addons."),
    h("button", { type: "button", class: "ghost", onclick: () => manageAddons() }, "Manage addons…"),
    ...updates,
    h("h3", {}, "AI assistant"),
    h("p", { class: "hint" }, "Chat inside tend with Claude, ChatGPT, models on OpenRouter or your own server, using your own API keys. Changes it wants to make are shown to you first."),
    h("button", { type: "button", class: "ghost", onclick: () => assistantSetupDialog() }, "Set up the assistant…"),
    ...(snippet ? claudeSection(snippet) : []),
  ].filter(Boolean) as Node[]);
  if (!data) return;
  await attemptThen(() => api.settingsSet({
    reminders: {
      enabled: data.get("enabled") === "on",
      event_lead_minutes: Math.max(0, Number(data.get("lead") ?? 10)),
      day_start: String(data.get("day_start") || "09:00"),
    },
    close_to_tray: data.get("tray") === "on",
    autostart: data.get("autostart") === "on",
  }), loadReminderDefaults);
}

async function attemptThen<T>(fn: () => Promise<T>, then: () => unknown) {
  if ((await attempt(fn)) !== undefined) await then();
}

/** A profile's own reminder times, or the app's. */
function reminderTimesSection(existing?: Profile): { nodes: Node[]; read: (data: FormData) => Profile["reminders"] } {
  const own = existing?.reminders ?? null;
  const ownBox = h("input", { type: "checkbox", name: "own_times", checked: !!own });
  const lead = h("input", { name: "p_lead", type: "number", min: 0, max: 1440, value: String(own?.event_lead_minutes ?? 10) });
  const dayStart = h("input", { name: "p_day_start", type: "time", value: own?.day_start ?? "09:00" });
  const fields = h("div", { class: "row" }, field("Remind before events (minutes)", lead), field("Remind about all-day items at", dayStart));
  const sync = () => { fields.hidden = !ownBox.checked; };
  ownBox.addEventListener("change", sync);
  sync();
  return {
    nodes: [h("label", { class: "check" }, ownBox, h("span", {}, "Use its own reminder times instead of the app's")), fields],
    read: (data) => data.get("own_times") === "on"
      ? { enabled: true, event_lead_minutes: Math.max(0, Number(data.get("p_lead") ?? 10)), day_start: String(data.get("p_day_start") || "09:00") }
      : null,
  };
}

/** Sync status and actions inside the profile settings dialog. */
function syncSection(p: Profile): HTMLElement {
  const closeAnd = (fn: () => Promise<boolean>) => async (e: Event) => {
    closeDialogOf(e.currentTarget);
    if (await fn()) await refresh();
  };
  return h("fieldset", { class: "field sync-box" }, h("legend", {}, "Sync"),
    p.sync === "synced"
      ? h("div", {},
          h("p", {}, h("strong", {}, "Synced"), " · ", lastSynced(p)),
          h("p", { class: "hint path" }, p.sync_folder ?? ""),
          h("div", { class: "row" },
            h("button", { type: "button", class: "ghost", onclick: async () => {
              const errs = await attempt(() => api.syncNow());
              if (errs) { state.syncErrors = errs; toast(errs.length ? errs[0].message : "Synced."); await refresh(); }
            } }, "Sync now"),
            h("button", { type: "button", class: "ghost", onclick: () => syncDetails(p) }, "Details…"),
            h("button", { type: "button", class: "ghost", onclick: closeAnd(() => disableSync(p)) }, "Stop syncing…"),
          ))
      : h("div", {},
          h("p", {}, h("strong", {}, "Local only"), " · never leaves this device."),
          h("button", { type: "button", class: "ghost", onclick: closeAnd(() => enableSync(p)) }, "Turn on sync…")),
  );
}

async function profileDialog(existing?: Profile) {
  const name = h("input", { name: "name", required: true, value: existing?.name ?? "", placeholder: "e.g. Work" });
  const color = h("input", { name: "color", type: "color", value: existing?.color ?? DEFAULT_COLOR });
  const claude = h("input", { type: "checkbox", name: "claude", checked: existing?.claude_access ?? false });
  const inApp = h("input", { type: "checkbox", name: "in_app_claude", checked: existing?.in_app_claude ?? false });
  const notify = h("input", { type: "checkbox", name: "notify", checked: existing?.notify ?? true });
  const times = reminderTimesSection(existing);
  let deleted = false;
  const del = existing && state.profiles!.profiles.length > 1
    ? h("button", { type: "button", class: "danger", onclick: async (e: Event) => {
        const button = e.currentTarget;
        const sure = await confirmDialog(`Delete "${existing.name}"?`,
          "The profile and everything in it disappear from tend. A copy is kept in tend's data folder for 30 days, " +
          "then erased. Other devices that sync it keep their own copies.", "Delete profile");
        if (!sure) return;
        deleted = true;
        closeDialogOf(button);
      } }, "Delete profile")
    : undefined;
  const data = await dialog(existing ? "Profile settings" : "New profile", [
    field("Name", name),
    field("Color", color),
    existing ? syncSection(existing) : h("p", { class: "hint" }, "New profiles start local only: their data never leaves this device. You can turn on sync later in the profile's settings."),
    h("label", { class: "check" }, notify, h("span", {}, "Show reminders from this profile")),
    ...times.nodes,
    h("label", { class: "check" }, inApp, h("span", {}, "Let the assistant in tend see this profile")),
    isPhone ? null : h("label", { class: "check" }, claude, h("span", {}, "Let Claude Desktop see this profile")),
  ].filter(Boolean) as Node[], existing ? "Save" : "Create", del);
  if (deleted && existing) {
    stopAddons();
    await attempt(() => api.profileDelete(existing.id));
    return refresh();
  }
  if (!data) return;
  if (existing) {
    await attempt(() => api.profileUpdate({
      ...existing,
      name: String(data.get("name")),
      color: String(data.get("color")),
      claude_access: isPhone ? existing.claude_access : data.get("claude") === "on",
      in_app_claude: data.get("in_app_claude") === "on",
      notify: data.get("notify") === "on",
      reminders: times.read(data),
    }));
  } else {
    const p = await attempt(() => api.profileCreate(String(data.get("name")), "local"));
    if (!p) return;
    await api.profileUpdate({
      ...p,
      color: String(data.get("color")),
      claude_access: data.get("claude") === "on",
      in_app_claude: data.get("in_app_claude") === "on",
      notify: data.get("notify") === "on",
      reminders: times.read(data),
    });
    stopAddons();
    await api.profileSwitch(p.id);
  }
  await refresh();
}

function sidebar(): HTMLElement {
  const profile = activeProfile();
  const v = state.view;
  const isTasks = (kind: string, id?: string) =>
    v.kind === "tasks" && v.filter.kind === kind &&
    (id === undefined || ((v.filter.kind === "list" || v.filter.kind === "filter") && v.filter.id === id) ||
      (v.filter.kind === "tag" && v.filter.tag === id));
  const nav = (label: string, active: boolean, onclick: () => void, extra?: Node) =>
    h("button", { class: `nav-item${active ? " active" : ""}`, "aria-current": active ? "page" : null, onclick }, h("span", {}, label), extra ?? null);

  const switcher = h("select", {
    class: "profile-select",
    "aria-label": "Profile",
    onchange: async (e: Event) => {
      const id = (e.target as HTMLSelectElement).value;
      if (id === "__new") return profileDialog();
      if (id === "__join") {
        // Joining opens the new profile, so stop this one's addons first.
        stopAddons();
        await joinSync();
        await refresh();
        return;
      }
      // Addons run for one profile; stop them before another one opens.
      stopAddons();
      await attempt(() => api.profileSwitch(id));
      await refresh();
    },
  },
    ...state.profiles!.profiles.map((p) =>
      h("option", { value: p.id, selected: p.id === state.profiles!.active },
        `${p.name}${p.sync === "local" ? "  · local" : "  · synced"}`)),
    h("option", { value: "__new" }, "+ New profile…"),
    h("option", { value: "__join" }, "+ Add a synced profile…"),
  );

  return h("aside", { class: `sidebar${state.navOpen ? " open" : ""}` },
    h("div", { class: "profile-row" },
      h("span", { class: "dot", style: `background:${profile?.color ?? "#888"}` }),
      switcher,
      h("button", { class: "icon", title: "Profile settings", "aria-label": "Profile settings", onclick: () => profileDialog(profile) }, icon("settings")),
    ),
    h("form", { class: "search", role: "search", onsubmit: (e: Event) => {
      e.preventDefault();
      const q = String(new FormData(e.currentTarget as HTMLFormElement).get("q") ?? "").trim();
      if (q) go({ kind: "tasks", filter: { kind: "search", query: q } });
    } },
      h("input", { name: "q", type: "search", placeholder: "Search", "aria-label": "Search tasks and events",
        value: v.kind === "tasks" && v.filter.kind === "search" ? v.filter.query : "" }),
      h("button", { type: "button", class: "icon", title: "Commands (Ctrl+K)", "aria-label": "Commands", "aria-keyshortcuts": "Control+K",
        onclick: () => { state.navOpen = false; openCommandBar(); } }, icon("command"))),
    h("nav", { "aria-label": "Views" },
      nav("Dashboard", v.kind === "dashboard", () => go({ kind: "dashboard" })),
      nav("Today", isTasks("today"), () => go({ kind: "tasks", filter: { kind: "today" } })),
      nav("Upcoming", isTasks("upcoming"), () => go({ kind: "tasks", filter: { kind: "upcoming" } })),
      nav("All tasks", isTasks("all"), () => go({ kind: "tasks", filter: { kind: "all" } })),
      nav("Calendar", v.kind === "calendar", () => go({ kind: "calendar" })),
      nav("Habits", v.kind === "habits", () => go({ kind: "habits" })),
      nav("Goals", v.kind === "goals" || v.kind === "goal", () => go({ kind: "goals" })),
      nav("Notes", v.kind === "notes" || v.kind === "note", () => go({ kind: "notes" })),
      nav("Time", v.kind === "time", () => go({ kind: "time" })),
      nav("Insights", v.kind === "insights", () => go({ kind: "insights" })),
      nav("Assistant", v.kind === "claude", () => go({ kind: "claude" })),
      nav("Reminders", false, () => {
        // On a phone, the menu closes behind it.
        state.navOpen = false;
        render();
        remindersDialog(refresh);
      },
        recentReminders().length
          ? h("span", { class: "count", "aria-label": `${recentReminders().length} to deal with` }, String(recentReminders().length))
          : undefined),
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
      } }, icon("plus")),
    ),
    h("nav", { "aria-label": "Lists" }, ...state.lists.map((l) => nav(l.name, isTasks("list", l.id), () => go({ kind: "tasks", filter: { kind: "list", id: l.id } })))),
    h("div", { class: "nav-heading" },
      h("span", {}, "Filters"),
      h("button", { class: "icon", title: "New filter", "aria-label": "New filter", onclick: async () => {
        const f = await filterDialog();
        if (f) {
          state.view = { kind: "tasks", filter: { kind: "filter", id: f.id } };
          await refresh();
        }
      } }, icon("plus")),
    ),
    h("nav", { "aria-label": "Filters" }, ...state.filters.map((f) => nav(f.name, isTasks("filter", f.id), () => go({ kind: "tasks", filter: { kind: "filter", id: f.id } })))),
    state.tags.length ? h("div", { class: "nav-heading" }, h("span", {}, "Tags")) : null,
    h("nav", { class: "tags", "aria-label": "Tags" }, ...state.tags.map((t) => nav(`#${t}`, isTasks("tag", t), () => go({ kind: "tasks", filter: { kind: "tag", tag: t } })))),
    addonViews().length ? h("div", { class: "nav-heading" }, h("span", {}, "Addons")) : null,
    h("nav", { "aria-label": "Addons" }, ...addonViews().map((a) =>
      nav(a.title, v.kind === "addon" && v.id === a.addonId, () => go({ kind: "addon", id: a.addonId })))),
    h("div", { class: "spacer" }),
    state.syncErrors.length
      ? h("p", { class: "sync-error", title: state.syncErrors.map((e) => `${e.profile}: ${e.message}`).join("\n") },
          `⚠ Sync problem: ${state.syncErrors[0].profile}`)
      : null,
    nav("Settings", v.kind === "appearance", settingsDialog),
  );
}

async function render() {
  if (!state.profiles) return;
  // The keyboard stays on the same control across the redraw.
  const restoreFocus = keepFocus();
  const wasIn = document.activeElement?.closest("main, .sidebar");
  const main = h("main", { id: "main", tabindex: -1 });
  const skip = h("a", { class: "skip-link", href: "#main", onclick: (e: Event) => { e.preventDefault(); main.focus(); } }, "Skip to main content");
  const menu = h("button", { class: "icon menu-toggle", "aria-label": "Menu", onclick: () => { state.navOpen = !state.navOpen; render(); } }, icon("menu"));
  const scrim = state.navOpen ? h("div", { class: "scrim", onclick: () => { state.navOpen = false; render(); } }) : null;
  app.replaceChildren(skip, sidebar(), scrim ?? "",
    h("div", { class: "content" }, h("div", { class: "topbar" }, menu), state.view.kind === "time" ? null : timerBar(), main));
  setProfileColor(activeProfile()?.color ?? DEFAULT_COLOR);
  const v = state.view;
  showAddon(v.kind === "addon" ? v.id : null);
  if (v.kind === "calendar") await renderCalendar(main);
  else if (v.kind === "habits") await renderHabits(main);
  else if (v.kind === "time") await renderTime(main);
  else if (v.kind === "insights") await renderInsights(main);
  else if (v.kind === "claude") await renderAssistant(main);
  else if (v.kind === "goals") await renderGoals(main);
  else if (v.kind === "goal") await renderGoal(main, v.id);
  else if (v.kind === "notes") await renderNotes(main);
  else if (v.kind === "note") await renderNote(main, v.id);
  else if (v.kind === "appearance") await renderAppearance(main);
  else if (v.kind === "dashboard") await renderDashboard(main);
  else if (v.kind === "tasks") await renderTasks(main, v.filter);
  const title = main.querySelector("h1")?.textContent?.trim() || "tend";
  document.title = title === "tend" ? "tend" : `${title} · tend`;
  if (viewChanged) {
    viewChanged = false;
    announce(title);
  }
  restoreFocus(() => {
    if (!wasIn) return null;
    if (wasIn.matches(".sidebar")) return app.querySelector<HTMLElement>(".sidebar .nav-item[aria-current=page]");
    const heading = main.querySelector<HTMLElement>("h1");
    if (heading) heading.tabIndex = -1;
    return heading ?? main;
  });
}

// ---- commands (Ctrl+K) and keyboard shortcuts ----

const VIEWS: [string, View, string?][] = [
  ["Dashboard", { kind: "dashboard" }, "home widgets"],
  ["Today", { kind: "tasks", filter: { kind: "today" } }],
  ["Upcoming", { kind: "tasks", filter: { kind: "upcoming" } }],
  ["All tasks", { kind: "tasks", filter: { kind: "all" } }],
  ["Calendar", { kind: "calendar" }, "events schedule"],
  ["Habits", { kind: "habits" }],
  ["Goals", { kind: "goals" }],
  ["Notes", { kind: "notes" }],
  ["Time", { kind: "time" }, "timer focus tracking"],
  ["Insights", { kind: "insights" }, "stats charts"],
  ["Assistant", { kind: "claude" }, "ai chat claude chatgpt"],
];

/** Change the text size by `step` pixels (0 = back to the theme's). */
function textSize(step: number) {
  updateAppearance((a) => {
    const font = (a.changes.font ??= {});
    if (step === 0) delete font.size;
    else font.size = Math.min(LIMITS.fontSize.max, Math.max(LIMITS.fontSize.min, currentLook().font.size + step));
  });
  endGesture();
  announce(`Text size ${currentLook().font.size} pixels`);
}

registerCommands("app", (query) => {
  const q = query.trim();
  const cmds: Command[] = [
    ...VIEWS.map(([title, view, keywords]): Command => ({ id: `go:${title}`, title, group: "Go to", keywords, run: () => go(view) })),
    { id: "go:reminders", title: "Reminders", group: "Go to", keywords: "notifications snooze", run: () => remindersDialog(refresh) },
    ...state.lists.map((l): Command => ({ id: `list:${l.id}`, title: l.name, group: "List", run: () => go({ kind: "tasks", filter: { kind: "list", id: l.id } }) })),
    ...state.filters.map((f): Command => ({ id: `filter:${f.id}`, title: f.name, group: "Filter", run: () => go({ kind: "tasks", filter: { kind: "filter", id: f.id } }) })),
    ...state.tags.map((t): Command => ({ id: `tag:${t}`, title: `#${t}`, group: "Tag", run: () => go({ kind: "tasks", filter: { kind: "tag", tag: t } }) })),
    ...state.goals.filter((g) => !g.archived).map((g): Command => ({ id: `goal:${g.id}`, title: g.title, group: "Goal", run: () => go({ kind: "goal", id: g.id }) })),
    ...addonViews().map((a): Command => ({ id: `addon:${a.addonId}`, title: a.title, group: "Addon", run: () => go({ kind: "addon", id: a.addonId }) })),
    { id: "new:task", title: "New task", group: "Create", shortcut: "Ctrl+N", keywords: "add todo", run: () => editTask(null) },
    { id: "new:event", title: "New event", group: "Create", keywords: "add calendar meeting", run: () => editEvent(null, new Date(), Math.min(23, new Date().getHours() + 1)) },
    { id: "new:habit", title: "New habit", group: "Create", run: () => editHabit(null) },
    { id: "new:goal", title: "New goal", group: "Create", run: () => editGoal(null) },
    { id: "new:note", title: "New note", group: "Create", run: () => newNote() },
    runningTimer()
      ? { id: "timer:stop", title: "Stop the timer", group: "Time", run: () => stopTimer().then(refresh) }
      : { id: "timer:start", title: "Start a timer", group: "Time", keywords: "track", run: () => startTimer("track", null).then(refresh) },
    runningTimer() ? null : { id: "timer:focus", title: "Start a focus session", group: "Time", keywords: "pomodoro", run: () => startTimer("focus", null).then(refresh) },
    { id: "settings", title: "Settings", group: "Open", keywords: "preferences options", run: () => settingsDialog() },
    { id: "widget-add", title: "Add a widget to the Dashboard", group: "Dashboard", keywords: "widget home", run: async () => { if (state.view.kind !== "dashboard") go({ kind: "dashboard" }); await addWidgetDialog(); } },
    { id: "widget-reset", title: "Reset the Dashboard", group: "Dashboard", keywords: "widgets home default", run: async () => { await resetDashboard(); go({ kind: "dashboard" }); } },
    { id: "appearance", title: "Appearance", group: "Open", keywords: "theme font size colors dark light look layout", run: () => go({ kind: "appearance" }) },
    { id: "profile:settings", title: "Profile settings", group: "Open", keywords: "sync", run: () => profileDialog(activeProfile()) },
    ...(state.profiles?.profiles ?? []).filter((p) => p.id !== state.profiles?.active).map((p): Command => ({
      id: `profile:${p.id}`, title: `Switch to ${p.name}`, group: "Profile", run: async () => {
        stopAddons();
        await attempt(() => api.profileSwitch(p.id));
        await refresh();
      } })),
    { id: "mode:light", title: "Light mode", group: "Appearance", run: () => { updateAppearance((a) => { a.changes.mode = "light"; }); endGesture(); } },
    { id: "mode:dark", title: "Dark mode", group: "Appearance", run: () => { updateAppearance((a) => { a.changes.mode = "dark"; }); endGesture(); } },
    { id: "mode:system", title: "Same mode as the system", group: "Appearance", keywords: "light dark auto", run: () => { updateAppearance((a) => { a.changes.mode = "system"; }); endGesture(); } },
    ...installedThemes().themes.map((t): Command => ({ id: `theme:${t.id}`, title: `${t.doc.name ?? t.id} theme`, group: "Appearance", run: () => chooseTheme(t.id) })),
    { id: "text:bigger", title: "Bigger text", group: "Appearance", shortcut: "Ctrl+=", keywords: "zoom larger font size", run: () => textSize(1) },
    { id: "text:smaller", title: "Smaller text", group: "Appearance", shortcut: "Ctrl+-", keywords: "zoom font size", run: () => textSize(-1) },
    { id: "text:reset", title: "Normal text size", group: "Appearance", shortcut: "Ctrl+0", keywords: "zoom reset font size", run: () => textSize(0) },
    { id: "help:keys", title: "Keyboard shortcuts", group: "Help", keywords: "keys hotkeys", run: () => shortcutsDialog() },
  ].filter((c): c is Command => c !== null);
  if (q) {
    cmds.push(
      { id: "search", title: `Search for "${q}"`, group: "Search", run: () => go({ kind: "tasks", filter: { kind: "search", query: q } }) },
      { id: "add", title: `Add task "${q}"`, group: "Create", run: () => editTask(null, { title: q }) },
    );
  }
  return cmds;
});

const SHORTCUTS: [string, string][] = [
  ["Ctrl+K", "Open the command bar"],
  ["Ctrl+N", "New task"],
  ["Ctrl+= / Ctrl+-", "Bigger or smaller text"],
  ["Ctrl+0", "Normal text size"],
  ["Alt+arrows", "On a calendar item: move it a day, or 15 minutes (a week in the month view)"],
  ["Escape", "Close a dialog or the command bar"],
  ["Tab, Shift+Tab", "Move between controls; the first stop skips to the page"],
];

function shortcutsDialog() {
  return dialog("Keyboard shortcuts", [
    h("table", { class: "shortcuts" },
      h("tbody", {}, ...SHORTCUTS.map(([k, what]) => h("tr", {}, h("th", { scope: "row" }, h("kbd", {}, k)), h("td", {}, what))))),
    h("p", { class: "hint" }, "On a Mac, use ⌘ instead of Ctrl."),
  ], "Done", undefined, false);
}

addEventListener("keydown", (e) => {
  const mod = e.ctrlKey || e.metaKey;
  if (!mod || e.altKey) return;
  const inDialog = !!document.querySelector("dialog[open]");
  const key = e.key.toLowerCase();
  if (key === "k" && !e.shiftKey) {
    if (inDialog && !document.querySelector("dialog.command-bar[open]")) return;
    e.preventDefault();
    openCommandBar();
  } else if (inDialog) {
    return;
  } else if (key === "n" && !e.shiftKey) {
    e.preventDefault();
    editTask(null);
  } else if (key === "=" || key === "+") {
    e.preventDefault();
    textSize(1);
  } else if (key === "-") {
    e.preventDefault();
    textSize(-1);
  } else if (key === "0") {
    e.preventDefault();
    textSize(0);
  }
});

attempt(async () => {
  await loadAppearance();
  state.view = startView(currentLook().layout.start);
  await refresh();
});
startUpdateChecks();
// "Same as system" follows the system's mode; the accent's colors depend on it too.
matchMedia("(prefers-color-scheme: dark)").addEventListener("change", () => { applyLook(); render(); });
// A reminder was shown: update the count beside Reminders. On phones the
// system shows them, so look again every minute.
async function recheckReminders() {
  const before = recentReminders().map((r) => r.key).join();
  const now = (await loadRecentReminders()).map((r) => r.key).join();
  if (now !== before) render();
}
listen("reminders-changed", () => recheckReminders());
setInterval(recheckReminders, 60_000);
// Another device's edits arrived for the open profile.
listen("data-changed", () => attempt(refresh));
addEventListener("tend-data-changed", () => attempt(refresh));
listen<SyncError[]>("sync-status", (e) => {
  const had = state.syncErrors.length;
  state.syncErrors = e.payload;
  if (had || e.payload.length) render();
});
