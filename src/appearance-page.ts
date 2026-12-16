// Settings > Appearance: the look without writing any code. Every change shows
// at once and is saved as the person's changes on top of a theme; "Save as
// theme" turns them into a theme file that can be shared or edited by hand.

import { save } from "@tauri-apps/plugin-dialog";
import { api } from "./api";
import {
  addThemeFile, appearanceLoadProblem, canUndo, chooseTheme, currentAppearance, currentLook, endGesture,
  hasOwnLook, installedThemes, setOwnLook, onAppearanceChange, removeThemeFile, resetAppearance, ThemeEntry, undoAppearance, updateAppearance,
} from "./appearance";
import { addonThemeNames } from "./addons";
import { attempt, choiceGroup, confirmDialog, dialog, field, h, isPhone, rangeField, toast, uid } from "./dom";
import { icon } from "./icons";
import { MAX_BOTTOM, bottomBar, changeLayout, detailsMode, device, layoutsForTheme, otherDeviceLayout, type DetailsMode } from "./layout";
import { setEditing } from "./editmode";
import { restart, safeMode } from "./safemode";
import { DEFAULT_BOTTOM, refresh, resetLayout, viewChoices } from "./main";
import {
  checkTheme, Density, FONTS, LIMITS, Mode, Palette, PALETTE_KEYS, PALETTE_LABELS, resolve, shownMode,
  SidebarSide, START_PAGES, StartPage, themeId, toFile,
} from "./theme-file";

let stopListening: (() => void) | null = null;
/** Redraw the page, after a change that moves many controls at once (undo, reset). */
let redraw = () => {};

export async function renderAppearance(main: HTMLElement) {
  stopListening?.();
  const draw = () => {
    if (!main.isConnected) { stopListening?.(); return; }
    // Keep the keyboard where it was across a redraw.
    const focusedId = (document.activeElement as HTMLElement | null)?.dataset?.key;
    main.replaceChildren(...page().filter((n): n is Node => n !== null));
    if (focusedId) (main.querySelector(`[data-key="${focusedId}"]`) as HTMLElement | null)?.focus();
  };
  // Redraw on changes that alter the page itself (theme, undo, reset), not on every slider step.
  let lastShape = shapeKey();
  stopListening = onAppearanceChange(() => {
    const now = shapeKey();
    if (now !== lastShape) { lastShape = now; draw(); } else updateLive(main);
  });
  redraw = draw;
  draw();
}

/** What, if changed, needs the page redrawn. */
function shapeKey(): string {
  const a = currentAppearance();
  const look = currentLook();
  const t = installedThemes();
  return JSON.stringify([hasOwnLook(), a.base, look.accent === null, look.font.family in FONTS, t.themes.length, t.broken.length,
    document.documentElement.dataset.mode]);
}

/** Bits of the page that follow the look without a redraw. */
function updateLive(main: HTMLElement) {
  const undo = main.querySelector<HTMLButtonElement>('[data-key="undo"]');
  if (undo) undo.disabled = !canUndo();
  const clear = main.querySelector<HTMLButtonElement>('[data-key="clear"]');
  if (clear) clear.hidden = Object.keys(currentAppearance().changes).length === 0;
  const fixes = main.querySelector(".appearance-fixes");
  if (fixes) fixes.replaceChildren(...fixesBody());
}

function page(): (Node | null)[] {
  const look = currentLook();
  const a = currentAppearance();
  const problem = appearanceLoadProblem();
  return [
    h("div", { class: "view-header" },
      h("h1", {}, "Appearance"),
      h("div", { class: "header-actions" },
        h("button", { class: "ghost", "data-key": "undo", disabled: !canUndo(), onclick: () => { undoAppearance(); redraw(); } }, icon("undo"), "Undo"),
      )),
    h("p", { class: "hint" }, "Changes show right away and are kept. Everything here can also be saved as a theme file to share or edit by hand."),
    problem ? h("p", { class: "notice", role: "status" }, problem) : null,
    section("Whose look", [
      choiceGroup<"app" | "own">("This profile uses", "whose", [["app", "The same look as tend"], ["own", "A look of its own"]],
        hasOwnLook() ? "own" : "app", (v) => { attempt(() => setOwnLook(v === "own")); }),
      h("p", { class: "hint" }, hasOwnLook()
        ? "Changes on this page only apply to this profile. Switch back to use tend's look again; this profile's own look is then forgotten."
        : "Changes on this page apply to every profile that doesn't have a look of its own."),
    ]),
    section("Theme", themeSection(a.base)),
    section("Mode", [
      choiceGroup<Mode>("Light or dark", "mode", [["light", "Light"], ["dark", "Dark"], ["system", "Same as system"]], look.mode,
        (v) => commit((x) => { x.changes.mode = v; })),
    ]),
    section("Text", textSection()),
    section("Colors", colorSection()),
    section("Shape and spacing", [
      rangeField("Roundness", { min: LIMITS.radius.min, max: LIMITS.radius.max, value: look.radius, unit: "px", name: "radius" },
        (v) => updateAppearance((x) => { (x.changes.shape ??= {}).radius = v; }), endGesture),
      choiceGroup<Density>("Spacing", "density", [["compact", "Compact"], ["comfortable", "Comfortable"], ["roomy", "Roomy"]], look.density,
        (v) => commit((x) => { x.changes.density = v; })),
    ]),
    section("Layout", [
      choiceGroup<SidebarSide>("Sidebar", "sidebar", [["left", "Left"], ["right", "Right"]], look.layout.sidebar,
        (v) => commit((x) => { (x.changes.layout ??= {}).sidebar = v; })),
      field("Open tend to", h("select", { name: "start", "data-key": "start", onchange: (e: Event) =>
        commit((x) => { (x.changes.layout ??= {}).start = (e.target as HTMLSelectElement).value as StartPage; }) },
        ...START_PAGES.map(([id, label]) => h("option", { value: id, selected: id === look.layout.start }, label)))),
      choiceGroup<DetailsMode>("Task details open in", "details", [["popup", "A popup"], ["panel", "A side panel"]], detailsMode(),
        (v) => { changeLayout((d) => ({ ...d, details: v })); }),
      bottomBarField(),
      h("p", { class: "hint" }, "To move, hide or rename sidebar items, and arrange the Dashboard and Today, use the pencil (Ctrl+E)."),
      h("div", { class: "row" },
        h("button", { class: "ghost", "data-key": "edit-layout", onclick: () => setEditing(true) }, icon("pencil"), "Edit the layout"),
        h("button", { class: "ghost", "data-key": "reset-layout", onclick: () => resetLayout() }, "Reset the layout")),
      copyLayoutButton(),
    ]),
    section("Start over", [
      h("p", { class: "hint" }, "Resetting only changes how tend looks. Your tasks, profiles and other settings stay as they are."),
      h("div", { class: "row" },
        h("button", { class: "ghost", "data-key": "clear", hidden: Object.keys(a.changes).length === 0,
          onclick: () => { commit((x) => { x.changes = {}; }); redraw(); } }, "Clear my changes to this theme"),
        h("button", { class: "ghost danger", "data-key": "reset", onclick: async () => {
          if (await confirmDialog("Reset the appearance?", "tend goes back to its default look: the Minimal theme, with none of your changes. Undo brings them back.", "Reset")) { resetAppearance(); redraw(); }
        } }, "Reset to default")),
      h("p", { class: "hint" }, "If a theme, layout or addon is making tend hard to use, safe mode starts tend without any of them, so you can fix or remove it. Nothing is deleted."),
      h("div", { class: "row" },
        safeMode
          ? h("button", { class: "ghost", "data-key": "safe", onclick: () => restart(false) }, "Leave safe mode")
          : h("button", { class: "ghost", "data-key": "safe", onclick: () => restart(true) }, "Restart in safe mode")),
    ]),
  ];
}

/** Copy the other kind of device's layout (phone or computer) to this one. */
function copyLayoutButton(): HTMLElement | null {
  const other = otherDeviceLayout();
  if (!other) return null;
  const from = device === "phone" ? "computer" : "phone";
  return h("div", { class: "row" },
    h("button", { class: "ghost", "data-key": "copy-layout", onclick: async () => {
      if (!await confirmDialog(`Use the ${from} layout here?`,
        `This profile's Dashboard, Today, sidebar and other layout choices on this ${device === "phone" ? "phone" : "computer"} are replaced by the ones from the ${from}.`, "Use it")) return;
      await changeLayout(() => JSON.parse(JSON.stringify(other)));
      toast(`Using the ${from} layout.`);
      await refresh();
    } }, `Use the ${from} layout here`));
}

/** Which views the phone's bottom bar shows (this device's layout). */
function bottomBarField(): HTMLElement {
  const chosen = bottomBar(DEFAULT_BOTTOM);
  const box = h("fieldset", { class: "field bottom-bar-choice" },
    h("legend", {}, `Bottom bar on a phone (up to ${MAX_BOTTOM})`),
    ...viewChoices().map((v) => h("label", { class: "check" },
      h("input", { type: "checkbox", name: `bottom-${v.id}`, value: v.id, checked: chosen.includes(v.id),
        onchange: () => {
          const ticked = [...box.querySelectorAll<HTMLInputElement>("input:checked")].map((i) => i.value);
          for (const i of box.querySelectorAll<HTMLInputElement>("input")) i.disabled = !i.checked && ticked.length >= MAX_BOTTOM;
          changeLayout((d) => ({ ...d, bottom: ticked })).then(refresh);
        } }),
      h("span", {}, v.name))));
  for (const i of box.querySelectorAll<HTMLInputElement>("input")) i.disabled = !i.checked && chosen.length >= MAX_BOTTOM;
  return box;
}

function section(title: string, body: (Node | null)[]): HTMLElement {
  const id = uid("sec");
  return h("section", { class: "settings-section", "aria-labelledby": id }, h("h2", { id }, title), ...body);
}

/** A change that is one Undo step on its own. */
function commit(fn: Parameters<typeof updateAppearance>[0]) {
  updateAppearance(fn);
  endGesture();
}

// ---- theme ----

function themeSection(base: string): (Node | null)[] {
  const { themes, broken } = installedThemes();
  const addon = addonThemeNames();
  return [
    h("fieldset", { class: "theme-grid" }, h("legend", { class: "visually-hidden" }, "Theme"),
      ...themes.map((t) => themeCard(t, t.id === base))),
    broken.length
      ? h("div", { class: "notice" }, h("p", {}, "Some files in the themes folder couldn't be used:"),
          h("ul", {}, ...broken.map((b) => h("li", {}, h("strong", {}, b.file), ": ", b.error))))
      : null,
    addon.length
      ? h("p", { class: "hint" }, `Also on in this profile: ${addon.join(", ")} (from Addons). Addon styles go on top of the theme, so they can change what you set here.`)
      : null,
    h("div", { class: "row" },
      h("button", { class: "ghost", "data-key": "save-theme", onclick: saveAsTheme }, "Save as theme…"),
      h("button", { class: "ghost", "data-key": "import", onclick: importTheme }, "Import…"),
      h("button", { class: "ghost", "data-key": "export", onclick: exportTheme }, "Export…"),
      isPhone ? null : h("button", { class: "ghost", "data-key": "folder", onclick: () => attempt(() => api.themesOpenFolder()) }, "Open themes folder"),
    ),
  ];
}

function themeCard(t: ThemeEntry, chosen: boolean): HTMLElement {
  const look = resolve(t.doc);
  const p = look.palettes[shownMode(look, document.documentElement.dataset.mode === "dark")];
  const swatch = h("span", { class: "theme-swatch", "aria-hidden": "true",
    style: `background:${p.bg};border-color:${p.line};font-family:${look.font.family in FONTS ? FONTS[look.font.family as keyof typeof FONTS].stack : "inherit"}` },
    h("span", { class: "theme-swatch-side", style: `background:${p.panel}` }),
    h("span", { class: "theme-swatch-text", style: `color:${p.text}` }, "Aa"),
    h("span", { class: "theme-swatch-muted", style: `background:${p.muted}` }),
    h("span", { class: "theme-swatch-accent", style: `background:${look.accent ?? "var(--accent-fill)"}` }));
  return h("div", { class: `theme-card${chosen ? " chosen" : ""}` },
    h("label", { class: "theme-pick" },
      h("input", { type: "radio", name: "theme", value: t.id, checked: chosen, "data-key": `theme-${t.id}`,
        onchange: () => chooseTheme(t.id) }),
      swatch,
      h("span", { class: "theme-text" },
        h("span", { class: "theme-name" }, t.doc.name ?? t.id),
        h("small", {}, t.doc.description ?? (t.builtIn ? "" : "Your theme file")),
        t.notes.length ? h("small", { class: "danger-text" }, `${t.notes.length} part${t.notes.length === 1 ? "" : "s"} of this file couldn't be used`) : null)),
    t.builtIn ? null : h("button", { class: "icon", title: `Delete ${t.doc.name}`, "aria-label": `Delete theme ${t.doc.name}`,
      onclick: async () => {
        if (await confirmDialog(`Delete "${t.doc.name}"?`, "The theme file is removed from the themes folder. If you're using it, tend switches to Minimal and keeps your other changes.", "Delete")) {
          await attempt(() => removeThemeFile(t.id));
        }
      } }, icon("trash")));
}

async function saveAsTheme() {
  const name = h("input", { name: "name", required: true, maxlength: 60, value: currentLook().name === "Minimal" ? "" : `${currentLook().name} (mine)`, placeholder: "e.g. Evening" });
  const author = h("input", { name: "author", maxlength: 80 });
  const data = await dialog("Save as theme", [
    h("p", { class: "hint" }, "Saves the whole look as it is now into your themes folder. You can share the file or edit it by hand (see docs/THEMES.md)."),
    field("Name", name),
    field("Your name (optional)", author),
    h("label", { class: "check" }, h("input", { type: "checkbox", name: "layouts" }),
      h("span", {}, "Also save where things are (the Dashboard, Today, the sidebar and the bottom bar)")),
  ], "Save");
  if (!data) return;
  const themeName = String(data.get("name")).trim();
  const taken = installedThemes().themes.filter((t) => !t.builtIn).map((t) => t.id.replace(/^file:/, ""));
  const doc = toFile(currentLook(), { name: themeName, author: String(data.get("author") ?? "").trim() || undefined },
    data.get("layouts") === "on" ? layoutsForTheme() : undefined);
  const id = await attempt(() => addThemeFile(themeId(themeName, taken), doc));
  if (!id) return;
  // The new theme is now the base, with nothing changed on top of it.
  commit((x) => { x.base = id; x.changes = {}; });
  toast(`Saved "${themeName}".`);
}

function importTheme() {
  const input = h("input", { type: "file", accept: ".json,application/json" });
  input.addEventListener("change", async () => {
    const file = input.files?.[0];
    if (!file) return;
    if (file.size > 512 * 1024) return toast("That file is too big to be a theme.");
    let checked;
    try {
      checked = checkTheme(JSON.parse(await file.text()));
    } catch (e) {
      return toast(e instanceof SyntaxError ? "That file isn't valid JSON, so it can't be a theme." : String((e as Error).message));
    }
    const name = checked.theme.name ?? file.name.replace(/\.json$/i, "");
    const taken = installedThemes().themes.filter((t) => !t.builtIn).map((t) => t.id.replace(/^file:/, ""));
    const id = await attempt(() => addThemeFile(themeId(name, taken), { ...checked.theme, name }));
    if (!id) return;
    chooseTheme(id);
    if (checked.notes.length) {
      await dialog(`Imported "${name}"`, [
        h("p", {}, "Some parts of the file couldn't be used and were left out:"),
        h("ul", { class: "plain" }, ...checked.notes.map((n) => h("li", {}, n))),
      ], "OK", undefined, false);
    } else toast(`Imported "${name}".`);
  });
  input.click();
}

async function exportTheme() {
  const look = currentLook();
  const name = look.name;
  const file = `${themeId(name, [])}.json`;
  const text = JSON.stringify(toFile(look, { name }), null, 2);
  let path: string | null = null;
  if (!isPhone) {
    path = await save({ defaultPath: file, filters: [{ name: "tend theme", extensions: ["json"] }] });
    if (!path) return;
  }
  if (await attempt(() => api.themeExport(path, file, text))) toast("Theme exported.");
}

// ---- text ----

function textSection(): (Node | null)[] {
  const look = currentLook();
  const custom = !(look.font.family in FONTS);
  const customName = h("input", { name: "font-name", "data-key": "font-name", value: custom ? look.font.family : "",
    placeholder: "e.g. Inter", maxlength: 60 });
  customName.addEventListener("change", () => {
    const v = customName.value.trim();
    if (!v) return;
    const ok = checkTheme({ font: { family: v } }, false);
    if (ok.notes.length) return toast("A font name can only have letters, digits, spaces, dots and dashes.");
    commit((x) => { (x.changes.font ??= {}).family = v; });
  });
  const customBox = h("label", { class: "field", hidden: !custom }, h("span", {}, "Font name, as installed on this device"), customName);
  return [
    h("div", { class: "row" },
      field("Font", h("select", { name: "font", "data-key": "font", onchange: (e: Event) => {
        const v = (e.target as HTMLSelectElement).value;
        if (v === "__custom") { customBox.hidden = false; customName.focus(); return; }
        commit((x) => { (x.changes.font ??= {}).family = v; });
      } },
        ...Object.entries(FONTS).map(([k, f]) => h("option", { value: k, selected: k === look.font.family }, f.label)),
        h("option", { value: "__custom", selected: custom }, "A font on this device…"))),
    ),
    customBox,
    rangeField("Text size", { min: LIMITS.fontSize.min, max: LIMITS.fontSize.max, value: look.font.size, unit: "px", name: "font-size" },
      (v) => updateAppearance((x) => { (x.changes.font ??= {}).size = v; }), endGesture),
    h("p", { class: "type-sample" }, "The quick brown fox jumps over the lazy dog. 0123456789"),
  ];
}

// ---- colors ----

function colorSection(): (Node | null)[] {
  const look = currentLook();
  const a = currentAppearance();
  const mode = document.documentElement.dataset.mode === "dark" ? "dark" : "light";
  const custom = look.accent !== null;
  const accentInput = h("input", { type: "color", name: "accent", "data-key": "accent", "aria-label": "Accent color",
    value: look.accent ?? "#6b8afd", disabled: !custom });
  accentInput.addEventListener("input", () => updateAppearance((x) => { x.changes.accent = accentInput.value; }));
  accentInput.addEventListener("change", endGesture);
  const palette = look.palettes[mode];
  const own = a.changes.colors?.[mode] ?? {};
  return [
    choiceGroup("Accent", "accent-kind", [["profile", "Each profile's color"], ["custom", "One color everywhere"]],
      custom ? "custom" : "profile",
      (v) => commit((x) => { x.changes.accent = v === "custom" ? (look.accent ?? "#6b8afd") : null; })),
    custom ? field("Accent color", accentInput) : null,
    h("details", { class: "colors-more", open: Object.keys(own).length > 0 },
      h("summary", {}, `Theme colors for ${mode} mode`),
      h("p", { class: "hint" }, `These change ${mode} mode only. Switch the mode above to change the other one.`),
      h("div", { class: "color-grid" }, ...PALETTE_KEYS.map((k) => colorField(k, palette[k], mode, k in own)))),
    fixesNote(),
  ];
}

function colorField(k: keyof Palette, value: string, mode: "light" | "dark", changed: boolean): HTMLElement {
  const input = h("input", { type: "color", name: `color-${k}`, "data-key": `color-${k}`, value });
  input.addEventListener("input", () => updateAppearance((x) => {
    ((x.changes.colors ??= {})[mode] ??= {})[k] = input.value;
  }));
  input.addEventListener("change", endGesture);
  return h("div", { class: "color-field" },
    field(PALETTE_LABELS[k], input),
    changed ? h("button", { class: "ghost", "data-key": `color-reset-${k}`, "aria-label": `Use the theme's ${PALETTE_LABELS[k].toLowerCase()} color`,
      onclick: () => { commit((x) => { delete x.changes.colors?.[mode]?.[k]; }); redraw(); } }, "Theme's") : null);
}

/** Colors tend changed so they stay readable, said out loud as they change. */
function fixesNote(): HTMLElement {
  return h("div", { class: "appearance-fixes", role: "status" }, ...fixesBody());
}

function fixesBody(): Node[] {
  const fixes = currentLook().fixes;
  return fixes.length
    ? [h("div", { class: "notice" },
        h("p", {}, "Some colors were adjusted so text stays readable (WCAG AA, 4.5:1):"),
        h("ul", {}, ...fixes.map((f) => h("li", {}, f))))]
    : [];
}
