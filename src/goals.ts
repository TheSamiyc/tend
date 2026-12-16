// Goals: the list with progress, one goal's page (milestones, tasks and
// habits that count toward it), and the dialogs to add or change them.
import { api, Goal, GoalInput, GoalStatus, Habit, Task } from "./api";
import { attempt, closeDialogOf, dialog, field, friendlyDue, h, isOverdue, toast } from "./dom";
import { goals, openView, refresh } from "./main";
import { editTask } from "./tasks";
import { icon } from "./icons";
import { newNote, notesList } from "./notes";

let showReached = false;

const percent = (p: number | null) => (p === null ? null : Math.round(p * 100));

function progressBar(st: GoalStatus): HTMLElement {
  const p = percent(st.progress);
  return h("div", {
    class: "goal-progress", role: "progressbar", "aria-label": `${st.goal.title} progress`,
    "aria-valuemin": 0, "aria-valuemax": 100, "aria-valuenow": p ?? 0,
    "aria-valuetext": p === null ? "Nothing counts toward it yet" : `${p}%`,
  }, h("div", { class: "goal-progress-fill", style: `width:${p ?? 0}%` }));
}

/** "2 of 3 milestones · 1 of 2 tasks · 1 habit". */
function partsLabel(st: GoalStatus): string {
  const tasks = st.tasks.filter((t) => !t.repeats);
  return [
    st.milestones.length ? `${st.milestones.filter((m) => m.done_at).length} of ${st.milestones.length} milestones` : null,
    tasks.length ? `${tasks.filter((t) => t.done).length} of ${tasks.length} tasks` : null,
    st.habits.length ? `${st.habits.length} habit${st.habits.length === 1 ? "" : "s"}` : null,
  ].filter(Boolean).join(" · ") || "Add milestones, tasks or habits to track progress";
}

const dueLabel = (g: Goal) => (g.due ? `by ${friendlyDue(g.due)}` : null);

export async function renderGoals(main: HTMLElement) {
  const statuses = await api.goalStatuses(showReached);
  const header = h("header", { class: "view-header" },
    h("h1", {}, "Goals"),
    h("div", { class: "header-actions" },
      h("button", { class: "ghost", "aria-pressed": String(showReached), onclick: () => { showReached = !showReached; refresh(); } },
        showReached ? "Hide reached" : "Show reached"),
      h("button", { class: "primary", onclick: () => editGoal(null) }, "New goal")));
  main.replaceChildren(header,
    statuses.length
      ? h("ul", { class: "goal-list" }, ...statuses.map((st) => {
          const g = st.goal;
          const p = percent(st.progress);
          return h("li", { class: `goal-card${g.completed_at ? " reached" : ""}` },
            h("button", { class: "goal-card-body", onclick: () => openView({ kind: "goal", id: g.id }) },
              h("span", { class: "goal-title" }, g.title, g.completed_at ? h("span", { class: "chip" }, " · Reached") : null),
              h("span", { class: "goal-meta" },
                [p === null ? null : `${p}%`, dueLabel(g), partsLabel(st)].filter(Boolean).join(" · ")),
              progressBar(st)));
        }))
      : h("p", { class: "empty" }, showReached ? "No goals yet." : "No open goals. Add one and break it into milestones."));
}

export async function renderGoal(main: HTMLElement, id: string) {
  const st = await attempt(() => api.goalStatus(id));
  if (!st) return openView({ kind: "goals" });
  const g = st.goal;
  const header = h("header", { class: "view-header" },
    h("button", { class: "icon", "aria-label": "Back to goals", onclick: () => openView({ kind: "goals" }) }, icon("left")),
    h("h1", {}, g.title),
    h("div", { class: "header-actions" },
      h("button", { class: "ghost", onclick: () => editGoal(g) }, "Edit…"),
      h("button", { class: g.completed_at ? "ghost" : "primary", onclick: async () => {
        const done = !g.completed_at;
        if (await attempt(() => api.goalSetDone(g.id, done))) {
          if (done) toast(`Reached "${g.title}".`, { label: "Undo", run: () => attempt(() => api.goalSetDone(g.id, false)).then(refresh) });
          await refresh();
        }
      } }, g.completed_at ? "Reopen" : "Mark reached")));
  const p = percent(st.progress);
  const summary = h("div", { class: "goal-summary" },
    h("p", { class: "goal-meta" }, [p === null ? null : `${p}% there`, dueLabel(g), g.completed_at ? "Reached" : null].filter(Boolean).join(" · ") || "No target date"),
    progressBar(st),
    g.notes ? h("p", { class: "goal-notes" }, g.notes) : null);
  const notes = await api.notesAbout(g.id, null);
  const notesSection = h("section", { class: "goal-section", "aria-label": "Notes" },
    h("h2", { class: "section-title" }, "Notes"),
    notesList(notes, "Plans, ideas and progress notes for this goal."),
    h("div", { class: "row" }, h("button", { type: "button", class: "ghost", onclick: () => newNote({ goal_id: g.id }) }, "New note")));
  main.replaceChildren(header, summary, milestonesSection(st), tasksSection(st), habitsSection(st), notesSection);
}

function milestonesSection(st: GoalStatus): HTMLElement {
  const input = h("input", { name: "milestone", placeholder: "Add a milestone", "aria-label": "New milestone", required: true });
  const add = h("form", { class: "quick-form", onsubmit: async (e: Event) => {
    e.preventDefault();
    const title = input.value.trim();
    if (!title) return;
    if (await attempt(() => api.milestoneAdd(st.goal.id, title, null))) await refresh();
  } }, input, h("button", { type: "submit", class: "ghost" }, "Add"));
  return h("section", { class: "goal-section", "aria-label": "Milestones" },
    h("h2", { class: "section-title" }, "Milestones"),
    h("ul", { class: "task-list" }, ...st.milestones.map((m) =>
      h("li", { class: `task${m.done_at ? " done" : ""}` },
        h("div", { class: "task-main" },
          h("input", { type: "checkbox", checked: !!m.done_at, "aria-label": `Done: ${m.title}`, onchange: async () => {
            await attempt(() => api.milestoneSetDone(m.id, !m.done_at));
            await refresh();
          } }),
          h("button", { class: "task-body", onclick: () => editMilestone(m) },
            h("span", { class: "task-title" }, m.title),
            m.due ? h("span", { class: "task-meta" },
              h("span", { class: `chip${!m.done_at && isOverdue(m.due) ? " overdue" : ""}` }, friendlyDue(m.due))) : null),
          h("button", { class: "icon subtle", "aria-label": `Delete milestone ${m.title}`, title: "Delete", onclick: async () => {
            if (!(await attempt(async () => { await api.milestoneDelete(m.id); return true; }))) return;
            toast(`Deleted "${m.title}".`, { label: "Undo", run: () => attempt(() => api.milestoneRestore(m.id)).then(refresh) });
            await refresh();
          } }, icon("close")))))),
    add);
}

async function editMilestone(m: { id: string; title: string; due: string | null }) {
  const data = await dialog("Edit milestone", [
    field("Title", h("input", { name: "title", required: true, value: m.title })),
    field("Target date (optional)", h("input", { name: "due", type: "date", value: m.due ?? "" })),
  ], "Save");
  if (!data) return;
  const ok = await attempt(() => api.milestoneUpdate(m.id, String(data.get("title")), String(data.get("due") ?? "") || null));
  if (ok) await refresh();
}

function tasksSection(st: GoalStatus): HTMLElement {
  const input = h("input", { name: "task", placeholder: "Add a task for this goal", "aria-label": "New task for this goal", required: true });
  const add = h("form", { class: "quick-form", onsubmit: async (e: Event) => {
    e.preventDefault();
    const title = input.value.trim();
    if (!title) return;
    const t = await attempt(async () => {
      const made = await api.taskCreate({
        title, notes: "", list_id: null, parent_id: null, due: null, priority: 0, rrule: null, tags: [],
        start: null, deadline: null, estimate_minutes: null, reminders: null,
      });
      await api.taskSetGoal(made.id, st.goal.id);
      return made;
    });
    if (t) await refresh();
  } }, input, h("button", { type: "submit", class: "ghost" }, "Add"),
    h("button", { type: "button", class: "ghost", onclick: () => linkTask(st) }, "Link a task…"));
  return h("section", { class: "goal-section", "aria-label": "Tasks" },
    h("h2", { class: "section-title" }, "Tasks"),
    st.tasks.length ? h("ul", { class: "task-list" }, ...st.tasks.map((t) =>
      h("li", { class: `task${t.done ? " done" : ""}` },
        h("div", { class: "task-main" },
          h("input", { type: "checkbox", checked: t.done, "aria-label": `Complete ${t.title}`, onchange: async () => {
            await attempt(() => (t.done ? api.taskReopen(t.id) : api.taskComplete(t.id)));
            await refresh();
          } }),
          h("button", { class: "task-body", onclick: async () => {
            const full = (await api.tasks(null, true)).find((x) => x.id === t.id);
            if (full) await editTask(full);
          } },
            h("span", { class: "task-title" }, t.title),
            t.due || t.repeats ? h("span", { class: "task-meta" },
              t.due ? h("span", { class: "chip" }, friendlyDue(t.due)) : null,
              t.repeats ? h("span", { class: "chip", title: "Repeating tasks don't count toward progress" }, "↻ repeats") : null) : null),
          h("button", { class: "icon subtle", "aria-label": `Unlink ${t.title}`, title: "Unlink from this goal", onclick: async () => {
            if (await attempt(async () => { await api.taskSetGoal(t.id, null); return true; })) await refresh();
          } }, icon("close")))))) : null,
    add);
}

async function linkTask(st: GoalStatus) {
  const linked = new Set(st.tasks.map((t) => t.id));
  const open = (await api.tasks(null, false)).filter((t: Task) => !linked.has(t.id));
  if (!open.length) return toast("Every open task is already linked to this goal.");
  const data = await dialog("Link a task", [
    field("Task", h("select", { name: "task" }, ...open.map((t) => h("option", { value: t.id }, t.title)))),
    h("p", { class: "hint" }, "A task counts toward one goal; linking moves it here."),
  ], "Link");
  if (!data) return;
  if (await attempt(async () => { await api.taskSetGoal(String(data.get("task")), st.goal.id); return true; })) await refresh();
}

function habitsSection(st: GoalStatus): HTMLElement {
  return h("section", { class: "goal-section", "aria-label": "Habits" },
    h("h2", { class: "section-title" }, "Habits"),
    st.habits.length ? h("ul", { class: "task-list" }, ...st.habits.map((x) =>
      h("li", { class: "task" },
        h("div", { class: "task-main" },
          h("div", { class: "task-body" },
            h("span", { class: "task-title" }, x.name),
            h("span", { class: "task-meta" }, h("span", { class: "chip" },
              [x.rate_30 === null ? "Not logged yet" : `${Math.round(x.rate_30 * 100)}% in 30 days`,
                x.streak ? `${x.streak}-day streak` : null].filter(Boolean).join(" · ")))),
          h("button", { class: "icon subtle", "aria-label": `Unlink ${x.name}`, title: "Unlink from this goal", onclick: async () => {
            if (await attempt(async () => { await api.habitSetGoal(x.id, null); return true; })) await refresh();
          } }, icon("close")))))) : h("p", { class: "hint" }, "Habits count toward a goal by how often you keep them."),
    h("div", { class: "row" }, h("button", { type: "button", class: "ghost", onclick: () => linkHabit(st) }, "Link a habit…")));
}

async function linkHabit(st: GoalStatus) {
  const linked = new Set(st.habits.map((x) => x.id));
  const all = (await api.habitsAll()).filter((x: Habit) => !x.archived && !linked.has(x.id));
  if (!all.length) return toast("No other habits to link. Add one in Habits first.");
  const data = await dialog("Link a habit", [
    field("Habit", h("select", { name: "habit" }, ...all.map((x) => h("option", { value: x.id }, x.name)))),
  ], "Link");
  if (!data) return;
  if (await attempt(async () => { await api.habitSetGoal(String(data.get("habit")), st.goal.id); return true; })) await refresh();
}

export async function editGoal(existing: Goal | null) {
  const g = existing;
  const archived = h("input", { type: "checkbox", name: "archived", checked: g?.archived ?? false });
  let removed = false;
  const del = g ? h("button", { type: "button", class: "danger", onclick: (e: Event) => {
    removed = true;
    closeDialogOf(e.currentTarget);
  } }, "Delete") : undefined;
  const data = await dialog(g ? "Edit goal" : "New goal", [
    field("Title", h("input", { name: "title", required: true, value: g?.title ?? "", placeholder: "e.g. Run a 10k" })),
    field("Target date (optional)", h("input", { name: "due", type: "date", value: g?.due ?? "" })),
    field("Why it matters (optional)", h("textarea", { name: "notes", rows: 3 }, g?.notes ?? "")),
    g ? h("label", { class: "check" }, archived, h("span", {}, "Archived (hidden from Goals)")) : null,
  ].filter((n): n is HTMLElement => n !== null), g ? "Save" : "Add", del);
  if (removed && g) {
    if (!(await attempt(async () => { await api.goalDelete(g.id); return true; }))) return;
    toast(`Deleted "${g.title}". Its tasks and habits stay.`, { label: "Undo", run: () => attempt(() => api.goalRestore(g.id)).then(refresh) });
    return openView({ kind: "goals" });
  }
  if (!data) return;
  const input: GoalInput = {
    title: String(data.get("title")),
    notes: String(data.get("notes") ?? ""),
    due: String(data.get("due") ?? "") || null,
    color: g?.color ?? null,
    archived: data.get("archived") === "on",
  };
  const saved = await attempt(() => (g ? api.goalUpdate(g.id, input) : api.goalCreate(input)));
  if (!saved) return;
  if (g && input.archived) return openView({ kind: "goals" });
  return g ? refresh() : openView({ kind: "goal", id: saved.id });
}

/** The Goal field for the task and habit dialogs; null when there are no goals. */
export function goalField(current: string | null | undefined): HTMLElement | null {
  const open = goals().filter((x) => (!x.completed_at && !x.archived) || x.id === current);
  if (!open.length) return null;
  return field("Goal", h("select", { name: "goal" },
    h("option", { value: "" }, "No goal"),
    ...open.map((x) => h("option", { value: x.id, selected: x.id === current }, x.title))));
}

/** Links `id` to the goal chosen in a dialog, if it changed. */
export async function saveGoalChoice(kind: "task" | "habit", id: string, before: string | null | undefined, data: FormData) {
  if (!data.has("goal")) return;
  const goal = String(data.get("goal") ?? "") || null;
  if (goal === (before ?? null)) return;
  await attempt(async () => { await (kind === "task" ? api.taskSetGoal(id, goal) : api.habitSetGoal(id, goal)); return true; });
}
