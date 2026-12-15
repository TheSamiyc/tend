// Sync screens: turn sync on or off for a profile, and join a profile that
// another device already syncs.
import { open } from "@tauri-apps/plugin-dialog";
import { api, Profile, SyncInfo } from "./api";
import { attempt, dialog, field, h, isPhone, toast } from "./dom";

async function pickFolder(title: string): Promise<string | null> {
  const picked = await open({ directory: true, multiple: false, title });
  return typeof picked === "string" ? picked : null;
}

function folderField(label: string, title: string): { el: HTMLElement; value: () => string } {
  const input = h("input", { name: "folder", required: true, readonly: true, placeholder: "No folder chosen" });
  // On Android the folder is a system reference (content://…), shown by its name.
  let chosen = "";
  const el = field(label, h("div", { class: "row" },
    input,
    h("button", { type: "button", class: "ghost", onclick: async () => {
      if (isPhone) {
        const f = await attempt(() => api.syncPickFolder());
        if (f) { chosen = f.uri; input.value = f.name || f.uri; }
      } else {
        const f = await pickFolder(title);
        if (f) { chosen = f; input.value = f; }
      }
    } }, "Choose…"),
  ));
  return { el, value: () => chosen };
}

const PHONE_FOLDER_HINT =
  "On Android, pick a folder on this phone that another app keeps in step with your other devices, " +
  "such as Syncthing or FolderSync. The Google Drive app doesn't offer its folders to other apps.";
const phoneHint = (): Node[] => (isPhone ? [h("p", { class: "hint" }, PHONE_FOLDER_HINT)] : []);

function passwordCheck(form: FormData): string | null {
  const pw = String(form.get("password") ?? "");
  if (pw.length < 8) {
    toast("The password needs at least 8 characters.");
    return null;
  }
  if (form.has("password2") && pw !== form.get("password2")) {
    toast("The passwords don't match.");
    return null;
  }
  return pw;
}

export async function enableSync(p: Profile): Promise<boolean> {
  const folder = folderField("Sync folder", "Choose a folder that syncs between your devices");
  const data = await dialog(`Sync "${p.name}"`, [
    h("p", { class: "hint" },
      "Pick a folder that is already shared between your devices, such as Google Drive, OneDrive or Syncthing. " +
      "tend puts this profile there, encrypted with a password, so the folder's owner can't read it."),
    ...phoneHint(),
    folder.el,
    field("Sync password", h("input", { name: "password", type: "password", required: true, minlength: 8, autocomplete: "new-password" })),
    field("Repeat password", h("input", { name: "password2", type: "password", required: true, autocomplete: "new-password" })),
    h("p", { class: "hint" }, "You'll type this password once on each device. If it's lost, the synced copy can't be opened, but this device keeps its data."),
  ], "Turn on sync");
  if (!data) return false;
  const pw = passwordCheck(data);
  if (!pw || !folder.value()) return false;
  const ok = await attempt(() => api.syncEnable(p.id, folder.value(), pw));
  if (ok) toast(`"${p.name}" now syncs.`);
  return !!ok;
}

export async function disableSync(p: Profile): Promise<boolean> {
  const data = await dialog(`Stop syncing "${p.name}"?`, [
    h("p", { class: "hint" }, "The profile stays on this device and becomes local only. Other devices keep their copies."),
    h("label", { class: "check" },
      h("input", { type: "checkbox", name: "remove", checked: true }),
      h("span", {}, "Also delete this device's encrypted copy from the sync folder")),
  ], "Stop syncing");
  if (!data) return false;
  const ok = await attempt(() => api.syncDisable(p.id, data.get("remove") === "on"));
  return !!ok;
}

export async function joinSync(): Promise<boolean> {
  const folder = folderField("Sync folder", "Choose the profile's sync folder (it contains sync.json)");
  const data = await dialog("Add a synced profile", [
    h("p", { class: "hint" }, "Choose the profile's folder (named tend-…) inside your synced folder, and type its sync password."),
    ...phoneHint(),
    folder.el,
    field("Sync password", h("input", { name: "password", type: "password", required: true, autocomplete: "current-password" })),
  ], "Add profile");
  if (!data) return false;
  const pw = passwordCheck(data);
  if (!pw || !folder.value()) return false;
  const ok = await attempt(() => api.syncJoin(folder.value(), pw));
  if (ok) toast("Profile added.");
  return !!ok;
}

export function lastSynced(p: Profile): string {
  if (!p.last_synced) return "Not synced yet";
  const d = new Date(p.last_synced);
  return `Last synced ${d.toLocaleString(undefined, { dateStyle: "medium", timeStyle: "short" })}`;
}

const FIELD_NAMES: Record<string, string> = {
  title: "title", name: "name", notes: "notes", due: "due date", priority: "priority", rrule: "repeat",
  completed_at: "completion", list_id: "list", parent_id: "parent task", tags: "tags", deleted: "deleted",
  start: "start", end: "end", all_day: "all day", location: "location", color: "color", position: "order",
};

const when = (s: string) => new Date(s).toLocaleString(undefined, { dateStyle: "medium", timeStyle: "short" });

function shown(v: string): string {
  return v === "" ? "(empty)" : `"${v.length > 60 ? v.slice(0, 57) + "…" : v}"`;
}

/** Where keys are kept, other devices, conflicts and recent syncs. */
export async function syncDetails(p: Profile): Promise<void> {
  const info: SyncInfo | undefined = await attempt(() => api.syncInfo(p.id));
  if (!info) return;
  const devices = info.devices.length
    ? h("ul", { class: "plain sync-devices" }, ...info.devices.map((d) =>
        h("li", {},
          h("strong", {}, d.name || `Device ${d.id.slice(0, 8)}`),
          ` · last changed ${when(d.written_at)}`,
          d.format < 2 ? h("span", { class: "hint" }, " · runs an older tend: update it so edits merge field by field") : null)))
    : h("p", { class: "hint" }, "No other device has synced this profile yet.");
  const conflicts = info.conflicts.length
    ? h("ul", { class: "plain sync-conflicts" }, ...info.conflicts.map((c) =>
        h("li", {},
          `${c.kind[0].toUpperCase()}${c.kind.slice(1)} `, h("strong", {}, c.title || "(untitled)"),
          `: ${FIELD_NAMES[c.field] ?? c.field} was changed on two devices. Kept ${shown(c.kept)}, replaced ${shown(c.lost)}.`,
          h("span", { class: "hint" }, ` ${when(c.at)}`))))
    : h("p", { class: "hint" }, "None. When two devices change the same thing before syncing, the later change is kept and the other is listed here.");
  const history = info.history.length
    ? h("ul", { class: "plain sync-history" }, ...info.history.map((r) =>
        h("li", {}, h("span", { class: "hint" }, when(r.at)), " · ",
          r.error
            ? h("span", { class: "danger-text" }, `Failed: ${r.error}`)
            : `${r.pulled ? `${r.pulled} change${r.pulled === 1 ? "" : "s"} from` : "Nothing new from"} ${r.devices} other device${r.devices === 1 ? "" : "s"}` +
              (r.published ? ", this device's changes shared" : "") +
              (r.problems.length ? `. Couldn't read: ${r.problems.join("; ")}` : ""))))
    : h("p", { class: "hint" }, "Not synced yet.");
  await dialog(`Sync details: ${p.name}`, [
    h("p", { class: "hint" }, `This device${info.this_device ? ` (${info.this_device})` : ""} keeps the sync key in ${info.key_store}.`),
    h("h3", {}, "Other devices"), devices,
    h("h3", {}, "Conflicts"), conflicts,
    h("h3", {}, "Recent syncs"), history,
  ], "Done");
}
