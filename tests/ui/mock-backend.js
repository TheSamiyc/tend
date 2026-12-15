// A stand-in for tend's Rust side, injected before the app loads, so UI
// tests can run in a plain browser. Every call is recorded in window.__calls.
(() => {
  const today = new Date();
  const pad = (n) => String(n).padStart(2, "0");
  const ymd = `${today.getFullYear()}-${pad(today.getMonth() + 1)}-${pad(today.getDate())}`;
  const profile = (id, name, sync) => ({
    id, name, color: "#6b8afd", sync, sync_folder: sync === "synced" ? "C:/Drive/tend-home" : null,
    claude_access: false, notify: true, sync_id: null, last_synced: null, addons: {},
  });
  const db = {
    profiles: { active: "p1", profiles: [profile("p1", "Home", "synced"), profile("p2", "Work", "local")] },
    tasks: [{
      id: "t1", list_id: null, parent_id: null, title: "Water plants", notes: "", due: ymd, priority: 0,
      rrule: null, completed_at: null, tags: [], created_at: "x",
    }],
  };
  const handlers = {
    profiles: () => db.profiles,
    lists: () => [],
    tags: () => [],
    tasks_due_between: () => db.tasks,
    tasks: () => db.tasks,
    task_create: ({ input }) => ({ id: "new", completed_at: null, created_at: "x", notes: "", list_id: null, parent_id: null, rrule: null, ...input }),
    task_delete: ({ id }) => { db.tasks = db.tasks.filter((t) => t.id !== id); return null; },
    task_restore: () => null,
    addons_list: () => ({ installed: [], samples: [], permissions: {} }),
    app_version: () => "0.0.0-test",
    update_check: () => null,
    sync_now: () => [],
    sync_disable: () => profile("p1", "Home", "local"),
    profile_delete: () => db.profiles,
    events_between: () => [],
  };
  window.__calls = [];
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
