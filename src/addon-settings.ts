// Settings screens for addons: install, remove, and turn on per profile
// with a permission prompt.
import { open } from "@tauri-apps/plugin-dialog";
import { addonApi, AddonsView, Manifest, withoutThemes } from "./addons";
import { attempt, closeDialogOf, confirmDialog, dialog, h, toast } from "./dom";
import { reloadAddons } from "./main";

/** Ask which of an addon's permissions to allow. Null if cancelled. */
async function askPermissions(m: Manifest, labels: Record<string, string>): Promise<string[] | null> {
  if (m.permissions.length === 0) return [];
  const data = await dialog(`Turn on "${m.name}"?`, [
    h("p", { class: "hint" }, `In this profile, ${m.name} asks to:`),
    ...m.permissions.map((p) =>
      h("label", { class: "check" },
        h("input", { type: "checkbox", name: p, checked: true }),
        h("span", {}, labels[p] ?? p, p === "network" ? h("small", { class: "hint" }, " (it could send data it can see to other services)") : null))),
    h("p", { class: "hint" }, "Untick anything you don't want to allow. The addon may not work fully without it. Other profiles are not affected."),
  ], "Allow");
  if (!data) return null;
  return m.permissions.filter((p) => data.get(p) === "on");
}

export async function manageAddons() {
  for (;;) {
    const view = await attempt(() => addonApi.list());
    if (!view) return;
    // Theme addons are taken out while these dialogs are open, so a theme
    // can't hide or reword the permissions being granted.
    const action = await withoutThemes(() => addonsDialog(view));
    if (!action) return;
    await withoutThemes(action);
    await reloadAddons();
  }
}

/** Shows the list; resolves with the action picked, or null when closed. */
function addonsDialog(view: AddonsView): Promise<(() => Promise<void>) | null> {
  return new Promise((resolve) => {
    let picked: (() => Promise<void>) | null = null;
    const pick = (fn: () => Promise<void>) => (e: Event) => {
      picked = fn;
      closeDialogOf(e.currentTarget);
    };
    const row = (m: Manifest, controls: Node[]) =>
      h("div", { class: "addon-row" },
        h("div", { class: "addon-info" },
          h("strong", {}, m.name), h("small", { class: "hint" }, ` ${m.version}${m.author ? ` · ${m.author}` : ""}`),
          h("p", { class: "hint" }, m.description),
          m.permissions.length ? h("p", { class: "hint" }, "Can ask to: " + m.permissions.map((p) => view.permissions[p] ?? p).join(", ").toLowerCase()) : null),
        h("div", { class: "addon-controls" }, ...controls));

    const installed = view.installed.map((a) => row(a.manifest, [
      h("label", { class: "check" },
        h("input", { type: "checkbox", checked: a.enabled, onchange: pick(async () => {
          if (a.enabled) {
            await attempt(() => addonApi.set(a.manifest.id, false, []));
            return;
          }
          const perms = await askPermissions(a.manifest, view.permissions);
          if (perms) await attempt(() => addonApi.set(a.manifest.id, true, perms));
        }) }),
        h("span", {}, "On in this profile")),
      h("button", { type: "button", class: "ghost danger", onclick: pick(async () => {
        const sure = await confirmDialog(`Remove "${a.manifest.name}"?`,
          "It is removed from every profile, with its permissions.", "Remove");
        if (sure) await attempt(() => addonApi.remove(a.manifest.id));
      }) }, "Remove"),
    ]));
    const samples = view.samples.map((m) => row(m, [
      h("button", { type: "button", class: "ghost", onclick: pick(async () => {
        const ok = await attempt(() => addonApi.installSample(m.id));
        if (ok) toast(`Installed "${m.name}". Turn it on to use it.`);
      }) }, "Install"),
    ]));

    dialog("Addons", [
      installed.length ? h("div", { class: "addon-list" }, ...installed) : h("p", { class: "hint" }, "No addons installed yet."),
      h("button", { type: "button", class: "ghost", onclick: pick(async () => {
        const folder = await open({ directory: true, multiple: false, title: "Choose an addon folder (it contains manifest.json)" });
        if (typeof folder !== "string") return;
        const check = await attempt(() => addonApi.inspect(folder));
        if (!check) return;
        const old = check.replaces;
        if (old) {
          const who = (m: Manifest) => `${m.name} ${m.version}${m.author ? ` by ${m.author}` : ""}`;
          const sure = await confirmDialog(`Replace "${old.name}"?`,
            `${who(old)} is installed with the same id. Installing ${who(check.manifest)} replaces it ` +
            "in every profile, and the new version gets the permissions each profile allowed the old one.",
            "Replace");
          if (!sure) return;
        }
        const m = await attempt(() => addonApi.install(folder));
        if (m) toast(`Installed "${m.name}". Turn it on to use it.`);
      }) }, "Install from a folder…"),
      samples.length ? h("h3", {}, "Samples") : null,
      ...(samples.length ? [h("div", { class: "addon-list" }, ...samples)] : []),
    ].filter(Boolean) as Node[], "Done").then(() => resolve(picked));
  });
}
