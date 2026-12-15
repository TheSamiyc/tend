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
const tests = [];
const test = (name, fn) => tests.push({ name, fn });
const calls = (page, cmd) => page.evaluate((c) => window.__calls.filter((x) => x.cmd === c), cmd);
function assert(cond, msg) { if (!cond) throw new Error(msg); }

async function open(addons = [], pageOptions = {}, homeSync = "synced") {
  const page = await browser.newPage(pageOptions);
  await page.addInitScript((m) => { window.__homeSync = m; }, homeSync);
  const errors = [];
  page.on("pageerror", (e) => errors.push(String(e)));
  await page.addInitScript((a) => { window.__addons = a; }, addons);
  await page.addInitScript(mock);
  await page.goto(`http://localhost:${PORT}/`);
  await page.getByRole("heading", { name: "Today" }).waitFor();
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
  await page.getByRole("button", { name: "Water plants" }).click();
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

let failed = 0;
for (const t of tests) {
  try {
    await t.fn();
    console.log(`ok   ${t.name}`);
  } catch (e) {
    failed++;
    console.log(`FAIL ${t.name}\n     ${e.message.split("\n")[0]}`);
  }
}
await browser.close();
stopServer();
console.log(`${tests.length - failed} passed, ${failed} failed`);
process.exit(failed ? 1 : 0);
