// The command bar (Ctrl+K): every meaningful action and place in tend, found by
// typing a few letters. Each part of the app registers its own commands with
// `registerCommands`, so adding one never means editing a central list.

import { h, uid } from "./dom";

export interface Command {
  /** Stable, e.g. "go:calendar". */
  id: string;
  title: string;
  /** Shown beside the title, and searched: "Go to", "Create", "Appearance"… */
  group: string;
  /** More words that should find it. */
  keywords?: string;
  /** Shown to the right, e.g. "Ctrl+N". */
  shortcut?: string;
  run: () => unknown;
}

/** Commands from one part of the app. Called each time the bar opens, so they can depend on the moment. */
export type CommandSource = (query: string) => Command[];

const sources = new Map<string, CommandSource>();

/** Add (or replace) the commands of one part of the app. */
export function registerCommands(name: string, source: CommandSource) {
  sources.set(name, source);
}

export function allCommands(query = ""): Command[] {
  return [...sources.values()].flatMap((s) => {
    try { return s(query); } catch { return []; }
  });
}

/** Commands that match every word of `query`, best first: title starts, then title has, then anything has. */
export function findCommands(query: string, list = allCommands(query)): Command[] {
  const words = query.toLowerCase().split(/\s+/).filter(Boolean);
  if (!words.length) return list;
  const scored: [number, number, Command][] = [];
  list.forEach((c, i) => {
    const title = c.title.toLowerCase();
    const all = `${title} ${c.group.toLowerCase()} ${c.keywords?.toLowerCase() ?? ""}`;
    if (!words.every((w) => all.includes(w))) return;
    const score = title.startsWith(words[0]) ? 0 : words.every((w) => title.includes(w)) ? 1 : 2;
    scored.push([score, i, c]);
  });
  return scored.sort((a, b) => a[0] - b[0] || a[1] - b[1]).map(([, , c]) => c);
}

let openBar: HTMLDialogElement | null = null;

/** Open the command bar. Typing filters it; arrows choose; Enter runs; Escape closes. */
export function openCommandBar(initial = "") {
  if (openBar) { openBar.querySelector("input")?.focus(); return; }
  const listId = uid("cmds");
  const input = h("input", {
    type: "text", class: "command-input", role: "combobox", "aria-expanded": "true", "aria-controls": listId,
    "aria-autocomplete": "list", "aria-label": "Type a command or search", placeholder: "Type a command or search…",
    autocomplete: "off", spellcheck: false, value: initial,
  });
  const list = h("ul", { id: listId, class: "command-list", role: "listbox", "aria-label": "Commands" });
  const count = h("p", { class: "visually-hidden", role: "status", "aria-live": "polite" });
  const dlg = h("dialog", { class: "command-bar", "aria-label": "Command bar" },
    h("div", { class: "command-box" }, input, list, count,
      h("p", { class: "command-help hint", "aria-hidden": "true" }, "↑↓ to choose · Enter to run · Esc to close")));
  let shown: Command[] = [];
  let active = 0;

  const close = () => {
    dlg.close();
    dlg.remove();
    openBar = null;
  };
  const run = (c: Command | undefined) => {
    if (!c) return;
    close();
    // After the bar is gone, so a command that opens a dialog gets the keyboard.
    setTimeout(() => c.run(), 0);
  };
  const highlight = () => {
    list.querySelectorAll("[role=option]").forEach((el, i) => {
      el.setAttribute("aria-selected", String(i === active));
      if (i === active) {
        input.setAttribute("aria-activedescendant", el.id);
        (el as HTMLElement).scrollIntoView({ block: "nearest" });
      }
    });
    if (!shown.length) input.removeAttribute("aria-activedescendant");
  };
  const update = () => {
    shown = findCommands(input.value).slice(0, 60);
    active = 0;
    list.replaceChildren(...(shown.length
      ? shown.map((c, i) => h("li", {
          id: `${listId}-${i}`, role: "option", class: "command-item", "aria-selected": "false",
          onclick: () => run(c), onpointermove: () => { if (active !== i) { active = i; highlight(); } },
        },
          h("span", { class: "command-title" }, c.title),
          h("span", { class: "command-group" }, c.group),
          c.shortcut ? h("kbd", {}, c.shortcut) : null))
      : [h("li", { class: "command-empty" }, "Nothing matches. Try other words.")]));
    count.textContent = shown.length === 1 ? "1 command" : `${shown.length} commands`;
    highlight();
  };
  input.addEventListener("input", update);
  input.addEventListener("keydown", (e) => {
    if (e.key === "ArrowDown" || e.key === "ArrowUp") {
      e.preventDefault();
      if (!shown.length) return;
      active = (active + (e.key === "ArrowDown" ? 1 : -1) + shown.length) % shown.length;
      highlight();
    } else if (e.key === "Home" && e.ctrlKey) { active = 0; highlight(); }
    else if (e.key === "End" && e.ctrlKey) { active = Math.max(0, shown.length - 1); highlight(); }
    else if (e.key === "Enter") { e.preventDefault(); run(shown[active]); }
  });
  dlg.addEventListener("cancel", (e) => { e.preventDefault(); close(); });
  // A click on the dimmed area around it closes it.
  dlg.addEventListener("click", (e) => { if (e.target === dlg) close(); });
  document.body.append(dlg);
  openBar = dlg;
  dlg.showModal();
  update();
  input.focus();
  input.select();
}
