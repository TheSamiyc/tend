// Prints one version's section of CHANGELOG.md, for the release and the
// update prompt. Fails if the version has no section or it is empty.
//
//   node scripts/release-notes.mjs 0.3.0

import { readFileSync } from "node:fs";
import { fileURLToPath } from "node:url";

/** The text under `## <version>` up to the next `## ` heading. */
export function notesFor(changelog, version) {
  const lines = changelog.replace(/\r/g, "").split("\n");
  const start = lines.findIndex((l) => l.trim() === `## ${version}`);
  if (start < 0) return null;
  let end = lines.findIndex((l, i) => i > start && l.startsWith("## "));
  if (end < 0) end = lines.length;
  const text = lines.slice(start + 1, end).join("\n").trim();
  return text || null;
}

if (process.argv[1] === fileURLToPath(import.meta.url)) {
  const version = process.argv[2];
  const changelog = readFileSync(new URL("../CHANGELOG.md", import.meta.url), "utf8");
  const notes = version && notesFor(changelog, version);
  if (!notes) {
    console.error(`CHANGELOG.md has no section for ${version ?? "(no version given)"}. Add "## ${version}" with what's new.`);
    process.exit(1);
  }
  console.log(notes);
}
