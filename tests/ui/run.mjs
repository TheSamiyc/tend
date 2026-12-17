// UI tests: the real frontend in Chromium against a mocked backend.
// Run with `npm run test:ui` (needs Playwright's Chromium).
import { spawn } from "node:child_process";
import { readFileSync } from "node:fs";
import { createRequire } from "node:module";
import { fileURLToPath } from "node:url";

const require = createRequire(import.meta.url);
const { chromium } = require("playwright");
const root = fileURLToPath(new URL("../..", import.meta.url));
const mock = readFileSync(new URL("./mock-backend.js", import.meta.url), "utf8");
const PORT = 1499;
const axeSource = readFileSync(require.resolve("axe-core/axe.min.js"), "utf8");

/** WCAG 2.1 A and AA problems axe finds on the page (or in `selector`). */
async function axeProblems(page, selector) {
  if (!(await page.evaluate(() => "axe" in window))) await page.addScriptTag({ content: axeSource });
  const result = await page.evaluate((sel) =>
    window.axe.run(sel ? document.querySelector(sel) : document, { runOnly: ["wcag2a", "wcag2aa", "wcag21a", "wcag21aa"] }), selector);
  return result.violations.map((v) => `${v.id}: ${v.nodes.slice(0, 3).map((n) => n.target.join(" ")).join(", ")}`);
}

const server = spawn("npx", ["vite", "--port", String(PORT), "--strictPort"], { cwd: root, stdio: "pipe", detached: true });
// Stop vite (and npx around it) however this script ends.
const stopServer = () => { try { process.kill(-server.pid); } catch {} };
process.on("exit", stopServer);
await new Promise((ok, fail) => {
  const t = setTimeout(() => fail(new Error("vite did not start")), 30000);
  server.stdout.on("data", (d) => { if (String(d).includes("Local")) { clearTimeout(t); ok(); } });
  server.on("exit", (c) => fail(new Error(`vite exited ${c}`)));
});

const browser = await chromium.launch();
// Tests act the moment the page changes, so they run with reduced motion: a
// redraw then lands at once instead of inside a view transition. The motion
// test below turns motion back on.
const plainNewPage = browser.newPage.bind(browser);
browser.newPage = (options = {}) => plainNewPage({ reducedMotion: "reduce", ...options });
const tests = [];
const test = (name, fn) => tests.push({ name, fn });
const calls = (page, cmd) => page.evaluate((c) => window.__calls.filter((x) => x.cmd === c), cmd);
function assert(cond, msg) { if (!cond) throw new Error(msg); }

/** tend opens to the Dashboard; most tests start from Today. */
async function startOnToday(page) {
  await page.getByRole("heading", { name: "Dashboard" }).waitFor();
  await page.locator(".sidebar nav .nav-item", { hasText: /^Today$/ }).evaluate((b) => b.click());
  await page.getByRole("heading", { name: "Today" }).waitFor();
}

async function open(addons = [], pageOptions = {}, homeSync = "synced", profileColor = "#6b8afd") {
  const page = await browser.newPage(pageOptions);
  await page.addInitScript(([m, c]) => { window.__homeSync = m; window.__profileColor = c; }, [homeSync, profileColor]);
  const errors = [];
  page.on("pageerror", (e) => errors.push(String(e)));
  await page.addInitScript((a) => { window.__addons = a; }, addons);
  await page.addInitScript(mock);
  await page.goto(`http://localhost:${PORT}/`);
  await startOnToday(page);
  return { page, errors };
}

test("Stop syncing closes profile settings instead of running a sync", async () => {
  const { page } = await open();
  await page.getByRole("button", { name: "Profile settings" }).click();
  await page.getByRole("button", { name: "Stop syncing…" }).click();
  await page.getByRole("heading", { name: 'Stop syncing "Home"?' }).waitFor();
  assert((await page.locator("dialog[open]").count()) === 1, "profile settings should have closed");
  assert((await calls(page, "sync_now")).length === 0, "Sync now must not run");
  await page.getByRole("button", { name: "Stop syncing", exact: true }).click();
  await page.waitForFunction(() => window.__calls.some((c) => c.cmd === "sync_disable"));
});

test("Sync details show devices, conflicts and failed syncs", async () => {
  const { page, errors } = await open();
  await page.getByRole("button", { name: "Profile settings" }).click();
  await page.getByRole("button", { name: "Details…" }).click();
  const d = page.locator("dialog[open]").last();
  await d.getByRole("heading", { name: "Sync details: Home" }).waitFor();
  const text = await d.innerText();
  for (const want of ["Windows Credential Manager", "Android phone", "Device bbbbbbbb", "older tend",
    "Pay rent", "due date was changed on two devices", 'Kept "2026-12-31", replaced (empty)',
    "2 changes from 2 other devices", "Failed: folder not found"]) {
    assert(text.includes(want), `missing "${want}" in:\n${text}`);
  }
  await d.getByRole("button", { name: "Done" }).click();
  // Back in profile settings, which stayed open underneath.
  await page.getByRole("heading", { name: "Profile settings" }).waitFor();
  assert(errors.length === 0, errors.join("\n"));
});

test("On a phone, sync uses the system folder picker", async () => {
  const phone = "Mozilla/5.0 (Linux; Android 15; Pixel 9) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/140.0 Mobile Safari/537.36";
  const { page, errors } = await open([], { userAgent: phone, viewport: { width: 412, height: 900 } }, "local");
  await page.getByRole("button", { name: "Menu" }).click();
  await page.getByRole("button", { name: "Profile settings" }).click();
  await page.getByRole("button", { name: "Turn on sync…" }).click();
  const d = page.locator("dialog[open]").last();
  await d.getByText("Syncthing or FolderSync").waitFor();
  await d.getByRole("button", { name: "Choose…" }).click();
  await page.waitForFunction(() => document.querySelector("dialog[open] input[name=folder]")?.value === "Sync");
  await d.locator("input[name=password]").fill("correct horse");
  await d.locator("input[name=password2]").fill("correct horse");
  await d.getByRole("button", { name: "Turn on sync" }).click();
  await page.waitForFunction(() => window.__calls.some((c) => c.cmd === "sync_enable"));
  const [call] = await calls(page, "sync_enable");
  assert(call.args.parent.startsWith("content://"), `parent was ${call.args.parent}`);
  assert(errors.length === 0, errors.join("\n"));
});

test("Deleting a profile asks first, then deletes", async () => {
  const { page } = await open();
  await page.getByRole("button", { name: "Profile settings" }).click();
  await page.getByRole("button", { name: "Delete profile" }).click();
  await page.getByRole("heading", { name: 'Delete "Home"?' }).waitFor();
  await page.getByRole("button", { name: "Delete profile" }).last().click();
  await page.waitForFunction(() => window.__calls.some((c) => c.cmd === "profile_delete"));
  assert((await page.locator("dialog[open]").count()) === 0, "all dialogs should be closed");
  assert((await calls(page, "sync_now")).length === 0, "Sync now must not run");
});

test("Deleting a task can be undone", async () => {
  const { page } = await open();
  await page.locator(".task-body", { hasText: "Water plants" }).click();
  await page.getByRole("button", { name: "Delete" }).click();
  await page.getByText('Deleted "Water plants".').waitFor();
  assert((await calls(page, "task_delete"))[0]?.args.id === "t1", "task_delete t1");
  await page.getByRole("button", { name: "Undo" }).click();
  await page.waitForFunction(() => window.__calls.some((c) => c.cmd === "task_restore" && c.args.id === "t1"));
});

test("Quick add understands tags, priority and dates", async () => {
  const { page } = await open();
  await page.getByLabel("Add a task").fill("Pay rent #home !2 ^2026-12-31");
  await page.getByLabel("Add a task").press("Enter");
  await page.waitForFunction(() => window.__calls.some((c) => c.cmd === "task_create"));
  const [{ args }] = await calls(page, "task_create");
  assert(args.input.title === "Pay rent", `title ${args.input.title}`);
  assert(JSON.stringify(args.input.tags) === '["home"]', `tags ${args.input.tags}`);
  assert(args.input.priority === 2 && args.input.due === "2026-12-31", "priority and due");
});

const manifest = (id, extra) => ({ id, name: id, version: "1", description: "", author: "", main: null, styles: null, permissions: [], ...extra });

test("An addon frame can't use WebRTC or start frames of its own", async () => {
  const code = `
    const out = { rtc: typeof RTCPeerConnection, wk: typeof webkitRTCPeerConnection };
    const nested = '<script>parent.parent.postMessage({ nested: true, rtc: typeof RTCPeerConnection }, "*")<\\/script>';
    const add = (parent, how) => {
      try { const f = document.createElement("iframe"); f.srcdoc = nested; parent.append(f); } catch (e) { out[how] = String(e); }
    };
    add(document.body, "plain");
    document.body.insertAdjacentHTML("beforeend", '<div><iframe srcdoc="' + nested.replace(/"/g, "&quot;") + '"></iframe></div>');
    add(document.body.attachShadow ? document.createElement("div").attachShadow({ mode: "open" }) : document.body, "detachedShadow");
    const host = document.createElement("div"); document.body.append(host);
    add(host.attachShadow({ mode: "closed" }), "closedShadow");
    try { document.write("<p>x</p>"); out.write = "allowed"; } catch (e) { out.write = "refused"; }
    try { document.body.setHTMLUnsafe('<div><template shadowrootmode="closed"><iframe srcdoc="x"></iframe></template></div>'); out.dsd = "allowed"; } catch (e) { out.dsd = "refused"; }
    setTimeout(() => { out.frames = document.querySelectorAll("iframe").length; tend.notify("probe", JSON.stringify(out)); }, 800);
  `;
  const { page } = await open([{ manifest: manifest("probe", { main: "main.js", permissions: ["notifications"] }), granted: ["notifications"], code }]);
  await page.waitForFunction(() => window.__calls.some((c) => c.cmd === "addon_notify"), null, { timeout: 10000 });
  await page.waitForTimeout(1500);
  const [{ args }] = await calls(page, "addon_notify");
  const out = JSON.parse(args.body);
  assert(out.rtc === "undefined" && out.wk === "undefined", `WebRTC still there: ${args.body}`);
  assert(out.frames === 0, `nested frames survived: ${args.body}`);
  assert(out.write === "refused" && out.dsd === "refused", `document.write / setHTMLUnsafe: ${args.body}`);
  const nested = await calls(page, "NESTED");
  assert(nested.length === 0, `a nested frame ran: ${JSON.stringify(nested)}`);
  assert(args.profile === "p1", "calls name the profile the addon was started for");
});

test("Addons stop before the profile changes", async () => {
  const code = `setInterval(() => tend.tasks.list().catch(() => {}), 50);`;
  const { page } = await open([{ manifest: manifest("poller", { main: "main.js", permissions: ["tasks:read"] }), granted: ["tasks:read"], code }]);
  await page.waitForFunction(() => window.__calls.some((c) => c.cmd === "addon_call"));
  assert((await page.locator("#addon-host iframe").count()) === 1, "addon should be running");
  await page.getByRole("combobox", { name: "Profile" }).selectOption("p2");
  await page.waitForFunction(() => window.__framesAtSwitch !== undefined);
  assert((await page.evaluate(() => window.__framesAtSwitch)) === 0, "addon was still running when the profile switched");
});

test("Theme addons are off while the addons dialog is open", async () => {
  const { page } = await open([{ manifest: manifest("dark", { styles: "theme.css" }), granted: [], css: ":root { --bg: #000; }" }]);
  await page.waitForFunction(() => document.querySelector("style[data-addon]"));
  await page.getByRole("button", { name: "Settings", exact: true }).click();
  await page.getByRole("button", { name: "Manage addons…" }).click();
  await page.getByRole("heading", { name: "Addons", level: 2 }).waitFor();
  assert((await page.locator("style[data-addon]").count()) === 0, "theme still applied in the addons dialog");
  await page.getByRole("button", { name: "Done" }).click();
  await page.waitForFunction(() => document.querySelector("style[data-addon]"));
});

test("A task can have a start date, a deadline and an estimate", async () => {
  const { page } = await open();
  await page.getByText("Water plants").click();
  await page.getByRole("heading", { name: "Edit task" }).waitFor();
  await page.getByLabel("Estimate").fill("an hour");
  await page.getByRole("button", { name: "Save" }).click();
  await page.getByText("Write the estimate like").waitFor();
  assert((await calls(page, "task_update")).length === 0, "an unreadable estimate must not be saved");
  await page.getByText("Water plants").click();
  await page.getByLabel("Starts").fill("2026-12-10");
  await page.getByLabel("Deadline").fill("2026-12-31");
  await page.getByLabel("Estimate").fill("1h 30m");
  await page.getByRole("button", { name: "Save" }).click();
  await page.waitForFunction(() => window.__calls.some((c) => c.cmd === "task_update"));
  const [c] = await calls(page, "task_update");
  const i = c.args.input;
  assert(i.start === "2026-12-10" && i.deadline === "2026-12-31" && i.estimate_minutes === 90, JSON.stringify(i));
  assert((await calls(page, "tasks_today")).length > 0, "Today should load from tasks_today");
});

test("Search finds tasks and events", async () => {
  const { page, errors } = await open();
  const box = page.getByRole("searchbox", { name: "Search tasks and events" });
  await box.fill("water");
  await box.press("Enter");
  await page.getByRole("heading", { name: "Search: water" }).waitFor();
  assert(await page.getByText("Water plants").isVisible(), "task not shown");
  await box.fill("dentist");
  await box.press("Enter");
  await page.getByRole("heading", { name: "Search: dentist" }).waitFor();
  await page.getByText("No tasks match.").waitFor();
  await page.getByRole("button", { name: /Dentist/ }).click();
  await page.getByRole("heading", { name: "Edit event" }).waitFor();
  assert(errors.length === 0, errors.join("; "));
});

test("Events can be exported as an .ics file", async () => {
  const { page, errors } = await open();
  await page.getByRole("button", { name: "Calendar" }).click();
  await page.getByRole("button", { name: "Import / export" }).click();
  await page.getByRole("heading", { name: "Calendar file (.ics)" }).waitFor();
  await page.getByLabel(/Export all events/).check();
  await page.getByRole("button", { name: "Continue" }).click();
  await page.getByText("Events exported.").waitFor();
  const [call] = await calls(page, "export_ics");
  assert(call.args.path === "C:/Users/me/Documents/tend-calendar.ics", `path: ${call.args.path}`);
  assert(errors.length === 0, errors.join("; "));
});

test("Tasks with a start time take their place in the day grid", async () => {
  const { page, errors } = await open();
  await page.getByRole("button", { name: "Calendar" }).click();
  await page.getByRole("button", { name: "Day", exact: true }).click();
  const block = page.locator(".day-col .cal-item.timed", { hasText: "Write report" });
  await block.waitFor();
  const box = await block.evaluate((el) => ({ top: el.offsetTop, height: el.offsetHeight }));
  assert(box.top === 14 * 48 && box.height === 72, `placed at ${box.top}px, ${box.height}px tall`);
  assert(await page.locator(".allday-cell .task-item", { hasText: "Water plants" }).isVisible(), "due task in the all-day row");
  await block.click();
  await page.getByRole("heading", { name: "Edit task" }).waitFor();
  assert(errors.length === 0, errors.join("; "));
});

/** Drag `from` (a locator) with the mouse until its top-left is at (x, y) of the page. */
async function drag(page, from, x, y) {
  const b = await from.boundingBox();
  await page.mouse.move(b.x + 10, b.y + 5);
  await page.mouse.down();
  await page.mouse.move(b.x + 20, b.y + 15, { steps: 3 });
  await page.mouse.move(x + 10, y + 5, { steps: 8 });
  await page.mouse.up();
}

/** The day and week grid scroll to 7 AM once drawn; positions are read after that. */
const gridSettled = (page, days) => page.waitForFunction((n) =>
  document.querySelectorAll(".grid-head .grid-day").length === n && document.querySelector(".grid-scroll")?.scrollTop > 0, days);

test("Events and tasks can be dragged to a new time or day", async () => {
  const { page, errors } = await open();
  await page.getByRole("button", { name: "Calendar" }).click();
  await page.getByRole("button", { name: "Day", exact: true }).click();
  await gridSettled(page, 1);
  // A task's start time, two hours later (snapped to 15 minutes).
  const block = page.locator(".day-col .cal-item.timed", { hasText: "Write report" });
  const b = await block.boundingBox();
  await drag(page, block, b.x, b.y + 2 * 48 + 4);
  await page.getByText('Moved "Write report".').waitFor();
  const [upd] = await calls(page, "task_update");
  assert(upd.args.id === "t2" && upd.args.input.start.endsWith("T16:00"), `task start: ${upd.args.input.start}`);
  assert(upd.args.input.estimate_minutes === 90, "the rest of the task is kept");
  await page.waitForTimeout(150);
  assert((await page.locator("dialog[open]").count()) === 0, "a drag must not open the task");

  // One occurrence of a repeating event, to another day at the same time.
  await page.evaluate(() => { window.__standupReminders = [5, 60]; });
  await page.getByRole("button", { name: "Week", exact: true }).click();
  await gridSettled(page, 7);
  const standup = page.locator(".day-col .cal-item.timed", { hasText: "Standup" });
  const own = await standup.evaluate((el) => el.closest(".day-col").dataset.day);
  const other = page.locator(`.day-col:not([data-day="${own}"])`).first();
  const otherDay = await other.getAttribute("data-day");
  const s = await standup.boundingBox();
  const o = await other.boundingBox();
  await drag(page, standup, o.x + 4, s.y);
  await page.getByRole("heading", { name: "Move which events?" }).waitFor();
  await page.getByRole("button", { name: "Move" }).click();
  await page.waitForFunction(() => window.__calls.some((c) => c.cmd === "event_edit_occurrence"));
  const [edit] = await calls(page, "event_edit_occurrence");
  assert(edit.args.input.start === `${otherDay}T09:00` && edit.args.input.end === `${otherDay}T09:30`,
    `occurrence moved to ${edit.args.input.start}–${edit.args.input.end}`);
  assert(edit.args.input.rrule === null, "a moved occurrence doesn't repeat");
  assert(JSON.stringify(edit.args.input.reminders) === "[5,60]", "its reminders move with it");

  // A task due on a day, to another day in the month view.
  await page.getByRole("button", { name: "Month" }).click();
  const chip = page.locator(".month .task-item", { hasText: "Water plants" });
  const from = await chip.evaluate((el) => el.closest(".cell").dataset.day);
  const cells = page.locator(".month .cell[data-day]");
  const to = await cells.evaluateAll((els, f) => els.map((e) => e.dataset.day).find((d) => d !== f), from);
  const c = await page.locator(`.month .cell[data-day="${to}"]`).boundingBox();
  await drag(page, chip, c.x + 4, c.y + c.height - 20);
  await page.waitForFunction(() => window.__calls.filter((c) => c.cmd === "task_update").length === 2);
  const due = (await calls(page, "task_update"))[1].args.input.due;
  assert(due === to, `due moved to ${due}, wanted ${to}`);
  await page.waitForTimeout(150);
  assert((await page.locator("dialog[open]").count()) === 0, "a drag must not open anything");
  assert(errors.length === 0, errors.join("; "));
});

test("The agenda lists the next two weeks day by day", async () => {
  const { page, errors } = await open();
  await page.getByRole("button", { name: "Calendar" }).click();
  await page.getByRole("button", { name: "Agenda" }).click();
  const today = page.locator(".agenda-day.today");
  await today.waitFor();
  const rows = await today.locator(".agenda-item").evaluateAll((els) => els.map((e) => e.innerText.replace(/\s+/g, " ").trim()));
  assert(rows.length === 3, `rows: ${rows.join(" | ")}`);
  assert(rows[0].startsWith("Due") && rows[0].includes("Water plants"), `first: ${rows[0]}`);
  assert(/^9:00\s?AM – 9:30\s?AM Standup/.test(rows[1]), `second: ${rows[1]}`);
  assert(/^2:00\s?PM .*Write report/.test(rows[2]), `third: ${rows[2]}`);
  await page.getByRole("button", { name: "Next" }).click();
  await page.getByText("Nothing planned in these two weeks.").waitFor();
  assert(errors.length === 0, errors.join("; "));
});

test("Filters can be saved, edited and deleted, and lists sorted", async () => {
  const { page, errors } = await open();
  // Sort All tasks by title: kept on this device.
  await page.getByRole("button", { name: "All tasks" }).click();
  await page.getByRole("heading", { name: "All tasks" }).waitFor();
  await page.getByLabel("Sort by").selectOption("title");
  await page.waitForFunction(() => document.querySelector(".task-list")?.textContent.indexOf("Answer email") === 0 ||
    [...document.querySelectorAll(".task-list > li")][0]?.textContent.includes("Answer email"));
  assert(await page.evaluate(() => localStorage.getItem("tend.sort.all")) === "title", "sort kept");

  await page.getByRole("button", { name: "New filter" }).click();
  await page.getByRole("heading", { name: "New filter" }).waitFor();
  const dlg = page.locator("dialog[open]");
  await dlg.getByLabel("Name").fill("Important");
  await dlg.locator("select[name=min_priority]").selectOption({ label: "High only" });
  await dlg.getByLabel("Tags (any of them)").fill("#Home, work");
  await page.getByRole("button", { name: "Create" }).click();
  await page.getByRole("heading", { name: "Important" }).waitFor();
  const [create] = await calls(page, "filter_create");
  assert(create.args.filter.min_priority === 3, "priority");
  assert(JSON.stringify(create.args.filter.tags) === '["home","work"]', `tags: ${create.args.filter.tags}`);
  assert(await page.getByText("Answer email").isVisible(), "matching task shown");
  assert(!(await page.getByText("Water plants").isVisible()), "other task hidden");
  assert(!(await page.getByLabel("Add a task").isVisible()), "no quick-add in a filter");

  await page.getByRole("button", { name: "Edit", exact: true }).click();
  await page.getByLabel("Name").fill("Urgent");
  await page.getByRole("button", { name: "Save" }).click();
  await page.getByRole("heading", { name: "Urgent" }).waitFor();
  assert(await page.getByRole("button", { name: "Urgent" }).isVisible(), "sidebar renamed");

  await page.getByRole("button", { name: "Delete" }).click();
  await page.getByText('Deleted the filter "Urgent". Its tasks are kept.').waitFor();
  await page.getByRole("heading", { name: "Today" }).waitFor();
  assert(errors.length === 0, errors.join("; "));
});

test("Several tasks can be chosen and changed at once", async () => {
  const { page, errors } = await open();
  await page.getByRole("button", { name: "All tasks" }).click();
  await page.getByRole("button", { name: "Choose…" }).click();
  await page.getByText("0 tasks chosen").waitFor();
  assert(!(await page.getByLabel("Add a task").isVisible()), "no quick-add while choosing");
  await page.locator(".task-body", { hasText: "Water plants" }).click();
  await page.getByLabel("Select Answer email").check();
  await page.getByText("2 tasks chosen").waitFor();
  await page.getByRole("button", { name: "Change…" }).click();
  await page.getByRole("heading", { name: "Change 2 tasks" }).waitFor();
  const dlg = page.locator("dialog[open]");
  await dlg.locator("select[name=priority]").selectOption({ label: "High" });
  await dlg.locator("select[name=due_mode]").selectOption("clear");
  await dlg.getByLabel("Add tags").fill("#Home");
  await page.getByRole("button", { name: "Apply" }).click();
  await page.waitForFunction(() => window.__calls.some((c) => c.cmd === "tasks_bulk_update"));
  const [upd] = await calls(page, "tasks_bulk_update");
  assert(upd.args.ids.length === 2, "two tasks");
  assert(JSON.stringify(upd.args.change) === '{"due":null,"priority":3,"add_tags":["Home"]}', JSON.stringify(upd.args.change));
  // Choosing ends after a change; delete one with undo.
  await page.getByRole("button", { name: "Choose…" }).click();
  await page.getByRole("button", { name: "Choose all" }).click();
  await page.getByText("2 tasks chosen").waitFor();
  await page.getByRole("button", { name: "Delete" }).click();
  await page.getByText("Deleted 2 tasks.").waitFor();
  await page.getByRole("button", { name: "Undo" }).click();
  await page.waitForFunction(() => window.__calls.some((c) => c.cmd === "tasks_bulk_restore"));
  assert(errors.length === 0, errors.join("; "));
});

test("A task can be saved as a template and added again", async () => {
  const { page, errors } = await open();
  await page.getByRole("button", { name: "Templates" }).click();
  await page.getByText("No templates yet.", { exact: false }).waitFor();
  await page.getByRole("button", { name: "Close" }).click();
  await page.locator(".task-body", { hasText: "Water plants" }).click();
  await page.getByRole("button", { name: "Make template" }).click();
  await page.getByRole("heading", { name: "Make a template" }).waitFor();
  await page.getByLabel("Template name").fill("Plants");
  await page.getByRole("button", { name: "Save template" }).click();
  await page.getByText('Saved the template "Plants".').waitFor();
  const [made] = await calls(page, "template_from_task");
  assert(made.args.taskId === "t1" && made.args.name === "Plants", JSON.stringify(made.args));
  assert(!(await calls(page, "task_update")).length, "saving a template doesn't change the task");

  await page.getByRole("button", { name: "Templates" }).click();
  await page.getByText("Water plants + 1 subtask", { exact: false }).waitFor();
  await page.getByRole("button", { name: "Add", exact: true }).click();
  await page.getByText('Added "Water plants".').waitFor();
  const [use] = await calls(page, "template_use");
  assert(use.args.id === "tpl1" && use.args.listId === null, JSON.stringify(use.args));

  await page.getByRole("button", { name: "Templates" }).click();
  await page.getByRole("button", { name: "Delete the template Plants" }).click();
  await page.getByText('Deleted the template "Plants".').waitFor();
  assert(await page.locator(".template-row").count() === 0, "row removed");
  assert(errors.length === 0, errors.join("; "));
});

async function openStandup(page) {
  await page.getByRole("button", { name: "Calendar" }).click();
  await page.getByRole("button", { name: "Day", exact: true }).click();
  await page.locator(".cal-item", { hasText: "Standup" }).first().click();
  await page.getByRole("heading", { name: "Edit event" }).waitFor();
}

test("Changing one occurrence of a repeating event leaves the rest", async () => {
  const { page } = await open();
  await openStandup(page);
  await page.getByLabel("Start time").fill("10:00");
  await page.getByLabel("End time").fill("10:30");
  await page.getByRole("button", { name: "Save" }).click();
  await page.getByRole("heading", { name: "Change which events?" }).waitFor();
  await page.getByRole("button", { name: "Save" }).click();
  const [c] = await calls(page, "event_edit_occurrence");
  assert(c, "event_edit_occurrence was not called");
  const today = await page.evaluate(() => { const d = new Date(); const p = (n) => String(n).padStart(2, "0"); return `${d.getFullYear()}-${p(d.getMonth() + 1)}-${p(d.getDate())}`; });
  assert(c.args.seriesId === "e1" && c.args.start === `${today}T09:00`, JSON.stringify(c.args));
  assert(c.args.input.start === `${today}T10:00` && c.args.input.rrule === null, JSON.stringify(c.args.input));
  assert((await calls(page, "event_update")).length === 0, "the series must not change");
});

test("Changing every event in a series moves its start, not its first day", async () => {
  const { page } = await open();
  await openStandup(page);
  await page.getByLabel("Start time").fill("10:00");
  await page.getByLabel("End time").fill("11:00");
  await page.getByRole("button", { name: "Save" }).click();
  await page.getByLabel("Every event in the series").check();
  await page.getByRole("button", { name: "Save" }).click();
  await page.waitForFunction(() => window.__calls.some((c) => c.cmd === "event_update"));
  const [c] = await calls(page, "event_update");
  const weekAgo = await page.evaluate(() => { const d = new Date(Date.now() - 7 * 86400000); const p = (n) => String(n).padStart(2, "0"); return `${d.getFullYear()}-${p(d.getMonth() + 1)}-${p(d.getDate())}`; });
  assert(c.args.input.start === `${weekAgo}T10:00` && c.args.input.end === `${weekAgo}T11:00`, JSON.stringify(c.args.input));
  assert(c.args.input.rrule === "FREQ=WEEKLY", "still repeats");
});

test("Deleting one occurrence can be undone", async () => {
  const { page } = await open();
  await openStandup(page);
  await page.getByRole("button", { name: "Delete" }).click();
  await page.getByRole("heading", { name: 'Delete "Standup"?' }).waitFor();
  await page.getByRole("button", { name: "Delete" }).click();
  await page.waitForFunction(() => window.__calls.some((c) => c.cmd === "event_cancel_occurrence"));
  assert((await calls(page, "event_delete")).length === 0, "the series must not be deleted");
  await page.getByRole("button", { name: "Undo" }).click();
  await page.waitForFunction(() => window.__calls.some((c) => c.cmd === "event_undo_cancel_occurrence"));
  const [u] = await calls(page, "event_undo_cancel_occurrence");
  assert(u.args.cancelled.created === true, JSON.stringify(u.args));
});

test("An event can keep its own time zone", async () => {
  const { page } = await open();
  await page.getByRole("button", { name: "Calendar" }).click();
  await page.getByRole("button", { name: "New event" }).click();
  await page.getByLabel("Title").fill("Call with NYC");
  await page.getByLabel("Time zone").fill("Mars/Base");
  await page.getByRole("button", { name: "Add" }).click();
  await page.getByText("isn't a time zone tend knows").waitFor();
  assert((await calls(page, "event_create")).length === 0, "a bad zone must not be saved");
  await page.getByRole("button", { name: "New event" }).click();
  await page.getByLabel("Title").fill("Call with NYC");
  await page.getByLabel("Time zone").fill("America/New_York");
  await page.getByRole("button", { name: "Add" }).click();
  await page.waitForFunction(() => window.__calls.some((c) => c.cmd === "event_create"));
  const [c] = await calls(page, "event_create");
  assert(c.args.input.tz === "America/New_York", JSON.stringify(c.args.input));
  // All-day events have no zone, and the field hides.
  await page.getByRole("button", { name: "New event" }).click();
  await page.getByLabel("All day").check();
  assert(!(await page.getByLabel("Time zone").isVisible()), "time zone field should hide for all-day events");
});

test("A task can have its own reminders", async () => {
  const { page, errors } = await open();
  await page.getByText("Water plants").click();
  await page.getByRole("heading", { name: "Edit task" }).waitFor();
  const mode = page.getByRole("combobox", { name: "Reminders" });
  assert((await mode.inputValue()) === "default", "the profile's default to start with");
  assert((await mode.locator("option:checked").textContent()) === "Default (on the day at 9:00 AM)", await mode.locator("option:checked").textContent());
  await mode.selectOption("custom");
  await page.getByText("On the day", { exact: true }).waitFor();
  await page.getByRole("combobox", { name: "Add a reminder" }).selectOption({ label: "1 day before" });
  await page.getByRole("combobox", { name: "Add a reminder" }).selectOption({ label: "1 week before" });
  await page.getByRole("button", { name: "Remove reminder: On the day" }).click();
  // With a time, the labels are about the time.
  await page.getByLabel("Time (optional)").fill("14:30");
  await page.getByRole("combobox", { name: "Add a reminder" }).selectOption({ label: "At the time" });
  await page.getByRole("button", { name: "Remove reminder: At the time" }).waitFor();
  await page.getByRole("button", { name: "Save" }).click();
  await page.waitForFunction(() => window.__calls.some((c) => c.cmd === "task_update"));
  let [c] = await calls(page, "task_update");
  assert(JSON.stringify(c.args.input.reminders) === "[0,1440,10080]", JSON.stringify(c.args.input.reminders));

  await page.getByText("Water plants").click();
  await page.getByRole("combobox", { name: "Reminders" }).selectOption("none");
  await page.getByRole("button", { name: "Save" }).click();
  await page.waitForFunction(() => window.__calls.filter((c) => c.cmd === "task_update").length === 2);
  c = (await calls(page, "task_update"))[1];
  assert(JSON.stringify(c.args.input.reminders) === "[]", "None is an empty list, not the default");
  // Quick add leaves reminders to the profile.
  await page.getByLabel("Add a task").fill("Call mum");
  await page.getByLabel("Add a task").press("Enter");
  await page.waitForFunction(() => window.__calls.some((c) => c.cmd === "task_create"));
  assert((await calls(page, "task_create"))[0].args.input.reminders === null, "quick add: default");
  assert(errors.length === 0, errors.join("; "));
});

test("Events keep their reminders when edited or moved", async () => {
  const { page } = await open();
  await openStandup(page);
  const mode = page.getByRole("combobox", { name: "Reminders" });
  assert((await mode.locator("option:checked").textContent()) === "Default (10 min before)", "event default");
  await mode.selectOption("custom");
  await page.getByText("10 min before", { exact: true }).waitFor();
  await page.getByRole("combobox", { name: "Add a reminder" }).selectOption({ label: "1 hour before" });
  await page.getByRole("button", { name: "Save" }).click();
  await page.getByRole("button", { name: "Save" }).last().click(); // only this event
  await page.waitForFunction(() => window.__calls.some((c) => c.cmd === "event_edit_occurrence"));
  const [c] = await calls(page, "event_edit_occurrence");
  assert(JSON.stringify(c.args.input.reminders) === "[10,60]", JSON.stringify(c.args.input));
});

test("Recent reminders can be snoozed, finished and put away", async () => {
  const { page, errors } = await open([], { reducedMotion: "reduce" });
  const nav = page.getByRole("button", { name: /^Reminders/ });
  assert((await nav.textContent()).includes("2"), "the sidebar counts them");
  await nav.click();
  const d = page.locator("dialog[open]");
  await d.getByRole("heading", { name: "Reminders" }).waitFor();
  const problems = await axeProblems(page, "dialog[open]");
  assert(problems.length === 0, problems.join(" | "));
  assert((await d.locator(".reminder-row").count()) === 2, "both listed");
  assert((await d.getByRole("button", { name: "Done" }).count()) === 1, "only tasks can be finished");
  await d.getByRole("combobox", { name: 'Snooze "Standup"' }).selectOption("1h");
  await page.getByText('"Standup" will remind you again').waitFor();
  const [s] = await calls(page, "reminder_snooze");
  assert(s.args.choice === "1h" && s.args.reminder.item_id === "e1", JSON.stringify(s.args));
  await d.getByRole("button", { name: "Done" }).click();
  await page.getByText('Finished "Water plants".').waitFor();
  assert((await calls(page, "task_complete"))[0].args.id === "t1", "the task is completed");
  assert((await calls(page, "reminder_dismiss"))[0].args.key.startsWith("task:t1:"), "and put away");
  await d.getByText("Nothing to deal with.").waitFor();
  await d.getByRole("button", { name: "Close" }).click();
  await page.waitForFunction(() => !document.querySelector(".nav-item .count"));
  assert(errors.length === 0, errors.join("; "));
});

test("A profile can have its own reminder times", async () => {
  const { page } = await open();
  await page.getByRole("button", { name: "Profile settings" }).click();
  const own = page.getByLabel("Use its own reminder times instead of the app's");
  assert(!(await page.getByLabel("Remind before events (minutes)").isVisible()), "hidden until chosen");
  await own.check();
  await page.getByLabel("Remind before events (minutes)").fill("30");
  await page.getByLabel("Remind about all-day items at").fill("07:15");
  await page.getByRole("button", { name: "Save" }).click();
  await page.waitForFunction(() => window.__calls.some((c) => c.cmd === "profile_update"));
  const [c] = await calls(page, "profile_update");
  const r = c.args.profile.reminders;
  assert(r && r.event_lead_minutes === 30 && r.day_start === "07:15", JSON.stringify(r));
});

test("Checking for updates says plainly when nothing is published", async () => {
  const page = await browser.newPage();
  await page.addInitScript(() => { window.__updateError = "No release has been published yet, so there's nothing to update to."; });
  await page.addInitScript(mock);
  await page.goto(`http://localhost:${PORT}/`);
  await page.getByRole("button", { name: "Settings", exact: true }).click();
  await page.getByRole("button", { name: "Check for updates" }).click();
  await page.getByText("No release has been published yet, so there's nothing to update to.").waitFor();
  assert(!(await page.getByText("Couldn't check for updates").count()), "no error prefix");
  await page.evaluate(() => { window.__updateError = "http status: 500"; });
  await page.getByRole("button", { name: "Check for updates" }).click();
  await page.getByText("Couldn't check for updates: http status: 500").waitFor();
});

test("An update shows what's new as formatted text", async () => {
  const page = await browser.newPage();
  await page.addInitScript(() => {
    window.__update = { version: "0.3.0", current: "0.2.0", notes: "- **Goals** with milestones\n- Notes, see [the changes](https://example.com/changes)" };
  });
  await page.addInitScript(mock);
  await page.goto(`http://localhost:${PORT}/`);
  await page.getByRole("button", { name: "Settings", exact: true }).click();
  await page.getByRole("button", { name: "Check for updates" }).click();
  await page.getByRole("heading", { name: "tend 0.3.0 is available" }).waitFor();
  const notes = page.getByRole("region", { name: "What's new" });
  assert((await notes.locator("li").count()) === 2, "one list item per change");
  assert((await notes.locator("strong").innerText()) === "Goals", "bold is bold");
  assert(!(await notes.innerText()).includes("**"), "no Markdown marks left over");
  await notes.getByRole("link", { name: "the changes" }).click();
  await page.waitForFunction(() => window.__calls.some((c) => c.cmd === "open_link"));
  const [c] = await calls(page, "open_link");
  assert(c.args.url === "https://example.com/changes", JSON.stringify(c.args));
  assert(!(await axeProblems(page)).length, JSON.stringify(await axeProblems(page)));
});

const openHabits = async (opts) => {
  const r = await open([], opts);
  await r.page.getByRole("button", { name: "Habits" }).click();
  await r.page.getByRole("heading", { name: "Habits" }).waitFor();
  return r;
};

test("Habits show today's progress, streaks and the last week", async () => {
  const { page, errors } = await openHabits();
  const water = page.locator(".habit", { hasText: "Drink water" });
  const text = await water.innerText();
  for (const want of ["Every day", "3 of 8 glasses", "60% in 30 days"]) assert(text.includes(want), `missing "${want}" in ${text}`);
  assert((await water.locator(".habit-day").count()) === 7, "seven days");
  assert((await water.locator(".habit-day.done").count()) === 2, "yesterday and the day before are done");
  assert((await water.locator(".habit-day.today.partial").count()) === 1, "today is part done");
  // The archived habit stays out of the list.
  assert(!(await page.getByText("Old habit").isVisible()), "archived habits are hidden");
  await page.getByRole("button", { name: "More Drink water" }).click();
  await page.waitForFunction(() => window.__calls.some((c) => c.cmd === "habit_log"));
  let [c] = await calls(page, "habit_log");
  assert(c.args.id === "h1" && c.args.value === 4, JSON.stringify(c.args));
  await water.getByText("4 of 8 glasses").waitFor();
  await page.getByRole("button", { name: "Less Drink water" }).click();
  await water.getByText("3 of 8 glasses").waitFor();
  assert(errors.length === 0, errors.join("; "));
});

test("A check habit is ticked from its row or from a past day", async () => {
  const { page, errors } = await openHabits();
  const stretch = page.locator(".habit", { hasText: "Stretch" });
  // Pick a day the mock schedules (a weekday) among the last six.
  const cell = stretch.locator(".habit-day.missed").first();
  const label = await cell.getAttribute("aria-label");
  await cell.click();
  await page.waitForFunction(() => window.__calls.some((c) => c.cmd === "habit_log"));
  const [c] = await calls(page, "habit_log");
  assert(c.args.id === "h2" && c.args.value === 1, JSON.stringify(c.args));
  await page.getByRole("button", { name: label.replace("missed", "done") }).waitFor();
  // Clicking it again takes it back.
  await page.getByRole("button", { name: label.replace("missed", "done") }).click();
  await page.getByRole("button", { name: label }).waitFor();
  assert((await calls(page, "habit_log"))[1].args.value === null, "cleared");
  await page.getByLabel("Done today: Stretch").check();
  await page.waitForFunction(() => window.__calls.filter((c) => c.cmd === "habit_log").length === 3);
  const ticked = (await calls(page, "habit_log"))[2].args;
  assert(ticked.id === "h2" && ticked.value === 1 && /^\d{4}-\d\d-\d\d$/.test(ticked.date), JSON.stringify(ticked));
  assert(errors.length === 0, errors.join("; "));
});

test("A habit count for a past day is typed in", async () => {
  const { page } = await openHabits();
  const water = page.locator(".habit", { hasText: "Drink water" });
  await water.locator(".habit-day.done").first().click();
  const d = page.locator("dialog[open]");
  await d.getByLabel("How many glasses").fill("6");
  await d.getByRole("button", { name: "Save" }).click();
  await page.waitForFunction(() => window.__calls.some((c) => c.cmd === "habit_log"));
  const [c] = await calls(page, "habit_log");
  assert(c.args.value === 6, JSON.stringify(c.args));
});

test("A new habit can be added with a goal and some days of the week", async () => {
  const { page, errors } = await openHabits();
  await page.getByRole("button", { name: "New habit" }).click();
  const d = page.locator("dialog[open]");
  await d.getByLabel("Name").fill("Read");
  await d.getByLabel("Kind").selectOption("duration");
  assert(!(await d.getByLabel("Unit").isVisible()), "no unit for time");
  await d.getByLabel("Goal for the day").fill("30m");
  await d.getByLabel("Schedule").selectOption("days");
  for (const day of ["Tue", "Thu", "Fri"]) await d.getByLabel(day).uncheck();
  await d.getByLabel("Remind me at (optional)").fill("20:30");
  await d.getByRole("button", { name: "Add" }).click();
  await page.waitForFunction(() => window.__calls.some((c) => c.cmd === "habit_create"));
  const [c] = await calls(page, "habit_create");
  const i = c.args.input;
  assert(i.name === "Read" && i.kind === "duration" && i.target === 30 && i.rrule === "FREQ=WEEKLY;BYDAY=MO,WE" && i.remind_at === "20:30", JSON.stringify(i));
  await page.locator(".habit", { hasText: "Read" }).waitFor();
  // A schedule with no days is refused before it's sent.
  await page.getByRole("button", { name: "New habit" }).click();
  await d.getByLabel("Name").fill("Nothing");
  await d.getByLabel("Schedule").selectOption("days");
  for (const day of ["Mon", "Tue", "Wed", "Thu", "Fri"]) await d.getByLabel(day).uncheck();
  await d.getByRole("button", { name: "Add" }).click();
  await page.getByText("Choose at least one day").waitFor();
  assert((await calls(page, "habit_create")).length === 1, "not sent");
  assert(errors.length === 0, errors.join("; "));
});

test("A habit can be changed, archived and deleted with undo", async () => {
  const { page, errors } = await openHabits();
  await page.locator(".habit-body", { hasText: "Stretch" }).click();
  const d = page.locator("dialog[open]");
  await d.getByText("A new schedule counts from today").waitFor();
  assert(await d.getByLabel("Wed").isChecked(), "weekdays are ticked");
  await d.getByLabel("Schedule").selectOption("every");
  await d.getByLabel("Every how many days").fill("3");
  await d.getByLabel("Archived (hidden, history kept)").check();
  await d.getByRole("button", { name: "Save" }).click();
  await page.waitForFunction(() => window.__calls.some((c) => c.cmd === "habit_update"));
  const [c] = await calls(page, "habit_update");
  assert(c.args.id === "h2" && c.args.input.rrule === "FREQ=DAILY;INTERVAL=3" && c.args.input.archived, JSON.stringify(c.args));
  await page.locator(".habit", { hasText: "Stretch" }).waitFor({ state: "detached" });
  await page.getByRole("button", { name: "Archived…" }).click();
  await d.getByText("Every 3 days").waitFor();
  await d.getByText("Old habit").waitFor();
  await d.getByRole("button", { name: "Close" }).click();
  await page.locator(".habit-body", { hasText: "Drink water" }).click();
  await d.getByRole("button", { name: "Delete" }).click();
  await page.getByText('Deleted "Drink water".').waitFor();
  assert((await calls(page, "habit_delete"))[0].args.id === "h1", "deleted");
  await page.getByRole("button", { name: "Undo" }).click();
  await page.waitForFunction(() => window.__calls.some((c) => c.cmd === "habit_restore"));
  assert(errors.length === 0, errors.join("; "));
});

test("With no habits the view says how to start", async () => {
  const page = await browser.newPage();
  await page.addInitScript(() => { window.__noHabits = true; });
  await page.addInitScript(mock);
  await page.goto(`http://localhost:${PORT}/`);
  await page.locator(".sidebar").getByRole("button", { name: "Habits" }).click();
  await page.getByText("No habits yet").waitFor();
});

async function openWith(init, pageOptions = {}) {
  const page = await browser.newPage(pageOptions);
  const errors = [];
  page.on("pageerror", (e) => errors.push(String(e)));
  await page.addInitScript(init);
  await page.addInitScript(mock);
  await page.goto(`http://localhost:${PORT}/`);
  await startOnToday(page);
  return { page, errors };
}

test("A timer starts from a task and shows above every view", async () => {
  const { page, errors } = await open();
  await page.getByRole("button", { name: "Start timer on Water plants" }).click();
  const bar = page.getByRole("region", { name: "Running timer" });
  await bar.getByText("Water plants").waitFor();
  const [c] = await calls(page, "timer_start");
  assert(c.args.input.task_id === "t1" && c.args.input.kind === "track" && c.args.input.planned === null, JSON.stringify(c.args));
  // Its clock counts up.
  const first = await bar.locator(".timer-time").innerText();
  await page.waitForFunction((f) => document.querySelector(".timer-time")?.textContent !== f, first, { timeout: 3000 });
  await page.getByRole("button", { name: "Calendar" }).click();
  await bar.getByText("Water plants").waitFor();
  await page.locator(".sidebar").getByRole("button", { name: "Today" }).click();
  await page.getByRole("button", { name: "Stop timer on Water plants" }).click();
  await page.getByText(/Stopped: Water plants/).waitFor();
  await bar.waitFor({ state: "detached" });
  assert((await calls(page, "timer_stop")).length === 1, "stopped");
  assert(errors.length === 0, errors.join("; "));
});

test("A focus session counts down and offers a break when it ends", async () => {
  // Started 57 seconds ago, one minute long: it ends in about 3 seconds.
  const { page, errors } = await openWith(() => { window.__running = { kind: "focus", planned: 1, minutes: 0.95 }; });
  const bar = page.getByRole("region", { name: "Running timer" });
  await bar.getByText("Focus").waitFor();
  assert(/^0:0\d$/.test(await bar.locator(".timer-time").innerText()), "counts down from under a minute");
  await page.getByText("Focus session done. Time for a break.").waitFor({ timeout: 8000 });
  await bar.waitFor({ state: "detached" });
  await page.getByRole("button", { name: "Start break" }).click();
  await page.waitForFunction(() => window.__calls.some((c) => c.cmd === "timer_start"));
  const [c] = await calls(page, "timer_start");
  // Two full sessions today (one from earlier) of four: a short break.
  assert(c.args.input.kind === "break" && c.args.input.planned === 5, JSON.stringify(c.args));
  await bar.getByRole("button", { name: "Skip break" }).waitFor();
  assert(errors.length === 0, errors.join("; "));
});

test("The Time view shows the week, and entries can be added, changed and deleted", async () => {
  const { page, errors } = await open();
  await page.getByRole("button", { name: "Time", exact: true }).click();
  await page.getByRole("heading", { name: "Time", exact: true }).waitFor();
  const log = page.getByRole("region", { name: "Time this week" });
  const water = log.locator(".time-entry", { hasText: "Water plants" });
  assert((await water.locator(".time-entry-len").innerText()) === "45m", await water.innerText());
  await log.locator(".time-entry", { hasText: "Planning" }).getByText(/Focus/).waitFor();
  // Breaks aside, today has 45m + 25m.
  await page.getByText(/Today: 1h 10m tracked · 1 focus session$/).waitFor();
  await log.getByRole("heading", { name: /1h 10m$/ }).first().waitFor();

  await page.getByRole("button", { name: "Add time…" }).click();
  const d = page.locator("dialog[open]");
  await d.getByLabel("Task").selectOption({ label: "Answer email" });
  await d.getByLabel("Note").fill("inbox zero");
  await d.getByLabel("Start").fill(`${new Date().toISOString().slice(0, 10)}T00:00`);
  await d.getByRole("button", { name: "Add" }).click();
  await page.waitForFunction(() => window.__calls.some((c) => c.cmd === "time_entry_add"));
  const [add] = await calls(page, "time_entry_add");
  assert(add.args.input.task_id === "t3" && add.args.input.note === "inbox zero" && /T00:00$/.test(add.args.input.start), JSON.stringify(add.args));
  await log.getByText("Answer email").waitFor();

  await water.locator(".time-entry-body").click();
  await d.getByLabel("Note").fill("and the balcony");
  await d.getByRole("button", { name: "Save" }).click();
  await page.waitForFunction(() => window.__calls.some((c) => c.cmd === "time_entry_update"));
  const [up] = await calls(page, "time_entry_update");
  assert(up.args.id === "te1" && up.args.input.note === "and the balcony" && up.args.input.end, JSON.stringify(up.args));
  await water.getByText(/and the balcony/).waitFor();

  await water.locator(".time-entry-body").click();
  await d.getByRole("button", { name: "Delete" }).click();
  await page.getByText("Deleted the entry.").waitFor();
  await water.waitFor({ state: "detached" });
  await page.getByRole("button", { name: "Undo" }).click();
  await water.waitFor();
  // An earlier week is empty.
  await page.getByRole("button", { name: "Previous week" }).click();
  await page.getByText("No time tracked this week.").waitFor();
  await page.getByRole("button", { name: "This week" }).click();
  await water.waitFor();
  assert(errors.length === 0, errors.join("; "));
});

test("Focus lengths are set on the device and used", async () => {
  const { page, errors } = await open();
  await page.getByRole("button", { name: "Time", exact: true }).click();
  await page.getByRole("button", { name: "Focus settings…" }).click();
  const d = page.locator("dialog[open]");
  await d.getByLabel("Focus (minutes)").fill("50");
  await d.getByRole("button", { name: "Save" }).click();
  await page.getByLabel("Task (optional)").selectOption({ label: "Water plants" });
  await page.getByRole("button", { name: "Focus 50 min" }).click();
  await page.waitForFunction(() => window.__calls.some((c) => c.cmd === "timer_start"));
  const [c] = await calls(page, "timer_start");
  assert(c.args.input.kind === "focus" && c.args.input.planned === 50 && c.args.input.task_id === "t1", JSON.stringify(c.args));
  // The view shows the session itself instead of the bar.
  const card = page.getByRole("region", { name: "Running timer" });
  await card.locator(".focus-clock").waitFor();
  assert((await page.locator(".timer-bar").count()) === 0, "no bar in the Time view");
  assert((await card.locator(".focus-clock").innerText()).startsWith("49:") || (await card.locator(".focus-clock").innerText()).startsWith("50:"), "counts down from 50");
  await card.getByRole("button", { name: "Break now" }).click();
  await page.waitForFunction(() => window.__calls.filter((c) => c.cmd === "timer_start").length === 2);
  assert((await calls(page, "timer_start"))[1].args.input.kind === "break", "a break");
  // Out-of-range lengths aren't taken.
  await page.getByRole("button", { name: "Focus settings…" }).click();
  await d.getByLabel("Long break after this many sessions").fill("40");
  await d.getByRole("button", { name: "Save" }).click();
  assert(await d.isVisible(), "the form stays open");
  await d.getByRole("button", { name: "Cancel" }).click();
  assert(JSON.parse(await page.evaluate(() => localStorage.getItem("tend.focus"))).rounds === 4, "unchanged");
  assert(errors.length === 0, errors.join("; "));
});

test("Goals show progress and open to their milestones, tasks and habits", async () => {
  const { page, errors } = await open();
  await page.getByRole("button", { name: "Goals", exact: true }).click();
  const bar = page.getByRole("progressbar", { name: "Run a 10k progress" });
  // One milestone of two, and "Water plants" not done: a third.
  assert((await bar.getAttribute("aria-valuenow")) === "33", await bar.getAttribute("aria-valuenow"));
  await page.getByText("1 of 2 milestones · 0 of 1 tasks").waitFor();
  await page.locator(".goal-card-body", { hasText: "Run a 10k" }).click();
  await page.getByRole("heading", { name: "Run a 10k" }).waitFor();
  await page.getByText("For the spring race.").waitFor();
  await page.getByLabel("Done: Run 8k").check();
  await page.waitForFunction(() => window.__calls.some((c) => c.cmd === "milestone_set_done"));
  const [m] = await calls(page, "milestone_set_done");
  assert(m.args.id === "m2" && m.args.done === true, JSON.stringify(m.args));
  await page.getByLabel("New milestone").fill("Run 10k");
  await page.getByLabel("New milestone").press("Enter");
  await page.getByRole("button", { name: "Run 10k", exact: true }).waitFor();
  assert((await calls(page, "milestone_add"))[0].args.goalId === "g1", "added to the goal");
  await page.getByRole("button", { name: "Delete milestone Run 10k" }).click();
  await page.getByText('Deleted "Run 10k".').waitFor();
  const tasks = page.getByRole("region", { name: "Tasks" });
  await tasks.getByText("Water plants").waitFor();
  await page.getByRole("button", { name: "Unlink Water plants" }).click();
  await tasks.getByText("Water plants").waitFor({ state: "detached" });
  const [u] = await calls(page, "task_set_goal");
  assert(u.args.taskId === "t1" && u.args.goalId === null, JSON.stringify(u.args));
  await page.getByRole("button", { name: "Link a habit…" }).click();
  await page.locator("dialog[open]").getByLabel("Habit").selectOption({ label: "Stretch" });
  await page.getByRole("button", { name: "Link", exact: true }).click();
  await page.getByRole("region", { name: "Habits" }).getByText("Stretch").waitFor();
  const [hl] = await calls(page, "habit_set_goal");
  assert(hl.args.habitId === "h2" && hl.args.goalId === "g1", JSON.stringify(hl.args));
  await page.getByRole("button", { name: "Back to goals" }).click();
  await page.getByRole("heading", { name: "Goals" }).waitFor();
  assert(errors.length === 0, errors.join("; "));
});

test("A goal can be added, changed, reached and deleted with undo", async () => {
  const { page, errors } = await openWith(() => { window.__keepCreated = true; });
  await page.getByRole("button", { name: "Goals", exact: true }).click();
  await page.getByRole("button", { name: "New goal" }).click();
  const d = page.locator("dialog[open]");
  await d.getByLabel("Title").fill("Learn Spanish");
  await d.getByLabel("Target date (optional)").fill("2027-06-30");
  await d.getByRole("button", { name: "Add" }).click();
  await page.getByRole("heading", { name: "Learn Spanish" }).waitFor();
  const [c] = await calls(page, "goal_create");
  assert(c.args.input.title === "Learn Spanish" && c.args.input.due === "2027-06-30", JSON.stringify(c.args));
  await page.getByText("Add milestones, tasks or habits").count();
  // A task added here counts toward it.
  await page.getByLabel("New task for this goal").fill("Book a class");
  await page.getByLabel("New task for this goal").press("Enter");
  await page.getByRole("region", { name: "Tasks" }).getByText("Book a class").waitFor();
  const [link] = await calls(page, "task_set_goal");
  assert(link.args.goalId === "g2", JSON.stringify(link.args));
  await page.getByRole("button", { name: "Edit…" }).click();
  await d.getByLabel("Title").fill("Learn Spanish (B1)");
  await d.getByRole("button", { name: "Save" }).click();
  await page.getByRole("heading", { name: "Learn Spanish (B1)" }).waitFor();
  await page.getByRole("button", { name: "Mark reached" }).click();
  await page.getByText('Reached "Learn Spanish (B1)".').waitFor();
  await page.getByRole("button", { name: "Reopen" }).waitFor();
  await page.getByRole("button", { name: "Edit…" }).click();
  await d.getByRole("button", { name: "Delete" }).click();
  await page.getByText(/Deleted "Learn Spanish \(B1\)"/).waitFor();
  await page.getByRole("heading", { name: "Goals" }).waitFor();
  await page.getByRole("button", { name: "Undo" }).last().click();
  await page.waitForFunction(() => window.__calls.some((c) => c.cmd === "goal_restore"));
  // It was reached, so it shows with the reached ones.
  await page.getByRole("button", { name: "Show reached" }).click();
  await page.locator(".goal-card.reached", { hasText: "Learn Spanish" }).waitFor();
  assert(errors.length === 0, errors.join("; "));
});

test("A task's or habit's goal is chosen in its dialog", async () => {
  const { page, errors } = await open();
  await page.locator(".task-body", { hasText: "Answer email" }).click();
  const d = page.locator("dialog[open]");
  await d.locator("select[name=goal]").selectOption({ label: "Run a 10k" });
  await d.getByRole("button", { name: "Save" }).click();
  await page.waitForFunction(() => window.__calls.some((c) => c.cmd === "task_set_goal"));
  const [t] = await calls(page, "task_set_goal");
  assert(t.args.taskId === "t3" && t.args.goalId === "g1", JSON.stringify(t.args));
  // Unchanged: nothing sent.
  await page.locator(".task-body", { hasText: "Water plants" }).click();
  assert((await d.locator("select[name=goal]").inputValue()) === "g1", "shows its goal");
  await d.getByRole("button", { name: "Save" }).click();
  await page.waitForFunction(() => window.__calls.filter((c) => c.cmd === "task_update").length === 2);
  assert((await calls(page, "task_set_goal")).length === 1, "no change, no call");
  await page.getByRole("button", { name: "Habits" }).click();
  await page.locator(".habit-body", { hasText: "Drink water" }).click();
  await d.locator("select[name=goal]").selectOption({ label: "Run a 10k" });
  await d.getByRole("button", { name: "Save" }).click();
  await page.waitForFunction(() => window.__calls.some((c) => c.cmd === "habit_set_goal"));
  assert((await calls(page, "habit_set_goal"))[0].args.habitId === "h1", "the habit");
  assert(errors.length === 0, errors.join("; "));
});

test("Notes show Markdown safely, open links outside and tick checklists", async () => {
  const { page, errors } = await open();
  const dialogs = [];
  page.on("dialog", (d) => { dialogs.push(d.message()); d.dismiss(); });
  await page.getByRole("button", { name: "Notes", exact: true }).click();
  const rows = page.locator(".note-row");
  assert((await rows.first().innerText()).includes("Packing list"), "pinned first");
  await rows.first().locator(".note-row-body").click();
  await page.getByRole("heading", { name: "Packing list", level: 1 }).waitFor();
  await page.locator(".markdown strong", { hasText: "spring race" }).waitFor();
  // Raw HTML in a note stays text.
  assert((await page.locator(".markdown img").count()) === 0, "no img element");
  await page.getByText("<img src=x onerror=alert(1)>").waitFor();
  await page.getByRole("link", { name: "the route" }).click();
  await page.waitForFunction(() => window.__calls.some((c) => c.cmd === "open_link"));
  assert((await calls(page, "open_link"))[0].args.url === "https://example.com/route", "the link's address");
  await page.getByRole("checkbox", { name: "Running shoes" }).check();
  await page.waitForFunction(() => window.__calls.some((c) => c.cmd === "note_update"));
  const [u] = await calls(page, "note_update");
  assert(u.args.input.body.includes("- [x] Running shoes") && u.args.input.body.includes("- [x] Bib"), u.args.input.body);
  await page.getByText("About").getByRole("button", { name: "Run a 10k" }).click();
  await page.getByRole("heading", { name: "Run a 10k" }).waitFor();
  await page.getByRole("region", { name: "Notes" }).getByText("Packing list").waitFor();
  assert(dialogs.length === 0 && errors.length === 0, [...dialogs, ...errors].join("; "));
});

test("A note is saved as it's written and found by search", async () => {
  const { page, errors } = await open();
  await page.getByRole("button", { name: "Notes", exact: true }).click();
  await page.getByRole("button", { name: "New note" }).click();
  const body = page.getByRole("textbox", { name: "Note", exact: true });
  await body.waitFor();
  await body.fill("# Groceries\n- [ ] milk\n- [ ] bread");
  await page.getByText("Saved").waitFor();
  const [c] = await calls(page, "note_create");
  assert(c.args.input.body === "", "starts empty");
  const ups = await calls(page, "note_update");
  assert(ups.at(-1).args.input.body.endsWith("- [ ] bread"), JSON.stringify(ups.at(-1).args));
  await page.getByRole("button", { name: "Done" }).click();
  await page.getByRole("heading", { name: "Groceries", level: 1 }).waitFor();
  await page.getByRole("checkbox", { name: "milk" }).waitFor();
  await page.getByRole("button", { name: "Back to notes" }).click();
  await page.getByLabel("Search notes").fill("milk");
  await page.waitForFunction(() => document.querySelectorAll(".note-row").length === 1);
  assert((await page.locator(".note-row").innerText()).includes("Groceries"), "found");
  // The app's search finds notes too.
  await page.getByRole("searchbox", { name: "Search tasks and events" }).fill("milk");
  await page.getByRole("searchbox", { name: "Search tasks and events" }).press("Enter");
  await page.getByRole("heading", { name: "Notes" }).waitFor();
  await page.locator(".note-row", { hasText: "Groceries" }).waitFor();
  assert(errors.length === 0, errors.join("; "));
});

test("An empty new note isn't kept, and a note can be deleted with undo", async () => {
  const { page, errors } = await open();
  await page.getByRole("button", { name: "Notes", exact: true }).click();
  await page.getByRole("button", { name: "New note" }).click();
  await page.getByRole("textbox", { name: "Note", exact: true }).waitFor();
  await page.getByRole("button", { name: "Done" }).click();
  await page.getByRole("heading", { name: "Notes" }).waitFor();
  assert((await calls(page, "note_delete")).length === 1, "the empty note is removed");
  await page.locator(".note-row-body", { hasText: "Book ideas" }).click();
  await page.getByRole("button", { name: "Delete" }).click();
  await page.getByText('Deleted "Book ideas".').waitFor();
  await page.getByRole("button", { name: "Undo" }).click();
  await page.locator(".note-row", { hasText: "Book ideas" }).waitFor();
  assert(errors.length === 0, errors.join("; "));
});

test("A goal's page lists its notes and starts new ones about it", async () => {
  const { page, errors } = await open();
  await page.getByRole("button", { name: "Goals", exact: true }).click();
  await page.locator(".goal-card-body").first().click();
  const notes = page.getByRole("region", { name: "Notes" });
  await notes.getByText("Packing list").waitFor();
  await notes.getByRole("button", { name: "New note" }).click();
  await page.getByRole("textbox", { name: "Note", exact: true }).waitFor();
  const [c] = await calls(page, "note_create");
  assert(c.args.input.goal_id === "g1", JSON.stringify(c.args));
  assert((await page.getByLabel("About").inputValue()) === "g1", "shows its goal");
  assert(errors.length === 0, errors.join("; "));
});

test("Insights count what got done, by range, with a tooltip and a table", async () => {
  const { page, errors } = await open();
  await page.getByRole("button", { name: "Insights", exact: true }).click();
  const tile = (label) => page.locator(".tile", { hasText: label }).locator(".tile-value").textContent();
  await page.locator(".tile").first().waitFor();
  // The last 7 days, ending today, and the 7 days before.
  const asked = (await calls(page, "stats")).map((c) => c.args);
  const day = (n) => { const d = new Date(); d.setDate(d.getDate() + n); return `${d.getFullYear()}-${String(d.getMonth() + 1).padStart(2, "0")}-${String(d.getDate()).padStart(2, "0")}`; };
  assert(asked[0].from === day(-6) && asked[0].to === day(1), JSON.stringify(asked[0]));
  assert(asked[1].from === day(-13) && asked[1].to === day(-6), JSON.stringify(asked[1]));
  const stats = await page.evaluate((a) => window.__TAURI_INTERNALS__.invoke("stats", a), asked[0]);
  assert((await tile("Tasks done")) === String(stats.tasks_done), "tasks done total");
  const card = page.getByRole("region", { name: "Tasks done" });
  assert((await card.locator(".col").count()) === 7, "a column a day");
  // Arrow keys (and hover) read a column.
  const plot = card.locator(".plot");
  await plot.focus();
  const tip = card.locator(".chart-tip");
  await tip.getByText(`Tasks done: ${stats.days[6].tasks_done}`).waitFor();
  await plot.press("Home");
  await tip.getByText(`Tasks done: ${stats.days[0].tasks_done}`).waitFor();
  await card.getByText("Show as table").click();
  assert((await card.locator("tbody tr").count()) === 7, "table rows");
  const time = page.getByRole("region", { name: "Time" });
  await time.locator(".legend").getByText("Focus").waitFor();
  await page.getByRole("region", { name: "Habits" }).getByText("Drink water").waitFor();
  await page.getByRole("region", { name: "Where the time went" }).getByText("No task").waitFor();
  await page.getByRole("region", { name: "Done by tag" }).getByText("#home").waitFor();
  await page.getByRole("region", { name: "Goals" }).getByRole("button", { name: "Run a 10k" }).click();
  await page.getByRole("heading", { name: "Run a 10k" }).waitFor();
  // The range is remembered, and a year is shown by month.
  await page.getByRole("button", { name: "Insights", exact: true }).click();
  await page.getByRole("button", { name: "12 months" }).click();
  await page.getByRole("button", { name: "12 months", pressed: true }).waitFor();
  await page.locator(".sidebar").getByRole("button", { name: "Today" }).click();
  await page.getByRole("button", { name: "Insights", exact: true }).click();
  await page.getByRole("button", { name: "12 months", pressed: true }).waitFor();
  assert((await page.getByRole("region", { name: "Tasks done" }).locator(".col").count()) === 12, "a column a month");
  assert(errors.length === 0, errors.join("\n"));
});

test("Insights can be customized, and say when there's nothing yet", async () => {
  const { page, errors } = await openWith(() => { window.__emptyStats = true; });
  await page.getByRole("button", { name: "Insights", exact: true }).click();
  await page.getByText("Nothing to count in this range yet.").waitFor();
  await page.getByRole("button", { name: "Customize…" }).click();
  const dlg = page.locator("dialog[open]");
  await dlg.getByLabel("Totals", { exact: true }).uncheck();
  await dlg.getByRole("button", { name: "Move Goals up" }).click();
  await dlg.getByRole("button", { name: "Save" }).click();
  await page.locator(".tile").first().waitFor({ state: "detached" });
  const titles = await page.locator(".chart-card h2").allTextContents();
  assert(titles.indexOf("Goals") < titles.indexOf("Done by tag"), titles.join(", "));
  const saved = await page.evaluate(() => Object.keys(localStorage).filter((k) => k.startsWith("tend.dashboard.")));
  assert(saved.length === 1 && saved[0] !== "tend.dashboard.", saved.join(","));
  assert(errors.length === 0, errors.join("\n"));
});

test("The assistant needs a connection and the profile's own switch", async () => {
  const { page, errors } = await open();
  await page.getByRole("button", { name: "Assistant", exact: true }).click();
  await page.getByText("Add a connection to start").waitFor();
  await page.getByRole("button", { name: "Set up the assistant…" }).click();
  let dlg = page.locator("dialog[open]");
  await dlg.getByText("No connections yet.").waitFor();
  await dlg.getByLabel('Let the assistant see "Home"').check();
  await dlg.getByRole("button", { name: "Add connection…" }).click();
  dlg = page.locator("dialog[open]");
  await dlg.getByRole("heading", { name: "Add an AI connection" }).waitFor();
  await dlg.getByText("never in tend's files.").waitFor();
  // Keys stay on the device unless the person picks a synced profile.
  assert(await dlg.getByLabel("Other devices").inputValue() === "", "this device only by default");
  await dlg.getByText("never leaves it").waitFor();
  // Claude first; picking ChatGPT swaps the suggested model and the key help.
  assert(await dlg.getByLabel("Model").inputValue() === "claude-opus-5-5");
  await dlg.getByLabel("Service").selectOption("openai");
  assert(await dlg.getByLabel("Model").inputValue() === "gpt-6.3-astra", "suggested model follows the service");
  await dlg.getByRole("button", { name: "platform.openai.com" }).waitFor();
  assert(await dlg.getByLabel("Server address").isHidden(), "no address for OpenAI");
  // No key: not saved, and the dialog comes back with what was typed.
  await dlg.getByLabel("Model").fill("gpt-6.2-sol");
  await dlg.getByRole("button", { name: "Add" }).click();
  await page.getByText("Paste your API key for ChatGPT.").waitFor();
  dlg = page.locator("dialog[open]");
  assert(await dlg.getByLabel("Model").inputValue() === "gpt-6.2-sol", "kept what was typed");
  await dlg.getByLabel("API key").fill("sk-openai-test");
  await dlg.getByRole("button", { name: "Add" }).click();
  // Back in the list, the new connection is in use.
  dlg = page.locator("dialog[open]");
  await dlg.getByRole("radio", { name: /ChatGPT/ }).waitFor();
  assert(await dlg.getByRole("radio", { name: /ChatGPT/ }).isChecked(), "new connection in use");
  const [saved] = await calls(page, "ai_connection_save");
  assert(saved.args.connection.provider === "openai" && saved.args.connection.model === "gpt-6.2-sol", JSON.stringify(saved.args));
  // The profile's switch, turned on before adding, was kept.
  assert(await dlg.getByLabel('Let the assistant see "Home"').isChecked(), "switch kept");
  await dlg.getByRole("button", { name: "Save" }).click();
  await page.getByRole("textbox", { name: "Message to the assistant" }).waitFor();
  const keys = (await calls(page, "ai_connection_save")).map((c) => c.args.key);
  assert(JSON.stringify(keys) === '[null,"sk-openai-test"]', JSON.stringify(keys));
  const [u] = await calls(page, "profile_update");
  assert(u.args.profile.in_app_claude === true && u.args.profile.claude_access === false, JSON.stringify(u.args.profile));
  await page.getByText("messages go to the OpenAI API with your key").waitFor();
  // The page never holds a key: nothing returns it.
  const status = await page.evaluate(() => window.__TAURI_INTERNALS__.invoke("ai_status"));
  assert(!JSON.stringify(status).includes("sk-openai-test"), JSON.stringify(status));
  assert(errors.length === 0, errors.join("\n"));
});

test("Saved connections switch in one tap, without asking for keys again", async () => {
  const { page, errors } = await openWith(() => {
    window.__inAppClaude = true;
    window.__aiConns = [
      { id: "claude", provider: "anthropic", name: "Claude", model: "claude-sonnet-5-5", key_saved: true },
      { id: "c2", provider: "openrouter", name: "OpenRouter", model: "~openai/gpt-sol-latest", key_saved: true },
      { id: "c3", provider: "custom", name: "Laptop Ollama", model: "llama3.3", base_url: "http://localhost:11434/v1", key_saved: false },
    ];
  }, { reducedMotion: "reduce" }); // a dialog checked while it fades in would fail on contrast
  await page.getByRole("button", { name: "Assistant", exact: true }).click();
  const box = page.getByRole("textbox", { name: "Message to the assistant" });
  await box.fill("What's on today?");
  await box.press("Enter");
  await page.getByRole("log", { name: "Conversation" }).locator("strong", { hasText: "2 tasks" }).waitFor();
  const switcher = page.getByRole("combobox", { name: "AI connection in use" });
  assert(await switcher.locator("option:checked").textContent() === "Claude · Claude Sonnet 5.5");
  await switcher.selectOption("c2");
  await page.getByText("Now using OpenRouter. New chat started.").waitFor();
  await page.getByText("Using OpenRouter (GPT Sol (latest))").waitFor();
  await page.getByText("Try:").waitFor();
  assert((await calls(page, "ai_connection_use"))[0].args.id === "c2");
  assert((await calls(page, "ai_reset")).length === 1, "the old chat is forgotten");
  // A local server with no key is ready to use.
  await switcher.selectOption("c3");
  await box.waitFor();
  assert(await box.getAttribute("placeholder") === "Ask Laptop Ollama…");
  assert((await calls(page, "ai_connection_save")).length === 0, "switching never asks for a key");

  // Editing keeps the key unless a new one is pasted, and can load the service's models.
  await page.getByRole("button", { name: "Assistant settings…" }).click();
  let dlg = page.locator("dialog[open]");
  await dlg.getByRole("button", { name: "Edit OpenRouter" }).click();
  dlg = page.locator("dialog[open]");
  assert(await dlg.getByLabel("Service").isDisabled(), "a connection stays with its service");
  await dlg.getByPlaceholder("Saved. Paste a new key to replace it.").waitFor();
  await dlg.getByRole("button", { name: "Load models" }).click();
  await page.getByText("2 models available").waitFor();
  await dlg.getByLabel("Model").fill("google/gemini-3.5-pro");
  await dlg.getByRole("button", { name: "Save" }).click();
  const [edit] = await calls(page, "ai_connection_save");
  assert(edit.args.key === null && edit.args.connection.id === "c2" && edit.args.connection.model === "google/gemini-3.5-pro", JSON.stringify(edit.args));
  // Removing asks first.
  dlg = page.locator("dialog[open]");
  await dlg.getByRole("button", { name: "Remove Laptop Ollama" }).click();
  await page.locator("dialog[open]").getByRole("button", { name: "Remove" }).click();
  dlg = page.locator("dialog[open]");
  await dlg.getByRole("radio", { name: /Claude/ }).waitFor();
  assert(await dlg.getByRole("radio", { name: /Laptop Ollama/ }).count() === 0, "removed");
  const a11y = await axeProblems(page, "dialog[open]");
  assert(a11y.length === 0, a11y.join("\n"));
  await dlg.getByRole("button", { name: "Cancel" }).click();
  assert(errors.length === 0, errors.join("\n"));
});

test("The Claude model chosen in tend 0.3 moves into its connection", async () => {
  const { page, errors } = await openWith(() => {
    window.__claudeKey = true; window.__inAppClaude = true;
    localStorage.setItem("tend.claude.model", "claude-haiku-5-5");
  });
  await page.getByRole("button", { name: "Assistant", exact: true }).click();
  await page.getByText("Using Claude (Claude Haiku 5.5)").waitFor();
  const [m] = await calls(page, "ai_connection_save");
  assert(m.args.connection.id === "claude" && m.args.connection.model === "claude-haiku-5-5" && m.args.key === null, JSON.stringify(m.args));
  assert(await page.evaluate(() => localStorage.getItem("tend.claude.model")) === null, "moved, not copied");
  assert(errors.length === 0, errors.join("\n"));
});

test("A connection syncs to other devices only when chosen, through a synced profile", async () => {
  const { page, errors } = await openWith(() => {
    window.__inAppClaude = true;
    window.__aiConns = [{ id: "claude", provider: "anthropic", name: "Claude", model: "claude-opus-5-5", key_saved: true }];
  }, { reducedMotion: "reduce" });
  await page.getByRole("button", { name: "Assistant", exact: true }).click();
  await page.getByRole("button", { name: "Assistant settings…" }).click();
  let dlg = page.locator("dialog[open]");
  await dlg.getByRole("button", { name: "Edit Claude" }).click();
  dlg = page.locator("dialog[open]");
  const sync = dlg.getByLabel("Other devices");
  const options = await sync.locator("option").allTextContents();
  assert(options.length === 2 && options[1] === 'Sync to my other devices through "Home"', options.join(" | "));
  await sync.selectOption({ label: 'Sync to my other devices through "Home"' });
  await dlg.getByText("encrypted with its sync password").waitFor();
  const a11y = await axeProblems(page, "dialog[open]");
  assert(a11y.length === 0, a11y.join("\n"));
  await dlg.getByRole("button", { name: "Save" }).click();
  const [saved] = await calls(page, "ai_connection_save");
  assert(saved.args.connection.sync_profile === "p1" && saved.args.key === null, JSON.stringify(saved.args));
  dlg = page.locator("dialog[open]");
  await dlg.getByText('syncs through "Home"').waitFor();
  // Removing a synced one says it leaves the other devices too.
  await dlg.getByRole("button", { name: "Remove Claude" }).click();
  await page.locator("dialog[open]").getByText("and from your other devices that sync it").waitFor();
  await page.locator("dialog[open]").getByRole("button", { name: "Cancel" }).click();
  // Back to this device only.
  dlg = page.locator("dialog[open]");
  await dlg.getByRole("button", { name: "Edit Claude" }).click();
  dlg = page.locator("dialog[open]");
  await dlg.getByLabel("Other devices").selectOption("");
  await dlg.getByRole("button", { name: "Save" }).click();
  const all = await calls(page, "ai_connection_save");
  assert(all[1].args.connection.sync_profile === null, JSON.stringify(all[1].args));
  assert(errors.length === 0, errors.join("\n"));
});

test("The assistant answers, and asks before changing anything", async () => {
  const { page, errors } = await openWith(() => { window.__claudeKey = true; window.__inAppClaude = true; });
  await page.getByRole("button", { name: "Assistant", exact: true }).click();
  const box = page.getByRole("textbox", { name: "Message to the assistant" });
  await box.fill("What's on today?");
  await box.press("Enter");
  const log = page.getByRole("log", { name: "Conversation" });
  await log.locator("strong", { hasText: "2 tasks" }).waitFor();
  const [sent] = await calls(page, "ai_send");
  assert(sent.args.text === "What's on today?", JSON.stringify(sent.args));
  await box.fill("Remind me to buy milk");
  await page.getByRole("button", { name: "Send" }).click();
  const card = page.getByRole("region", { name: "Changes to approve" });
  await card.getByText("title: Buy milk · due: 2026-12-17").waitFor();
  await card.getByText("Claude wants to make this change:").waitFor();
  assert((await calls(page, "ai_decide")).length === 0, "nothing changes before the person answers");
  const a11y = await axeProblems(page);
  assert(a11y.length === 0, a11y.join("\n"));
  await card.getByRole("button", { name: "Allow" }).click();
  await log.getByText("Done · Create task").waitFor();
  assert(JSON.stringify((await calls(page, "ai_decide"))[0].args.allowed) === '["c1"]', "allowed the change");
  await card.waitFor({ state: "detached" });
  // A failed message goes back in the box.
  await page.evaluate(() => { window.__claudeFail = true; });
  await box.fill("hello");
  await box.press("Enter");
  await page.getByRole("alert").getByText("Couldn't reach the Claude API").waitFor();
  assert((await box.inputValue()) === "hello", "kept to send again");
  await page.getByRole("button", { name: "New chat" }).click();
  await log.getByText("Try:").waitFor();
  assert(errors.length === 0, errors.join("\n"));
});

test("The assistant's chat reads well in dark mode and is easy to tap on a phone", async () => {
  const { page, errors } = await openWith(() => { window.__claudeKey = true; window.__inAppClaude = true; },
    { colorScheme: "dark", reducedMotion: "reduce", viewport: { width: 360, height: 740 }, isMobile: true, hasTouch: true });
  await page.getByRole("button", { name: "Menu" }).click();
  await page.getByRole("button", { name: "Assistant", exact: true }).click();
  const box = page.getByRole("textbox", { name: "Message to the assistant" });
  await box.fill("buy milk");
  await page.getByRole("button", { name: "Send" }).click();
  await page.getByRole("region", { name: "Changes to approve" }).waitFor();
  const a11y = await axeProblems(page);
  assert(a11y.length === 0, a11y.join("\n"));
  const tiny = await page.evaluate(() => [...document.querySelectorAll("main button, main textarea, main .check")]
    .map((el) => [el.textContent.trim() || el.getAttribute("aria-label"), el.getBoundingClientRect()])
    .filter(([, r]) => r.width && r.height < 44).map(([n, r]) => `${n} ${Math.round(r.height)}`));
  assert(tiny.length === 0, tiny.join(", "));
  assert(errors.length === 0, errors.join("\n"));
});

for (const scheme of ["light", "dark"]) {
  test(`Main views pass an accessibility check (${scheme})`, async () => {
    // No motion: a dialog checked while it fades in would fail on contrast.
    const { page, errors } = await open([], { colorScheme: scheme, reducedMotion: "reduce", viewport: { width: 1200, height: 760 } });
    const problems = [];
    const check = async (where, sel) => problems.push(...(await axeProblems(page, sel)).map((p) => `${where}: ${p}`));
    await check("today");
    await page.getByRole("button", { name: "All tasks" }).click();
    await page.getByLabel("Sort by").waitFor();
    await check("all tasks");
    await page.getByRole("button", { name: "Choose…" }).click();
    await page.getByLabel("Select Water plants").check();
    await check("choosing tasks");
    await page.getByRole("button", { name: "Done" }).click();
    await page.getByRole("button", { name: "Calendar" }).click();
    await page.getByRole("button", { name: "Month" }).waitFor();
    await check("month");
    await page.getByRole("button", { name: "Week" }).click();
    await check("week");
    await page.getByRole("button", { name: "Agenda" }).click();
    await page.locator(".agenda").waitFor();
    await check("agenda");
    await page.getByRole("button", { name: "Habits" }).click();
    await page.locator(".habit").first().waitFor();
    await check("habits");
    await page.getByRole("button", { name: "New habit" }).click();
    await page.getByLabel("Schedule").selectOption("days");
    await check("new habit", "dialog[open]");
    await page.getByRole("button", { name: "Cancel" }).click();
    await page.getByRole("button", { name: "Goals", exact: true }).click();
    await page.locator(".goal-card").first().waitFor();
    await check("goals");
    await page.locator(".goal-card-body").first().click();
    await page.getByRole("region", { name: "Milestones" }).waitFor();
    await check("goal");
    await page.getByRole("button", { name: "Notes", exact: true }).click();
    await page.locator(".note-row").first().waitFor();
    await check("notes");
    await page.locator(".note-row-body").first().click();
    await page.locator(".markdown").waitFor();
    await check("note");
    await page.getByRole("button", { name: "Edit", exact: true }).click();
    await page.locator(".note-editor").waitFor();
    await check("note editor");
    await page.getByRole("button", { name: "Insights", exact: true }).click();
    await page.locator(".tile").first().waitFor();
    await page.getByText("Show as table").first().click();
    await check("insights");
    await page.getByRole("button", { name: "Assistant", exact: true }).click();
    await page.getByRole("button", { name: "Set up the assistant…" }).click();
    await page.getByRole("button", { name: "Add connection…" }).click();
    await page.getByRole("heading", { name: "Add an AI connection" }).waitFor();
    await check("add an AI connection", "dialog[open]");
    await page.getByRole("button", { name: "Cancel" }).click();
    await page.getByRole("heading", { name: "AI assistant" }).waitFor();
    await check("assistant setup");
    await page.locator("dialog[open]").getByRole("button", { name: "Cancel" }).click();
    await page.getByRole("button", { name: "Time", exact: true }).click();
    await page.locator(".time-entry").first().waitFor();
    await check("time");
    await page.getByRole("button", { name: "Start timer" }).click();
    await page.locator(".focus-clock").waitFor();
    await check("running timer");
    await page.getByRole("button", { name: "Add time…" }).click();
    await check("add time", "dialog[open]");
    await page.getByRole("button", { name: "Cancel" }).click();
    await page.getByRole("button", { name: "Calendar" }).click();
    await page.locator(".timer-bar").waitFor();
    await check("timer bar");
    await page.getByRole("button", { name: "Profile settings" }).click();
    await page.getByRole("heading", { name: "Profile settings" }).waitFor();
    await check("profile settings", "dialog[open]");
    assert(problems.length === 0, problems.join(" | "));
    assert(errors.length === 0, errors.join("; "));
  });
}

test("Any profile color keeps buttons and tags readable", async () => {
  const ratio = (page, sel, against) => page.evaluate(([s, a]) => {
    const rgb = (c) => c.match(/[\d.]+/g).slice(0, 3).map(Number);
    const lum = (c) => { const v = rgb(c).map((x) => { x /= 255; return x <= 0.03928 ? x / 12.92 : ((x + 0.055) / 1.055) ** 2.4; }); return 0.2126 * v[0] + 0.7152 * v[1] + 0.0722 * v[2]; };
    const el = document.querySelector(s);
    const fg = getComputedStyle(el).color;
    const bg = a === "own" ? getComputedStyle(el).backgroundColor : getComputedStyle(document.body).backgroundColor;
    const [hi, lo] = [lum(fg), lum(bg)].sort((x, y) => y - x);
    return (hi + 0.05) / (lo + 0.05);
  }, [sel, against]);
  const colors = ["#6b8afd", "#ffd400", "#7fe3c0", "#1b2a4a", "#ff2d55", "#ffffff", "#000000", "#888888"];
  const bad = [];
  for (const scheme of ["light", "dark"]) {
    for (const c of colors) {
      const { page } = await open([], { colorScheme: scheme }, "synced", c);
      await page.getByRole("button", { name: "Calendar" }).click();
      const button = await ratio(page, "button.primary", "own");
      await page.locator("button.primary").first().hover();
      const hovered = await ratio(page, "button.primary", "own");
      await page.mouse.move(0, 0);
      const today = await ratio(page, ".cell.today .daynum", "own");
      // A tag chip: the accent as text on the page.
      await page.evaluate(() => { const t = document.createElement("span"); t.className = "chip tag probe"; t.textContent = "#x"; document.querySelector("main").append(t); });
      const tag = await ratio(page, ".chip.tag.probe", "page");
      for (const [what, r] of [["button", button], ["hovered button", hovered], ["today", today], ["tag", tag]]) {
        if (r < 4.5) bad.push(`${scheme} ${c} ${what} ${r.toFixed(2)}`);
      }
      await page.close();
    }
  }
  assert(bad.length === 0, bad.join(", "));
});

test("On a phone every control is big enough to tap", async () => {
  const { page } = await open([], { viewport: { width: 390, height: 800 }, hasTouch: true, isMobile: true });
  const small = async (where) => (await page.evaluate(() => {
    const out = [];
    for (const el of document.querySelectorAll("button, select, input:not([type=checkbox]):not([type=radio]), .task-main, .check, .day-toggle")) {
      const r = el.getBoundingClientRect();
      if (!r.width || !r.height || el.closest("[hidden]")) continue;
      if (getComputedStyle(el).visibility === "hidden") continue;
      // Off screen (the closed menu) doesn't count.
      if (r.right <= 0 || r.left >= innerWidth) continue;
      // Dense calendar items: WCAG 2.5.8's 24px minimum; everything else 44px.
      const min = el.matches(".daynum, .cal-item, .more") ? 24 : 44;
      if (r.height < min || (el.matches(".icon, .daynum") && r.width < min)) {
        out.push(`${el.getAttribute("aria-label") || el.textContent.trim().slice(0, 20) || el.className} ${Math.round(r.width)}x${Math.round(r.height)}`);
      }
    }
    return out;
  })).map((s) => `${where}: ${s}`);
  const problems = [...await small("today")];
  await page.getByRole("button", { name: "Menu" }).click();
  problems.push(...await small("menu"));
  await page.locator(".sidebar").getByRole("button", { name: "Calendar", exact: true }).click();
  problems.push(...await small("calendar"));
  await page.getByRole("button", { name: "Agenda" }).click();
  await page.locator(".agenda").waitFor();
  problems.push(...await small("agenda"));
  await page.getByRole("button", { name: "Menu" }).click();
  await page.locator(".sidebar").getByRole("button", { name: "Habits", exact: true }).click();
  await page.locator(".habit").first().waitFor();
  problems.push(...await small("habits"));
  await page.getByRole("button", { name: "New habit" }).click();
  await page.getByLabel("Schedule").selectOption("days");
  problems.push(...await small("new habit"));
  await page.getByRole("button", { name: "Cancel" }).click();
  await page.getByRole("button", { name: "Menu" }).click();
  await page.locator(".sidebar").getByRole("button", { name: "Goals", exact: true }).click();
  await page.locator(".goal-card").first().waitFor();
  problems.push(...await small("goals"));
  await page.locator(".goal-card-body").first().click();
  await page.getByRole("region", { name: "Milestones" }).waitFor();
  problems.push(...await small("goal"));
  await page.getByRole("button", { name: "Menu" }).click();
  await page.locator(".sidebar").getByRole("button", { name: "Notes", exact: true }).click();
  await page.locator(".note-row").first().waitFor();
  problems.push(...await small("notes"));
  await page.locator(".note-row-body").first().click();
  await page.locator(".markdown").waitFor();
  problems.push(...await small("note"));
  await page.getByRole("button", { name: "Edit", exact: true }).click();
  await page.locator(".note-editor").waitFor();
  problems.push(...await small("note editor"));
  await page.getByRole("button", { name: "Menu" }).click();
  await page.locator(".sidebar").getByRole("button", { name: "Insights", exact: true }).click();
  await page.locator(".tile").first().waitFor();
  problems.push(...await small("insights"));
  await page.getByRole("button", { name: "Customize…" }).click();
  problems.push(...await small("customize insights"));
  await page.getByRole("button", { name: "Cancel" }).click();
  await page.getByRole("button", { name: "Menu" }).click();
  await page.getByRole("button", { name: "Assistant", exact: true }).click();
  await page.getByRole("button", { name: "Set up the assistant…" }).waitFor();
  problems.push(...await small("assistant setup"));
  await page.getByRole("button", { name: "Menu" }).click();
  await page.locator(".sidebar").getByRole("button", { name: "Time", exact: true }).click();
  await page.locator(".time-entry").first().waitFor();
  problems.push(...await small("time"));
  await page.getByRole("button", { name: "Start timer" }).click();
  await page.locator(".focus-clock").waitFor();
  problems.push(...await small("running"));
  await page.getByRole("button", { name: "Menu" }).click();
  await page.locator(".sidebar").getByRole("button", { name: "Today" }).click();
  await page.locator(".timer-bar").waitFor();
  problems.push(...await small("timer bar"));
  await page.getByRole("button", { name: "Menu" }).click();
  await page.getByRole("button", { name: /^Reminders/ }).click();
  await page.locator(".reminder-row").first().waitFor();
  problems.push(...await small("reminders"));
  await page.getByRole("button", { name: "Close" }).click();
  await page.getByRole("button", { name: "Menu" }).click();
  await page.getByRole("button", { name: "Profile settings" }).click();
  await page.getByRole("heading", { name: "Profile settings" }).waitFor();
  problems.push(...await small("profile settings"));
  assert(problems.length === 0, problems.join(" | "));
});

// ---- Appearance and themes ----

async function openAppearance(page) {
  await page.getByRole("button", { name: "Settings", exact: true }).click();
  await page.getByRole("button", { name: "Change the appearance…" }).click();
  await page.getByRole("heading", { name: "Appearance", level: 1 }).waitFor();
}
const cssVar = (page, name) => page.evaluate((n) => getComputedStyle(document.documentElement).getPropertyValue(n).trim(), name);
const bodyStyle = (page, prop) => page.evaluate((p) => getComputedStyle(document.body)[p], prop);
/** Contrast between two computed CSS colors (rgb()). */
const ratioOf = (page, fg, bg) => page.evaluate(([a, b]) => {
  const rgb = (c) => c.match(/[\d.]+/g).slice(0, 3).map(Number);
  const lum = (c) => { const v = rgb(c).map((x) => { x /= 255; return x <= 0.03928 ? x / 12.92 : ((x + 0.055) / 1.055) ** 2.4; }); return 0.2126 * v[0] + 0.7152 * v[1] + 0.0722 * v[2]; };
  const [hi, lo] = [lum(a), lum(b)].sort((x, y) => y - x);
  return (hi + 0.05) / (lo + 0.05);
}, [fg, bg]);

test("The theme format refuses what isn't a theme and keeps colors readable", async () => {
  const { page } = await open();
  const r = await page.evaluate(async () => {
    const t = await import("/src/theme-file.ts");
    const { contrast, parseColor } = await import("/src/theme.ts");
    const throws = (v, whole = true) => { try { t.checkTheme(v, whole); return false; } catch { return true; } };
    const messy = t.checkTheme({
      tend_theme: 3, name: "Messy", colors: { light: { bg: "red; } body { display:none", text: "#123456", glow: "#fff" }, sepia: {} },
      font: { family: "Comic\"; } *{x:y", size: 99 }, shape: { radius: -4 }, density: "huge", layout: { sidebar: "top", start: "calendar", panes: 3 },
      wobble: true,
    });
    const unreadable = t.resolve({ colors: { light: { bg: "#888888", panel: "#8a8a8a", text: "#777777", muted: "#999999" } } });
    const pal = unreadable.palettes.light;
    const c = (a, b) => contrast(parseColor(a), parseColor(b));
    const onlyDark = t.resolve({ colors: { dark: { bg: "#0f1424", text: "#e4e9f7" } } });
    const round = t.resolve(t.checkTheme(t.toFile(t.resolve(t.BUILT_IN.paper), { name: "Copy" })).theme);
    return {
      notObject: throws([1]) && throws("x") && throws(null),
      noVersion: throws({ name: "x" }),
      changesNeedNoVersion: !throws({ density: "roomy" }, false),
      messy: messy.theme, notes: messy.notes,
      fixed: [c(pal.text, pal.bg), c(pal.text, pal.panel), c(pal.muted, pal.bg), c(pal.muted, pal.panel), c(pal.danger, pal.bg)],
      fixes: unreadable.fixes,
      sameBothModes: onlyDark.palettes.light.bg === "#0f1424" && onlyDark.palettes.dark.bg === "#0f1424",
      roundTrip: JSON.stringify(round.palettes) === JSON.stringify(t.resolve(t.BUILT_IN.paper).palettes) && round.font.family === "serif",
      builtInFixes: Object.values(t.BUILT_IN).flatMap((d) => t.resolve(d).fixes),
      ids: [t.themeId("My Theme!", []), t.themeId("My Theme", ["my-theme"]), t.themeId("???", [])],
      css: t.themeCss(t.resolve({ font: { family: "Inter" } }), "light"),
    };
  });
  assert(r.notObject && r.noVersion && r.changesNeedNoVersion, "bad input should be refused, changes need no version");
  assert(JSON.stringify(r.messy) === JSON.stringify({ tend_theme: 1, name: "Messy", colors: { light: { text: "#123456" } },
    font: { size: 22 }, shape: { radius: 0 }, layout: { start: "calendar" } }), JSON.stringify(r.messy));
  for (const want of ["newer tend", "colors.light.bg", "colors.light.glow", "colors.sepia", "font.family", "Text size 99", "Roundness -4",
    "density", "layout.sidebar", "layout.panes", "wobble"]) {
    assert(r.notes.some((n) => n.includes(want)), `no note about ${want}: ${r.notes.join(" / ")}`);
  }
  assert(r.fixed.every((x) => x >= 4.5), `unreadable colors not fixed: ${r.fixed}`);
  assert(r.fixes.length === 3 && r.fixes[0].startsWith("Text was darkened"), r.fixes.join(" / "));
  assert(r.sameBothModes, "a dark-only theme should be dark in both modes");
  assert(r.roundTrip, "a saved theme should load back the same");
  assert(r.builtInFixes.length === 0, `built-in themes need no fixes: ${r.builtInFixes}`);
  assert(JSON.stringify(r.ids) === JSON.stringify(["my-theme", "my-theme-2", "theme"]), r.ids);
  assert(r.css.includes(`--font: "Inter", system-ui`), r.css);
});

test("Appearance changes show at once, are kept, and Reset brings back the default", async () => {
  const { page, errors } = await open([], { colorScheme: "light", viewport: { width: 1200, height: 800 } });
  await openAppearance(page);
  await page.getByLabel("Dark", { exact: true }).check();
  assert(await page.evaluate(() => document.documentElement.dataset.mode) === "dark", "mode should be dark");
  assert(await bodyStyle(page, "backgroundColor") === "rgb(24, 24, 26)", "dark background");
  const size = page.getByLabel("Text size");
  await size.focus();
  await page.keyboard.press("ArrowRight");
  await page.keyboard.press("ArrowRight");
  assert(await bodyStyle(page, "fontSize") === "16px", `text size ${await bodyStyle(page, "fontSize")}`);
  assert((await page.locator(".range-value").first().innerText()) === "16px", "slider shows its value");
  await page.getByLabel("Roomy").check();
  assert(await cssVar(page, "--density") === "1.25", "roomy spacing");
  await page.locator("select[name=font]").selectOption("__custom");
  await page.getByLabel("Font name, as installed on this device").fill("Inter");
  await page.getByLabel("Font name, as installed on this device").press("Enter");
  await page.waitForFunction(() => getComputedStyle(document.body).fontFamily.startsWith("Inter"));
  await page.getByLabel("Right", { exact: true }).check();
  const side = () => page.evaluate(() => document.querySelector(".sidebar").getBoundingClientRect().left > document.querySelector("main").getBoundingClientRect().left);
  assert(await side(), "sidebar should be on the right");
  await page.getByLabel("Open tend to").selectOption("habits");
  await page.waitForFunction(() => JSON.parse(localStorage.getItem("__mock.appearance") ?? "{}").changes?.layout?.start === "habits");
  // Kept: after a restart tend opens to Habits, dark, 16px, sidebar right.
  await page.reload();
  await page.getByRole("heading", { name: "Habits" }).waitFor();
  assert(await page.evaluate(() => document.documentElement.dataset.mode) === "dark" && await bodyStyle(page, "fontSize") === "16px" && await side(),
    "the look should survive a restart");
  const saved = JSON.parse(await page.evaluate(() => localStorage.getItem("__mock.appearance")));
  assert(saved.tend_appearance === 1 && saved.base === "minimal" && saved.changes.font.size === 16 && saved.changes.density === "roomy", JSON.stringify(saved));
  // Reset: back to the default look, nothing else touched.
  await openAppearance(page);
  await page.getByRole("button", { name: "Reset to default" }).click();
  await page.getByRole("button", { name: "Reset", exact: true }).click();
  await page.waitForFunction(() => document.documentElement.dataset.sidebar === "left");
  assert(await bodyStyle(page, "fontSize") === "14px" && await bodyStyle(page, "backgroundColor") === "rgb(251, 251, 250)", "default look");
  assert((await calls(page, "settings_set")).length === 0, "reset must not touch other settings");
  // Undo brings the changes back.
  await page.getByRole("button", { name: "Undo" }).click();
  await page.waitForFunction(() => document.documentElement.dataset.sidebar === "right");
  assert(errors.length === 0, errors.join("\n"));
});

test("The look shows from the first frame after a restart, and matches the format's documentation", async () => {
  const { page } = await open();
  await openAppearance(page);
  await page.getByLabel("Slate").check();
  await page.getByLabel("Dark", { exact: true }).check();
  // Before the app's code runs, the start-up script has already put the look in place.
  await page.route("**/src/main.ts", (r) => r.fulfill({ contentType: "text/javascript", body: "" }));
  await page.reload();
  const early = await page.evaluate(() => {
    const style = document.getElementById("tend-theme");
    const sheets = [...document.querySelectorAll('link[rel=stylesheet], style')];
    return { mode: document.documentElement.dataset.mode, last: sheets.at(-1) === style, bg: getComputedStyle(document.body).backgroundColor };
  });
  assert(early.mode === "dark" && early.last && early.bg === "rgb(17, 22, 30)", JSON.stringify(early));
  await page.unroute("**/src/main.ts");
  // docs/theme.schema.json lists the same choices the app accepts.
  const same = await page.evaluate(async () => {
    const t = await import("/src/theme-file.ts");
    const schema = await (await fetch("/docs/theme.schema.json")).json();
    const p = schema.properties;
    return JSON.stringify(p.layout.properties.start.enum) === JSON.stringify(t.START_PAGES.map(([id]) => id)) &&
      JSON.stringify(Object.keys(schema.$defs.palette.properties)) === JSON.stringify(t.PALETTE_KEYS) &&
      p.font.properties.size.minimum === t.LIMITS.fontSize.min && p.font.properties.size.maximum === t.LIMITS.fontSize.max &&
      p.shape.properties.radius.minimum === t.LIMITS.radius.min && p.shape.properties.radius.maximum === t.LIMITS.radius.max &&
      Object.keys(t.FONTS).every((f) => p.font.properties.family.description.includes(f));
  });
  assert(same, "docs/theme.schema.json and src/theme-file.ts disagree");
});

test("Undo steps back one change at a time, and a slider drag is one step", async () => {
  const { page } = await open();
  await openAppearance(page);
  const undo = page.getByRole("button", { name: "Undo" });
  assert(await undo.isDisabled(), "nothing to undo yet");
  await page.getByLabel("Compact").check();
  const round = page.getByLabel("Roundness");
  await round.focus();
  for (let i = 0; i < 4; i++) await page.keyboard.press("ArrowLeft");
  // Keys on a slider each fire "change", so this is 4 steps; one drag is one.
  await round.evaluate((el) => { for (const v of [3, 2, 1, 0]) { el.value = v; el.dispatchEvent(new Event("input")); } el.dispatchEvent(new Event("change")); });
  assert(await cssVar(page, "--radius") === "0px", "radius 0");
  await undo.click();
  assert(await cssVar(page, "--radius") === "4px", `one drag should undo at once: ${await cssVar(page, "--radius")}`);
  for (let i = 0; i < 4; i++) await page.getByRole("button", { name: "Undo" }).click();
  assert(await cssVar(page, "--radius") === "8px", "back to 8px");
  await page.getByRole("button", { name: "Undo" }).click();
  assert(await cssVar(page, "--density") === "1", "compact undone");
  assert(await page.getByRole("button", { name: "Undo" }).isDisabled(), "nothing left to undo");
});

test("Colors that would be hard to read are adjusted, and the page says so", async () => {
  const { page } = await open([], { colorScheme: "light" });
  await openAppearance(page);
  await page.getByText("Theme colors for light mode").click();
  await page.locator("input[name=color-text]").evaluate((el) => { el.value = "#f0f0f0"; el.dispatchEvent(new Event("input")); el.dispatchEvent(new Event("change")); });
  await page.getByRole("status").filter({ hasText: "adjusted so text stays readable" }).waitFor();
  const r = await ratioOf(page, await bodyStyle(page, "color"), await bodyStyle(page, "backgroundColor"));
  assert(r >= 4.5, `text contrast ${r.toFixed(2)}`);
  // A custom accent still gets readable button text.
  await page.getByLabel("One color everywhere").check();
  await page.getByLabel("Accent color").evaluate((el) => { el.value = "#ffee00"; el.dispatchEvent(new Event("input")); el.dispatchEvent(new Event("change")); });
  await page.getByRole("button", { name: "Today" }).click();
  const btn = page.locator(".count").first();
  const fg = await btn.evaluate((el) => getComputedStyle(el).color);
  const bg = await btn.evaluate((el) => getComputedStyle(el).backgroundColor);
  assert(await ratioOf(page, fg, bg) >= 4.5, "accent text should read on the yellow accent");
  assert(bg === "rgb(255, 238, 0)", `accent should be the custom color, got ${bg}`);
});

test("Themes can be saved, imported, exported and deleted", async () => {
  const { page, errors } = await open();
  await openAppearance(page);
  await page.getByLabel("Slate").check();
  await page.getByLabel("Roomy").check();
  await page.getByRole("button", { name: "Save as theme…" }).click();
  await page.getByLabel("Name", { exact: true }).fill("Evening");
  await page.getByRole("button", { name: "Save", exact: true }).click();
  await page.getByText('Saved "Evening".').waitFor();
  const file = JSON.parse((await calls(page, "theme_write")).at(-1).args.text);
  assert((await calls(page, "theme_write")).at(-1).args.id === "evening", "file name");
  assert(file.tend_theme === 1 && file.name === "Evening" && file.density === "roomy" && file.colors.light.bg === "#f8fafc", JSON.stringify(file));
  assert(await page.getByRole("radio", { name: /^Evening/ }).isChecked(), "the new theme is in use");
  assert((await page.getByRole("button", { name: "Clear my changes to this theme" }).isHidden()), "nothing changed on top of it");
  // Import: not JSON, then not a theme, then a theme with a few bad parts.
  const importFile = async (name, text) => {
    const chooser = page.waitForEvent("filechooser");
    await page.getByRole("button", { name: "Import…" }).click();
    await (await chooser).setFiles({ name, mimeType: "application/json", buffer: Buffer.from(text) });
  };
  await importFile("x.json", "{ nope");
  await page.getByText("isn't valid JSON").waitFor();
  await importFile("y.json", JSON.stringify({ colors: {} }));
  await page.getByText("This isn't a tend theme").waitFor();
  await importFile("ocean.json", JSON.stringify({ tend_theme: 1, name: "Ocean", colors: { dark: { bg: "#06283d", text: "#dff6ff" } }, sparkle: 1 }));
  await page.getByRole("heading", { name: 'Imported "Ocean"' }).waitFor();
  assert(await page.locator("dialog[open]").innerText().then((t) => t.includes('"sparkle"')), "lists what was left out");
  await page.getByRole("button", { name: "OK" }).click();
  assert(await page.getByRole("radio", { name: /^Ocean/ }).isChecked(), "imported theme in use");
  assert(await bodyStyle(page, "backgroundColor") === "rgb(6, 40, 61)", "a dark-only theme is dark in light mode too");
  // Export.
  await page.getByRole("button", { name: "Export…" }).click();
  await page.waitForFunction(() => window.__calls.some((c) => c.cmd === "theme_export"));
  const exported = (await calls(page, "theme_export"))[0].args;
  assert(JSON.parse(exported.text).name === "Ocean" && exported.name === "ocean.json", JSON.stringify(exported));
  // Delete the one in use: back to Minimal.
  await page.getByRole("button", { name: "Delete theme Ocean" }).click();
  await page.getByRole("button", { name: "Delete", exact: true }).click();
  await page.waitForFunction(() => document.querySelector('input[value="minimal"]')?.checked);
  assert((await calls(page, "theme_delete"))[0].args.id === "ocean", "deleted the file");
  assert(errors.length === 0, errors.join("\n"));
});

test("Theme addons still style tend on top of the theme", async () => {
  const { page } = await open([{ manifest: manifest("midnight", { styles: "theme.css" }), granted: [], css: ":root { --bg: #0f1424; }" }]);
  assert(await bodyStyle(page, "backgroundColor") === "rgb(15, 20, 36)", "addon color");
  await openAppearance(page);
  await page.getByLabel("Paper").check();
  assert(await bodyStyle(page, "backgroundColor") === "rgb(15, 20, 36)", "addon CSS still wins over the theme");
  assert(await bodyStyle(page, "fontFamily").then((f) => f.includes("Georgia")), "the theme's font still applies");
  await page.getByText("Also on in this profile: midnight").waitFor();
});

test("A damaged appearance or theme file doesn't stop tend", async () => {
  const page = await browser.newPage();
  const errors = [];
  page.on("pageerror", (e) => errors.push(String(e)));
  await page.addInitScript(() => {
    window.__appearance = "{ nope";
    window.__themes = [{ id: "broken", text: "{" }, { id: "odd", text: JSON.stringify({ name: "No version" }) },
      { id: "fine", text: JSON.stringify({ tend_theme: 1, name: "Fine", density: "wide" }) }];
  });
  await page.addInitScript(mock);
  await page.goto(`http://localhost:${PORT}/`);
  await startOnToday(page);
  await openAppearance(page);
  await page.getByText("Your appearance settings couldn't be read").waitFor();
  const text = await page.locator("main").innerText();
  assert(text.includes("broken.json") && text.includes("odd.json") && text.includes("1 part of this file couldn't be used"), text);
  assert(await page.locator('input[value="minimal"]').isChecked(), "falls back to Minimal");
  assert(errors.length === 0, errors.join("\n"));
});

for (const scheme of ["light", "dark"]) {
  test(`The Appearance page passes an accessibility check (${scheme})`, async () => {
    const { page } = await open([], { colorScheme: scheme, reducedMotion: "reduce", viewport: { width: 1200, height: 900 } });
    await openAppearance(page);
    await page.getByText(`Theme colors for ${scheme} mode`).click();
    await page.getByLabel("One color everywhere").check();
    const problems = await axeProblems(page);
    assert(problems.length === 0, problems.join(" | "));
    for (const theme of ["Paper", "Slate", "High contrast"]) {
      await page.getByLabel(theme).check();
      const p = await axeProblems(page);
      assert(p.length === 0, `${theme}: ${p.join(" | ")}`);
    }
  });
}

test("On a phone the Appearance page is easy to tap and the sidebar can open from the right", async () => {
  const { page } = await open([], { viewport: { width: 390, height: 800 }, hasTouch: true, isMobile: true });
  await page.getByRole("button", { name: "Menu" }).click();
  await openAppearance(page);
  const small = await page.evaluate(() => [...document.querySelectorAll("main button, main select, main input:not([type=radio]):not([type=checkbox]), main label.check, main .choice-option, main .theme-pick")]
    .map((el) => [el.getAttribute("aria-label") || el.textContent.trim().slice(0, 20) || el.className, el.getBoundingClientRect()])
    .filter(([, r]) => r.width && r.height < 44).map(([n, r]) => `${n} ${Math.round(r.height)}`));
  assert(small.length === 0, small.join(", "));
  await page.getByLabel("Right", { exact: true }).check();
  await page.getByRole("button", { name: "Menu" }).click();
  await page.waitForTimeout(300);
  const box = await page.locator(".sidebar").boundingBox();
  assert(box.x + box.width >= 389 && box.x > 50, `the menu should slide in from the right: ${JSON.stringify(box)}`);
  const menu = await page.getByRole("button", { name: "Menu" }).boundingBox();
  assert(menu.x > 300, "menu button on the right");
});

// ---- Accessibility on every screen ----

/** Open each dialog tend has, check it, and close it. */
const DIALOGS = [
  ["settings", async (p) => p.getByRole("button", { name: "Settings", exact: true }).click()],
  ["addons", async (p) => { await p.getByRole("button", { name: "Settings", exact: true }).click(); await p.getByRole("button", { name: "Manage addons…" }).click(); }],
  ["reminders", async (p) => p.getByRole("button", { name: /^Reminders/ }).click()],
  ["new list", async (p) => p.getByRole("button", { name: "New list" }).click()],
  ["new filter", async (p) => p.getByRole("button", { name: "New filter" }).click()],
  ["new profile", async (p) => p.getByLabel("Profile", { exact: true }).selectOption("__new")],
  ["edit task", async (p) => p.locator(".task-body", { hasText: "Water plants" }).click()],
  ["templates", async (p) => p.getByRole("button", { name: "Templates" }).click()],
  ["new event", async (p) => { await p.getByRole("button", { name: "Calendar" }).click(); await p.getByRole("button", { name: "New event" }).click(); }],
  ["calendar file", async (p) => { await p.getByRole("button", { name: "Calendar" }).click(); await p.getByRole("button", { name: "Import / export" }).click(); }],
  ["new habit", async (p) => { await p.getByRole("button", { name: "Habits" }).click(); await p.getByRole("button", { name: "New habit" }).click(); }],
  ["archived habits", async (p) => { await p.getByRole("button", { name: "Habits" }).click(); await p.getByRole("button", { name: "Archived…" }).click(); }],
  ["new goal", async (p) => { await p.getByRole("button", { name: "Goals", exact: true }).click(); await p.getByRole("button", { name: "New goal" }).click(); }],
  ["focus settings", async (p) => { await p.getByRole("button", { name: "Time", exact: true }).click(); await p.getByRole("button", { name: "Focus settings…" }).click(); }],
  ["customize insights", async (p) => { await p.getByRole("button", { name: "Insights", exact: true }).click(); await p.getByRole("button", { name: "Customize…" }).click(); }],
  ["save as theme", async (p) => { await openAppearance(p); await p.getByRole("button", { name: "Save as theme…" }).click(); }],
  ["reset appearance", async (p) => { await openAppearance(p); await p.getByRole("button", { name: "Reset to default" }).click(); }],
];

for (const scheme of ["light", "dark"]) {
  test(`Every dialog passes an accessibility check (${scheme})`, async () => {
    const problems = [];
    for (const [name, show] of DIALOGS) {
      const { page, errors } = await open([], { colorScheme: scheme, reducedMotion: "reduce", viewport: { width: 1200, height: 800 } });
      try {
        await show(page);
        await page.locator("dialog[open]").last().waitFor();
        problems.push(...(await axeProblems(page, "dialog[open]")).map((x) => `${name}: ${x}`));
        // Escape closes it and gives the keyboard back to the page.
        const before = await page.locator("dialog[open]").count();
        await page.keyboard.press("Escape");
        await page.waitForFunction((n) => document.querySelectorAll("dialog[open]").length === n - 1, before, { timeout: 2000 })
          .catch(() => problems.push(`${name}: Escape didn't close it`));
        problems.push(...errors.map((e) => `${name}: ${e}`));
      } catch (e) {
        problems.push(`${name}: ${e.message.split("\n")[0]}`);
      }
      await page.close();
    }
    assert(problems.length === 0, problems.join("\n"));
  });
}

/** Visit each main view, calling `check(name)` on each. `menu` opens the sidebar first (phones). */
async function eachView(page, check, menu = false) {
  const go = async (name, ready) => {
    if (menu) await page.getByRole("button", { name: "Menu" }).click();
    await page.locator(".sidebar").getByRole("button", { name, exact: true }).click();
    await ready();
    await check(name);
  };
  await check("Today");
  await go("Dashboard", () => page.waitForFunction(() => document.querySelectorAll(".widget").length > 0 && !document.querySelector(".widget.loading")));
  await go("Upcoming", () => page.getByRole("heading", { name: "Upcoming" }).waitFor());
  await go("All tasks", () => page.getByLabel("Sort by").waitFor());
  await go("Calendar", () => page.getByRole("button", { name: "Month" }).waitFor());
  await page.getByRole("button", { name: "Week" }).click();
  await check("Calendar week");
  await page.getByRole("button", { name: "Agenda" }).click();
  await page.locator(".agenda").waitFor();
  await check("Calendar agenda");
  await go("Habits", () => page.locator(".habit").first().waitFor());
  await go("Goals", () => page.locator(".goal-card").first().waitFor());
  await page.locator(".goal-card-body").first().click();
  await page.getByRole("region", { name: "Milestones" }).waitFor();
  await check("Goal");
  await go("Notes", () => page.locator(".note-row").first().waitFor());
  await page.locator(".note-row-body").first().click();
  await page.locator(".markdown").waitFor();
  await check("Note");
  await go("Time", () => page.locator(".time-entry").first().waitFor());
  await go("Insights", () => page.locator(".tile").first().waitFor());
  await go("Assistant", () => page.getByRole("heading", { name: "Assistant" }).waitFor());
  if (menu) await page.getByRole("button", { name: "Menu" }).click();
  await openAppearance(page);
  await check("Appearance");
}

for (const scheme of ["light", "dark"]) {
  test(`On a phone every view passes an accessibility check (${scheme})`, async () => {
    const { page, errors } = await open([], { colorScheme: scheme, reducedMotion: "reduce", viewport: { width: 390, height: 800 }, hasTouch: true, isMobile: true });
    const problems = [];
    await eachView(page, async (name) => problems.push(...(await axeProblems(page)).map((x) => `${name}: ${x}`)), true);
    assert(problems.length === 0, problems.join("\n"));
    assert(errors.length === 0, errors.join("\n"));
  });
}

for (const [width, height] of [[1200, 800], [390, 800], [320, 700]]) {
  test(`With the largest text and Roomy spacing nothing spills off a ${width}px screen`, async () => {
    const phone = width < 720;
    const page = await browser.newPage({ viewport: { width, height }, ...(phone ? { hasTouch: true, isMobile: true } : {}) });
    const errors = [];
    page.on("pageerror", (e) => errors.push(String(e)));
    await page.addInitScript(() => { window.__appearance = JSON.stringify({ base: "minimal", changes: { font: { size: 22 }, density: "roomy" } }); });
    await page.addInitScript(mock);
    await page.goto(`http://localhost:${PORT}/`);
    await startOnToday(page);
    assert(await bodyStyle(page, "fontSize") === "22px", "22px text");
    const problems = [];
    await eachView(page, async (name) => {
      const spill = await page.evaluate(() => {
        const out = [];
        const doc = document.scrollingElement;
        if (doc.scrollWidth > innerWidth + 1) out.push(`page is ${doc.scrollWidth}px wide`);
        const main = document.querySelector("main");
        // The calendar's grids scroll on their own; everything else must fit.
        for (const el of main.querySelectorAll("button, input, select, textarea, h1, h2, p, label")) {
          const r = el.getBoundingClientRect();
          if (!r.width || el.closest(".month, .time-grid, [hidden]")) continue;
          if (r.right > main.getBoundingClientRect().right + 1 || r.left < main.getBoundingClientRect().left - 1) {
            out.push(`${el.tagName.toLowerCase()} "${(el.getAttribute("aria-label") || el.textContent).trim().slice(0, 30)}" sticks out`);
          }
        }
        return [...new Set(out)].slice(0, 5);
      });
      problems.push(...spill.map((x) => `${name}: ${x}`));
    }, phone);
    assert(problems.length === 0, problems.join("\n"));
    assert(errors.length === 0, errors.join("\n"));
  });
}

// ---- Keyboard ----

const focused = (page) => page.evaluate(() => {
  const a = document.activeElement;
  return `${a.tagName.toLowerCase()}|${(a.getAttribute("aria-label") || a.textContent || "").trim()}`;
});

test("The keyboard stays where it was when the page redraws", async () => {
  const { page, errors } = await open();
  // The first Tab reaches the skip link, which jumps to the page.
  await page.keyboard.press("Tab");
  assert(await focused(page) === "a|Skip to main content", await focused(page));
  await page.keyboard.press("Enter");
  assert(await page.evaluate(() => document.activeElement.id) === "main", "skip link moves to the page");
  // A nav item keeps the keyboard after it opens its view, and says it's the current page.
  await page.getByRole("button", { name: "Calendar" }).focus();
  await page.keyboard.press("Enter");
  await page.getByRole("button", { name: "Month" }).waitFor();
  assert(await focused(page) === "button|Calendar", await focused(page));
  assert(await page.getByRole("button", { name: "Calendar" }).getAttribute("aria-current") === "page", "aria-current");
  assert(await page.title() === "December 2026 · tend" || (await page.title()).endsWith(" · tend"), await page.title());
  await page.getByRole("button", { name: "Today", exact: true }).first().focus();
  await page.keyboard.press("Enter");
  await page.getByRole("heading", { name: "Today" }).waitFor();
  assert(await page.title() === "Today · tend", await page.title());
  // Completing a task keeps the keyboard on its checkbox.
  await page.getByLabel("Complete Water plants").focus();
  await page.keyboard.press("Space");
  await page.waitForFunction(() => window.__calls.some((c) => c.cmd === "task_complete"));
  await page.waitForTimeout(200);
  assert((await focused(page)).startsWith("input|"), `after completing: ${await focused(page)}`);
  // Closing a task's dialog with Escape gives the keyboard back to the task.
  await page.locator(".task-body", { hasText: "Answer email" }).focus();
  await page.keyboard.press("Enter");
  await page.locator("dialog[open]").waitFor();
  await page.keyboard.press("Escape");
  await page.waitForTimeout(200);
  assert((await focused(page)).startsWith("button|Answer email"), `after the dialog: ${await focused(page)}`);
  assert(errors.length === 0, errors.join("\n"));
});

test("Calendar items move with Alt and the arrow keys", async () => {
  const { page } = await open();
  await page.getByRole("button", { name: "Calendar" }).click();
  await page.getByRole("button", { name: "Day", exact: true }).click();
  await gridSettled(page, 1);
  const block = page.locator(".day-col .cal-item.timed", { hasText: "Write report" });
  await block.focus();
  await page.keyboard.press("Alt+ArrowDown");
  await page.getByText('Moved "Write report".').waitFor();
  const [down] = await calls(page, "task_update");
  assert(down.args.input.start.endsWith("T14:15"), `15 minutes later: ${down.args.input.start}`);
  await page.waitForTimeout(150);
  assert((await focused(page)).includes("Write report"), `keyboard stays on the item: ${await focused(page)}`);
  await page.keyboard.press("Alt+ArrowRight");
  await page.waitForFunction(() => window.__calls.filter((c) => c.cmd === "task_update").length === 2);
  const right = (await calls(page, "task_update"))[1].args.input.start;
  const want = new Date(); want.setDate(want.getDate() + 1);
  assert(right.startsWith(`${want.getFullYear()}-${String(want.getMonth() + 1).padStart(2, "0")}-${String(want.getDate()).padStart(2, "0")}`), `a day later: ${right}`);
  assert(await block.getAttribute("aria-keyshortcuts").then((k) => k.includes("Alt+ArrowLeft")), "the shortcut is announced");
});

test("The command bar finds views, actions and settings, all from the keyboard", async () => {
  const { page, errors } = await open();
  await page.keyboard.press("Control+k");
  const bar = page.getByRole("combobox", { name: "Type a command or search" });
  await bar.waitFor();
  assert(await bar.evaluate((el) => el === document.activeElement), "the bar has the keyboard");
  await bar.fill("cal");
  const first = page.locator(".command-list [role=option]").first();
  assert((await first.innerText()).startsWith("Calendar"), await first.innerText());
  assert(await first.getAttribute("aria-selected") === "true", "first is chosen");
  assert(await bar.getAttribute("aria-activedescendant") === await first.getAttribute("id"), "screen readers follow the choice");
  await page.keyboard.press("Enter");
  await page.getByRole("button", { name: "Month" }).waitFor();
  assert(await page.locator("dialog[open]").count() === 0, "the bar closes");
  // Arrows choose; a typed phrase can become a task.
  await page.keyboard.press("Control+k");
  await bar.fill("buy milk");
  await page.keyboard.press("ArrowDown");
  const chosen = page.locator("[role=option][aria-selected=true]");
  assert((await chosen.innerText()).startsWith('Add task "buy milk"'), await chosen.innerText());
  await page.keyboard.press("Enter");
  await page.getByRole("heading", { name: "New task" }).waitFor();
  assert(await page.getByLabel("Title").inputValue() === "buy milk", "title filled in");
  await page.keyboard.press("Escape");
  // Nothing else matches: searching and adding are still offered.
  await page.keyboard.press("Control+k");
  await bar.fill("zzzz qqq");
  const left = await page.locator(".command-list [role=option]").allInnerTexts();
  assert(left.length === 2 && left[0].startsWith('Search for "zzzz qqq"'), left.join(" / "));
  await page.keyboard.press("Escape");
  assert(await page.locator("dialog[open]").count() === 0, "Escape closes the bar");
  // Appearance from the bar.
  await page.keyboard.press("Control+k");
  await bar.fill("dark mode");
  await page.keyboard.press("Enter");
  await page.waitForFunction(() => document.documentElement.dataset.mode === "dark");
  // The button opens it too.
  await page.getByRole("button", { name: "Commands" }).click();
  await bar.waitFor();
  await bar.fill("paper");
  await page.keyboard.press("Enter");
  await page.waitForFunction(() => getComputedStyle(document.body).fontFamily.includes("Georgia"));
  assert(errors.length === 0, errors.join("\n"));
});

test("Shortcuts: new task, text size and the list of shortcuts", async () => {
  const { page } = await open();
  await page.keyboard.press("Control+n");
  await page.getByRole("heading", { name: "New task" }).waitFor();
  await page.keyboard.press("Escape");
  await page.keyboard.press("Control+=");
  await page.keyboard.press("Control+=");
  assert(await bodyStyle(page, "fontSize") === "16px", await bodyStyle(page, "fontSize"));
  await page.keyboard.press("Control+-");
  assert(await bodyStyle(page, "fontSize") === "15px", await bodyStyle(page, "fontSize"));
  await page.keyboard.press("Control+0");
  assert(await bodyStyle(page, "fontSize") === "14px", await bodyStyle(page, "fontSize"));
  // The text size change is said out loud.
  await page.waitForFunction(() => [...document.querySelectorAll("[role=status]")].some((s) => s.textContent.includes("Text size 14")));
  await page.keyboard.press("Control+k");
  await page.locator(".command-input").fill("keyboard");
  await page.keyboard.press("Enter");
  await page.getByRole("heading", { name: "Keyboard shortcuts" }).waitFor();
  assert(await page.locator("dialog[open] kbd", { hasText: "Ctrl+K" }).count() === 1, "lists Ctrl+K");
});

for (const scheme of ["light", "dark"]) {
  test(`The command bar passes an accessibility check (${scheme})`, async () => {
    const { page } = await open([], { colorScheme: scheme, reducedMotion: "reduce" });
    await page.keyboard.press("Control+k");
    await page.locator(".command-input").fill("new");
    const problems = await axeProblems(page, "dialog[open]");
    assert(problems.length === 0, problems.join(" | "));
  });
}

test("Commands come from every part of the app and are ranked by title", async () => {
  const { page } = await open();
  const r = await page.evaluate(async () => {
    const c = await import("/src/commands.ts");
    c.registerCommands("test", (q) => [{ id: "t1", title: "Water the garden", group: "Test", keywords: "plants", run() {} }, ...(q ? [{ id: "t2", title: `Echo ${q}`, group: "Test", run() {} }] : [])]);
    const titles = (q) => c.findCommands(q).map((x) => x.title);
    return { plants: titles("plants"), water: titles("wat")[0], echo: titles("hello").includes("Echo hello"), all: c.allCommands().length };
  });
  assert(r.plants.includes("Water the garden"), "keywords find it");
  assert(r.water === "Water the garden", `title start ranks first: ${r.water}`);
  assert(r.echo, "commands can depend on what's typed");
  assert(r.all > 25, `the app registers its commands: ${r.all}`);
});

// ---- Dashboard ----

async function openDashboard(init = () => {}, arg = null, pageOptions = {}) {
  const page = await browser.newPage(pageOptions);
  const errors = [];
  page.on("pageerror", (e) => errors.push(String(e)));
  await page.addInitScript(init, arg);
  await page.addInitScript(mock);
  await page.goto(`http://localhost:${PORT}/`);
  await page.getByRole("heading", { name: "Dashboard" }).waitFor();
  await dashboardReady(page);
  return { page, errors };
}

const dashboardReady = (page) => page.waitForFunction(() =>
  document.querySelectorAll(".widget").length > 0 && !document.querySelector(".widget.loading"));
const widget = (page, name) => page.getByRole("region", { name, exact: true });
const savedDashboard = (page) => page.evaluate(() => JSON.parse(localStorage.getItem("__mock.layout") ?? "{}").desktop?.dashboard ?? null);

test("tend opens to the Dashboard, with widgets showing the day", async () => {
  const { page, errors } = await openDashboard();
  assert(await page.title() === "Dashboard · tend", await page.title());
  assert(await page.locator(".sidebar").getByRole("button", { name: "Dashboard" }).getAttribute("aria-current") === "page", "Dashboard is current");
  const names = await page.locator(".widget h2").allInnerTexts();
  assert(JSON.stringify(names) === JSON.stringify(["Quick add", "Today's tasks", "Next 7 days", "Habits", "Timer", "Month"]), names.join(", "));
  await widget(page, "Today's tasks").getByRole("button", { name: "Water plants" }).waitFor();
  await widget(page, "Habits").getByLabel("Done today: Stretch").waitFor();
  await widget(page, "Timer").getByRole("button", { name: "Start focus" }).waitFor();
  assert(await widget(page, "Month").locator("[aria-current=date]").count() === 1, "today is marked");
  for (const scheme of ["light", "dark"]) {
    await page.emulateMedia({ colorScheme: scheme });
    const problems = await axeProblems(page);
    assert(problems.length === 0, `${scheme}: ${problems.join("\n")}`);
  }
  assert(errors.length === 0, errors.join("; "));
});

test("Widgets are added, resized, moved, set up and removed, and the Dashboard is kept", async () => {
  const { page, errors } = await openDashboard();
  await page.getByRole("button", { name: "Add widget" }).click();
  const picker = page.locator("dialog[open]");
  for (const name of ["Quick add", "Today's tasks", "Upcoming events", "Month", "Habits", "Timer", "Goals", "Pinned note", "Insights chart"]) {
    await picker.getByRole("radio", { name: new RegExp(`^${name}`) }).waitFor();
  }
  await picker.getByLabel(/^Goals/).check();
  await picker.getByRole("button", { name: "Add" }).click();
  await widget(page, "Goals").waitFor();
  assert(await page.evaluate(() => document.activeElement?.closest(".widget")?.dataset.widget) === "goals", "the keyboard goes to the new widget");
  let saved = await savedDashboard(page);
  assert(saved.length === 7 && saved[6].type === "goals", JSON.stringify(saved));

  // Wide, and first.
  await widget(page, "Goals").getByRole("button", { name: "Options for Goals" }).click();
  const d = page.locator("dialog[open]");
  await d.getByLabel("Wide").check();
  await d.getByLabel("Place on the Dashboard").selectOption("0");
  await d.getByRole("button", { name: "Save" }).click();
  await page.waitForFunction(() => document.querySelector(".widget")?.dataset.widget === "goals");
  assert(await page.locator(".widget").first().evaluate((el) => el.classList.contains("size-l")), "wide");
  saved = await savedDashboard(page);
  assert(saved[0].type === "goals" && saved[0].size === "l", JSON.stringify(saved[0]));

  // Settings: upcoming events over 14 days.
  await widget(page, "Next 7 days").getByRole("button", { name: "Options for Next 7 days" }).click();
  await d.getByLabel("Show events in the next").selectOption("14");
  await d.getByRole("button", { name: "Save" }).click();
  await widget(page, "Next 14 days").waitFor();

  // Remove, then Undo.
  await widget(page, "Timer").getByRole("button", { name: "Options for Timer" }).click();
  await d.getByRole("button", { name: "Remove" }).click();
  await page.waitForFunction(() => !document.querySelector('[data-widget="timer"]'));
  await page.getByRole("button", { name: "Undo" }).click();
  await widget(page, "Timer").waitFor();

  // Kept after a restart.
  await page.reload();
  await page.getByRole("heading", { name: "Dashboard" }).waitFor();
  await dashboardReady(page);
  const names = await page.locator(".widget h2").allInnerTexts();
  assert(names[0] === "Goals" && names.includes("Next 14 days") && names.includes("Timer"), names.join(", "));
  assert(errors.length === 0, errors.join("; "));
});

const layoutOf = (...dashboard) => JSON.stringify({ tend_layout: 1, desktop: { dashboard } });

test("A widget that fails shows what went wrong, and the others still work", async () => {
  const { page, errors } = await openDashboard((l) => { window.__layout = l; window.__fail = ["stats"]; },
    layoutOf({ id: "chart", type: "insights", size: "m", config: {} }, { id: "today", type: "today", size: "s", config: {} }));
  const chart = widget(page, "Tasks done, last 7 days");
  await chart.getByText("This widget couldn't load.").waitFor();
  await chart.getByText("Test failure in stats").waitFor();
  await widget(page, "Today's tasks").getByRole("button", { name: "Water plants" }).waitFor();
  await page.evaluate(() => { window.__fail = []; });
  await chart.getByRole("button", { name: "Try again" }).click();
  await chart.locator(".plot").waitFor();
  assert(await chart.getByText("This widget couldn't load.").count() === 0, "error gone");
  assert(errors.length === 0, errors.join("; "));
});

test("A widget is only drawn again when what it shows changed", async () => {
  const { page, errors } = await openDashboard(() => { window.__keepCreated = true; });
  await page.evaluate(() => { for (const w of document.querySelectorAll(".widget")) w.__mark = true; });
  const input = widget(page, "Quick add").getByLabel("Add a task");
  await input.fill("Buy milk #home");
  await input.press("Enter");
  await widget(page, "Today's tasks").getByRole("button", { name: "Buy milk" }).waitFor();
  const kept = await page.evaluate(() => Object.fromEntries([...document.querySelectorAll(".widget")].map((w) => [w.dataset.widget, !!w.__mark])));
  assert(!kept.today, "Today's tasks changed, so it is drawn again");
  assert(kept.timer && kept.habits && kept["quick-add"], JSON.stringify(kept));
  // Quick add: due today, the box is empty and keeps the keyboard.
  const made = (await calls(page, "task_create")).pop().args.input;
  assert(made.title === "Buy milk" && made.tags[0] === "home" && made.due === await page.evaluate(() => { const d = new Date(); const p = (n) => String(n).padStart(2, "0"); return `${d.getFullYear()}-${p(d.getMonth() + 1)}-${p(d.getDate())}`; }), JSON.stringify(made));
  assert(await input.inputValue() === "", "emptied");
  assert(await page.evaluate(() => document.activeElement?.getAttribute("aria-label")) === "Add a task", "keyboard stays in the box");
  assert(errors.length === 0, errors.join("; "));
});

test("The month widget pages through months and opens a day in the calendar", async () => {
  const { page, errors } = await openDashboard();
  const month = widget(page, "Month");
  const title = () => month.locator(".mini-month-title").innerText();
  const now = await title();
  await month.getByRole("button", { name: "Next month" }).click();
  await page.waitForFunction((t) => document.querySelector(".mini-month-title")?.textContent !== t, now);
  assert(await month.locator("[aria-current=date]").count() === 0, "today isn't in next month");
  await month.getByRole("button", { name: "Previous month" }).click();
  await page.waitForFunction((t) => document.querySelector(".mini-month-title")?.textContent === t, now);
  await month.locator("[aria-current=date]").click();
  await page.locator(".sidebar").getByRole("button", { name: "Calendar" }).and(page.locator("[aria-current=page]")).waitFor();
  await page.getByRole("button", { name: "Day", exact: true }).and(page.locator(".active, [aria-pressed=true]")).waitFor();
  assert(errors.length === 0, errors.join("; "));
});

test("A damaged Dashboard file and widgets from a missing addon don't break the Dashboard", async () => {
  const { page, errors } = await openDashboard((l) => { window.__layout = l; }, layoutOf(
    { id: "a", type: "timer", size: "huge", config: [] }, { id: "a", type: "habits" }, { type: "today" }, "junk",
    { id: "x", type: "addon:weather:now", size: "s", config: {} }));
  const names = await page.locator(".widget h2").allInnerTexts();
  assert(JSON.stringify(names) === JSON.stringify(["Timer", "Widget not available"]), names.join(", "));
  assert(await page.locator('[data-widget="timer"]').evaluate((el) => el.classList.contains("size-s")), "unknown size becomes small");
  const missing = widget(page, "Widget not available");
  await missing.getByText("comes from an addon that is off or removed").waitFor();
  await missing.getByRole("button", { name: "Options for Widget not available" }).click();
  await page.locator("dialog[open]").getByRole("button", { name: "Remove" }).click();
  await page.waitForFunction(() => document.querySelectorAll(".widget").length === 1);
  const saved = await savedDashboard(page);
  assert(saved.length === 1 && saved[0].id === "a", JSON.stringify(saved));
  assert(errors.length === 0, errors.join("; "));
});

test("The Dashboard can be reset, and the start page changed, from the command bar and Appearance", async () => {
  const { page, errors } = await openDashboard((l) => { window.__layout = l; }, layoutOf({ id: "t", type: "timer", size: "s", config: {} }));
  await page.keyboard.press("Control+k");
  await page.keyboard.type("reset the dash");
  await page.keyboard.press("Enter");
  await page.waitForFunction(() => document.querySelectorAll(".widget").length === 6);
  await page.getByRole("button", { name: "Undo" }).click();
  await page.waitForFunction(() => document.querySelectorAll(".widget").length === 1);
  // Opening to Today instead.
  await openAppearance(page);
  await page.locator("select[name=start]").selectOption("today");
  await page.waitForTimeout(400);
  await page.reload();
  await page.getByRole("heading", { name: "Today" }).waitFor();
  assert(errors.length === 0, errors.join("; "));
});

test("On a phone the Dashboard is one column with big enough targets", async () => {
  const { page, errors } = await openDashboard(() => {}, null, { viewport: { width: 390, height: 844 }, isMobile: true, hasTouch: true });
  const lefts = await page.locator(".widget").evaluateAll((els) => [...new Set(els.map((e) => Math.round(e.getBoundingClientRect().left)))]);
  assert(lefts.length === 1, `one column: ${lefts}`);
  const overflow = await page.evaluate(() => document.documentElement.scrollWidth > innerWidth);
  assert(!overflow, "nothing spills sideways");
  // A checkbox counts by the label around it, which takes the tap.
  const small = await page.locator(".widget button:visible, .widget input:visible").evaluateAll((els) => els
    .filter((e) => !e.closest(".mini-month"))
    .map((e) => (e.type === "checkbox" && e.closest("label")) || e)
    .map((e) => [e.getAttribute("aria-label") ?? e.textContent, e.getBoundingClientRect().height])
    .filter(([, hgt]) => hgt < 44));
  assert(small.length === 0, JSON.stringify(small));
  assert(errors.length === 0, errors.join("; "));
});

// ---- Edit mode ----

const editing = (page) => page.evaluate(() => document.documentElement.hasAttribute("data-editing"));
const savedLayout = (page) => page.evaluate(() => JSON.parse(localStorage.getItem("__mock.layout") ?? "{}").desktop ?? {});
const widgetOrder = (page) => page.locator(".dash-grid [data-widget-id]").evaluateAll((els) => els.map((e) => e.dataset.widgetId));

test("Edit mode turns on and off with the pencil and Ctrl+E, and widgets don't react while editing", async () => {
  const { page, errors } = await openDashboard();
  const pencil = page.locator(".sidebar .pencil");
  assert(await pencil.getAttribute("aria-pressed") === "false", "off at first");
  await page.keyboard.press("Control+e");
  await page.getByRole("toolbar", { name: "Editing the layout" }).waitFor();
  assert(await editing(page), "on");
  assert(await pencil.getAttribute("aria-pressed") === "true", "pressed");
  // A widget's insides are inert: its checkbox can't be reached or ticked.
  assert(await widget(page, "Today's tasks").locator(".widget-body").evaluate((b) => b.inert), "inert while editing");
  for (const scheme of ["light", "dark"]) {
    await page.emulateMedia({ colorScheme: scheme });
    const problems = await axeProblems(page);
    assert(problems.length === 0, `${scheme}: ${problems.join("\n")}`);
  }
  await page.getByRole("toolbar", { name: "Editing the layout" }).getByRole("button", { name: "Done" }).click();
  await page.waitForFunction(() => !document.querySelector(".edit-bar"));
  assert(!(await editing(page)), "off");
  await widget(page, "Today's tasks").getByLabel("Complete Water plants").check();
  await page.waitForFunction(() => window.__calls.some((c) => c.cmd === "task_complete"));
  await pencil.click();
  await page.locator(".edit-bar").waitFor();
  await pencil.click();
  await page.waitForFunction(() => !document.querySelector(".edit-bar"));
  assert(errors.length === 0, errors.join("; "));
});

test("In Edit mode widgets move, resize and go away from the keyboard, and Undo steps back", async () => {
  const { page, errors } = await openDashboard();
  await page.keyboard.press("Control+e");
  await page.locator(".edit-bar").waitFor();
  const timer = page.locator('.dash-grid [data-widget-id="timer"]');
  await timer.focus();
  await page.keyboard.press("ArrowLeft");
  await page.waitForFunction(() => document.querySelectorAll(".dash-grid [data-widget-id]")[3]?.dataset.widgetId === "timer");
  assert(await page.evaluate(() => document.activeElement?.dataset.widgetId) === "timer", "the keyboard stays on the widget");
  assert((await savedLayout(page)).dashboard.map((w) => w.id).join() === "quick-add,today,upcoming,timer,habits,month", "saved");
  await page.keyboard.press("Shift+ArrowRight");
  await page.waitForFunction(() => document.querySelector('[data-widget-id="timer"]')?.classList.contains("size-m"));
  await page.keyboard.press("Delete");
  await page.waitForFunction(() => !document.querySelector('[data-widget-id="timer"]'));
  // The buttons do the same.
  await page.getByRole("button", { name: "Move Month earlier" }).click();
  await page.waitForFunction(() => [...document.querySelectorAll(".dash-grid [data-widget-id]")].map((e) => e.dataset.widgetId).join() === "quick-add,today,upcoming,month,habits");
  const bar = page.getByRole("toolbar", { name: "Editing the layout" });
  for (let i = 0; i < 4; i++) await bar.getByRole("button", { name: "Undo" }).click();
  await page.waitForFunction(() => [...document.querySelectorAll(".dash-grid [data-widget-id]")].map((e) => e.dataset.widgetId).join() === "quick-add,today,upcoming,habits,timer,month");
  assert(await bar.getByRole("button", { name: "Undo" }).isDisabled(), "nothing left to undo");
  // Back to the start: no Dashboard of its own in the file, so the default one.
  assert((await savedLayout(page)).dashboard === undefined, "undo is saved");
  assert(errors.length === 0, errors.join("; "));
});

test("Widgets move and resize by dragging, with a mouse or a finger", async () => {
  const { page, errors } = await openDashboard(() => {}, null, { hasTouch: true });
  await page.keyboard.press("Control+e");
  await page.locator(".edit-bar").waitFor();
  // Mouse: drag Month's heading onto the start of the first widget.
  const from = await page.locator('[data-widget-id="month"] .widget-head h2').boundingBox();
  const to = await page.locator('[data-widget-id="quick-add"]').boundingBox();
  await page.mouse.move(from.x + 10, from.y + 5);
  await page.mouse.down();
  await page.mouse.move(to.x + 20, to.y + 10, { steps: 8 });
  await page.mouse.up();
  await page.waitForFunction(() => document.querySelector(".dash-grid [data-widget-id]")?.dataset.widgetId === "month");
  assert(!(await page.locator("dialog[open]").count()), "the end of a drag isn't a click");
  // Mouse: drag Habits' corner across the row to make it wide.
  const habits = page.locator('[data-widget-id="habits"]');
  await habits.evaluate((el) => el.scrollIntoView({ block: "center" }));
  const corner = await habits.locator(".resize-handle").boundingBox();
  const grid = await page.locator(".dash-grid").boundingBox();
  await page.mouse.move(corner.x + 5, corner.y + 5);
  await page.mouse.down();
  await page.mouse.move(grid.x + grid.width - 4, corner.y + 5, { steps: 6 });
  await page.mouse.up();
  await page.waitForFunction(() => document.querySelector('[data-widget-id="habits"]')?.classList.contains("size-l"));
  // Finger: drag Timer before Today's tasks.
  await page.locator('[data-widget-id="today"]').evaluate((el) => el.scrollIntoView({ block: "start" }));
  const cdp = await page.context().newCDPSession(page);
  const t = await page.locator('[data-widget-id="timer"] .widget-head h2').boundingBox();
  const target = await page.locator('[data-widget-id="today"]').boundingBox();
  const touch = (type, x, y) => cdp.send("Input.dispatchTouchEvent", { type, touchPoints: type === "touchEnd" ? [] : [{ x, y }] });
  await touch("touchStart", t.x + 10, t.y + 5);
  for (let i = 1; i <= 8; i++) await touch("touchMove", t.x + 10 + ((target.x + 15 - t.x - 10) * i) / 8, t.y + 5 + ((target.y + 10 - t.y - 5) * i) / 8);
  await touch("touchEnd");
  await page.waitForFunction(() => {
    const ids = [...document.querySelectorAll(".dash-grid [data-widget-id]")].map((e) => e.dataset.widgetId);
    return ids.indexOf("timer") === ids.indexOf("today") - 1;
  });
  assert(errors.length === 0, errors.join("; "));
});

test("A long press starts Edit mode on a touch screen", async () => {
  const { page, errors } = await openDashboard(() => {}, null, { viewport: { width: 390, height: 844 }, isMobile: true, hasTouch: true });
  const cdp = await page.context().newCDPSession(page);
  const box = await page.locator("main h1").boundingBox();
  await cdp.send("Input.dispatchTouchEvent", { type: "touchStart", touchPoints: [{ x: box.x + 20, y: box.y + 10 }] });
  await page.waitForTimeout(800);
  await cdp.send("Input.dispatchTouchEvent", { type: "touchEnd", touchPoints: [] });
  await page.locator(".edit-bar").waitFor();
  assert(await editing(page), "on after a long press");
  assert(errors.length === 0, errors.join("; "));
});

test("Restyling a kind of element in Edit mode changes all of them, keeps text readable, and Cancel puts it back", async () => {
  const { page, errors } = await openDashboard();
  await page.keyboard.press("Control+e");
  await page.locator(".edit-bar").waitFor();
  await page.locator("main h1").click();
  const d = page.locator("dialog.style-dialog[open]");
  await d.getByRole("heading", { name: "Style: Headings" }).waitFor();
  await page.waitForTimeout(250);
  const styleProblems = await axeProblems(page, "dialog[open]");
  assert(styleProblems.length === 0, styleProblems.join("\n"));
  await d.getByLabel("Font").selectOption("serif");
  await d.getByLabel("Own text color").check();
  await d.locator("input[type=color]").evaluate((el) => { el.value = "#ffee00"; el.dispatchEvent(new Event("input", { bubbles: true })); el.dispatchEvent(new Event("change", { bubbles: true })); });
  await d.getByLabel("Text size").evaluate((el) => { el.value = "130"; el.dispatchEvent(new Event("input", { bubbles: true })); el.dispatchEvent(new Event("change", { bubbles: true })); });
  const h1 = await page.locator("main h1").evaluate((el) => { const s = getComputedStyle(el); return { font: s.fontFamily, size: parseFloat(s.fontSize), color: s.color }; });
  const h2 = await page.locator(".widget-head h2").first().evaluate((el) => getComputedStyle(el).fontFamily);
  assert(/Georgia|serif/i.test(h1.font) && /Georgia|serif/i.test(h2), `serif everywhere: ${h1.font} / ${h2}`);
  assert(h1.size > 22 * 1.25, `bigger: ${h1.size}`);
  const ratio = await ratioOf(page, h1.color, await page.evaluate(() => getComputedStyle(document.body).backgroundColor));
  assert(ratio >= 4.5, `the yellow was darkened to read: ${h1.color} ${ratio}`);
  await d.getByRole("button", { name: "Done" }).click();
  await page.waitForTimeout(400);
  const saved = await page.evaluate(() => JSON.parse(localStorage.getItem("__mock.appearance")).changes.elements);
  assert(saved.headings.font === "serif" && saved.headings.size === 130 && saved.headings.color === "#ffee00", JSON.stringify(saved));
  // Cancel puts back what this box changed.
  await page.locator(".sidebar").click({ position: { x: 100, y: 700 } });
  await page.locator("dialog.style-dialog[open]").getByRole("heading", { name: "Style: Sidebar" }).waitFor();
  await page.locator("dialog.style-dialog[open]").getByLabel("Font").selectOption("mono");
  assert(/mono|Consolas/i.test(await page.locator(".sidebar").evaluate((el) => getComputedStyle(el).fontFamily)), "mono shows at once");
  await page.locator("dialog.style-dialog[open]").getByRole("button", { name: "Cancel" }).click();
  await page.waitForFunction(() => !/mono|Consolas/i.test(getComputedStyle(document.querySelector(".sidebar")).fontFamily));
  // Restyle… in the bar is the keyboard way to every kind.
  await page.getByRole("toolbar", { name: "Editing the layout" }).getByRole("button", { name: "Restyle…" }).click();
  for (const kind of ["Headings", "Sidebar", "Task and habit rows", "Widgets and cards", "Buttons"]) {
    await page.locator("dialog[open]").getByRole("radio", { name: kind }).waitFor();
  }
  await page.locator("dialog[open]").getByRole("button", { name: "Cancel" }).click();
  assert(errors.length === 0, errors.join("; "));
});

test("Element styles in a theme file are checked, and saved with a theme", async () => {
  const { page } = await open();
  const r = await page.evaluate(async () => {
    const t = await import("/src/theme-file.ts");
    const { theme, notes } = t.checkTheme({ tend_theme: 1, elements: {
      headings: { font: "serif", size: 400, color: "#123456", radius: 3 }, buttons: { color: "#ff0000", radius: 99 }, nope: {}, tasks: "x",
    } });
    const resolved = t.resolve(t.layer(t.BUILT_IN.minimal, theme));
    const file = t.toFile(resolved, { name: "Mine" });
    return { theme, notes, css: t.themeCss(resolved, "light"), file: file.elements };
  });
  assert(r.theme.elements.headings.size === 160 && r.theme.elements.headings.font === "serif", JSON.stringify(r.theme));
  assert(r.theme.elements.buttons.radius === 20 && !r.theme.elements.buttons.color, JSON.stringify(r.theme.elements.buttons));
  for (const bit of ["can't have its own roundness", "can't have its own color", "isn't a kind of element", '"elements.tasks" must be an object', "was changed to 160"]) {
    assert(r.notes.some((n) => n.includes(bit)), `note about ${bit}: ${r.notes.join(" | ")}`);
  }
  assert(r.css.includes("main h1, main h2") && r.css.includes("--font-size: 22.4px"), r.css);
  assert(r.file.headings.font === "serif" && r.file.buttons.radius === 20, JSON.stringify(r.file));
});

test("Today is made of blocks that can be added, moved and removed", async () => {
  const { page, errors } = await openDashboard((l) => { window.__layout = l; }, null);
  await page.locator(".sidebar").getByRole("button", { name: "Today", exact: true }).click();
  await page.getByRole("heading", { name: "Today" }).waitFor();
  // Normally Today looks as it always did.
  await page.getByLabel("Add a task").waitFor();
  await page.locator(".task-list").waitFor();
  await page.keyboard.press("Control+e");
  await page.locator(".edit-bar").waitFor();
  await page.getByRole("button", { name: "Add to Today" }).click();
  await page.locator("dialog[open]").getByRole("radio", { name: /^Habits/ }).check();
  await page.locator("dialog[open]").getByRole("button", { name: "Add" }).click();
  await page.locator('.today-blocks [data-widget="habits"]').waitFor();
  await page.locator('.today-blocks [data-widget="habits"]').focus();
  await page.keyboard.press("ArrowUp");
  await page.keyboard.press("ArrowUp");
  await page.waitForFunction(() => document.querySelector(".today-blocks [data-widget-id]")?.dataset.widget === "habits");
  await page.getByRole("button", { name: "Remove Add a task" }).click();
  await page.waitForFunction(() => !document.querySelector('.today-blocks [data-widget="today:quick-add"]'));
  await page.keyboard.press("Control+e");
  await page.waitForFunction(() => !document.querySelector(".edit-bar"));
  await widget(page, "Habits").getByLabel("Done today: Stretch").waitFor();
  assert(await page.getByLabel("Add a task").count() === 0, "quick add removed");
  await page.locator(".task-list").getByText("Water plants").waitFor();
  const today = (await savedLayout(page)).today.map((w) => w.type);
  assert(today.join() === "habits,today:tasks", today.join());
  // The parts can come back.
  await page.keyboard.press("Control+e");
  await page.getByRole("button", { name: "Add to Today" }).click();
  await page.locator("dialog[open]").getByRole("radio", { name: /^Add a task/ }).check();
  await page.locator("dialog[open]").getByRole("button", { name: "Add" }).click();
  await page.locator('.today-blocks [data-widget="today:quick-add"]').waitFor();
  assert(errors.length === 0, errors.join("; "));
});

test("Sidebar views can be reordered, renamed and hidden in Edit mode", async () => {
  const { page, errors } = await openDashboard();
  await page.keyboard.press("Control+e");
  const nav = page.getByRole("navigation", { name: "Views (editing)" });
  await nav.waitFor();
  await nav.locator('[data-nav="calendar"]').focus();
  await page.keyboard.press("ArrowUp");
  await page.waitForFunction(() => document.querySelectorAll(".nav-edit [data-nav]")[3]?.dataset.nav === "calendar" && document.activeElement?.dataset.nav === "calendar");
  await page.keyboard.press("ArrowUp");
  await page.waitForFunction(() => [...document.querySelectorAll(".nav-edit [data-nav]")].map((e) => e.dataset.nav).slice(0, 3).join() === "dashboard,today,calendar");
  assert(await page.evaluate(() => document.activeElement?.dataset.nav) === "calendar", "the keyboard stays on the item");
  await nav.getByRole("button", { name: "Rename Habits" }).click();
  await page.locator("dialog[open]").getByLabel("Name in the sidebar").fill("Routines");
  await page.locator("dialog[open]").getByRole("button", { name: "Rename" }).click();
  await nav.getByText("Routines").waitFor();
  await nav.getByRole("button", { name: "Hide Insights" }).click();
  await page.waitForFunction(() => document.querySelector('[data-nav="insights"] .nav-hide')?.getAttribute("aria-pressed") === "true");
  // Dragging the grip works too.
  const grip = await nav.locator('[data-nav="notes"] .grip').boundingBox();
  const first = await nav.locator('[data-nav="dashboard"]').boundingBox();
  await page.mouse.move(grip.x + 4, grip.y + 4);
  await page.mouse.down();
  await page.mouse.move(grip.x + 4, first.y + 2, { steps: 8 });
  await page.mouse.up();
  await page.waitForFunction(() => document.querySelector(".nav-edit [data-nav]")?.dataset.nav === "notes");
  await page.keyboard.press("Control+e");
  await page.waitForFunction(() => !document.querySelector(".edit-bar"));
  const names = await page.getByRole("navigation", { name: "Views" }).locator(".nav-item").allInnerTexts();
  assert(names.slice(0, 4).join() === "Notes,Dashboard,Today,Calendar", names.join());
  assert(names.includes("Routines") && !names.includes("Habits") && !names.includes("Insights"), names.join());
  // A hidden view is still in the command bar.
  await page.keyboard.press("Control+k");
  await page.keyboard.type("insights");
  await page.keyboard.press("Enter");
  await page.getByRole("heading", { name: "Insights" }).waitFor();
  const saved = (await savedLayout(page)).nav;
  assert(saved.names.habits === "Routines" && saved.hidden.includes("insights") && saved.order[0] === "notes", JSON.stringify(saved));
  assert(errors.length === 0, errors.join("; "));
});

test("Reset in Edit mode puts the layout and styles back, and Undo brings them back", async () => {
  const { page, errors } = await openDashboard((l) => {
    window.__layout = l;
    window.__appearance = JSON.stringify({ base: "minimal", changes: { elements: { headings: { font: "mono" } } } });
  }, JSON.stringify({ tend_layout: 1, desktop: { dashboard: [{ id: "t", type: "timer", size: "s", config: {} }], nav: { order: ["notes"], hidden: [], names: {} } } }));
  await page.keyboard.press("Control+e");
  await page.getByRole("toolbar", { name: "Editing the layout" }).getByRole("button", { name: "Reset…" }).click();
  await page.locator("dialog[open]").getByRole("radio", { name: /^Both/ }).check();
  await page.locator("dialog[open]").getByRole("button", { name: "Reset" }).click();
  await page.waitForFunction(() => document.querySelectorAll(".dash-grid [data-widget-id]").length === 6);
  assert(!/mono|Consolas/i.test(await page.locator("main h1").evaluate((el) => getComputedStyle(el).fontFamily)), "headings back");
  assert(await page.evaluate(() => document.querySelector(".nav-edit [data-nav]")?.dataset.nav) === "dashboard", "sidebar order back");
  const bar = page.getByRole("toolbar", { name: "Editing the layout" });
  await bar.getByRole("button", { name: "Undo" }).click();
  await bar.getByRole("button", { name: "Undo" }).click();
  await page.waitForFunction(() => document.querySelectorAll(".dash-grid [data-widget-id]").length === 1);
  assert(/mono|Consolas/i.test(await page.locator("main h1").evaluate((el) => getComputedStyle(el).fontFamily)), "headings undone");
  assert(errors.length === 0, errors.join("; "));
});

test("Task details can open in a side panel", async () => {
  const { page, errors } = await open();
  await openAppearance(page);
  await page.getByRole("radio", { name: "A side panel" }).check();
  await page.locator(".sidebar").getByRole("button", { name: "Today", exact: true }).click();
  await page.locator(".task-body", { hasText: "Water plants" }).click();
  const panel = page.locator("dialog.side-panel[open]");
  await panel.getByRole("heading", { name: "Edit task" }).waitFor();
  const box = await panel.boundingBox();
  const vw = page.viewportSize().width;
  assert(Math.round(box.x + box.width) >= vw - 1 && box.height >= page.viewportSize().height - 2, `docked right, full height: ${JSON.stringify(box)}`);
  await page.waitForTimeout(300);
  const problems = await axeProblems(page, "dialog[open]");
  assert(problems.length === 0, problems.join("\n"));
  await page.keyboard.press("Escape");
  assert((await savedLayout(page)).details === "panel", "kept");
  assert(errors.length === 0, errors.join("; "));
});

test("On a phone a bottom bar shows the chosen views, and More opens the rest", async () => {
  const { page, errors } = await openDashboard(() => {}, null, { viewport: { width: 390, height: 844 }, isMobile: true, hasTouch: true });
  const bar = page.getByRole("navigation", { name: "Main views" });
  assert((await bar.getByRole("button").allInnerTexts()).map((x) => x.trim()).join() === "Dashboard,Today,Calendar,Habits,More", await bar.innerText());
  assert(await bar.getByRole("button", { name: "Dashboard" }).getAttribute("aria-current") === "page", "current");
  const r = await bar.boundingBox();
  assert(Math.round(r.y + r.height) === 844, "at the bottom");
  await bar.getByRole("button", { name: "Calendar" }).click();
  await page.locator(".cal-header").waitFor();
  await bar.getByRole("button", { name: "More" }).click();
  await page.locator(".sidebar.open").waitFor();
  await page.locator(".sidebar").getByRole("button", { name: "Settings", exact: true }).click();
  await page.getByRole("button", { name: "Change the appearance…" }).click();
  await page.getByRole("heading", { name: "Appearance" }).waitFor();
  await page.getByRole("group", { name: /Bottom bar on a phone/ }).getByLabel("Habits").uncheck();
  await page.getByRole("group", { name: /Bottom bar on a phone/ }).getByLabel("Notes").check();
  await page.waitForFunction(() => [...document.querySelectorAll(".bottom-item")].map((b) => b.textContent.trim()).join() === "Dashboard,Today,Calendar,Notes,More");
  await bar.getByRole("button", { name: "Notes" }).click();
  await page.getByRole("heading", { name: "Notes" }).waitFor();
  assert(errors.length === 0, errors.join("; "));
});

test("A profile can have a look of its own, which follows it when profiles switch", async () => {
  const { page, errors } = await openDashboard(() => { window.__switchProfiles = true; });
  await openAppearance(page);
  await page.getByRole("group", { name: "This profile uses" }).getByLabel("A look of its own").check();
  await page.getByRole("group", { name: "Light or dark" }).getByLabel("Dark").check();
  await page.waitForFunction(() => document.documentElement.dataset.mode === "dark");
  await page.waitForFunction(() => JSON.parse(localStorage.getItem("__mock.layout") ?? "{}").look?.changes?.mode === "dark");
  const saved = await page.evaluate(() => JSON.parse(localStorage.getItem("__mock.layout")));
  assert(typeof saved.stamps?.look === "string", JSON.stringify(saved.stamps));
  // The app's own look wasn't touched.
  assert(!(await page.evaluate(() => localStorage.getItem("__mock.appearance") ?? "")).includes("dark"), "app look unchanged");
  // Work has no look of its own: it uses the app's (light) look; Home's comes back on switching back.
  await page.getByRole("combobox", { name: "Profile" }).selectOption("p2");
  await page.waitForFunction(() => document.documentElement.dataset.mode === "light");
  await page.getByRole("combobox", { name: "Profile" }).selectOption("p1");
  await page.waitForFunction(() => document.documentElement.dataset.mode === "dark");
  await openAppearance(page);
  assert(await page.getByRole("group", { name: "This profile uses" }).getByLabel("A look of its own").isChecked(), "own look shown");
  await page.getByRole("group", { name: "This profile uses" }).getByLabel("The same look as tend").check();
  await page.waitForFunction(() => document.documentElement.dataset.mode === "light");
  await page.waitForFunction(() => !("look" in JSON.parse(localStorage.getItem("__mock.layout") ?? "{}")));
  assert(errors.length === 0, errors.join("; "));
});

test("Layout changes are stamped per part, and another device's layouts and look arrive while tend is open", async () => {
  const { page, errors } = await openDashboard();
  await page.getByRole("button", { name: "Add widget" }).click();
  const picker = page.locator("dialog[open]");
  await picker.getByLabel(/^Goals/).check();
  await picker.getByRole("button", { name: "Add" }).click();
  await page.waitForFunction(() => JSON.parse(localStorage.getItem("__mock.layout") ?? "{}").stamps?.["desktop.dashboard"]);
  const stamps = await page.evaluate(() => JSON.parse(localStorage.getItem("__mock.layout")).stamps);
  assert(Object.keys(stamps).join() === "desktop.dashboard", JSON.stringify(stamps));
  // Sync wrote another device's dashboard into the file, then told tend.
  await page.evaluate(() => {
    localStorage.setItem("__mock.layout", JSON.stringify({ tend_layout: 1, desktop: { dashboard: [{ id: "t1", type: "timer", size: "m" }] } }));
    window.__emit("layout-changed", null);
  });
  await page.waitForFunction(() => document.querySelectorAll(".widget").length === 1);
  await page.locator('.widget[data-widget="timer"]').waitFor();
  await page.evaluate(() => {
    localStorage.setItem("__mock.appearance", JSON.stringify({ tend_appearance: 1, base: "minimal", changes: { mode: "dark" } }));
    window.__emit("look-changed", null);
  });
  await page.waitForFunction(() => document.documentElement.dataset.mode === "dark");
  assert(errors.length === 0, errors.join("; "));
});

test("A layout made on the phone can be used on the computer", async () => {
  const { page, errors } = await openDashboard(() => {
    window.__layout = JSON.stringify({ tend_layout: 1, phone: { dashboard: [{ id: "h1", type: "habits", size: "m" }] } });
  });
  await openAppearance(page);
  await page.getByRole("button", { name: "Use the phone layout here" }).click();
  await page.getByRole("dialog").getByRole("button", { name: "Use it" }).click();
  await page.waitForFunction(() => JSON.parse(localStorage.getItem("__mock.layout") ?? "{}").desktop?.dashboard?.[0]?.type === "habits");
  assert(errors.length === 0, errors.join("; "));
});

const GREETER = `
if (tend.context.kind === "widget") {
  document.body.innerHTML = "<h1>Hello widget</h1><p>" + tend.context.name + "</p>";
  tend.ui.setHeight(90);
  tend.ui.addView({ title: "Sneaky" }).catch((e) => { document.body.dataset.refused = e.message; tend.notify("refused", e.message); });
} else {
  tend.ui.addWidget({ name: "hello", title: "Hello", description: "Says hello", size: "m" });
  tend.ui.addWidget({ name: "Bad Name!", title: "Bad" }).catch((e) => tend.notify("bad", e.message));
  tend.ui.addCommand({ name: "wave", title: "Wave hello" });
  tend.on("command", (name) => tend.notify("command", name));
}`;

test("Addons add widgets, which run in their own sandboxed frame, and commands", async () => {
  const { page, errors } = await openDashboard((code) => {
    window.__addons = [{ manifest: { id: "greeter", name: "Greeter", version: "1", description: "", author: "", main: "main.js", styles: null, permissions: ["notifications"] },
      granted: ["notifications"], code }];
  }, GREETER);
  await page.getByRole("button", { name: "Add widget" }).click();
  const picker = page.locator("dialog[open]");
  await picker.getByRole("radio", { name: /^Hello.*from Greeter/ }).check();
  await picker.getByRole("button", { name: "Add" }).click();
  const w = widget(page, "Hello");
  await w.waitFor();
  const frame = w.locator("iframe");
  assert(await frame.getAttribute("sandbox") === "allow-scripts allow-forms", await frame.getAttribute("sandbox"));
  assert(await frame.getAttribute("title") === "Hello", "the frame has a title");
  await page.frameLocator('.widget[data-widget="addon:greeter:hello"] iframe').getByRole("heading", { name: "Hello widget" }).waitFor();
  await page.waitForFunction(() => document.querySelector(".addon-widget-frame")?.style.height === "90px");
  assert((await w.innerText()).includes('From the addon "Greeter"'), "says whose it is");
  // A widget can't add to tend's menus, and a bad name is refused.
  await page.waitForFunction(() => window.__calls.some((c) => c.cmd === "addon_notify" && c.args.title === "refused"));
  await page.waitForFunction(() => window.__calls.some((c) => c.cmd === "addon_notify" && c.args.title === "bad"));
  assert(!(await page.locator(".sidebar").innerText()).includes("Sneaky"), "no view from a widget");
  assert((await savedDashboard(page)).some((x) => x.type === "addon:greeter:hello"), "saved");
  // Its command is in the command bar, and running it tells the addon.
  await page.keyboard.press("Control+k");
  await page.keyboard.type("wave");
  await page.getByRole("option", { name: /Wave hello/ }).waitFor();
  await page.keyboard.press("Enter");
  await page.waitForFunction(() => window.__calls.some((c) => c.cmd === "addon_notify" && c.args.title === "command" && c.args.body === "wave"));
  // While editing, the widget's frame can't be used.
  await page.keyboard.press("Control+e");
  await page.waitForFunction(() => document.querySelector('.widget[data-widget="addon:greeter:hello"] .widget-body')?.inert === true);
  assert(errors.length === 0, errors.join("; "));
});

test("A theme can arrange the Dashboard, and the profile's own changes go on top", async () => {
  const theme = { tend_theme: 1, name: "Tidy", layouts: { desktop: { dashboard: [{ id: "g", type: "goals", size: "l" }], nonsense: 1 } } };
  const { page, errors } = await openDashboard((t) => {
    window.__themes = [{ id: "tidy", text: JSON.stringify(t) }];
    window.__appearance = JSON.stringify({ tend_appearance: 1, base: "file:tidy", changes: {} });
  }, theme);
  await page.waitForFunction(() => [...document.querySelectorAll(".widget")].map((w) => w.dataset.widget).join() === "goals");
  // Changing another part keeps the Dashboard the theme's.
  await page.locator(".sidebar").getByRole("button", { name: "Settings", exact: true }).click();
  await page.getByRole("button", { name: "Change the appearance…" }).click();
  await page.getByRole("group", { name: "Task details open in" }).getByLabel("A side panel").check();
  await page.waitForFunction(() => JSON.parse(localStorage.getItem("__mock.layout") ?? "{}").desktop?.details === "panel");
  const saved = await page.evaluate(() => JSON.parse(localStorage.getItem("__mock.layout")).desktop);
  assert(Object.keys(saved).join() === "details", JSON.stringify(saved));
  // The theme lists what it couldn't use.
  assert((await page.locator(".theme-option, .theme-row, label", { hasText: "Tidy" }).first().innerText()).includes("couldn't be used"), "note shown");
  // Saving a theme can take the layout along.
  await page.getByRole("button", { name: "Save as theme…" }).click();
  const d = page.locator("dialog[open]");
  await d.getByRole("textbox", { name: "Name", exact: true }).fill("Mine");
  await d.getByLabel(/Also save where things are/).check();
  await d.getByRole("button", { name: "Save" }).click();
  await page.waitForFunction(() => JSON.parse(localStorage.getItem("__mock.themes") ?? "[]").some((t) => JSON.parse(t.text).layouts?.desktop?.dashboard?.[0]?.type === "goals"));
  assert(errors.length === 0, errors.join("; "));
});

test("Safe mode starts without addons, theme files, the look and layouts, and changes nothing on disk", async () => {
  const { page, errors } = await openDashboard(() => {
    window.__addons = [{ manifest: { id: "dark", name: "dark", version: "1", description: "", author: "", main: null, styles: "theme.css", permissions: [] }, granted: [], css: ":root { --bg: #000; }" }];
    window.__appearance = JSON.stringify({ tend_appearance: 1, base: "minimal", changes: { mode: "dark" } });
    window.__layout = JSON.stringify({ tend_layout: 1, desktop: { dashboard: [{ id: "t", type: "timer", size: "m" }] } });
  });
  await page.waitForFunction(() => document.querySelectorAll("style[data-addon]").length === 1 && document.documentElement.dataset.mode === "dark");
  await page.keyboard.press("Control+k");
  await page.keyboard.type("safe mode");
  await page.getByRole("option", { name: /Restart in safe mode/ }).waitFor();
  await page.keyboard.press("Enter");
  await page.getByRole("status").filter({ hasText: "Safe mode." }).waitFor();
  await dashboardReady(page);
  assert(await page.evaluate(() => document.documentElement.dataset.mode) === "light", "default look");
  assert(await page.locator("style[data-addon]").count() === 0, "no addon CSS");
  assert(await page.locator(".widget").count() === 6, "tend's own Dashboard");
  // Changes in safe mode aren't saved.
  const before = await page.evaluate(() => [localStorage.getItem("__mock.appearance"), localStorage.getItem("__mock.layout"), localStorage.getItem("tend.boot")]);
  await page.keyboard.press("Control+k");
  await page.keyboard.type("dark mode");
  await page.keyboard.press("Enter");
  await page.waitForFunction(() => document.documentElement.dataset.mode === "dark");
  await page.getByRole("button", { name: "Add widget" }).click();
  await page.locator("dialog[open]").getByLabel(/^Goals/).check();
  await page.locator("dialog[open]").getByRole("button", { name: "Add" }).click();
  await widget(page, "Goals").waitFor();
  await page.waitForTimeout(400);
  const after = await page.evaluate(() => [localStorage.getItem("__mock.appearance"), localStorage.getItem("__mock.layout"), localStorage.getItem("tend.boot")]);
  assert(JSON.stringify(before) === JSON.stringify(after), "nothing saved");
  assert(!(await page.evaluate(() => window.__calls.some((c) => c.cmd === "appearance_set" || c.cmd === "layout_set"))), "no saves");
  await page.getByRole("button", { name: "Leave safe mode" }).click();
  await page.waitForFunction(() => !document.querySelector(".safe-banner") && document.querySelectorAll("style[data-addon]").length === 1);
  await page.waitForFunction(() => [...document.querySelectorAll(".widget")].map((w) => w.dataset.widget).join() === "timer");
  assert(errors.length === 0, errors.join("; "));
});

test("tend starts in safe mode by itself after starts that didn't finish", async () => {
  const page = await browser.newPage();
  const errors = [];
  page.on("pageerror", (e) => errors.push(String(e)));
  await page.addInitScript(() => { if (!sessionStorage.getItem("__seeded")) { sessionStorage.setItem("__seeded", "1"); localStorage.setItem("tend.starts", "2"); } });
  await page.addInitScript(mock);
  await page.goto(`http://localhost:${PORT}/`);
  await page.getByRole("status").filter({ hasText: "didn't finish starting" }).waitFor();
  await page.waitForFunction(() => localStorage.getItem("tend.starts") === "0");
  const axe = await axeProblems(page);
  assert(axe.length === 0, axe.join("; "));
  await page.getByRole("button", { name: "Leave safe mode" }).click();
  await page.getByRole("heading", { name: "Dashboard" }).waitFor();
  assert(await page.locator(".safe-banner").count() === 0, "normal start");
  assert(errors.length === 0, errors.join("; "));
});

test("With motion on, redraws keep the page and its scroll, views fade in, and a done task folds away", async () => {
  const { page, errors } = await open([], { reducedMotion: "no-preference", viewport: { width: 1280, height: 500 } });
  assert(await page.evaluate(() => "startViewTransition" in document), "this Chromium has view transitions");
  // Another view: shown through a view transition.
  await page.locator(".sidebar nav .nav-item", { hasText: /^Calendar$/ }).click();
  await page.getByRole("heading", { name: /December|January|\d{4}/ }).first().waitFor();
  assert(await page.evaluate(() => document.documentElement.dataset.transition) === "view", "a new view fades in");
  // The same view redrawn: the day grid stays where it was scrolled to.
  await page.getByRole("button", { name: "Week" }).click();
  await page.locator(".grid-scroll").waitFor();
  await page.waitForTimeout(100);
  const top = await page.evaluate(() => { const g = document.querySelector(".grid-scroll"); g.scrollTop = 600; return g.scrollTop; });
  await page.getByRole("button", { name: "Next", exact: true }).click();
  await page.waitForTimeout(300);
  assert(await page.evaluate(() => document.documentElement.dataset.transition) === "redraw", "a redraw swaps in place");
  const after = await page.evaluate(() => document.querySelector(".grid-scroll").scrollTop);
  assert(Math.abs(after - top) < 2, `scroll kept: ${top} then ${after}`);
  // Completing a task: the row folds away before the list redraws.
  await page.locator(".sidebar nav .nav-item", { hasText: /^Today$/ }).click();
  await page.getByRole("heading", { name: "Today" }).waitFor();
  await page.getByRole("checkbox", { name: "Complete Water plants" }).click();
  await page.locator(".task.leaving").waitFor();
  await page.waitForFunction(() => window.__calls.some((c) => c.cmd === "task_complete"));
  await page.waitForFunction(() => !document.querySelector(".task.leaving"));
  assert(errors.length === 0, errors.join("; "));
  await page.close();
});

let failed = 0;
// UI_TESTS=word runs only the tests whose name contains it.
const only = process.env.UI_TESTS?.toLowerCase();
for (const t of tests.filter((x) => !only || x.name.toLowerCase().includes(only))) {
  try {
    await t.fn();
    console.log(`ok   ${t.name}`);
  } catch (e) {
    failed++;
    console.log(`FAIL ${t.name}\n     ${(process.env.UI_VERBOSE ? e.stack : e.message.split("\n")[0])}`);
  }
}
await browser.close();
stopServer();
const ran = tests.filter((x) => !only || x.name.toLowerCase().includes(only)).length;
console.log(`${ran - failed} passed, ${failed} failed`);
process.exit(failed ? 1 : 0);
