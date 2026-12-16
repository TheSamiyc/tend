// Notes: the list with search, one note's page (read with ticking
// checklists, or edit with saving as you type), and notes on a goal's page.
import { api, Note, NoteInput } from "./api";
import { attempt, h, toast } from "./dom";
import { goals, openView, refresh } from "./main";
import { icon } from "./icons";
import { preview, renderMarkdown, toggleLine } from "./markdown";

let query = "";
/** The note being written in; others open to read. */
let editing: string | null = null;
/** The note open for editing, kept across redraws so typing is never lost. */
let editor: { id: string; el: HTMLElement; flush: () => Promise<void> } | null = null;

const openLink = (url: string) => attempt(() => api.openLink(url));

const when = (stamp: string) => {
  const d = new Date(stamp);
  if (Number.isNaN(d.getTime())) return "";
  const today = new Date();
  return d.toDateString() === today.toDateString()
    ? d.toLocaleTimeString([], { hour: "numeric", minute: "2-digit" })
    : d.toLocaleDateString([], { month: "short", day: "numeric", year: d.getFullYear() === today.getFullYear() ? undefined : "numeric" });
};

const toInput = (n: Note): NoteInput =>
  ({ title: n.title, body: n.body, pinned: n.pinned, goal_id: n.goal_id, task_id: n.task_id });

/** A new note, opened for writing. */
export async function newNote(about: { goal_id?: string; task_id?: string } = {}) {
  const n = await attempt(() => api.noteCreate({ title: "", body: "", pinned: false, goal_id: about.goal_id ?? null, task_id: about.task_id ?? null }));
  if (!n) return;
  editing = n.id;
  openView({ kind: "note", id: n.id });
}

function noteRow(n: Note): HTMLElement {
  const goal = n.goal_id ? goals().find((g) => g.id === n.goal_id) : undefined;
  return h("li", { class: "note-row" },
    h("button", { class: "note-row-body", onclick: () => openView({ kind: "note", id: n.id }) },
      h("span", { class: "note-title" }, n.pinned ? h("span", { class: "visually-hidden" }, "Pinned: ") : null, n.title),
      h("span", { class: "note-meta" },
        [when(n.updated_at), goal ? `Goal: ${goal.title}` : null, preview(n.body, true) || null].filter(Boolean).join(" · "))),
    n.pinned ? h("span", { class: "note-pin", "aria-hidden": "true", title: "Pinned" }, "📌") : null);
}

export function notesList(notes: Note[], emptyText: string): HTMLElement {
  return notes.length ? h("ul", { class: "note-list" }, ...notes.map(noteRow)) : h("p", { class: "hint" }, emptyText);
}

export async function renderNotes(main: HTMLElement) {
  const notes = await api.notesList(query || null);
  const search = h("input", {
    type: "search", value: query, placeholder: "Search notes", "aria-label": "Search notes",
  });
  let timer = 0;
  search.addEventListener("input", () => {
    clearTimeout(timer);
    timer = window.setTimeout(async () => {
      query = search.value.trim();
      const found = await api.notesList(query || null);
      list.replaceWith(list = notesList(found, query ? "No notes match." : ""));
    }, 250);
  });
  let list = notesList(notes, query ? "No notes match." : "No notes yet. Write down ideas, plans and checklists.");
  main.replaceChildren(
    h("header", { class: "view-header" },
      h("h1", {}, "Notes"),
      h("div", { class: "header-actions" }, h("button", { class: "primary", onclick: () => newNote() }, "New note"))),
    search,
    list);
}

export async function renderNote(main: HTMLElement, id: string) {
  const n = await attempt(() => api.noteGet(id));
  if (!n) {
    editor = null;
    return openView({ kind: "notes" });
  }
  const isEditing = editing === id;
  const back = h("button", { class: "icon", "aria-label": "Back to notes", onclick: async () => {
    await editor?.flush();
    editing = null;
    openView({ kind: "notes" });
  } }, icon("left"));
  const pin = h("button", { class: "ghost", "aria-pressed": String(n.pinned), onclick: async () => {
    await editor?.flush();
    const cur = await api.noteGet(id);
    if (await attempt(() => api.noteUpdate(id, { ...toInput(cur), pinned: !cur.pinned }))) await refresh();
  } }, n.pinned ? "Unpin" : "Pin");
  const del = h("button", { class: "ghost danger", onclick: async () => {
    await editor?.flush();
    if (!(await attempt(async () => { await api.noteDelete(id); return true; }))) return;
    editor = null;
    editing = null;
    toast(`Deleted "${n.title}".`, { label: "Undo", run: () => attempt(() => api.noteRestore(id)).then(refresh) });
    openView({ kind: "notes" });
  } }, "Delete");
  const toggle = h("button", { class: isEditing ? "primary" : "ghost", onclick: async () => {
    if (isEditing) {
      await editor?.flush();
      const cur = await api.noteGet(id);
      editor = null;
      editing = null;
      // Nothing written: don't keep an empty note.
      if (!cur.body.trim() && cur.title === "Untitled") {
        await attempt(() => api.noteDelete(id));
        return openView({ kind: "notes" });
      }
    } else editing = id;
    await refresh();
  } }, isEditing ? "Done" : "Edit");

  const header = h("header", { class: "view-header" },
    back, h("h1", {}, n.title),
    h("div", { class: "header-actions" }, pin, del, toggle));

  if (!isEditing) {
    editor = null;
    const goal = n.goal_id ? goals().find((g) => g.id === n.goal_id) : undefined;
    const body = n.body.trim()
      ? renderMarkdown(n.body, {
          openLink,
          onToggle: async (line, checked) => {
            const cur = await api.noteGet(id);
            await attempt(() => api.noteUpdate(id, { ...toInput(cur), body: toggleLine(cur.body, line, checked) }));
            await refresh();
          },
        })
      : h("p", { class: "hint" }, "Empty. Choose Edit to write.");
    main.replaceChildren(header,
      goal ? h("p", { class: "note-about" }, "About ",
        h("button", { class: "link", onclick: () => openView({ kind: "goal", id: goal.id }) }, goal.title)) : "",
      body);
    return;
  }

  // Editing: the same editor stays while the note is open, so a redraw (a
  // sync, a reminder) never drops what is being typed.
  if (!editor || editor.id !== id) editor = makeEditor(n);
  const focused = document.activeElement;
  const sel = focused instanceof HTMLTextAreaElement || focused instanceof HTMLInputElement
    ? [focused, focused.selectionStart, focused.selectionEnd] as const : null;
  main.replaceChildren(header, editor.el);
  if (sel && editor.el.contains(sel[0])) {
    sel[0].focus();
    sel[0].setSelectionRange(sel[1], sel[2]);
  }
}

function makeEditor(n: Note) {
  const title = h("input", { class: "note-title-input", value: n.title === "Untitled" && !n.body ? "" : n.title,
    placeholder: "Title (or the first line)", "aria-label": "Title" });
  const body = h("textarea", { class: "note-body-input", rows: 16, "aria-label": "Note",
    placeholder: "Write in Markdown: # heading, - list, - [ ] checklist, **bold**, [link](https://…)" }, n.body);
  const goal = h("select", { name: "goal" },
    h("option", { value: "" }, "No goal"),
    ...goals().filter((g) => (!g.completed_at && !g.archived) || g.id === n.goal_id)
      .map((g) => h("option", { value: g.id, selected: g.id === n.goal_id }, g.title)));
  const status = h("span", { class: "hint note-status", role: "status" }, "");
  let timer = 0;
  let pending: Promise<void> | null = null;
  let dirty = false;
  const save = async () => {
    clearTimeout(timer);
    if (!dirty) return pending ?? undefined;
    dirty = false;
    status.textContent = "Saving…";
    const input: NoteInput = { title: title.value, body: body.value, pinned: n.pinned, goal_id: goal.value || null, task_id: n.task_id };
    pending = api.noteUpdate(n.id, input).then((saved) => {
      n.pinned = saved.pinned;
      status.textContent = "Saved";
      const h1 = document.querySelector("main .view-header h1");
      if (h1) h1.textContent = saved.title;
    }, (e) => {
      dirty = true;
      status.textContent = "Not saved";
      toast(`Couldn't save the note: ${e}`);
    }).finally(() => { pending = null; });
    return pending;
  };
  const changed = () => {
    dirty = true;
    status.textContent = "";
    clearTimeout(timer);
    timer = window.setTimeout(save, 700);
  };
  title.addEventListener("input", changed);
  body.addEventListener("input", changed);
  goal.addEventListener("change", () => { changed(); save(); });
  body.addEventListener("blur", () => { save(); });
  title.addEventListener("blur", () => { save(); });
  const el = h("div", { class: "note-editor" },
    title, body,
    h("div", { class: "row note-editor-foot" }, goals().length ? h("label", { class: "note-goal" }, "About ", goal) : null, status));
  queueMicrotask(() => (n.body ? body : title).focus());
  return { id: n.id, el, flush: save };
}

// Save what's typed if the window closes.
addEventListener("beforeunload", () => { editor?.flush(); });
