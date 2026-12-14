# Developing tend

## Layout

| Path | What it is |
| --- | --- |
| `crates/tend-core` | All data logic: profiles, tasks, events, repeat rules, `.ics` import. Plain Rust with tests, no UI. The MCP server (step 3) will reuse it. |
| `src-tauri` | The app shell. Each command just forwards to `tend-core`. |
| `src` | The interface: TypeScript, no framework. `api.ts` lists every command. |

## Data

Each profile is its own SQLite file in the app's data folder
(`%APPDATA%\app.tend.planner\profiles\<id>.sqlite` on Windows), listed in
`profiles.json` next to it. Rows are soft-deleted and carry `updated_at`, so
sync can merge changes from two devices later.

Dates are local wall-clock strings: `2026-12-14` or `2026-12-14T09:00`.
Repeats use iCalendar RRULEs (`FREQ=WEEKLY;BYDAY=MO`).

## Run it

You need [Rust](https://rustup.rs), [Node.js 22+](https://nodejs.org), and on
Windows the WebView2 runtime (already on Windows 10 and 11) plus the "Desktop
development with C++" workload from the Visual Studio Build Tools. See
[Tauri's prerequisites](https://v2.tauri.app/start/prerequisites/).

```sh
npm install
npm run tauri dev      # run with live reload
npm run tauri build    # make an installer in target/release/bundle
cargo test -p tend-core
```

Every push also builds a Windows installer in GitHub Actions; download it
from the run's "Artifacts" section.

## Quick add

In the task box: `Pay rent #home !3 ^2026-12-31` adds tag `home`, high
priority and a due date. `^today` and `^tomorrow` work too.
