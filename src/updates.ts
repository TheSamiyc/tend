// New versions: a quiet check after start and twice a day, and a button in Settings.
// Desktop installs the update itself; Android opens the new APK to install.
import { invoke } from "@tauri-apps/api/core";
import { api } from "./api";
import { dialog, h, isPhone, toast } from "./dom";
import { renderMarkdown } from "./markdown";

interface UpdateInfo {
  version: string;
  current: string;
  notes: string | null;
}

let asking = false;

/** Look for a newer version and offer it. `manual` also reports "up to date" and errors. */
export async function checkForUpdates(manual: boolean) {
  if (asking) return;
  let update: UpdateInfo | null;
  try {
    update = await invoke<UpdateInfo | null>("update_check");
  } catch (e) {
    // "No release has been published yet…" reads fine on its own.
    if (manual) toast(String(e).startsWith("No release") ? String(e) : `Couldn't check for updates: ${e}`);
    return;
  }
  if (!update) {
    if (manual) toast("tend is up to date.");
    return;
  }
  asking = true;
  const ok = await dialog(`tend ${update.version} is available`, [
    h("p", {}, isPhone
      ? `You have ${update.current}. tend will download the new version. Open the download and tap Install. Your tasks and settings stay as they are.`
      : `You have ${update.current}. Updating takes a few seconds and restarts tend. Your tasks and settings stay as they are.`),
    update.notes ? h("section", { class: "update-notes", "aria-label": "What's new", tabindex: "0" },
      renderMarkdown(update.notes, { openLink: (url) => void api.openLink(url).catch((e) => toast(String(e))) })) : null,
  ].filter(Boolean) as Node[], isPhone ? "Download" : "Update now");
  asking = false;
  if (!ok) return;
  if (!isPhone) toast("Downloading the update…");
  try {
    await invoke("update_install");
  } catch (e) {
    toast(`The update didn't install: ${e}`);
  }
}

/** Check shortly after start, then every 12 hours. */
export function startUpdateChecks() {
  setTimeout(() => checkForUpdates(false), 15_000);
  setInterval(() => checkForUpdates(false), 12 * 60 * 60 * 1000);
}

/** The Updates part of Settings. */
export async function updatesSection(): Promise<Node[]> {
  const version = await invoke<string>("app_version").catch(() => "");
  return [
    h("h3", {}, "Updates"),
    h("p", { class: "hint" }, `You have tend ${version}. tend checks for new versions on its own and asks before installing.`),
    h("button", { type: "button", class: "ghost", onclick: () => checkForUpdates(true) }, "Check for updates"),
  ];
}
