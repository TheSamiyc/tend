# Developing tend

## Layout

| Path | What it is |
| --- | --- |
| `crates/tend-core` | All data logic: profiles, tasks, events, repeat rules, `.ics` import and export. Plain Rust with tests, no UI. The MCP server reuses it. |
| `src-tauri` | The app shell. Each command just forwards to `tend-core`. |
| `src` | The interface: TypeScript, no framework. `api.ts` lists every command. Styles follow [DESIGN.md](DESIGN.md). |
| `crates/tend-mcp` | The MCP server for Claude, run as `tend --mcp`. |
| `addons` | Sample addons, bundled into the app so they can be installed from Settings. |

## Data

Each profile is its own SQLite file in the app's data folder
(`%APPDATA%\app.tend.planner\profiles\<id>.sqlite` on Windows), listed in
`profiles.json` next to it. Rows are soft-deleted and carry `updated_at`, so
sync can merge changes from two devices later.

The schema is upgraded on open by the numbered steps in
`crates/tend-core/src/store.rs` (`PRAGMA user_version` counts the steps
done). Each step runs in one transaction with its version bump, so an
interrupted upgrade resumes on the next open. Before upgrading an existing
profile the file is copied to `<id>.sqlite.before-v<N>.bak`; to undo an
upgrade, quit tend and put that copy back. A database from a newer tend is
refused, never downgraded. Never edit a released step except to make it
idempotent; add a new one.

Changes that touch several rows go through `Store::atomic`, so they are
saved whole or not at all. Deletes only mark rows deleted; `restore_task`,
`restore_list` and `restore_event` undo them. A deleted profile is moved to
`deleted/<id>-<time>/` and erased after 30 days.

Dates are local wall-clock strings: `2026-12-14` or `2026-12-14T09:00`.
Repeats use iCalendar RRULEs (`FREQ=WEEKLY;BYDAY=MO`).

A task has a planned `due` date and may also have a `start` (it shows in
Today from then), a hard `deadline` and an estimate in minutes. Today lists
open tasks that are due, started or at their deadline by the end of today.
When a repeating task moves on, its start and deadline move with its due date.

An event may name a time zone (`tz`, e.g. `America/New_York`). Its times are
then wall-clock in that zone: a series repeats there, so it keeps its local
time across that zone's daylight-saving changes, and `events_between`
returns each occurrence in the device's own time. Without `tz`, times are
the device's own, wherever it is.

One occurrence of a repeating event can be changed or cancelled on its own
(`edit_occurrence`, `cancel_occurrence`). It becomes a row of its own with
`series_id`, `recurrence_id` (its original start, in the series' terms;
`Occurrence.recurrence_id` gives it) and `cancelled`, and its id is
`<series id>:<recurrence_id>`, so two devices changing the same occurrence
change the same row when they sync. `.ics` import uses the same rows for
EXDATE and RECURRENCE-ID, and export writes them back out.

Saved filters ("smart lists") are rows in `filters`: a name and `spec`, a
JSON `TaskFilter` (lists, tags, minimum priority, due window, words,
completed or not, sort). They sync like lists; `spec` merges as one field.
The sort chosen for a list, a tag or All tasks is kept on the device only.
Task templates are rows in `templates` (a name and a JSON `TemplateSpec`:
the task, its subtask titles, and a due date as days after the day it is
used); they sync the same way.

`.ics` export names a zoned time by its IANA zone (`TZID=Asia/Tokyo`) without
VTIMEZONE rules, which Google, Apple and Outlook calendars accept. A repeat
rule's `UNTIL` is kept on the event's own wall clock inside tend, and written
as UTC in a file when the event has a zone (import converts it back). Events
tend made itself get the UID `<id>@tend`, so importing an export into the same
profile updates them instead of duplicating them.

## Run it

You need [Rust](https://rustup.rs), [Node.js 22+](https://nodejs.org), and on
Windows the WebView2 runtime (already on Windows 10 and 11) plus the "Desktop
development with C++" workload from the Visual Studio Build Tools. See
[Tauri's prerequisites](https://v2.tauri.app/start/prerequisites/).

```sh
npm install
npm run tauri dev      # run with live reload
npm run tauri build    # make an installer in target/release/bundle
```

## Tests

```sh
npm run build                                       # the app shell embeds dist/
cargo fmt --check
cargo clippy --workspace --all-targets -- -D warnings
cargo test --workspace                              # core, MCP and app shell
npm run test:ui                                     # needs Playwright's Chromium
node scripts/version.mjs                            # the version is the same everywhere
node --test tests/release-check.test.mjs            # release scripts
```

The UI tests (`tests/ui`) run the real frontend in Chromium with a mocked
backend (`tests/ui/mock-backend.js`), so they check what the screens send
and show, not the Rust side; the Rust tests cover that. On Linux the app
shell needs `libwebkit2gtk-4.1-dev libgtk-3-dev libayatana-appindicator3-dev
librsvg2-dev`. CI runs all of these, and the release workflow runs them
before publishing anything.

Every push also builds a Windows installer in GitHub Actions; download it
from the run's "Artifacts" section.

## Quick add

In the task box: `Pay rent #home !3 ^2026-12-31` adds tag `home`, high
priority and a due date. `^today` and `^tomorrow` work too.

Completing a task adds a row to `completions` (task id, its title and due date
at the time, and the local time it was done), so a repeating task leaves a
record each time it moves on. Reopening a done task takes its latest record
back. `completions_between` reads them; the coming analytics use them.

### Habits

A habit (`habits`) is a check (done or not), a count with a unit, or a
duration in minutes, with a goal for the day (`target`; 1 for a check). Its
schedule is a repeat rule in `habit_schedules`, one row per period with the
id `<habit>:<start date>`: changing the rule starts a new period today, so
past days are judged by the rule they had. The first period starts at
`0000-01-01`, meaning "from the beginning". Rules can't end (no COUNT or
UNTIL). Each day's value is a row in `habit_entries` with the id
`<habit>:<date>`, so two devices logging the same day merge into one row;
clearing a day soft-deletes it. Future days can't be logged.

A day is done when its value reaches the goal. A streak counts done days that
were due in a row, skipping days the habit isn't due; today doesn't break it
until it's over, and logging on a day that isn't due doesn't add to it.
Streaks count from the first day anything was logged. `rate_30` is the share
of the due days in the last 30 that were done (from the first logged day;
today counts once it's done).
A habit with `remind_at` reminds on its due days at that time, key
`habit:<id>:<date>`, until the day is done. Archived habits are hidden and
their history kept.

### Goals

A goal (`goals`) has a title, notes, an optional target date, and
milestones (`goal_milestones`). Tasks and habits count toward one goal each
through their `goal_id`, set only with `set_task_goal` / `set_habit_goal` so
that editing a task or habit never drops it. Progress is the share of parts
done: each milestone and each one-off task is one part, done or not; each
habit is one part worth its 30-day rate; repeating tasks are listed but don't
count (they never finish). With no parts, progress is `None`. Deleting a goal
soft-deletes it and leaves its tasks and habits alone, still pointing at it,
so restoring it brings the links back.

### Notes

A note (`notes`) is a title and a Markdown body (at most 512 KB), optionally
about a goal or a task. With no title, the first line is used, or "Untitled".
`src/markdown.ts` renders a small Markdown subset (headings, lists,
checklists, quotes, code, links, bold, italic) by building DOM nodes, never
through `innerHTML`, so HTML in a note shows as text. Links open outside the
app through the `open_link` command, which allows only `http`, `https` and
`mailto`. Ticking a checklist box rewrites that one line of the body.

Notes merge per field like everything else, so if two devices change the same
note's body before syncing, one body wins. After a merge, sync calls
`rescue_note_conflicts`, which saves each losing body as a new note
"<title> (other version)". Its id is built from the note and the losing
stamp, so every device makes the same single copy.

### Time tracking and focus

Timers, typed-in time, focus sessions and their breaks are all rows in
`time_entries` (`crates/tend-core/src/timer.rs`), `kind` `track`, `focus` or
`break`. Unlike the rest of the data, `start` and `end` are UTC instants
(`2026-12-16T03:00:00Z`), so a duration stays right across daylight-saving
changes and devices in other zones agree on when a timer started; reading by
day (`time_entries_between`) uses this device's local days. Inputs accept a
UTC instant or a local `YYYY-MM-DDTHH:MM`.

A running timer has no `end`, and only one runs per profile: starting one
stops the one running. If two devices each started one before syncing, the
merge keeps the latest running and ends the others where it began
(`repair_timers`). A focus session or break has a `planned` length (1 to 240
minutes); once that has passed it counts as ended at its planned end, and the
reminders include a notice at that time (key `focus:<id>`), so the desktop loop
and Android's scheduled plan both show it with no extra machinery. Stopping a
session early drops the notice. Breaks don't count as time spent. Focus,
short and long break lengths and how many sessions come before a long break
are kept per device (`localStorage`, key `tend.focus`).

### Insights

`Store::stats(from, to)` (`stats.rs`) counts, for each local day in the range
(at most 400 days): completions, tracked and focus seconds, and habit due days
kept. It also gives where the time went (top ten tasks), completions by tag,
and each habit's due and kept days. Time running past midnight is split
between the days; breaks are left out. A habit's days count from the day it
was made (or first logged), and today only once it's done, so a new habit
doesn't start with a row of misses. Everything is a plain count: there is no
score.

The Insights view asks for the range and the one before it (two calls) and
groups days by week for 12 weeks and by month for 12 months. Charts are plain
HTML and CSS (no chart library): each has a tooltip on hover, arrow keys on
the focused chart, and a table view. Series colors (`--series-1`, `--series-2`)
were checked for color-blind separation against both backgrounds. Which
widgets show, their order and the range are kept per device and profile
(`localStorage`, key `tend.dashboard.<profile id>`).

## Reminders

`tend-core`'s `due_reminders` decides what is due; `src-tauri/src/reminders.rs`
checks every profile (that has reminders on) every 20 seconds and shows a
system notification for each, then records it in the profile's `notified`
table so it fires once per device. Closing the window keeps tend in the tray
so reminders keep coming; "Quit" in the tray menu stops it.

On Android tend can be closed at any time, so the loop doesn't run there.
Instead, whenever something changes (and every 15 minutes while tend is
open), it hands Android a plan of the next 60 days' reminders, at most
1,000, in local time (`reminders::plan`, `src-tauri/src/android_alarms.rs`).
`ReminderAlarms.kt` keeps one exact alarm set for the next reminder; when it
goes off it shows what is due and sets the next one. After a restart, an
app update, or a change of clock or time zone the alarm is set again.
Reminders missed while the phone was off by more than 10 minutes come as one
notice. The last item of a plan asks you to open tend so reminders keep
coming. The plan's logic (`ReminderPlan.kt`) has JVM tests:
`gradle -p tests/android-logic test`.

What reminds when:

- A task or event has its own reminders in its `reminders` column: a JSON
  list of minutes before it (before the profile's start of the day, for
  date-only tasks and all-day events), at most five, up to four weeks ahead.
  NULL means the profile's default (tasks at their due time, timed events
  `event_lead_minutes` before); `[]` means none. They sync like any field
  and come in and out of `.ics` files as `VALARM`s (relative to the start).
- Each reminder's key is `task:<id>:<due>` or `event:<id>:<start>`, plus
  `@<minutes>` when it isn't the default time, so a repeating item reminds
  each time and an older version's reminders don't fire again.
- Snoozing (`snooze_reminder`) keeps the reminder in the profile's `snoozed`
  table, which doesn't sync: a snooze is about the notification someone saw on
  this device. It comes back with the key `<key>~<time>`.
- The window's Reminders list is `recent_reminders`: the last day's, minus the
  snoozed and the ones put away (`notified.dismissed`).
- A profile can have its own lead time and start of the day
  (`Profile.reminders`); otherwise the app's settings apply. The app's switch
  and the profile's "Show reminders" both have to be on.
- Desktop notes how far it has checked in `reminders-checked.txt` in the app's
  data folder about once a minute. The next start sums up what was missed
  while tend was closed (up to 7 days back) in one notification.
- On Android, a reminder's notification has a "Snooze 10 min" button, handled
  without starting tend: `ReminderAlarms.kt` keeps those in
  `reminder-snoozes.json` beside the plan.

## Sync

Sync is per profile and goes through a folder you already sync between
devices (Google Drive, OneDrive, Syncthing...). See `crates/tend-core/src/sync.rs`.

- `<folder>/sync.json` holds the password salt and a check value, no data.
- `<folder>/devices/<device-id>.tend` is one encrypted snapshot per device
  (XChaCha20-Poly1305, key from the sync password via Argon2id). A device
  only writes its own file, so the sync tool never sees conflicting edits.
- Syncing merges every other device's snapshot field by field (snapshot
  format 2, `crates/tend-core/src/merge.rs`). Each field carries a stamp:
  time, a counter, and the device. For each field the later stamp wins on
  every device, and deletions count as edits. Edits to different items, or
  to different fields of one item, on two offline devices all survive.
- Edits are found by comparing rows with `sync_fields`, a copy of what was
  last synced, so any writer (app, MCP, addons) is covered. A changed field
  is stamped with the row's `updated_at`, but never below the stamp it
  replaced: an edit made after seeing another device's value wins even if
  this device's clock is behind.
- Each stamp also records the stamp it replaced. When two devices changed a
  field without seeing each other's edit, the later one is kept and both
  devices log the other in `sync_conflicts` (shown in profile settings →
  Sync → Details).
- Fields and tables from a newer tend are kept and passed on. Format 1 files
  (whole rows, tend 0.1) are still read, each field stamped with the row's
  `updated_at`; tend 0.1 can't read format 2, so update every device.
- Subtasks that end up under another subtask, or under each other, after a
  merge are moved to the top level, the same way on every device.
- The same .ics imported on two devices converges on one row per calendar
  UID (the smaller id, keeping the latest edit of each field).
- Copies that can't be read (damaged, other password, newer tend) are
  reported as a sync problem and retried next time. Unchanged copies aren't
  decrypted again, and this device's copy is only rewritten when its data
  changed. Every attempt goes in `sync_runs`; other devices in
  `sync_devices`. Profile settings → Sync → Details shows both.
- The Argon2id settings (19 MiB, 2 passes, 1 lane) are recorded in
  `sync.json`; folders without that record use the same values.
- The app syncs on start, a few seconds after a local change, and every
  minute, and refreshes the window when another device's edits arrive.
- The derived key is kept so sync runs without asking: in Windows Credential
  Manager on Windows, and on Android in app storage encrypted by a key in the
  Android Keystore (`src-tauri/src/keys.rs`). Key files from older versions
  (`keys/<profile>.key`) are moved there on start and deleted once the key
  reads back the same. If the store can't be used, the file stays and keeps
  working; if a key can't be read, sync asks for the password again. Linux
  and macOS development builds keep key files.
- On Android, apps get no file paths for shared folders. The person picks
  the folder with the system folder picker and tend keeps permission to it
  (`SafPlugin.kt` in the Android project, `src-tauri/src/android_sync.rs`).
  Sync then works on a copy in `<data>/sync-mirror/`: other devices' files
  are copied in before each sync (unchanged ones skipped), and this device's
  file is copied back when it changed. Google Drive's app doesn't offer its
  folders to other apps, so on Android the folder has to be one another app
  keeps in step (Syncthing, FolderSync and the like).
- Performance: with 5,000 tasks, a sync where nothing changed takes about
  0.1 s, and a full first merge about 0.6 s (release build).

## Claude (MCP)

`crates/tend-mcp` is a small MCP server over stdio. The app runs it with
`tend --mcp`, so connecting Claude needs nothing extra: Settings → Claude in
the app shows the exact snippet for Claude Desktop's config. For Claude Code:

```sh
claude mcp add tend -- "C:\Program Files\tend\tend.exe" --mcp
```

Tools: `list_profiles`, `agenda`, `list_tasks` (optionally through a saved `filter`, with a `sort`), `list_filters`, `list_templates`, `use_template`, `list_lists`, `create_list`,
`create_task`, `update_task`, `complete_task`, `reopen_task`, `delete_task`,
`create_event`, `update_event`, `delete_event`, `search`, `list_habits`,
`log_habit`, `create_habit`, `get_timer`, `start_timer`, `stop_timer`,
`list_time_entries`, `log_time`, `list_goals`, `create_goal`,
`link_to_goal`, `complete_milestone`, `list_notes`, `read_note`,
`create_note`, `update_note` (replace or append), `get_stats`. Every tool takes an optional
`profile` (name or id) and defaults to the profile open in the app.

Only profiles with "Let Claude see this profile" are visible; others act as
if they don't exist. The server reads the same data folder as the app
(override with `--data-dir` or `TEND_DATA_DIR`), and the app notices its
edits within two seconds and refreshes.

For development: `cargo run -p tend-mcp -- --data-dir <folder>`.

## The assistant in tend

A chat view that talks to an AI service with the person's own key, using the
same tools as the MCP server (`crates/tend-mcp/src/assistant.rs`).

- **Services** (`Provider`): Claude (Anthropic `/v1/messages`), ChatGPT
  (OpenAI `/v1/responses`: OpenAI's current models need the Responses API
  for tool calls), OpenRouter (`/api/v1/chat/completions`) and any other
  server that speaks Chat Completions (Ollama, LM Studio, …), at an address
  the person types: `https://`, or plain `http://` only for `localhost`.
  The conversation keeps its messages in the service's own shape
  (`Dialect`), so it stays with the service it started on.
- **Connections**: service, name, model (and address for a custom server),
  saved in `<data>/ai.json` (`src-tauri/src/ai.rs`). That file is outside
  every profile; only connections the person chooses to sync leave the
  device (below). One connection is in use;
  switching is `ai_connection_use` and starts a new chat. Models are
  suggestions plus free text; "Load models" reads the service's `GET /models`
  (OpenAI's list is filtered to chat models).
- **Keys**: one OS credential entry per connection (`ai-key-<id>`) in Windows
  Credential Manager or the Android Keystore (development builds on other
  systems use files only the user can read). The web view can save or remove
  a key and ask whether one is saved, never read it. A Claude key saved by
  tend 0.3 (`claude-api-key`) becomes the connection `claude` the first time
  `ai.json` is missing, and the UI moves the model it kept in
  `localStorage["tend.claude.model"]` into that connection.
- **Syncing a key** (opt-in per connection, off by default): the connection
  names a synced profile (`sync.profile` in `ai.json`). After that profile
  syncs, `ai::sync_keys` reads the other devices' side files
  `<folder>/keys/<device>.tend` and writes this device's one
  (`tend_core::sync::{read_side_files, write_side_file}`: sealed with the
  folder key, XChaCha20-Poly1305 with the Argon2id key from the sync
  password, rewritten only when it changes). Each entry is a connection with
  its key, or a tombstone (`unshared`: devices keep their copy; `removed`:
  deleted everywhere), with a stamp (UTC time to the millisecond, then
  device id); per connection the latest stamp wins, and a local change is
  always stamped after the one it replaces, even with a slow clock. Keys
  arriving go into the device's own credential store; `ai.json` never holds
  one. Entries are checked like the person's own input. Older versions of
  tend don't look in `keys/`. On Android, `SafPlugin.pull` copies `keys/`
  into the working copy and the app pushes its own keys file back.
- **Which profiles**: its own switch per profile, `in_app_claude`, off for
  every profile until turned on (separate from Claude Desktop's
  `claude_access`, which is on for the first profile). `Server::in_app` sees
  only those profiles.
- **Changes need approval.** Tools marked read-only in their MCP annotations
  run straight away; any other tool call stops the loop and the app shows it
  to allow or decline. A declined change goes back to the model as an error
  result. A new message declines anything still waiting.
- **Requests**: raw HTTP with `ureq`.
  - Claude: `anthropic-version: 2026-10-21`, adaptive thinking (the
    default), effort `medium`, prompt caching, and the server-side refusal
    fallback (`fallbacks: "default"`, beta `server-side-fallback-2026-07-01`;
    only for the listed models, not Haiku). Claude's turns go back exactly
    as returned, thinking blocks included.
  - OpenAI: `store: false` (OpenAI keeps nothing) with
    `include: ["reasoning.encrypted_content"]`, so reasoning goes back
    encrypted; output items go back without their ids. A model that doesn't
    reason refuses that `include`; the request is sent once more without it.
  - Chat Completions: assistant turns go back with only `content`,
    `tool_calls` and OpenRouter's `reasoning_details` (unchanged). Tool
    arguments arrive as JSON text; text that isn't a JSON object fails that
    call with a message the model can act on. OpenRouter requests carry its
    app attribution headers (`HTTP-Referer`, `X-Title: tend`).
  - At most 12 requests per message; tool results over 100,000 characters
    are cut and say so.
- **Privacy**: nothing is sent until the person writes. Then the message and
  whatever the model looks up with the tools go to the service in use under
  their key. The conversation is kept in memory only, and forgotten on "New
  chat", on switching profile or connection, or when the app closes.

Tests run offline: `assistant.rs` drives the loop for each dialect against a
scripted fake API, and `ai.rs` checks connections, keys and the real
requests (headers, body, error messages) against a one-request HTTP server on
127.0.0.1.

## Addons

How to write one is in [ADDONS.md](ADDONS.md). How it works inside:

- `tend-core/src/addons.rs` validates manifests and copies addon folders into
  `<data>/addons/<id>/`. Each profile's on/off switch and granted permissions
  live in `profiles.json` under that profile's `addons`.
- `src/addons.ts` starts each enabled script in an
  `<iframe sandbox="allow-scripts allow-forms">` with its own CSP
  (`default-src 'none'`), so a script has a null origin, can't reach tend's
  window or Tauri, and can't load anything from the network. It talks to tend
  only by `postMessage`; the host checks the permission for every call before
  forwarding it to the normal commands.
- `notifications` and `network` go through `addon_notify` and `addon_fetch`
  in `src-tauri/src/addons.rs`, which check the profile's grant again on the
  Rust side. `addon_fetch` uses the OS certificate store on desktop.
- Theme CSS is injected into tend's own page as a `<style>`, so it can
  restyle anything but can't run code.

## Releases and updates

Installed copies of tend (Windows) check
`https://github.com/TheSamiyc/tend/releases/latest/download/latest.json`
shortly after starting and every 12 hours, and offer to install a newer
version. Settings → Updates has a "Check for updates" button too. An update
only installs if it is signed with the updater key; the public half is in
`tauri.conf.json` under `plugins.updater.pubkey`.

tend's version is written in `package.json`, `package-lock.json`,
`tauri.conf.json` (the version the app reports and the updater compares),
`Cargo.toml` and `Cargo.lock`. `node scripts/version.mjs` prints it and fails
if those disagree (CI runs it); `node scripts/version.mjs 0.4.0` sets it
everywhere.

To publish a version:

1. In a pull request, set the new version with `node scripts/version.mjs
   <version>` and add a `## <version>` section to `CHANGELOG.md` saying what's
   new, in plain words. That section becomes the release notes and the text
   of the update prompt (shown as Markdown, so keep each item on one line).
2. Once it's merged: Actions → **Release** → Run workflow, and enter the same
   version. Leave the notes empty to use the changelog.

The workflow refuses a version that isn't the repository's, isn't higher than
the last release, or has no changelog section. It runs every CI check, builds
and signs the installer, publishes the GitHub release with `latest.json`,
adds the Android APK, and then runs `node scripts/check-release.mjs`, which
does what an installed copy does: reads `latest.json`, downloads the
installer it names and verifies its signature against the updater key in
`tauri.conf.json`, and checks the APK is there. Run it yourself any time,
for example `node scripts/check-release.mjs 0.2.0`. The workflow needs the
repository secrets `TAURI_SIGNING_PRIVATE_KEY` and
`TAURI_SIGNING_PRIVATE_KEY_PASSWORD`. Releases have to be downloadable
without signing in, so the repository must be public.

On Android, tend checks the same `latest.json` and, when there's a newer
version, opens `tend-android.apk` from that release so Android can download
and install it (Android doesn't allow apps to update themselves silently
outside an app store). The APK is signed with the release keystore from the
`ANDROID_KEYSTORE` (base64) and `ANDROID_KEYSTORE_PASSWORD` secrets, key alias
`tend`; the signing settings are in
`src-tauri/gen/android/app/build.gradle.kts`. Every APK must be signed with that same keystore,
or Android refuses to install it over the old one.

If the private key is lost, make a new pair with `npx tauri signer generate`,
put the new public key in `tauri.conf.json`, and everyone has to install the
next version by hand once.

### The Android project

`src-tauri/gen/android` is kept in git, so Android-only settings and code
live there (the exact-alarm permission in `AndroidManifest.xml`, release
signing). Tauri regenerates the files its own `.gitignore` lists on every
build. After a Tauri upgrade, compare with a fresh `npx tauri android init`
in a scratch copy and bring over what changed, keeping tend's edits.

CI builds (`ci.yml`) skip the signed update files using
`src-tauri/tauri.ci.conf.json`, so they don't need the key.
