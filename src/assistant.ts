// The assistant inside tend: a chat that can read and, with the person's
// say-so, change their planner. It uses the AI service the person picked
// (Claude, ChatGPT, OpenRouter or their own server) with their own key, kept
// by the system (the page never sees it). Several connections can be saved
// and switched in one tap. The conversation lives in memory only.

import {
  api, type AiConnection, type AiOutcome, type AiPending, type AiProvider, type AiProviderId, type AiStatus, type Profile,
} from "./api";
import { attempt, closeDialogOf, confirmDialog, dialog, field, h, toast } from "./dom";
import { renderMarkdown } from "./markdown";
import { currentProfile, refresh } from "./main";

const openLink = (url: string) => { void attempt(() => api.openLink(url)); };

/** Where tend 0.3 kept the chosen Claude model. */
const LEGACY_MODEL_KEY = "tend.claude.model";

type Entry =
  | { who: "you"; text: string }
  | { who: "assistant"; outcome: AiOutcome }
  | { who: "error"; text: string };

let entries: Entry[] = [];
/** Which profile, connection and model the conversation started with; a change starts over. */
let entriesKey = "";
let busy = false;
let draft = "";

const providerOf = (status: AiStatus, id: AiProviderId) => status.providers.find((p) => p.id === id)!;
const activeOf = (status: AiStatus) => status.connections.find((c) => c.id === status.active);
const ready = (status: AiStatus, c: AiConnection) => c.key_saved || providerOf(status, c.provider).key_optional;

function modelLabel(status: AiStatus, c: AiConnection): string {
  return providerOf(status, c.provider).models.find(([id]) => id === c.model)?.[1] ?? c.model;
}

/** tend 0.3 kept the Claude model in this window's storage; it now belongs to the connection. */
async function migrateLegacyModel(status: AiStatus): Promise<AiStatus> {
  const model = localStorage.getItem(LEGACY_MODEL_KEY);
  if (model === null) return status;
  localStorage.removeItem(LEGACY_MODEL_KEY);
  const c = status.connections.find((x) => x.id === "claude" && x.provider === "anthropic");
  if (!c || c.model === model) return status;
  await attempt(() => api.aiConnectionSave(
    { id: c.id, provider: c.provider, name: c.name, model, base_url: null, sync_profile: c.sync?.profile ?? null }, null));
  return await attempt(() => api.aiStatus()) ?? status;
}

async function loadStatus(): Promise<AiStatus | undefined> {
  const status = await attempt(() => api.aiStatus());
  return status && await migrateLegacyModel(status);
}

async function setShared(p: Profile, on: boolean) {
  await attempt(() => api.profileUpdate({ ...p, in_app_claude: on }));
  await refresh();
}

function forget() {
  entries = [];
  draft = "";
}

/** Switches the connection in use. The next message starts a new chat with it. */
async function useConnection(status: AiStatus, id: string): Promise<boolean> {
  if (await attempt(() => api.aiConnectionUse(id)) === undefined) return false;
  await attempt(() => api.aiReset());
  forget();
  const c = status.connections.find((x) => x.id === id);
  if (c) toast(`Now using ${c.name}. New chat started.`);
  return true;
}

type Draft = { provider: AiProviderId; name: string; model: string; base_url: string; sync: string };

/** Where a connection syncs, for the list: "" when it stays on this device. */
function syncLabel(status: AiStatus, c: AiConnection): string {
  if (!c.sync) return "";
  const name = status.sync_profiles.find(([id]) => id === c.sync!.profile)?.[1];
  return name ? ` · syncs through "${name}"` : " · sync paused (its profile isn't synced)";
}

/** Add a connection (`existing` null) or change one. Resolves true if saved. */
async function connectionDialog(status: AiStatus, existing: AiConnection | null, start?: Draft): Promise<boolean> {
  const first = status.providers[0];
  const d: Draft = start ?? (existing
    ? { provider: existing.provider, name: existing.name, model: existing.model, base_url: existing.base_url ?? "", sync: existing.sync?.profile ?? "" }
    : { provider: first.id, name: "", model: first.models[0]?.[0] ?? "", base_url: "", sync: "" });
  let prov: AiProvider = providerOf(status, d.provider);

  const service = h("select", { name: "provider", disabled: !!existing },
    ...status.providers.map((p) => h("option", { value: p.id, selected: p.id === d.provider }, p.label)));
  const name = h("input", { name: "name", maxlength: 60, autocomplete: "off", value: d.name, placeholder: prov.short_name });
  const baseUrl = h("input", { name: "base_url", type: "url", autocomplete: "off", spellcheck: false, value: d.base_url,
    placeholder: "http://localhost:11434/v1" });
  const baseField = field("Server address", baseUrl);
  const listId = `ai-models-${Math.random().toString(36).slice(2)}`;
  const suggestions = h("datalist", { id: listId });
  const model = h("input", { name: "model", list: listId, autocomplete: "off", spellcheck: false, value: d.model, required: true });
  const key = h("input", { name: "key", type: "password", autocomplete: "off", spellcheck: false });
  // Syncing the key is opt-in, and only through a profile that already syncs (encrypted).
  const syncChoices: [string, string][] = [["", "Keep on this device only"],
    ...status.sync_profiles.map(([id, name]): [string, string] => [id, `Sync to my other devices through "${name}"`])];
  if (d.sync && !status.sync_profiles.some(([id]) => id === d.sync)) syncChoices.push([d.sync, "Sync through a profile that no longer syncs"]);
  const sync = h("select", { name: "sync" }, ...syncChoices.map(([id, label]) => h("option", { value: id, selected: id === d.sync }, label)));
  const syncHelp = h("p", { class: "hint" });
  const showSync = () => syncHelp.replaceChildren(sync.value
    ? "The connection and its key go into that profile's sync folder, encrypted with its sync password like your planner data. " +
      "Your devices that sync the profile add it to their own key store. Removing it later removes it there too."
    : status.sync_profiles.length
      ? "The key stays in this device's key store and never leaves it."
      : "The key stays in this device's key store. To sync it to your other devices, turn on sync for a profile first.");
  sync.addEventListener("change", showSync);
  showSync();
  const keyLabel = h("span", {});
  const keyHelp = h("p", { class: "hint" });
  const load = existing
    ? h("button", { type: "button", class: "ghost", onclick: async () => {
        const models = await attempt(() => api.aiModels(existing.id));
        if (!models) return;
        fill(models);
        toast(models.length ? `${models.length} models available. Type to search them.` : "The service didn't list any models.");
      } }, "Load models")
    : null;

  const fill = (models: [string, string][]) =>
    suggestions.replaceChildren(...models.map(([id, label]) => h("option", { value: id }, label === id ? "" : label)));
  const show = () => {
    baseField.hidden = !prov.needs_base_url;
    baseUrl.required = prov.needs_base_url;
    name.placeholder = prov.short_name;
    fill(prov.models);
    keyLabel.textContent = existing?.key_saved ? "API key (saved)" : prov.key_optional ? "API key (if the server needs one)" : "API key";
    key.placeholder = existing?.key_saved ? "Saved. Paste a new key to replace it." : prov.key_hint;
    keyHelp.replaceChildren(
      `Kept in ${status.key_store}, never in tend's files.`,
      ...(prov.key_url ? [" Get a key at ",
        h("button", { type: "button", class: "link", onclick: () => openLink(prov.key_url!) }, new URL(prov.key_url).host), "."] : []));
  };
  service.addEventListener("change", () => {
    const was = prov;
    prov = providerOf(status, service.value as AiProviderId);
    // A suggested model of the old service makes no sense for the new one.
    if (!model.value.trim() || was.models.some(([id]) => id === model.value)) model.value = prov.models[0]?.[0] ?? "";
    show();
  });
  show();

  const data = await dialog(existing ? `Edit "${existing.name}"` : "Add an AI connection", [
    field("Service", service),
    field("Name", name),
    baseField,
    h("div", { class: "row ai-model-row" }, field("Model", model), load),
    suggestions,
    h("label", { class: "field" }, keyLabel, key),
    keyHelp,
    status.sync_profiles.length || d.sync ? field("Other devices", sync) : null,
    syncHelp,
    h("p", { class: "hint" }, "What you write, and the items the assistant looks up to answer, go to this service with your key."),
  ].filter(Boolean) as Node[], existing ? "Save" : "Add");
  if (!data) return false;
  const values: Draft = {
    provider: existing?.provider ?? (String(data.get("provider")) as AiProviderId),
    name: String(data.get("name") ?? "").trim(),
    model: String(data.get("model") ?? "").trim(),
    base_url: String(data.get("base_url") ?? "").trim(),
    sync: String(data.get("sync") ?? ""),
  };
  const newKey = String(data.get("key") ?? "").trim();
  const saved = await attempt(() => api.aiConnectionSave({
    id: existing?.id ?? null, provider: values.provider, name: values.name, model: values.model,
    base_url: providerOf(status, values.provider).needs_base_url ? values.base_url : null,
    sync_profile: values.sync || null,
  }, newKey || null));
  // Not saved (the message says why): open it again with what was typed, but never the key.
  if (saved === undefined) return connectionDialog(status, existing, values);
  if (!existing) {
    forget();
    toast(`Added ${values.name || providerOf(status, values.provider).short_name}. It's now in use.`);
  }
  return true;
}

/** Settings → AI assistant: the saved connections, which one is in use, and this profile's switch. */
export async function assistantSetupDialog(): Promise<void> {
  const status = await loadStatus();
  if (!status) return;
  const p = currentProfile();
  const shared = h("input", { type: "checkbox", name: "shared", checked: !!p?.in_app_claude });
  // Buttons that open another dialog close this one (keeping the profile's
  // switch as set), then open it again.
  const then = (e: Event, next: () => Promise<unknown>) => {
    closeDialogOf(e.currentTarget);
    void (async () => {
      if (p && shared.checked !== p.in_app_claude) await setShared(p, shared.checked);
      await next();
      await refresh();
      await assistantSetupDialog();
    })();
  };
  const rows = status.connections.map((c) => {
    const prov = providerOf(status, c.provider);
    return h("div", { class: "ai-connection" },
      h("label", { class: "radio" },
        h("input", { type: "radio", name: "active", value: c.id, checked: c.id === status.active }),
        h("span", {}, c.name,
          h("small", {}, `${prov.label} · ${modelLabel(status, c)}${ready(status, c) ? "" : " · no key saved"}${syncLabel(status, c)}`))),
      h("div", { class: "row" },
        h("button", { type: "button", class: "ghost", "aria-label": `Edit ${c.name}`,
          onclick: (e: Event) => then(e, () => connectionDialog(status, c)) }, "Edit…"),
        h("button", { type: "button", class: "ghost danger", "aria-label": `Remove ${c.name}`,
          onclick: (e: Event) => then(e, async () => {
            const where = c.sync
              ? "Its key is deleted from this device, and from your other devices that sync it, the next time they sync."
              : "Its key is deleted from this device.";
            if (!await confirmDialog(`Remove "${c.name}"?`, `${where} Your other connections stay.`, "Remove")) return;
            if (await attempt(() => api.aiConnectionRemove(c.id)) !== undefined && c.id === status.active) forget();
          }) }, "Remove")));
  });
  const data = await dialog("AI assistant", [
    h("p", { class: "hint" },
      "Chat with an AI about your plans and let it add or change things for you. Use Claude, ChatGPT, any model on OpenRouter, " +
      "or your own OpenAI-compatible server, with your own API keys. Usage is billed by that service. Save as many connections as you " +
      "like and switch between them without typing a key again."),
    status.connections.length
      ? h("fieldset", { class: "field ai-connections" }, h("legend", {}, "Connections (the chosen one is in use)"), ...rows)
      : h("p", {}, "No connections yet."),
    h("button", { type: "button", class: status.connections.length ? "ghost" : "primary",
      onclick: (e: Event) => then(e, () => connectionDialog(status, null)) }, "Add connection…"),
    h("p", { class: "hint" }, `Keys are kept in ${status.key_store}. A key leaves this device only if you choose to sync that connection, ` +
      "and then only inside a synced profile's encrypted sync folder."),
    p ? h("label", { class: "check" }, shared, h("span", {}, `Let the assistant see "${p.name}"`)) : null,
    h("p", { class: "hint" },
      "Nothing is sent until you write to the assistant. Then your message, and the items it looks up to answer, go to the service " +
      "in use. Every change it wants to make is shown to you first. Each profile has its own switch, and only profiles with it on are visible."),
  ].filter(Boolean) as Node[], "Save");
  if (!data) return;
  const chosen = data.get("active");
  if (chosen && chosen !== status.active) await useConnection(status, String(chosen));
  if (p && (data.get("shared") === "on") !== p.in_app_claude) await setShared(p, data.get("shared") === "on");
  else await refresh();
}

function outcomeNode(o: AiOutcome, last: boolean, main: HTMLElement, who: string): HTMLElement {
  const body = h("div", { class: "claude-msg claude" });
  if (o.text) body.append(renderMarkdown(o.text, { openLink }));
  if (o.actions.length) {
    body.append(h("ul", { class: "claude-actions" }, ...o.actions.map((a) =>
      h("li", { class: `claude-action ${a.status}` },
        h("strong", {}, a.status === "done" ? "Done" : a.status === "declined" ? "Declined" : "Failed"),
        ` · ${a.title}`, a.summary ? ` · ${a.summary}` : "", a.error ? ` (${a.error})` : ""))));
  }
  if (o.kind === "reply" && o.note) body.append(h("p", { class: "hint" }, o.note));
  if (o.kind === "needs_approval") body.append(last ? approvalCard(o.pending, main, who) : h("p", { class: "hint" }, "Not answered."));
  return body;
}

function approvalCard(pending: AiPending[], main: HTMLElement, who: string): HTMLElement {
  const boxes = pending.map((p) => h("input", { type: "checkbox", name: p.id, checked: !p.destructive }));
  const decide = (allowAll: boolean | null) => {
    const allowed = pending.filter((_, i) => allowAll ?? (pending.length === 1 || boxes[i].checked)).map((p) => p.id);
    void send(main, { allowed });
  };
  return h("section", { class: "claude-approval", "aria-label": "Changes to approve" },
    h("p", { class: "claude-approval-title" }, `${who} wants to make ${pending.length === 1 ? "this change" : "these changes"}:`),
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
  busy = true;
  if ("text" in what) {
    entries.push({ who: "you", text: what.text });
    draft = "";
  }
  await renderAssistant(main);
  try {
    const out = "text" in what ? await api.aiSend(what.text) : await api.aiDecide(what.allowed);
    entries.push({ who: "assistant", outcome: out });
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
  await renderAssistant(main);
}

export async function renderAssistant(main: HTMLElement) {
  const status = await loadStatus();
  const p = currentProfile();
  if (!status || !p) return;
  const conn = activeOf(status);
  const key = `${p.id}|${conn?.id}|${conn?.model}`;
  if (entriesKey !== key) {
    entries = [];
    entriesKey = key;
  }
  const switcher = status.connections.length > 1
    ? h("select", { class: "ai-switch", "aria-label": "AI connection in use", disabled: busy, onchange: async (e: Event) => {
        if (await useConnection(status, (e.currentTarget as HTMLSelectElement).value)) await renderAssistant(main);
      } }, ...status.connections.map((c) =>
        h("option", { value: c.id, selected: c.id === status.active }, `${c.name} · ${modelLabel(status, c)}`)))
    : null;
  const header = h("header", { class: "view-header" },
    h("h1", {}, "Assistant"),
    h("div", { class: "header-actions" },
      switcher,
      entries.length ? h("button", { type: "button", class: "ghost", disabled: busy, onclick: async () => {
        await attempt(() => api.aiReset());
        forget();
        await renderAssistant(main);
      } }, "New chat") : null,
      h("button", { type: "button", class: "ghost", onclick: assistantSetupDialog }, "Assistant settings…")));

  const setup = (text: string, hint: string, label: string, run: () => unknown) =>
    main.replaceChildren(header, h("section", { class: "claude-setup" },
      h("p", {}, text), h("p", { class: "hint" }, hint),
      h("button", { type: "button", class: "primary", onclick: run }, label)));
  const intro = "Ask about your plans, or have the assistant add and change tasks, events, habits, goals and notes for you. You approve every change.";
  if (!conn) {
    return setup(intro, "It uses your own API key for Claude, ChatGPT or OpenRouter, or your own server. Add a connection to start.",
      "Set up the assistant…", assistantSetupDialog);
  }
  if (!ready(status, conn)) {
    return setup(intro, `"${conn.name}" has no API key on this device yet.`, `Add the key for "${conn.name}"…`, async () => {
      if (await connectionDialog(status, conn)) await renderAssistant(main);
    });
  }
  if (!p.in_app_claude) {
    return setup(intro, `The assistant can't see "${p.name}" yet. Each profile has its own switch.`,
      `Let the assistant see "${p.name}"`, () => setShared(p, true));
  }

  const who = conn.name;
  const log = h("div", { class: "claude-log", role: "log", "aria-live": "polite", "aria-label": "Conversation" },
    ...(entries.length ? [] : [h("p", { class: "hint claude-empty" },
      "Try: “What's on my plate this week?”, “Move my dentist appointment to Friday at 3” or “Make a packing list note for the trip.”")]),
    ...entries.map((e, i) => e.who === "you"
      ? h("div", { class: "claude-msg you" }, h("p", {}, e.text))
      : e.who === "error"
        ? h("div", { class: "claude-msg error", role: "alert" }, h("p", {}, e.text))
        : outcomeNode(e.outcome, i === entries.length - 1 && !busy, main, who)),
    busy ? h("p", { class: "hint claude-busy", role: "status" }, `${who} is working…`) : null);

  const input = h("textarea", { class: "claude-input", rows: 2, "aria-label": "Message to the assistant", placeholder: `Ask ${who}…`, disabled: busy }, draft);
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
    h("p", { class: "hint claude-foot" },
      `Sees "${p.name}". Using ${who} (${modelLabel(status, conn)}): messages go to ${providerOf(status, conn.provider).api_name} with your key.`)));
  log.scrollTop = log.scrollHeight;
  if (!busy) input.focus();
}
