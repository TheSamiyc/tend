// Sync screens: turn sync on or off for a profile, and join a profile that
// another device already syncs.
import { open } from "@tauri-apps/plugin-dialog";
import { api, Profile } from "./api";
import { attempt, dialog, field, h, toast } from "./dom";

async function pickFolder(title: string): Promise<string | null> {
  const picked = await open({ directory: true, multiple: false, title });
  return typeof picked === "string" ? picked : null;
}

function folderField(label: string, title: string): { el: HTMLElement; value: () => string } {
  const input = h("input", { name: "folder", required: true, readonly: true, placeholder: "No folder chosen" });
  const el = field(label, h("div", { class: "row" },
    input,
    h("button", { type: "button", class: "ghost", onclick: async () => {
      const f = await pickFolder(title);
      if (f) input.value = f;
    } }, "Choose…"),
  ));
  return { el, value: () => input.value };
}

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
