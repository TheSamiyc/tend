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

async function open() {
  const page = await browser.newPage();
  const errors = [];
  page.on("pageerror", (e) => errors.push(String(e)));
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
