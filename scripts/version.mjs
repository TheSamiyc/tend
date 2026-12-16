// tend's version is written in several files. This keeps them the same.
//
//   node scripts/version.mjs            prints the version, fails if the files disagree
//   node scripts/version.mjs 0.4.0      sets the version in every file
//
// The files: package.json, package-lock.json, src-tauri/tauri.conf.json (the
// version the app reports and the updater compares), Cargo.toml (the
// workspace version) and Cargo.lock (tend's own crates).

import { readFileSync, writeFileSync } from "node:fs";

const root = new URL("..", import.meta.url);
const read = (path) => readFileSync(new URL(path, root), "utf8");
const write = (path, text) => writeFileSync(new URL(path, root), text);
const CRATES = ["tend", "tend-core", "tend-mcp"];

function cargoLockVersions(text) {
  return CRATES.map((name) => {
    const m = text.match(new RegExp(`\\[\\[package\\]\\]\\nname = "${name}"\\nversion = "([^"]+)"`));
    return [`Cargo.lock (${name})`, m?.[1]];
  });
}

/** Every place the version is written, and what it says there. */
export function versions() {
  const pkg = JSON.parse(read("package.json"));
  const lock = JSON.parse(read("package-lock.json"));
  const conf = JSON.parse(read("src-tauri/tauri.conf.json"));
  const cargo = read("Cargo.toml").match(/\[workspace\.package\]\nversion = "([^"]+)"/)?.[1];
  return [
    ["package.json", pkg.version],
    ["package-lock.json", lock.version],
    ["package-lock.json (packages)", lock.packages?.[""]?.version],
    ["src-tauri/tauri.conf.json", conf.version],
    ["Cargo.toml", cargo],
    ...cargoLockVersions(read("Cargo.lock")),
  ];
}

export function setVersion(v) {
  const json = (path, change) => {
    const data = JSON.parse(read(path));
    change(data);
    write(path, JSON.stringify(data, null, 2) + "\n");
  };
  json("package.json", (d) => (d.version = v));
  json("package-lock.json", (d) => {
    d.version = v;
    d.packages[""].version = v;
  });
  json("src-tauri/tauri.conf.json", (d) => (d.version = v));
  write("Cargo.toml", read("Cargo.toml").replace(/(\[workspace\.package\]\nversion = ")[^"]+"/, `$1${v}"`));
  let lock = read("Cargo.lock");
  for (const name of CRATES) {
    lock = lock.replace(new RegExp(`(\\[\\[package\\]\\]\\nname = "${name}"\\nversion = ")[^"]+"`), `$1${v}"`);
  }
  write("Cargo.lock", lock);
}

const arg = process.argv[2];
if (arg) {
  if (!/^\d+\.\d+\.\d+$/.test(arg)) {
    console.error("The version must look like 1.2.3");
    process.exit(2);
  }
  setVersion(arg);
}
const found = versions();
const distinct = new Set(found.map(([, v]) => v));
if (distinct.size !== 1 || distinct.has(undefined)) {
  console.error("The version isn't the same everywhere:");
  for (const [file, v] of found) console.error(`  ${file}: ${v ?? "(not found)"}`);
  process.exit(1);
}
console.log([...distinct][0]);
