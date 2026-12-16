// A stand-in for tend's Rust side, injected before the app loads, so UI
// tests can run in a plain browser. Every call is recorded in window.__calls.
(() => {
  const today = new Date();
  const pad = (n) => String(n).padStart(2, "0");
  const ymd = `${today.getFullYear()}-${pad(today.getMonth() + 1)}-${pad(today.getDate())}`;
  const profile = (id, name, sync) => ({
    id, name, color: window.__profileColor ?? "#6b8afd", sync, sync_folder: sync === "synced" ? "C:/Drive/tend-home" : null,
    claude_access: false, notify: true, sync_id: null, last_synced: null, addons: {},
  });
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
  const db = {
    profiles: { active: "p1", profiles: [profile("p1", "Home", window.__homeSync ?? "synced"), profile("p2", "Work", "local")] },
    tasks: [{
      id: "t1", list_id: null, parent_id: null, title: "Water plants", notes: "", due: ymd, priority: 0,
      rrule: null, completed_at: null, tags: [], created_at: "x",
    }, {
      id: "t3", list_id: null, parent_id: null, title: "Answer email", notes: "", due: null, priority: 3,
      rrule: null, completed_at: null, tags: [], created_at: "x",
    }],
    filters: [],
    templates: [],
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
    task_create: ({ input }) => ({ id: "new", completed_at: null, created_at: "x", notes: "", list_id: null, parent_id: null, rrule: null, ...input }),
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
    app_version: () => "0.0.0-test",
    reminder_defaults: () => ({ enabled: true, event_lead_minutes: 10, day_start: "09:00" }),
    reminders_recent: () => db.reminders,
    reminder_snooze: ({ reminder }) => { db.reminders = db.reminders.filter((r) => r.key !== reminder.key); return `${ymd}T23:59`; },
    reminder_dismiss: ({ key }) => { db.reminders = db.reminders.filter((r) => r.key !== key); return null; },
    task_complete: ({ id }) => ({ ...db.tasks.find((t) => t.id === id), completed_at: "x" }),
    profile_update: ({ profile }) => profile,
    settings_get: () => ({ reminders: { enabled: true, event_lead_minutes: 10, day_start: "09:00" }, close_to_tray: true, autostart: false }),
    // window.__updateError makes the check fail with that message.
    update_check: () => { if (window.__updateError) throw window.__updateError; return null; },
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
    // Records how many addon frames were still running when the switch happened.
    profile_switch: () => { window.__framesAtSwitch = document.querySelectorAll("#addon-host iframe").length; return db.profiles; },
  };
  window.__calls = [];
  // Messages that reach the top window from frames nested inside an addon.
  addEventListener("message", (e) => { if (e.data && e.data.nested) window.__calls.push({ cmd: "NESTED", args: e.data }); });
  let nextId = 1;
  window.__TAURI_INTERNALS__ = {
    transformCallback: () => nextId++,
    unregisterCallback: () => {},
    convertFileSrc: (p) => p,
    invoke: async (cmd, args) => {
      window.__calls.push({ cmd, args });
      const f = handlers[cmd];
      return f ? f(args ?? {}) : null;
    },
  };
})();
