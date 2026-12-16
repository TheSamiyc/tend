// A stand-in for tend's Rust side, injected before the app loads, so UI
// tests can run in a plain browser. Every call is recorded in window.__calls.
(() => {
  const today = new Date();
  const pad = (n) => String(n).padStart(2, "0");
  const ymd = `${today.getFullYear()}-${pad(today.getMonth() + 1)}-${pad(today.getDate())}`;
  const profile = (id, name, sync) => ({
    id, name, color: window.__profileColor ?? "#6b8afd", sync, sync_folder: sync === "synced" ? "C:/Drive/tend-home" : null,
    claude_access: false, in_app_claude: !!window.__inAppClaude, notify: true, sync_id: null, last_synced: null, addons: {},
  });
  const aiState = () => window.__ai ??= window.__aiConns
    ? { connections: window.__aiConns, active: window.__aiConns[0]?.id ?? null }
    : window.__claudeKey
      ? { connections: [{ id: "claude", provider: "anthropic", name: "Claude", model: "claude-opus-5-5", key_saved: true }], active: "claude" }
      : { connections: [], active: null };
  const daysBack = (n) => {
    const d = new Date(today.getFullYear(), today.getMonth(), today.getDate() - n);
    return `${d.getFullYear()}-${pad(d.getMonth() + 1)}-${pad(d.getDate())}`;
  };
  const scheduledOn = (habit, date) => {
    const byday = /BYDAY=([A-Z,]+)/.exec(habit.rrule)?.[1].split(",");
    if (!byday) return true;
    const [y, mo, d] = date.split("-").map(Number);
    return byday.includes(["SU", "MO", "TU", "WE", "TH", "FR", "SA"][new Date(y, mo - 1, d).getDay()]);
  };
  const dayOf = (x, date) => {
    const value = x.values[date] ?? null;
    return { date, scheduled: scheduledOn(x.habit, date), value, done: value !== null && value >= x.habit.target };
  };
  const habitStatus = (x) => {
    const week = [6, 5, 4, 3, 2, 1, 0].map((n) => dayOf(x, daysBack(n)));
    let streak = 0;
    for (const d of [...week].reverse()) {
      if (d.done) streak++;
      else if (d.scheduled && d.date !== ymd) break;
    }
    return { habit: x.habit, today: week[6], streak, best_streak: Math.max(streak, x.best ?? 0), week, rate_30: x.rate ?? null };
  };
  const habit = (id, name, kind, target, unit, rrule) => ({
    id, name, kind, target, unit, color: null, remind_at: null, archived: false, rrule, created_at: "x",
  });
  // Time entries keep UTC instants like the real thing.
  const iso = (d) => d.toISOString().replace(/\.\d+Z$/, "Z");
  const todayAt = (hh, mm) => iso(new Date(today.getFullYear(), today.getMonth(), today.getDate(), hh, mm));
  const taskTitle = (id) => db.tasks.find((t) => t.id === id)?.title ?? null;
  const withSeconds = (e) => ({
    ...e, task_title: taskTitle(e.task_id),
    seconds: Math.max(0, Math.floor(((e.end ? Date.parse(e.end) : Date.now()) - Date.parse(e.start)) / 1000)),
  });
  const settle = () => {
    for (const e of db.time) {
      if (!e.end && e.planned && Date.parse(e.start) + e.planned * 60000 <= Date.now()) e.end = iso(new Date(Date.parse(e.start) + e.planned * 60000));
    }
  };
  const runningEntry = () => { settle(); return db.time.find((e) => !e.end && !e.deleted); };
  const localTime = (s) => (s.endsWith("Z") ? s : iso(new Date(s)));
  const db = {
    profiles: { active: "p1", profiles: [profile("p1", "Home", window.__homeSync ?? "synced"), profile("p2", "Work", "local")] },
    tasks: [{
      id: "t1", list_id: null, parent_id: null, title: "Water plants", notes: "", due: ymd, priority: 0,
      rrule: null, completed_at: null, tags: [], created_at: "x", goal_id: window.__noGoals ? null : "g1",
    }, {
      id: "t3", list_id: null, parent_id: null, title: "Answer email", notes: "", due: null, priority: 3,
      rrule: null, completed_at: null, tags: [], created_at: "x",
    }],
    filters: [],
    templates: [],
    notes: window.__noNotes ? [] : [
      { id: "n1", title: "Packing list", body: "# Packing list\n\nFor the **spring race**, see [the route](https://example.com/route).\n\n- [ ] Running shoes\n- [x] Bib\n\n<img src=x onerror=alert(1)>", pinned: true, goal_id: "g1", task_id: null, created_at: "x", updated_at: new Date().toISOString() },
      { id: "n2", title: "Book ideas", body: "Something about gardens", pinned: false, goal_id: null, task_id: null, created_at: "x", updated_at: "2026-11-02T10:00:00.000Z" },
    ],
    // "Run a 10k" with a milestone done of two and "Water plants" linked.
    goals: window.__noGoals ? [] : [{
      goal: { id: "g1", title: "Run a 10k", notes: "For the spring race.", due: "2027-04-01", color: null, completed_at: null, archived: false, created_at: "x" },
      milestones: [
        { id: "m1", goal_id: "g1", title: "Run 5k", due: null, done_at: "x" },
        { id: "m2", goal_id: "g1", title: "Run 8k", due: "2027-03-01", done_at: null },
      ],
    }],
    // A morning's work on "Water plants" and a focus session, unless a test
    // sets window.__noTime; window.__running starts a timer (minutes ago).
    time: window.__noTime ? [] : [
      { id: "te1", task_id: "t1", note: "", kind: "track", start: todayAt(0, 5), end: todayAt(0, 50), planned: null },
      { id: "te2", task_id: null, note: "Planning", kind: "focus", start: todayAt(0, 55), end: todayAt(1, 20), planned: 25 },
    ],
    habits: window.__noHabits ? [] : [
      { habit: habit("h1", "Drink water", "count", 8, "glasses", "FREQ=DAILY"), values: { [daysBack(1)]: 8, [daysBack(2)]: 8, [ymd]: 3 }, best: 5, rate: 0.6 },
      { habit: habit("h2", "Stretch", "check", 1, "", "FREQ=WEEKLY;BYDAY=MO,TU,WE,TH,FR"), values: {} },
      { habit: { ...habit("h3", "Old habit", "check", 1, "", "FREQ=DAILY"), archived: true }, values: {} },
    ],
    // Shown in the Reminders list until snoozed or put away.
    reminders: window.__noReminders ? [] : [
      { key: `task:t1:${ymd}`, title: "Water plants", body: "Due today", at: `${ymd}T09:00`, kind: "task", item_id: "t1", item_when: ymd },
      { key: `event:e1:${ymd}T09:00`, title: "Standup", body: "Starts at 9:00 AM", at: `${ymd}T08:50`, kind: "event", item_id: "e1", item_when: `${ymd}T09:00` },
    ],
  };
  const goalStatus = (x) => {
    const tasks = db.tasks.filter((t) => t.goal_id === x.goal.id)
      .map((t) => ({ id: t.id, title: t.title, due: t.due, done: !!t.completed_at, repeats: !!t.rrule }));
    const habits = db.habits.filter((y) => y.habit.goal_id === x.goal.id)
      .map((y) => ({ id: y.habit.id, name: y.habit.name, rate_30: y.rate ?? null, streak: 0 }));
    const ms = x.milestones.filter((m) => !m.deleted);
    const parts = ms.length + tasks.filter((t) => !t.repeats).length + habits.length;
    const done = ms.filter((m) => m.done_at).length + tasks.filter((t) => !t.repeats && t.done).length +
      habits.reduce((n, y) => n + (y.rate_30 ?? 0), 0);
    return { goal: x.goal, milestones: ms, tasks, habits, progress: parts ? done / parts : null };
  };
  const goalOf = (id) => db.goals.find((x) => x.goal.id === id && !x.deleted);
  if (window.__running) {
    db.time.push({ id: "run", task_id: "t3", note: "", kind: window.__running.kind ?? "track",
      start: iso(new Date(Date.now() - window.__running.minutes * 60000)), end: null, planned: window.__running.planned ?? null });
  }
  const listeners = {};
  const layoutKey = () => db.profiles.active === "p1" ? "__mock.layout" : `__mock.layout.${db.profiles.active}`;
  const handlers = {
    profiles: () => db.profiles,
    lists: () => [],
    tags: () => [],
    tasks_due_between: () => db.tasks,
    tasks_today: () => db.tasks,
    // A task with time set aside for it today, 14:00 for 90 minutes.
    tasks_on_calendar: () => [...db.tasks, {
      id: "t2", list_id: null, parent_id: null, title: "Write report", notes: "", due: null, priority: 0, rrule: null,
      completed_at: null, tags: [], created_at: "x", start: `${ymd}T14:00`, deadline: null, estimate_minutes: 90,
    }],
    search: ({ query }) => ({
      notes: db.notes.filter((n) => !n.deleted && (n.title + n.body).toLowerCase().includes(query.toLowerCase())),
      tasks: db.tasks.filter((t) => t.title.toLowerCase().includes(query.toLowerCase())),
      events: query.toLowerCase().includes("dentist")
        ? [{ id: "e9", title: "Dentist", notes: "", location: "Main St", start: "2026-12-20T10:00", end: null, all_day: false, rrule: null, ics_uid: null }]
        : [],
    }),
    tasks: () => db.tasks,
    // Sorted by title when asked, so tests can see the sort was passed on.
    filter_tasks: ({ filter }) => {
      const out = db.tasks.filter((t) => !filter.min_priority || t.priority >= filter.min_priority);
      return filter.sort === "title" ? [...out].sort((a, b) => a.title.localeCompare(b.title)) : out;
    },
    filters: () => db.filters,
    templates: () => db.templates,
    template_from_task: ({ taskId, name }) => {
      const t = db.tasks.find((x) => x.id === taskId);
      const tpl = { id: `tpl${db.templates.length + 1}`, name, spec: { title: t.title, notes: "", priority: t.priority, tags: [], rrule: null, estimate_minutes: null, due_in_days: 0, due_time: null, subtasks: ["Step one"] } };
      db.templates.push(tpl);
      return tpl;
    },
    template_use: ({ id }) => ({ ...db.tasks[0], id: "made", title: db.templates.find((t) => t.id === id).spec.title }),
    template_delete: ({ id }) => { db.templates = db.templates.filter((t) => t.id !== id); return null; },
    tasks_bulk_update: ({ ids }) => db.tasks.filter((t) => ids.includes(t.id)),
    tasks_bulk_complete: ({ ids }) => db.tasks.filter((t) => ids.includes(t.id)),
    tasks_bulk_delete: () => null,
    tasks_bulk_restore: ({ ids }) => db.tasks.filter((t) => ids.includes(t.id)),
    filter_create: ({ name, filter }) => { const f = { id: `f${db.filters.length + 1}`, name, filter }; db.filters.push(f); return f; },
    filter_update: ({ id, name, filter }) => {
      const f = db.filters.find((x) => x.id === id);
      Object.assign(f, { name, filter });
      return f;
    },
    filter_delete: ({ id }) => { db.filters = db.filters.filter((f) => f.id !== id); return null; },
    task_update: ({ id, input }) => ({ id, completed_at: null, created_at: "x", ...input }),
    task_create: ({ input }) => {
      const t = { id: "new", completed_at: null, created_at: "x", notes: "", list_id: null, parent_id: null, rrule: null, ...input };
      if (window.__keepCreated) db.tasks.push(t);
      return t;
    },
    task_delete: ({ id }) => { db.tasks = db.tasks.filter((t) => t.id !== id); return null; },
    task_restore: () => null,
    // Tests can install fake addons with window.__addons = [{ manifest, granted, code?, css? }].
    addons_list: () => ({
      installed: (window.__addons ?? []).map((a) => ({ manifest: a.manifest, enabled: true, granted: a.granted })),
      samples: [],
      permissions: { "tasks:read": "See your tasks and lists", notifications: "Show notifications" },
    }),
    addon_file: ({ id, which }) => {
      const a = (window.__addons ?? []).find((x) => x.manifest.id === id);
      return which === "main" ? a?.code : a?.css;
    },
    "plugin:dialog|save": () => "C:/Users/me/Documents/tend-calendar.ics",
    export_ics: () => true,
    // Appearance: kept in localStorage so it survives a reload. Tests can
    // start with window.__appearance (text) and window.__themes ([{ id, text }]).
    appearance_get: () => localStorage.getItem("__mock.appearance") ?? window.__appearance ?? "",
    appearance_set: ({ text }) => { JSON.parse(text); localStorage.setItem("__mock.appearance", text); return null; },
    // The open profile's layouts; start with window.__layout (text).
    // Each profile has its own layout file; the first profile's is "__mock.layout".
    layout_get: () => localStorage.getItem(layoutKey()) ?? (db.profiles.active === "p1" ? window.__layout : window.__layouts?.[db.profiles.active]) ?? "",
    layout_set: ({ text }) => { JSON.parse(text); localStorage.setItem(layoutKey(), text); return null; },
    // Events: tend listens through the event plugin; window.__emit(name, payload) sends one.
    "plugin:event|listen": ({ event, handler }) => { (listeners[event] ??= []).push(handler); return handler; },
    "plugin:event|unlisten": () => null,
    themes_list: () => JSON.parse(localStorage.getItem("__mock.themes") ?? "null") ?? window.__themes ?? [],
    theme_write: ({ id, text }) => {
      JSON.parse(text);
      const list = (JSON.parse(localStorage.getItem("__mock.themes") ?? "null") ?? window.__themes ?? []).filter((t) => t.id !== id);
      list.push({ id, text });
      localStorage.setItem("__mock.themes", JSON.stringify(list));
      return null;
    },
    theme_delete: ({ id }) => {
      const list = (JSON.parse(localStorage.getItem("__mock.themes") ?? "null") ?? window.__themes ?? []).filter((t) => t.id !== id);
      localStorage.setItem("__mock.themes", JSON.stringify(list));
      return null;
    },
    themes_open_folder: () => null,
    theme_export: () => true,
    app_version: () => "0.0.0-test",
    reminder_defaults: () => ({ enabled: true, event_lead_minutes: 10, day_start: "09:00" }),
    reminders_recent: () => db.reminders,
    reminder_snooze: ({ reminder }) => { db.reminders = db.reminders.filter((r) => r.key !== reminder.key); return `${ymd}T23:59`; },
    reminder_dismiss: ({ key }) => { db.reminders = db.reminders.filter((r) => r.key !== key); return null; },
    task_complete: ({ id }) => ({ ...db.tasks.find((t) => t.id === id), completed_at: "x" }),
    profile_update: ({ profile }) => {
      const i = db.profiles.profiles.findIndex((p) => p.id === profile.id);
      if (i >= 0) db.profiles.profiles[i] = profile;
      return profile;
    },
    // Saved AI connections. window.__claudeKey starts with the Claude
    // connection tend 0.3 made; window.__aiConns with any list.
    ai_status: () => {
      const ai = aiState();
      return {
        connections: ai.connections.map((c) => ({ ...c })), active: ai.active, key_store: "Windows Credential Manager", waiting: false,
        sync_profiles: db.profiles.profiles.filter((p) => p.sync === "synced").map((p) => [p.id, p.name]),
        providers: [
          { id: "anthropic", label: "Claude (Anthropic)", short_name: "Claude", api_name: "the Claude API",
            models: [["claude-opus-5-5", "Claude Opus 5.5"], ["claude-sonnet-5-5", "Claude Sonnet 5.5"], ["claude-haiku-5-5", "Claude Haiku 5.5"]],
            key_url: "https://console.anthropic.com/settings/keys", key_hint: "sk-ant-…", key_optional: false, needs_base_url: false },
          { id: "openai", label: "ChatGPT (OpenAI)", short_name: "ChatGPT", api_name: "the OpenAI API",
            models: [["gpt-6.3-astra", "GPT-6.3 Astra"], ["gpt-6.2-sol", "GPT-6.2 Sol"]],
            key_url: "https://platform.openai.com/api-keys", key_hint: "sk-…", key_optional: false, needs_base_url: false },
          { id: "openrouter", label: "OpenRouter", short_name: "OpenRouter", api_name: "OpenRouter",
            models: [["~anthropic/claude-opus-latest", "Claude Opus (latest)"], ["~openai/gpt-sol-latest", "GPT Sol (latest)"]],
            key_url: "https://openrouter.ai/settings/keys", key_hint: "sk-or-…", key_optional: false, needs_base_url: false },
          { id: "custom", label: "Other (OpenAI-compatible server)", short_name: "My server", api_name: "the AI server",
            models: [], key_url: null, key_hint: "Leave empty if the server needs none", key_optional: true, needs_base_url: true },
        ],
      };
    },
    ai_connection_save: ({ connection: c, key }) => {
      const ai = aiState();
      if (key !== null && /\s/.test(key)) throw "That doesn't look like an API key.";
      if (!c.model) throw "Choose or type a model.";
      if (c.provider === "custom" && !/^(https:\/\/.|http:\/\/localhost)/.test(c.base_url ?? "")) throw "Use an https:// address.";
      const names = { anthropic: "Claude", openai: "ChatGPT", openrouter: "OpenRouter", custom: "My server" };
      const old = ai.connections.find((x) => x.id === c.id);
      if (!old && !key && c.provider !== "custom") throw `Paste your API key for ${names[c.provider]}.`;
      const id = c.id ?? `c${ai.connections.length + 1}`;
      const conn = { id, provider: c.provider, name: c.name || names[c.provider], model: c.model,
        ...(c.base_url ? { base_url: c.base_url } : {}), ...(c.sync_profile ? { sync: { profile: c.sync_profile } } : {}),
        key_saved: !!key || !!old?.key_saved };
      if (old) { delete old.sync; Object.assign(old, conn); }
      else { ai.connections.push(conn); ai.active = id; }
      return id;
    },
    ai_connection_remove: ({ id }) => {
      const ai = aiState();
      ai.connections = ai.connections.filter((c) => c.id !== id);
      if (ai.active === id) ai.active = ai.connections[0]?.id ?? null;
      return null;
    },
    ai_connection_use: ({ id }) => { aiState().active = id; return null; },
    ai_models: () => [["openai/gpt-6.2-sol", "OpenAI: GPT-6.2 Sol"], ["google/gemini-3.5-pro", "Google: Gemini 3.5 Pro"]],
    ai_reset: () => null,
    ai_send: ({ text }) => {
      if (window.__claudeFail) { window.__claudeFail = false; throw "Couldn't reach the Claude API. Check the internet connection."; }
      if (/milk/i.test(text)) {
        return { kind: "needs_approval", text: "I'll add **Buy milk** for tomorrow.", actions: [],
          pending: [{ id: "c1", tool: "create_task", title: "Create task", summary: "title: Buy milk · due: 2026-12-17", destructive: false }] };
      }
      return { kind: "reply", text: "You have **2 tasks** today:\n\n- Water plants\n- Call mom", actions: [], note: null };
    },
    ai_decide: ({ allowed }) => ({
      kind: "reply", text: allowed.length ? "Added." : "Okay, I left it.", note: null,
      actions: [{ title: "Create task", summary: "title: Buy milk · due: 2026-12-17", status: allowed.length ? "done" : "declined", error: null }],
    }),
    settings_get: () => ({ reminders: { enabled: true, event_lead_minutes: 10, day_start: "09:00" }, close_to_tray: true, autostart: false }),
    // window.__updateError makes the check fail with that message;
    // window.__update is the update it finds.
    update_check: () => { if (window.__updateError) throw window.__updateError; return window.__update ?? null; },
    sync_now: () => [],
    sync_info: () => ({
      key_store: "Windows Credential Manager",
      this_device: "DESKTOP-1",
      devices: [
        { id: "aaaaaaaa-1", name: "Android phone", written_at: "2026-12-15T10:00:00.000Z", merged_at: "2026-12-15T10:01:00.000Z", format: 2 },
        { id: "bbbbbbbb-2", name: "", written_at: "2026-12-14T09:00:00.000Z", merged_at: "2026-12-15T10:01:00.000Z", format: 1 },
      ],
      conflicts: [
        { at: "2026-12-15T10:01:00.000Z", kind: "task", item_id: "t1", title: "Pay rent", field: "due", kept: "2026-12-31", lost: "" },
      ],
      history: [
        { at: "2026-12-15T10:01:00.000Z", pulled: 2, devices: 2, published: true, conflicts: 1, problems: [], error: null },
        { at: "2026-12-15T09:00:00.000Z", pulled: 0, devices: 0, published: false, conflicts: 0, problems: [], error: "folder not found: C:/Drive/tend-home" },
      ],
    }),
    sync_disable: () => profile("p1", "Home", "local"),
    sync_pick_folder: () => ({ uri: "content://com.android.externalstorage.documents/tree/primary%3ASync", name: "Sync" }),
    sync_enable: () => profile("p2", "Work", "synced"),
    profile_delete: () => db.profiles,
    // A weekly standup at 09:00 that began a week ago, unless a test sets
    // window.__noEvents.
    events_between: () => {
      if (window.__noEvents) return [];
      const back = new Date(today.getTime() - 7 * 86400000);
      const first = `${back.getFullYear()}-${pad(back.getMonth() + 1)}-${pad(back.getDate())}`;
      const event = {
        id: "e1", title: "Standup", notes: "", location: "", start: `${first}T09:00`, end: `${first}T09:30`,
        all_day: false, rrule: "FREQ=WEEKLY", ics_uid: null, series_id: null, recurrence_id: null, tz: null,
        reminders: window.__standupReminders ?? null,
      };
      return [{ event, start: `${ymd}T09:00`, end: `${ymd}T09:30`, recurrence_id: `${ymd}T09:00` }];
    },
    event_edit_occurrence: ({ seriesId, start, input }) => ({ id: `${seriesId}:${start}`, ...input }),
    event_update: ({ id, input }) => ({ id, ...input }),
    event_create: ({ input }) => ({ id: "new", ...input }),
    event_cancel_occurrence: ({ seriesId, start }) => ({ id: `${seriesId}:${start}`, created: true }),
    event_undo_cancel_occurrence: () => null,
    // Habits: "Drink water" (a count, every day) and "Stretch" (a check, on
    // weekdays), unless a test sets window.__noHabits. Values by date.
    habit_statuses: () => db.habits.filter((x) => !x.habit.archived).map(habitStatus),
    habits_all: () => db.habits.map((x) => x.habit),
    habit_create: ({ input }) => {
      const habit = { id: `h${db.habits.length + 1}`, ...input, target: input.kind === "check" ? 1 : input.target, rrule: input.rrule ?? "FREQ=DAILY", created_at: "x" };
      db.habits.push({ habit, values: {} });
      return habit;
    },
    habit_update: ({ id, input }) => {
      const x = db.habits.find((y) => y.habit.id === id);
      Object.assign(x.habit, input, { target: input.kind === "check" ? 1 : input.target, rrule: input.rrule ?? x.habit.rrule });
      return x.habit;
    },
    habit_delete: ({ id }) => { db.habits = db.habits.filter((x) => x.habit.id !== id); return null; },
    habit_restore: () => null,
    habit_log: ({ id, date, value }) => {
      const x = db.habits.find((y) => y.habit.id === id);
      if (value === null) delete x.values[date]; else x.values[date] = x.habit.kind === "check" ? (value > 0 ? 1 : 0) : value;
      return dayOf(x, date);
    },
    goal_statuses: ({ includeDone }) => db.goals.filter((x) => !x.deleted && !x.goal.archived && (includeDone || !x.goal.completed_at)).map(goalStatus),
    goals_all: () => db.goals.filter((x) => !x.deleted).map((x) => x.goal),
    goal_status: ({ id }) => { const x = goalOf(id); if (!x) throw "not found: goal"; return goalStatus(x); },
    goal_create: ({ input }) => {
      const goal = { id: `g${db.goals.length + 1}`, ...input, completed_at: null, created_at: "x" };
      db.goals.push({ goal, milestones: [] });
      return goal;
    },
    goal_update: ({ id, input }) => Object.assign(goalOf(id).goal, input),
    goal_set_done: ({ id, done }) => Object.assign(goalOf(id).goal, { completed_at: done ? "x" : null }),
    goal_delete: ({ id }) => { goalOf(id).deleted = true; return null; },
    goal_restore: ({ id }) => { db.goals.find((x) => x.goal.id === id).deleted = false; return null; },
    milestone_add: ({ goalId, title, due }) => {
      const m = { id: `m${Math.random().toString(36).slice(2, 7)}`, goal_id: goalId, title, due, done_at: null };
      goalOf(goalId).milestones.push(m);
      return m;
    },
    milestone_update: ({ id, title, due }) => Object.assign(db.goals.flatMap((x) => x.milestones).find((m) => m.id === id), { title, due }),
    milestone_set_done: ({ id, done }) => Object.assign(db.goals.flatMap((x) => x.milestones).find((m) => m.id === id), { done_at: done ? "x" : null }),
    milestone_delete: ({ id }) => { db.goals.flatMap((x) => x.milestones).find((m) => m.id === id).deleted = true; return null; },
    milestone_restore: ({ id }) => { db.goals.flatMap((x) => x.milestones).find((m) => m.id === id).deleted = false; return null; },
    task_set_goal: ({ taskId, goalId }) => { db.tasks.find((t) => t.id === taskId).goal_id = goalId; return null; },
    habit_set_goal: ({ habitId, goalId }) => { db.habits.find((x) => x.habit.id === habitId).habit.goal_id = goalId; return null; },
    notes_list: ({ query }) => db.notes.filter((n) => !n.deleted && (!query || query.toLowerCase().split(/\s+/)
      .every((w) => (n.title + " " + n.body).toLowerCase().includes(w)))).sort((a, b) => b.pinned - a.pinned || b.updated_at.localeCompare(a.updated_at)),
    notes_about: ({ goalId, taskId }) => db.notes.filter((n) => !n.deleted && ((goalId && n.goal_id === goalId) || (taskId && n.task_id === taskId))),
    note_get: ({ id }) => { const n = db.notes.find((x) => x.id === id && !x.deleted); if (!n) throw "not found: note"; return { ...n }; },
    note_create: ({ input }) => {
      const n = { id: `n${db.notes.length + 1}`, ...input, title: input.title.trim() || input.body.split("\n").find((l) => l.trim())?.replace(/^#+\s*/, "") || "Untitled", created_at: "x", updated_at: new Date().toISOString() };
      db.notes.push(n);
      return { ...n };
    },
    note_update: ({ id, input }) => {
      const n = db.notes.find((x) => x.id === id);
      Object.assign(n, input, { title: input.title.trim() || input.body.split("\n").find((l) => l.trim())?.replace(/^#+\s*/, "") || "Untitled", updated_at: new Date().toISOString() });
      return { ...n };
    },
    note_delete: ({ id }) => { db.notes.find((x) => x.id === id).deleted = true; return null; },
    note_restore: ({ id }) => { db.notes.find((x) => x.id === id).deleted = false; return null; },
    open_link: () => null,
    timer_running: () => { const e = runningEntry(); return e ? withSeconds(e) : null; },
    timer_start: ({ input }) => {
      const now = iso(new Date());
      const r = runningEntry();
      if (r) r.end = now;
      const e = { id: `te${db.time.length + 1}`, task_id: input.task_id, note: input.note, kind: input.kind, start: now, end: null, planned: input.planned };
      db.time.push(e);
      return withSeconds(e);
    },
    timer_stop: () => {
      const r = runningEntry();
      if (!r) return null;
      r.end = iso(new Date());
      return withSeconds(r);
    },
    stats: ({ from, to }) => {
      // Made-up but steady numbers from each date, so screenshots don't change.
      const days = [];
      for (let d = new Date(`${from}T00:00`); d < new Date(`${to}T00:00`); d.setDate(d.getDate() + 1)) {
        const date = `${d.getFullYear()}-${pad(d.getMonth() + 1)}-${pad(d.getDate())}`;
        const seed = (d.getDate() * 7 + d.getMonth() * 3) % 11;
        const future = date > ymd;
        days.push(window.__emptyStats || future
          ? { date, tasks_done: 0, tracked: 0, focus: 0, habits_due: 0, habits_done: 0 }
          : { date, tasks_done: seed % 6, tracked: (seed % 4) * 1500, focus: (seed % 3) * 1500, habits_due: 2, habits_done: seed % 3 ? 2 : 1 });
      }
      const sum = (k) => days.reduce((n, x) => n + x[k], 0);
      const empty = !!window.__emptyStats;
      return {
        from, to, days, tasks_done: sum("tasks_done"), tracked: sum("tracked"), focus: sum("focus"),
        focus_sessions: Math.floor(sum("focus") / 1500),
        top_tasks: empty ? [] : [
          { task_id: "t1", title: "Water plants", seconds: Math.round(sum("tracked") * 0.6) },
          { task_id: null, title: "", seconds: Math.round(sum("tracked") * 0.4) + sum("focus") },
        ].sort((a, b) => b.seconds - a.seconds),
        tags: empty ? [] : [{ tag: "home", done: Math.ceil(sum("tasks_done") / 2) }, { tag: "work", done: Math.floor(sum("tasks_done") / 3) }],
        habits: empty ? [] : [
          { habit_id: "h1", name: "Drink water", color: null, due: days.length, done: Math.round(sum("habits_done") / 2) },
          { habit_id: "h2", name: "Stretch", color: null, due: days.length, done: sum("habits_done") - Math.round(sum("habits_done") / 2) },
        ],
      };
    },
    time_entries: ({ from, to }) => {
      settle();
      const day = (s) => { const d = new Date(s); return `${d.getFullYear()}-${pad(d.getMonth() + 1)}-${pad(d.getDate())}`; };
      return db.time.filter((e) => !e.deleted && day(e.start) >= from && day(e.start) < to)
        .sort((a, b) => a.start.localeCompare(b.start)).map(withSeconds);
    },
    time_entry_add: ({ input }) => {
      const e = { id: `te${db.time.length + 1}`, task_id: input.task_id, note: input.note, kind: "track", start: localTime(input.start), end: localTime(input.end), planned: null };
      db.time.push(e);
      return withSeconds(e);
    },
    time_entry_update: ({ id, input }) => {
      const e = db.time.find((x) => x.id === id);
      Object.assign(e, { task_id: input.task_id, note: input.note, start: localTime(input.start), end: e.end ? localTime(input.end) : null });
      return withSeconds(e);
    },
    time_entry_delete: ({ id }) => { db.time.find((x) => x.id === id).deleted = true; return null; },
    time_entry_restore: ({ id }) => { db.time.find((x) => x.id === id).deleted = false; return null; },
    time_on_task: ({ id }) => db.time.filter((e) => !e.deleted && e.task_id === id && e.kind !== "break").map(withSeconds).reduce((n, e) => n + e.seconds, 0),
    // Records how many addon frames were still running when the switch happened.
    profile_switch: ({ id }) => {
      window.__framesAtSwitch = document.querySelectorAll("#addon-host iframe").length;
      if (window.__switchProfiles) db.profiles.active = id;
      return db.profiles;
    },
  };
  window.__calls = [];
  // Messages that reach the top window from frames nested inside an addon.
  addEventListener("message", (e) => { if (e.data && e.data.nested) window.__calls.push({ cmd: "NESTED", args: e.data }); });
  let nextId = 1;
  const callbacks = {};
  window.__emit = (event, payload) => { for (const id of listeners[event] ?? []) callbacks[id]?.({ event, id: 0, payload }); };
  window.__TAURI_INTERNALS__ = {
    transformCallback: (cb) => { const id = nextId++; callbacks[id] = cb; return id; },
    unregisterCallback: () => {},
    convertFileSrc: (p) => p,
    invoke: async (cmd, args) => {
      window.__calls.push({ cmd, args });
      // window.__fail = ["stats"] makes those commands fail, as a broken backend would.
      if ((window.__fail ?? []).includes(cmd)) throw `Test failure in ${cmd}`;
      const f = handlers[cmd];
      return f ? f(args ?? {}) : null;
    },
  };
})();
