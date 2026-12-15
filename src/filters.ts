// Saved filters ("smart lists"): a name and a TaskQuery, kept in the profile.
import { api, DueFilter, emptyQuery, SavedFilter, TaskQuery, TaskSort } from "./api";
import { attempt, dialog, field, h } from "./dom";
import { lists } from "./main";

export const DUE_OPTIONS: [DueFilter, string][] = [
  ["any", "Any due date"],
  ["overdue", "Overdue"],
  ["today", "Due today or earlier"],
  ["week", "Due within a week"],
  ["dated", "Has a due date"],
  ["undated", "No due date"],
];

export const SORT_OPTIONS: [TaskSort, string][] = [
  ["due", "Due date"],
  ["priority", "Priority"],
  ["deadline", "Deadline"],
  ["title", "Title"],
  ["created", "Newest first"],
];

const PRIORITY_OPTIONS = ["Any priority", "Low or higher", "Medium or higher", "High only"];

export function sortSelect(value: TaskSort, onchange: (s: TaskSort) => void): HTMLSelectElement {
  return h("select", {
    class: "sort-select", "aria-label": "Sort by",
    onchange: (e: Event) => onchange((e.target as HTMLSelectElement).value as TaskSort),
  }, ...SORT_OPTIONS.map(([v, label]) => h("option", { value: v, selected: v === value }, `Sort: ${label}`)));
}

/** "home, #work" → ["home", "work"] */
const parseTags = (s: string) => s.split(/[,\s]+/).map((t) => t.replace(/^#/, "").trim().toLowerCase()).filter(Boolean);

/** Create a saved filter, or change one. Resolves with it, or null if cancelled. */
export async function filterDialog(existing?: SavedFilter, start: Partial<TaskQuery> = {}): Promise<SavedFilter | null> {
  const q = { ...emptyQuery(), ...(existing?.filter ?? {}), ...start };
  const listBoxes = [{ id: "", name: "No list (Inbox)" }, ...lists()].map((l) =>
    h("label", { class: "check" },
      h("input", { type: "checkbox", name: "list", value: l.id, checked: q.lists.includes(l.id) }),
      h("span", {}, l.name)));
  const data = await dialog(existing ? "Edit filter" : "New filter", [
    field("Name", h("input", { name: "name", required: true, value: existing?.name ?? "", placeholder: "e.g. Important this week" })),
    h("fieldset", { class: "field" }, h("legend", {}, "Lists (none checked: every list)"), ...listBoxes),
    field("Tags (any of them)", h("input", { name: "tags", value: q.tags.map((t) => `#${t}`).join(" "), placeholder: "#home #errands" })),
    h("div", { class: "row" },
      field("Priority", h("select", { name: "min_priority" },
        ...PRIORITY_OPTIONS.map((label, i) => h("option", { value: String(i), selected: i === q.min_priority }, label)))),
      field("Due", h("select", { name: "due" },
        ...DUE_OPTIONS.map(([v, label]) => h("option", { value: v, selected: v === q.due }, label)))),
    ),
    field("Containing the words", h("input", { name: "text", value: q.text })),
    field("Sort by", h("select", { name: "sort" },
      ...SORT_OPTIONS.map(([v, label]) => h("option", { value: v, selected: v === q.sort }, label)))),
    h("label", { class: "check" },
      h("input", { type: "checkbox", name: "include_completed", checked: q.include_completed }),
      h("span", {}, "Include completed tasks")),
  ], existing ? "Save" : "Create");
  if (!data) return null;
  const filter: TaskQuery = {
    lists: data.getAll("list").map(String),
    tags: parseTags(String(data.get("tags") ?? "")),
    min_priority: Number(data.get("min_priority") ?? 0),
    due: String(data.get("due") ?? "any") as DueFilter,
    text: String(data.get("text") ?? "").trim(),
    include_completed: data.get("include_completed") === "on",
    sort: String(data.get("sort") ?? "due") as TaskSort,
  };
  const name = String(data.get("name"));
  const saved = await attempt(() => existing ? api.filterUpdate(existing.id, name, filter) : api.filterCreate(name, filter));
  return saved ?? null;
}
