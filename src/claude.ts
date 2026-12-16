// Claude inside tend: a chat that can read and, with the person's say-so,
// change their planner. Uses their own Claude API key, kept by the system
// (the page never sees it). The conversation lives in memory only.

import { api, type ClaudeOutcome, type ClaudePending, type ClaudeStatus, type Profile } from "./api";
import { attempt, closeDialogOf, confirmDialog, dialog, field, h, toast } from "./dom";
import { renderMarkdown } from "./markdown";
import { currentProfile, refresh } from "./main";

const openLink = (url: string) => { void attempt(() => api.openLink(url)); };

const MODEL_KEY = "tend.claude.model";

type Entry =
  | { who: "you"; text: string }
  | { who: "claude"; outcome: ClaudeOutcome }
  | { who: "error"; text: string };

let entries: Entry[] = [];
/** Which profile the conversation started in; a new profile starts over. */
let entriesProfile = "";
let busy = false;
let draft = "";

export function chosenModel(status: ClaudeStatus): string {
  const saved = localStorage.getItem(MODEL_KEY);
  return status.models.some(([id]) => id === saved) ? saved! : status.models[0][0];
}

async function setShared(p: Profile, on: boolean) {
  await attempt(() => api.profileUpdate({ ...p, in_app_claude: on }));
  await refresh();
}

/** Settings → Claude: the key, the model, and this profile's switch. */
export async function claudeSetupDialog() {
  const status = await attempt(() => api.claudeStatus());
  if (!status) return;
  const p = currentProfile();
  const key = h("input", { name: "key", type: "password", autocomplete: "off", spellcheck: false,
    placeholder: status.key_saved ? "Saved. Paste a new key to replace it." : "sk-ant-…" });
  const model = h("select", { name: "model" },
    ...status.models.map(([id, label]) => h("option", { value: id, selected: id === chosenModel(status) }, label)));
  const shared = h("input", { type: "checkbox", name: "shared", checked: !!p?.in_app_claude });
  const remove = status.key_saved
    ? h("button", { type: "button", class: "danger", onclick: async (e: Event) => {
        const button = e.currentTarget;
        if (!await confirmDialog("Remove the key?", "Claude in tend stops working until you add a key again.", "Remove key")) return;
        if (await attempt(() => api.claudeKeyRemove()) !== undefined) {
          entries = [];
          toast("Key removed.");
          closeDialogOf(button);
        }
      } }, "Remove key")
    : undefined;
  const data = await dialog("Claude in tend", [
    h("p", { class: "hint" },
      "Chat with Claude about your plans and let it add or change things for you. It uses your own Claude API key, " +
      "so usage is billed to your Claude Console account. Get a key at ",
      h("button", { type: "button", class: "link", onclick: () => openLink("https://console.anthropic.com/settings/keys") }, "console.anthropic.com"),
      "."),
    field(status.key_saved ? "API key (saved)" : "API key", key),
    h("p", { class: "hint" }, `The key is kept in ${status.key_store}, never in tend's files or in synced data.`),
    field("Model", model),
    p ? h("label", { class: "check" }, shared, h("span", {}, `Let Claude in tend see "${p.name}"`)) : null,
    h("p", { class: "hint" },
      "What you write, and the items Claude looks up to answer, are sent to Anthropic's Claude API. " +
      "Nothing is sent until you write to Claude. Every change Claude wants to make is shown to you first. " +
      "Each profile has its own switch, and only profiles with it on are visible."),
  ].filter(Boolean) as Node[], "Save", remove);
  if (!data) return;
  localStorage.setItem(MODEL_KEY, String(data.get("model")));
  const newKey = String(data.get("key") ?? "").trim();
  if (newKey && await attempt(() => api.claudeKeySet(newKey)) === undefined) return;
  if (p && (data.get("shared") === "on") !== p.in_app_claude) await setShared(p, data.get("shared") === "on");
  else await refresh();
}

function outcomeNode(o: ClaudeOutcome, last: boolean, main: HTMLElement): HTMLElement {
  const body = h("div", { class: "claude-msg claude" });
  if (o.text) body.append(renderMarkdown(o.text, { openLink }));
  if (o.actions.length) {
    body.append(h("ul", { class: "claude-actions" }, ...o.actions.map((a) =>
      h("li", { class: `claude-action ${a.status}` },
        h("strong", {}, a.status === "done" ? "Done" : a.status === "declined" ? "Declined" : "Failed"),
        ` · ${a.title}`, a.summary ? ` · ${a.summary}` : "", a.error ? ` (${a.error})` : ""))));
  }
  if (o.kind === "reply" && o.note) body.append(h("p", { class: "hint" }, o.note));
  if (o.kind === "needs_approval") body.append(last ? approvalCard(o.pending, main) : h("p", { class: "hint" }, "Not answered."));
  return body;
}

function approvalCard(pending: ClaudePending[], main: HTMLElement): HTMLElement {
  const boxes = pending.map((p) => h("input", { type: "checkbox", name: p.id, checked: !p.destructive }));
  const decide = (allowAll: boolean | null) => {
    const allowed = pending.filter((_, i) => allowAll ?? (pending.length === 1 || boxes[i].checked)).map((p) => p.id);
    void send(main, { allowed });
  };
  return h("section", { class: "claude-approval", "aria-label": "Changes to approve" },
    h("p", { class: "claude-approval-title" }, pending.length === 1 ? "Claude wants to make this change:" : "Claude wants to make these changes:"),
    ...pending.map((p, i) => {
      const what = h("span", {}, h("strong", {}, p.title), p.summary ? ` · ${p.summary}` : "");
      // One change: Allow or Decline is the whole choice, no box needed.
      return pending.length === 1
        ? h("p", { class: `claude-change${p.destructive ? " destructive" : ""}` }, what)
        : h("label", { class: `check${p.destructive ? " destructive" : ""}` }, boxes[i], what);
    }),
    h("div", { class: "row" },
      h("button", { type: "button", class: "primary", disabled: busy, onclick: () => decide(null) }, pending.length === 1 ? "Allow" : "Allow checked"),
      h("button", { type: "button", class: "ghost", disabled: busy, onclick: () => decide(false) }, pending.length === 1 ? "Decline" : "Decline all")));
}

async function send(main: HTMLElement, what: { text: string } | { allowed: string[] }) {
  if (busy) return;
  const status = await attempt(() => api.claudeStatus());
  if (!status) return;
  busy = true;
  if ("text" in what) {
    entries.push({ who: "you", text: what.text });
    draft = "";
  }
  await renderClaude(main);
  try {
    const out = "text" in what
      ? await api.claudeSend(what.text, chosenModel(status))
      : await api.claudeDecide(what.allowed);
    entries.push({ who: "claude", outcome: out });
    if (out.actions.some((a) => a.status === "done")) void refresh();
  } catch (e) {
    if ("text" in what) {
      // The message wasn't sent: put it back in the box to send again.
      const mine = entries.map((x) => x.who).lastIndexOf("you");
      if (mine >= 0) entries.splice(mine, 1);
      draft = what.text;
    }
    entries.push({ who: "error", text: String(e) });
  } finally {
    busy = false;
  }
  await renderClaude(main);
}

export async function renderClaude(main: HTMLElement) {
  const status = await attempt(() => api.claudeStatus());
  const p = currentProfile();
  if (!status || !p) return;
  if (entriesProfile !== p.id) {
    entries = [];
    entriesProfile = p.id;
  }
  const header = h("header", { class: "view-header" },
    h("h1", {}, "Claude"),
    h("div", { class: "header-actions" },
      entries.length ? h("button", { type: "button", class: "ghost", disabled: busy, onclick: async () => {
        await attempt(() => api.claudeReset());
        entries = [];
        await renderClaude(main);
      } }, "New chat") : null,
      h("button", { type: "button", class: "ghost", onclick: claudeSetupDialog }, "Claude settings…")));

  if (!status.key_saved || !p.in_app_claude) {
    main.replaceChildren(header, h("section", { class: "claude-setup" },
      h("p", {}, "Ask Claude about your plans, or have it add and change tasks, events, habits, goals and notes for you. You approve every change."),
      !status.key_saved
        ? h("p", { class: "hint" }, "Claude in tend uses your own Claude API key. Add one to start.")
        : h("p", { class: "hint" }, `Claude in tend can't see "${p.name}" yet. Each profile has its own switch.`),
      h("button", { type: "button", class: "primary", onclick: !status.key_saved ? claudeSetupDialog : () => setShared(p, true) },
        !status.key_saved ? "Set up Claude…" : `Let Claude see "${p.name}"`)));
    return;
  }

  const log = h("div", { class: "claude-log", role: "log", "aria-live": "polite", "aria-label": "Conversation" },
    ...(entries.length ? [] : [h("p", { class: "hint claude-empty" },
      "Try: “What's on my plate this week?”, “Move my dentist appointment to Friday at 3” or “Make a packing list note for the trip.”")]),
    ...entries.map((e, i) => e.who === "you"
      ? h("div", { class: "claude-msg you" }, h("p", {}, e.text))
      : e.who === "error"
        ? h("div", { class: "claude-msg error", role: "alert" }, h("p", {}, e.text))
        : outcomeNode(e.outcome, i === entries.length - 1 && !busy, main)),
    busy ? h("p", { class: "hint claude-busy", role: "status" }, "Claude is working…") : null);

  const input = h("textarea", { class: "claude-input", rows: 2, "aria-label": "Message to Claude", placeholder: "Ask Claude…", disabled: busy }, draft);
  input.addEventListener("input", () => { draft = input.value; });
  const submit = () => {
    const text = input.value.trim();
    if (text && !busy) void send(main, { text });
  };
  input.addEventListener("keydown", (e) => {
    if (e.key === "Enter" && !e.shiftKey && !e.isComposing) {
      e.preventDefault();
      submit();
    }
  });
  const form = h("div", { class: "claude-compose" }, input,
    h("button", { type: "button", class: "primary", disabled: busy, onclick: submit }, "Send"));
  main.replaceChildren(header, h("div", { class: "claude-chat" }, log, form,
    h("p", { class: "hint claude-foot" }, `Sees "${p.name}". Messages go to Anthropic's Claude API with your key.`)));
  log.scrollTop = log.scrollHeight;
  if (!busy) input.focus();
}
