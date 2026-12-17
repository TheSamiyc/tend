import { api, BulkTaskChange, CalEvent, Note, emptyQuery, Task, TaskQuery, TaskSort, taskToInput } from "./api";
import {
  addDays, attempt, closeDialogOf, confirmDialog, dialog, field, formatDuration, friendlyDue, h, isOverdue, parseDuration,
  play, repeatLabel, repeatSelect, startOfDay, toast, ymd,
} from "./dom";
import { lists, refresh, savedFilters } from "./main";
import { filterDialog, sortSelect } from "./filters";
import { icon } from "./icons";
import { editEvent } from "./calendar";
import { reminderField } from "./reminders";
import { taskTimerButton } from "./timer";
import { goalField, saveGoalChoice } from "./goals";
import { notesList } from "./notes";
import { drawSurface } from "./dashboard";
import { detailsMode } from "./layout";

/** Open an event found by search: the whole event, or series. */
function openEvent(e: CalEvent) {
  editEvent({ event: e, start: e.start, end: e.end ?? e.start, recurrence_id: null });
}

export type TaskFilter =
  | { kind: "today" }
  | { kind: "upcoming" }
  | { kind: "all" }
  | { kind: "list"; id: string }
  | { kind: "tag"; tag: string }
  | { kind: "filter"; id: string }
  | { kind: "search"; query: string };

/** The sort chosen for a list, tag or All tasks, kept on this device. */
const sortKey = (f: TaskFilter) =>
  `tend.sort.${f.kind}${f.kind === "list" || f.kind === "filter" ? `:${f.id}` : f.kind === "tag" ? `:${f.tag}` : ""}`;

function chosenSort(f: TaskFilter): TaskSort {
  const v = localStorage.getItem(sortKey(f));
  return v === "priority" || v === "deadline" || v === "title" || v === "created" ? v : "due";
}

const PRIORITIES = ["None", "Low", "Medium", "High"];

let showCompleted = false;
/** Tasks chosen for a bulk change, while choosing; null otherwise. */
let selection: Set<string> | null = null;
/** The view the selection was made in: changing views ends it. */
let selectionView = "";
/** Keep typing in quick-add after adding a task. */
let refocusQuickAdd = false;

/**
 * Quick-add syntax: "Pay rent #home !2 ^2026-12-31" gives tags, a priority
 * (!1 to !3) and a due date (^today, ^tomorrow or ^YYYY-MM-DD).
 */
export function parseQuickAdd(text: string): { title: string; tags: string[]; priority: number; due: string | null } {
  const tags: string[] = [];
  let priority = 0;
  let due = null as string | null;
  const words = text.split(/\s+/).filter((w) => {
    if (/^#\S+$/.test(w)) { tags.push(w.slice(1)); return false; }
    if (/^![0-3]$/.test(w)) { priority = Number(w.slice(1)); return false; }
    const m = /^\^(\S+)$/.exec(w);
    if (m) {
      const v = m[1].toLowerCase();
      if (v === "today") due = ymd(new Date());
      else if (v === "tomorrow") due = ymd(addDays(new Date(), 1));
      else if (/^\d{4}-\d{2}-\d{2}(t\d{2}:\d{2})?$/.test(v)) due = v.replace("t", "T");
      else return true;
      return false;
    }
    return true;
  });
  return { title: words.join(" "), tags, priority, due };
}

async function load(filter: TaskFilter): Promise<{ title: string; tasks: Task[]; events?: CalEvent[]; notes?: Note[] }> {
  const today = startOfDay(new Date());
  switch (filter.kind) {
    case "today": {
      // Overdue, due today, started, or at the deadline.
      const tasks = await api.tasksToday(ymd(addDays(today, 1)));
      return { title: "Today", tasks };
    }
    case "upcoming":
      return { title: "Upcoming", tasks: await api.tasksDueBetween(ymd(addDays(today, 1)), ymd(addDays(today, 15))) };
    case "all":
    case "list":
    case "tag": {
      const title = filter.kind === "all" ? "All tasks"
        : filter.kind === "list" ? lists().find((l) => l.id === filter.id)?.name ?? "List" : `#${filter.tag}`;
      const q: TaskQuery = {
        ...emptyQuery(),
        lists: filter.kind === "list" ? [filter.id] : [],
        tags: filter.kind === "tag" ? [filter.tag] : [],
        include_completed: filter.kind !== "tag" && showCompleted,
        sort: chosenSort(filter),
      };
      return { title, tasks: await api.filterTasks(q) };
    }
    case "filter": {
      const f = savedFilters().find((x) => x.id === filter.id);
      return { title: f?.name ?? "Filter", tasks: f ? await api.filterTasks(f.filter) : [] };
    }
    case "search": {
      const r = await api.search(filter.query);
      return { title: `Search: ${filter.query}`, tasks: r.tasks, events: r.events, notes: r.notes ?? [] };
    }
  }
}

export async function editTask(task: Task | null, defaults: Partial<Task> = {}) {
  const t = task ?? ({ title: "", notes: "", tags: [], priority: 0, due: null, rrule: null, list_id: null, parent_id: null, ...defaults } as Task);
  const dueVal = t.due ?? "";
  const hasTime = dueVal.includes("T");
  const title = h("input", { name: "title", required: true, value: t.title });
  const date = h("input", { name: "date", type: "date", value: dueVal.slice(0, 10) });
  const time = h("input", { name: "time", type: "time", value: hasTime ? dueVal.slice(11, 16) : "" });
  const list = h("select", { name: "list", disabled: !!t.parent_id },
    h("option", { value: "" }, "No list"),
    ...lists().map((l) => h("option", { value: l.id, selected: l.id === t.list_id }, l.name)));
  const priority = h("select", { name: "priority" },
    ...PRIORITIES.map((p, i) => h("option", { value: String(i), selected: i === t.priority }, p)));
  const tags = h("input", { name: "tags", value: t.tags.join(", "), placeholder: "home, errands" });
  const start = h("input", { name: "start", type: "date", value: (t.start ?? "").slice(0, 10) });
  const deadline = h("input", { name: "deadline", type: "date", value: (t.deadline ?? "").slice(0, 10) });
  const estimate = h("input", {
    name: "estimate", value: t.estimate_minutes ? formatDuration(t.estimate_minutes) : "", placeholder: "e.g. 45m or 1h 30m",
  });
  const notes = h("textarea", { name: "notes", rows: 4 }, t.notes);
  // Date-only until a time is set: the reminder labels follow.
  const remind = reminderField(t.reminders, "task", () => !time.value);
  time.addEventListener("input", () => remind.refresh());
  const goalEl = goalField(t.goal_id);
  // Time tracked on it, filled in once known.
  const spentHint = h("p", { class: "hint", hidden: true });
  if (task) {
    api.timeOnTask(task.id).then((sec) => {
      if (sec >= 60) {
        spentHint.textContent = `Time spent: ${formatDuration(Math.floor(sec / 60))}`;
        spentHint.hidden = false;
      }
    }).catch(() => {});
  }
  let removed = false;
  let asTemplate = false;
  const del = task
    ? h("button", { type: "button", class: "danger", onclick: (e: Event) => {
        removed = true;
        closeDialogOf(e.currentTarget);
      } }, "Delete")
    : undefined;

  const data = await dialog(task ? "Edit task" : t.parent_id ? "New subtask" : "New task", [
    field("Title", title),
    h("div", { class: "row" }, field("Due date", date), field("Time (optional)", time)),
    remind.el,
    h("div", { class: "row" }, field("Starts", start), field("Deadline", deadline), field("Estimate", estimate)),
    spentHint,
    h("div", { class: "row" }, field("Repeat", repeatSelect("rrule", t.rrule)), field("Priority", priority)),
    h("div", { class: "row" }, field("List", list), field("Tags", tags)),
    ...(goalEl ? [goalEl] : []),
    field("Notes", notes),
  ], task ? "Save" : "Add", del && task && !task.parent_id
    ? h("span", { class: "row" }, del, h("button", { type: "button", class: "ghost", onclick: (e: Event) => {
        asTemplate = true;
        closeDialogOf(e.currentTarget);
      } }, "Make template"))
    : del, true, { panel: detailsMode() === "panel" });

  if (asTemplate && task) return saveAsTemplate(task);

  if (removed && task) {
    if ((await attempt(() => api.taskDelete(task.id))) === undefined) return;
    toast(`Deleted "${task.title}".`, { label: "Undo", run: () => attempt(() => api.taskRestore(task.id)).then(refresh) });
    return refresh();
  }
  if (!data) return;
  const d = String(data.get("date") ?? "");
  const tm = String(data.get("time") ?? "");
  const minutes = parseDuration(String(data.get("estimate") ?? ""));
  if (Number.isNaN(minutes)) {
    toast("Write the estimate like 45m, 2h or 1h 30m.");
    return;
  }
  const input = {
    ...(task ? taskToInput(task) : { parent_id: t.parent_id }),
    title: String(data.get("title")),
    notes: String(data.get("notes") ?? ""),
    due: d ? (tm ? `${d}T${tm}` : d) : null,
    rrule: String(data.get("rrule") ?? "") || null,
    priority: Number(data.get("priority") ?? 0),
    list_id: t.parent_id ? t.list_id : String(data.get("list") ?? "") || null,
    tags: String(data.get("tags") ?? "").split(",").map((s) => s.trim()).filter(Boolean),
    start: String(data.get("start") ?? "") || null,
    deadline: String(data.get("deadline") ?? "") || null,
    estimate_minutes: minutes,
    reminders: remind.value(),
  };
  const ok = await attempt(() => (task ? api.taskUpdate(task.id, input) : api.taskCreate(input)));
  if (ok) await saveGoalChoice("task", ok.id, task ? task.goal_id : null, data);
  if (ok) await refresh();
}

function taskRow(t: Task, children: Task[]): HTMLElement {
  const done = !!t.completed_at;
  const chosen = selection?.has(t.id) ?? false;
  const toggle = () => {
    if (!selection) return;
    if (selection.has(t.id)) selection.delete(t.id); else selection.add(t.id);
    refresh();
  };
  const box = selection
    ? h("input", { type: "checkbox", class: "select-box", checked: chosen, "aria-label": `Select ${t.title}`, onchange: toggle })
    : h("input", {
      type: "checkbox",
      checked: done,
      "aria-label": `Complete ${t.title}`,
      onchange: async (e: Event) => {
        // Completing: the box ticks and the title is struck through, then the
        // row folds away (unless completed tasks are shown) before the list redraws.
        const row = (e.target as HTMLElement).closest(".task");
        await Promise.all([
          attempt(() => (done ? api.taskReopen(t.id) : api.taskComplete(t.id))),
          done ? null : play(row, showCompleted ? "completing" : "completing leaving", showCompleted ? 200 : 360),
        ]);
        await refresh();
      },
    });
  const meta = [
    t.due ? h("span", { class: `chip${!done && isOverdue(t.due) ? " overdue" : ""}` }, friendlyDue(t.due)) : null,
    t.deadline ? h("span", { class: `chip${!done && isOverdue(t.deadline) ? " overdue" : ""}` },
      `Deadline: ${friendlyDue(t.deadline)}`) : null,
    t.start && !done && t.start.slice(0, 10) > ymd(new Date())
      ? h("span", { class: "chip" }, `Starts: ${friendlyDue(t.start)}`) : null,
    t.estimate_minutes ? h("span", { class: "chip", title: "Estimate" }, `~${formatDuration(t.estimate_minutes)}`) : null,
    t.rrule ? h("span", { class: "chip", title: t.rrule }, "↻ " + repeatLabel(t.rrule)) : null,
    ...t.tags.map((tag) => h("span", { class: "chip tag" }, `#${tag}`)),
    children.length ? h("span", { class: "chip" }, `${children.filter((c) => c.completed_at).length}/${children.length}`) : null,
  ].filter(Boolean) as HTMLElement[];

  return h("li", { class: `task p${t.priority}${done ? " done" : ""}${chosen ? " selected" : ""}` },
    h("div", { class: "task-main" },
      box,
      h("button", { class: "task-body", "aria-pressed": selection ? String(chosen) : null, onclick: () => (selection ? toggle() : editTask(t)) },
        h("span", { class: "task-title" }, t.title),
        meta.length ? h("span", { class: "task-meta" }, ...meta) : null,
      ),
      !selection && !done ? taskTimerButton(t) : null,
      !t.parent_id && !selection
        ? h("button", { class: "icon subtle", title: "Add subtask", "aria-label": "Add subtask", onclick: () => editTask(null, { parent_id: t.id, list_id: t.list_id }) }, icon("plus"))
        : null,
    ),
    children.length ? h("ul", { class: "subtasks" }, ...children.map((c) => taskRow(c, []))) : null,
  );
}

async function saveAsTemplate(task: Task) {
  const data = await dialog("Make a template", [
    h("p", { class: "hint" },
      "The task, its open subtasks, tags, priority, estimate and repeat are kept. A due date is kept as so many days after the day the template is used."),
    field("Template name", h("input", { name: "name", required: true, value: task.title })),
  ], "Save template");
  if (!data) return;
  const t = await attempt(() => api.templateFromTask(task.id, String(data.get("name"))));
  if (t) toast(`Saved the template "${t.name}".`);
}

/** Add a task from a template, to `listId`. */
async function templatesDialog(listId: string | null) {
  const all = await attempt(() => api.templates());
  if (!all) return;
  let chosen: string | null = null;
  const rows = all.map((t) => h("li", { class: "template-row" },
    h("span", { class: "template-name" }, t.name,
      h("small", { class: "hint" }, t.spec.subtasks.length
        ? ` · ${t.spec.title} + ${t.spec.subtasks.length} subtask${t.spec.subtasks.length === 1 ? "" : "s"}`
        : ` · ${t.spec.title}`)),
    h("button", { type: "button", class: "ghost", onclick: (e: Event) => { chosen = t.id; closeDialogOf(e.currentTarget); } }, "Add"),
    h("button", { type: "button", class: "ghost danger", "aria-label": `Delete the template ${t.name}`, onclick: async (e: Event) => {
      const row = (e.currentTarget as HTMLElement).closest("li");
      if ((await attempt(() => api.templateDelete(t.id))) === undefined) return;
      row?.remove();
      toast(`Deleted the template "${t.name}".`, { label: "Undo", run: () => attempt(() => api.templateRestore(t.id)) });
    } }, "Delete")));
  await dialog("Add from a template", [
    all.length
      ? h("ul", { class: "plain templates" }, ...rows)
      : h("p", { class: "hint" }, "No templates yet. Open a task and choose Make template."),
  ], "Close");
  if (!chosen) return;
  const id = chosen;
  const made = await attempt(() => api.templateUse(id, listId));
  if (made) {
    toast(`Added "${made.title}".`);
    await refresh();
  }
}

/** The bar of actions for the chosen tasks. */
function bulkBar(shown: Task[]): HTMLElement {
  const ids = () => shown.filter((t) => selection!.has(t.id)).map((t) => t.id);
  const n = ids().length;
  const end = () => { selection = null; return refresh(); };
  const act = (label: string, run: () => Promise<unknown>, cls = "ghost") =>
    h("button", { class: cls, disabled: n === 0, onclick: run }, label);
  return h("div", { class: "bulk-bar", role: "toolbar", "aria-label": "Chosen tasks" },
    h("span", { class: "bulk-count", "aria-live": "polite" }, n === 1 ? "1 task chosen" : `${n} tasks chosen`),
    h("button", { class: "ghost", onclick: () => {
      const all = shown.every((t) => selection!.has(t.id));
      selection = all ? new Set() : new Set(shown.map((t) => t.id));
      refresh();
    } }, shown.length && shown.every((t) => selection!.has(t.id)) ? "Choose none" : "Choose all"),
    h("span", { class: "spacer" }),
    act("Complete", async () => {
      const chosen = ids();
      if ((await attempt(() => api.tasksBulkComplete(chosen))) === undefined) return;
      toast(chosen.length === 1 ? "Completed 1 task." : `Completed ${chosen.length} tasks.`);
      return end();
    }),
    act("Change…", async () => {
      const change = await bulkDialog(ids().length);
      if (!change) return;
      if ((await attempt(() => api.tasksBulkUpdate(ids(), change))) === undefined) return;
      return end();
    }),
    act("Delete", async () => {
      const chosen = ids();
      if ((await attempt(() => api.tasksBulkDelete(chosen))) === undefined) return;
      toast(chosen.length === 1 ? "Deleted 1 task." : `Deleted ${chosen.length} tasks.`,
        { label: "Undo", run: () => attempt(() => api.tasksBulkRestore(chosen)).then(refresh) });
      return end();
    }, "ghost danger"),
    h("button", { class: "primary", onclick: end }, "Done"),
  );
}

/** What to change on the chosen tasks; parts left at "Keep" aren't changed. */
async function bulkDialog(count: number): Promise<BulkTaskChange | null> {
  const KEEP = "__keep";
  const dueMode = h("select", { name: "due_mode", "aria-label": "Due date" },
    h("option", { value: KEEP }, "Keep"), h("option", { value: "clear" }, "No due date"), h("option", { value: "set" }, "Set to…"));
  const dueDate = h("input", { name: "due", type: "date", "aria-label": "New due date", value: ymd(new Date()) });
  const dueRow = h("div", { class: "row" }, field("Due date", dueMode), field("", dueDate));
  const sync = () => { dueDate.hidden = dueMode.value !== "set"; };
  dueMode.addEventListener("change", sync);
  sync();
  const data = await dialog(count === 1 ? "Change 1 task" : `Change ${count} tasks`, [
    field("List", h("select", { name: "list" },
      h("option", { value: KEEP }, "Keep"), h("option", { value: "" }, "No list"),
      ...lists().map((l) => h("option", { value: l.id }, l.name)))),
    dueRow,
    field("Priority", h("select", { name: "priority" },
      h("option", { value: KEEP }, "Keep"), ...PRIORITIES.map((p, i) => h("option", { value: String(i) }, p)))),
    field("Add tags", h("input", { name: "add_tags", placeholder: "#home #errands" })),
    field("Remove tags", h("input", { name: "remove_tags", placeholder: "#someday" })),
  ], "Apply");
  if (!data) return null;
  const tags = (k: string) => String(data.get(k) ?? "").split(/[,\s]+/).map((t) => t.replace(/^#/, "")).filter(Boolean);
  const change: BulkTaskChange = {};
  const list = String(data.get("list"));
  if (list !== KEEP) change.list_id = list || null;
  const mode = String(data.get("due_mode"));
  if (mode === "clear") change.due = null;
  if (mode === "set") change.due = String(data.get("due"));
  const priority = String(data.get("priority"));
  if (priority !== KEEP) change.priority = Number(priority);
  if (tags("add_tags").length) change.add_tags = tags("add_tags");
  if (tags("remove_tags").length) change.remove_tags = tags("remove_tags");
  return change;
}

export async function renderTasks(main: HTMLElement, filter: TaskFilter) {
  const viewKey = JSON.stringify(filter);
  if (selection && selectionView !== viewKey) selection = null;
  const { title, tasks, events, notes } = await load(filter);
  const byParent = new Map<string, Task[]>();
  for (const t of tasks) if (t.parent_id) byParent.set(t.parent_id, [...(byParent.get(t.parent_id) ?? []), t]);
  const ids = new Set(tasks.map((t) => t.id));
  // Subtasks whose parent isn't shown (e.g. a due subtask in Today) appear on their own.
  const roots = tasks.filter((t) => !t.parent_id || !ids.has(t.parent_id));

  const quick = h("input", {
    class: "quick-add",
    placeholder: "Add a task   (#tag  !1-3 priority  ^tomorrow)",
    "aria-label": "Add a task",
  });
  const form = h("form", { class: "quick-form", onsubmit: async (e: Event) => {
    e.preventDefault();
    const q = parseQuickAdd(quick.value.trim());
    if (!q.title) return;
    if (!q.due && filter.kind === "today") q.due = ymd(new Date());
    const ok = await attempt(() => api.taskCreate({
      ...q,
      list_id: filter.kind === "list" ? filter.id : null,
      tags: filter.kind === "tag" ? [...q.tags, filter.tag] : q.tags,
      reminders: null,
    }));
    if (ok) {
      refocusQuickAdd = true;
      await refresh();
    }
  } }, quick,
    h("button", { type: "button", class: "ghost", onclick: () => templatesDialog(filter.kind === "list" ? filter.id : null) }, "Templates"));

  const canShowDone = filter.kind === "all" || filter.kind === "list";
  const sortable = filter.kind === "all" || filter.kind === "list" || filter.kind === "tag" || filter.kind === "filter";
  const sortNow = filter.kind === "filter"
    ? savedFilters().find((x) => x.id === filter.id)?.filter.sort ?? "due"
    : chosenSort(filter);
  const header = h("header", { class: "view-header" },
    h("h1", {}, title),
    filter.kind === "list" ? h("div", { class: "header-actions" },
      h("button", { class: "ghost", onclick: async () => {
        const name = h("input", { name: "name", required: true, value: title });
        const data = await dialog("Rename list", [field("Name", name)]);
        if (data) { await attempt(() => api.listRename(filter.id, String(data.get("name")))); await refresh(); }
      } }, "Rename"),
      h("button", { class: "ghost danger", onclick: async () => {
        if (!(await confirmDialog(`Delete "${title}"?`, "The list and every task in it are deleted.", "Delete list"))) return;
        const id = filter.id;
        if ((await attempt(() => api.listDelete(id))) === undefined) return;
        toast(`Deleted the list "${title}".`, { label: "Undo", run: () => attempt(() => api.listRestore(id)).then(refresh) });
        await refresh();
      } }, "Delete"),
    ) : null,
    filter.kind === "filter" ? h("div", { class: "header-actions" },
      h("button", { class: "ghost", onclick: async () => {
        const f = savedFilters().find((x) => x.id === filter.id);
        if (f && (await filterDialog(f))) await refresh();
      } }, "Edit"),
      h("button", { class: "ghost danger", onclick: async () => {
        const id = filter.id;
        if ((await attempt(() => api.filterDelete(id))) === undefined) return;
        toast(`Deleted the filter "${title}". Its tasks are kept.`,
          { label: "Undo", run: () => attempt(() => api.filterRestore(id)).then(refresh) });
        await refresh();
      } }, "Delete"),
    ) : null,
    sortable ? sortSelect(sortNow, async (sort) => {
      if (filter.kind === "filter") {
        const f = savedFilters().find((x) => x.id === filter.id);
        if (f) await attempt(() => api.filterUpdate(f.id, f.name, { ...f.filter, sort }));
      } else {
        localStorage.setItem(sortKey(filter), sort);
      }
      await refresh();
    }) : null,
    tasks.length && !selection ? h("button", { class: "ghost", onclick: () => {
      selection = new Set();
      selectionView = viewKey;
      refresh();
    } }, "Choose…") : null,
    canShowDone ? h("label", { class: "check small" },
      h("input", { type: "checkbox", checked: showCompleted, onchange: async () => { showCompleted = !showCompleted; await refresh(); } }),
      h("span", {}, "Show completed")) : null,
  );

  const searching = filter.kind === "search";
  const found = events ?? [];
  const foundNotes = notes ?? [];
  const list = roots.length
    ? h("ul", { class: "task-list" }, ...roots.map((t) => taskRow(t, byParent.get(t.id) ?? [])))
    : h("p", { class: "empty" },
        searching ? (found.length || foundNotes.length ? "No tasks match." : "Nothing matches.")
        : filter.kind === "today" ? "Nothing due today." : "No tasks here yet.");
  // Today is made of blocks the person arranges in Edit mode (its quick-add and tasks, and widgets).
  const blocks = filter.kind === "today" && !selection ? h("div", { class: "today-blocks" }) : null;
  main.replaceChildren(
    header,
    ...(blocks ? [blocks] : [
      // A new task wouldn't necessarily match a search or filter, so they have no quick-add.
      searching || filter.kind === "filter" || selection ? "" : form,
      list,
    ]),
    searching && found.length ? h("h2", { class: "section-title" }, "Events") : "",
    searching && found.length
      ? h("ul", { class: "task-list" }, ...found.map((e) => h("li", { class: "task" },
          h("button", { class: "task-main", onclick: () => openEvent(e) },
            h("span", { class: "task-body" },
              h("span", { class: "task-title" }, e.title),
              h("span", { class: "task-meta" },
                h("span", { class: "chip" }, friendlyDue(e.start)),
                e.rrule ? h("span", { class: "chip" }, "↻ " + repeatLabel(e.rrule)) : null,
                e.location ? h("span", { class: "chip" }, e.location) : null))))))
      : "",
    searching && foundNotes.length ? h("h2", { class: "section-title" }, "Notes") : "",
    searching && foundNotes.length ? notesList(foundNotes, "") : "",
    selection ? bulkBar(tasks) : "",
  );
  if (blocks) await drawSurface("today", blocks, { "today:quick-add": () => form, "today:tasks": () => list });
  if (refocusQuickAdd) {
    refocusQuickAdd = false;
    quick.focus();
  }
}
