# Writing addons

An addon is a folder with a `manifest.json`. It can bring a **theme** (a CSS
file), a **script** (a page in the sidebar, or something that runs quietly in
the background), or both. Anyone can write one, and nothing has to be built
or signed: install the folder from **Settings → Manage addons… → Install
from a folder…**.

The three samples in [`addons/`](../addons) are good starting points:

| Sample | Shows |
| --- | --- |
| [`midnight`](../addons/midnight) | A theme: one CSS file that overrides tend's colors |
| [`day-summary`](../addons/day-summary) | A sidebar page that reads and adds tasks |
| [`public-holidays`](../addons/public-holidays) | Using another service over the internet and adding events |

## manifest.json

```json
{
  "id": "day-summary",
  "name": "Day summary",
  "version": "1.0.0",
  "description": "What it does, in a sentence or two.",
  "author": "You",
  "main": "main.js",
  "styles": "theme.css",
  "permissions": ["tasks:read", "tasks:write"]
}
```

- `id`: lowercase letters, digits and dashes. Installing an addon with the
  same id replaces the old version; tend asks first.
- `main` and `styles` are both optional, but an addon needs at least one.
  They are paths inside the addon folder.
- `permissions`: what the script may do. Ask only for what you use.

A whole addon folder can be at most 5 MB. Hidden files are skipped when
installing.

## Profiles and permissions

Installing an addon doesn't turn it on. Each profile turns addons on
separately, and when it does, tend shows the permissions the addon asks for
and the person can untick any of them. So the same addon can be on with full
access in a "Personal" profile and off in "Work". A script only ever sees the
profile that is open.

| Permission | Lets the script |
| --- | --- |
| `tasks:read` | `tend.tasks.list`, `tend.tasks.dueBetween`, `tend.tasks.lists` |
| `tasks:write` | `tend.tasks.create`, `tend.tasks.update`, `tend.tasks.complete` |
| `events:read` | `tend.events.between` |
| `events:write` | `tend.events.create`, `tend.events.update` |
| `notifications` | `tend.notify` |
| `network` | `tend.fetch` |

A call without its permission fails with an error, and tend tells the person
once which permission blocked it. Handle the error so your addon still makes
sense with less access.

tend checks permissions in two places: in the window that runs the addon,
and again in the app's backend, which also checks that the call is for the
profile that is open. When the person switches, creates, deletes or joins a
profile, all running addons are stopped first and only the new profile's
addons start again.

## Themes

Most themes don't need an addon: a **theme file** can set colors, fonts, text
size, roundness, spacing and layout, and people can install one from the
Appearance page ([THEMES.md](THEMES.md)). Write an addon theme when you need
CSS that a theme file can't express. Addon CSS loads after the theme file and
the person's own changes, so it wins over them.

tend's look comes from CSS variables (the full list is in
[`docs/DESIGN.md`](DESIGN.md)). A theme usually only overrides these:

```css
:root {
  --bg: #0f1424;
  --panel: #151c31;
  --line: #243050;
  --text: #e4e9f7;
  --muted: #8b97b8;
  --danger: #ff6b6b;
  --radius: 8px;
  --font: system-ui, sans-serif;
  color-scheme: dark;
}
```

The accent color comes from the open profile's color, so a theme can't set
it. tend works out the colors drawn from it (`--accent-fill`, `--on-accent`,
`--accent-text`) against your theme's background, so buttons and tags stay
readable. Keep `--text` and `--muted` at a contrast of at least 4.5:1 with
`--bg` and `--panel`, as tend's own colors are.

You can also style any element (see [`src/styles.css`](../src/styles.css) for
class names), but class names can change between versions, while the
variables are meant to stay. A theme's CSS is loaded into tend itself, so it
needs no permissions. Fonts and images must be inline (`data:` URLs).

While the addons dialog is open, themes are switched off, so a theme can't
hide or disguise the buttons that turn addons and permissions on or off.

## Scripts

A script runs in its own sandboxed page. It cannot touch tend's window, your
files, or the internet directly. The only way to reach tend is the global
`tend` object. Every call returns a promise.

If the script calls `tend.ui.addView({ title })`, its page shows up in the
sidebar under **Addons**, and whatever it puts in `document.body` is what the
person sees. Basic styles that follow the current theme are already applied
(`h1`, `button`, `input`, `.cards`, `.card`, `.muted`), and the theme
variables (`var(--accent-fill)`, `var(--on-accent)`, `var(--accent-text)`
and the rest) work too. A script that never calls
`addView` just runs in the background while its profile is open.

```js
tend.ui.addView({ title: "Hello" });

async function render() {
  const tasks = await tend.tasks.list();
  document.body.innerHTML = `<h1>Hello</h1><p>You have ${tasks.length} open tasks.</p>`;
}
tend.on("data-changed", render); // tasks or events changed anywhere
render();
```

### Dates

Dates are local wall-clock strings: `"2026-12-15"` for a day, and
`"2026-12-15T09:30"` for a time. Don't use `toISOString()`, which gives UTC
and can land on the wrong day:

```js
const pad = (n) => String(n).padStart(2, "0");
const ymd = (d) => `${d.getFullYear()}-${pad(d.getMonth() + 1)}-${pad(d.getDate())}`;
```

### API

**Tasks**

- `tend.tasks.list({ list_id?, include_completed? })` → tasks
- `tend.tasks.dueBetween(from, to)` → open tasks due from `from` (included)
  to `to` (not included)
- `tend.tasks.lists()` → `[{ id, name, color }]`
- `tend.tasks.create({ title, notes?, list_id?, parent_id?, due?, priority?, rrule?, tags? })` → task
- `tend.tasks.update(id, { ...same fields })` → task
- `tend.tasks.complete(id)`

A task looks like `{ id, list_id, parent_id, title, notes, due, priority (0-3), rrule, completed_at, tags, created_at }`.
`rrule` is an iCalendar repeat rule such as `"FREQ=WEEKLY;BYDAY=MO"`.

**Events**

- `tend.events.between(from, to)` → occurrences `[{ event, start, end }]`,
  with repeating events expanded
- `tend.events.create({ title, start, end?, all_day?, notes?, location?, rrule? })` → event
- `tend.events.update(id, { ...same fields })` → event

**Other**

- `tend.notify(title, body)` shows a system notification.
- `tend.fetch(url, { method?, headers?, body? })` → `{ status, body }`.
  Only `http` and `https` on the public internet: addresses on the
  computer itself or on a local or private network (`localhost`,
  `192.168.x.x`, `10.x.x.x` and the like) are refused, and so are
  redirects (a 3xx status is returned as is). `body` is text (use `JSON.parse`). Responses
  over 2 MB fail, and requests time out after 20 seconds. Not-OK statuses
  such as 404 are returned, not thrown, so check `status`.
- `tend.ui.addView({ title })` adds the sidebar page.
- `tend.ui.addWidget({ name, title, description?, size? })` adds a widget
  people can put on the Dashboard or Today (`size`: `"s"`, `"m"` or `"l"`;
  `name`: lowercase letters, digits and dashes). Up to 8 per addon. Returns its
  type, `"addon:<id>:<name>"`.
- `tend.ui.addCommand({ name, title })` adds an entry to the command bar
  (Ctrl+K). Choosing it sends your main script a `"command"` event with the
  name: `tend.on("command", (name) => ...)`. Up to 12 per addon.
- `tend.context` is `{ kind: "main" }` in the main script and
  `{ kind: "widget", name }` in a widget.
- `tend.ui.setHeight(px)` (widgets only) sets the widget's height, 48 to 600
  pixels.
- `tend.on("data-changed", fn)` runs `fn` when tasks or events change,
  including changes from sync, Claude, or other addons.

### Widgets

Each widget on a page is its own sandboxed frame running **the same script**,
with the same permissions and limits as the main one, and
`tend.context.kind === "widget"`. Check it first:

```js
if (tend.context.kind === "widget") {
  const draw = async () => {
    const tasks = await tend.tasks.list();
    document.body.innerHTML = `<h1>Open tasks</h1><p>${tasks.length}</p>`;
  };
  tend.on("data-changed", draw);
  draw();
  tend.ui.setHeight(90);
} else {
  tend.ui.addWidget({ name: "count", title: "Open tasks", description: "How many tasks are open." });
}
```

Widgets can't add views, widgets or commands. tend draws the widget's heading
and frame and marks it "From the addon …", so a widget can't pass as part of
tend; in Edit mode its frame can't be clicked. When the addon is off or
removed, its widgets say so and can be removed.

### What a script can't do

Besides having no direct network access, a script's page has no WebRTC
(`RTCPeerConnection` and friends are `undefined`), can't create frames of
its own (`iframe`, `object`, `embed`: they are removed as soon as they are
added), and can't use `document.write`, `document.open` or
`setHTMLUnsafe`. Build your page with the DOM or `innerHTML` instead.

These limits narrow the ways a script could send data out without the
`network` permission, but browsers keep adding features, so they are not a
guarantee. Treat any addon you turn on as able to send out what it can
read, and only turn on addons you trust.

## Trying it out

1. Make a folder with `manifest.json` and your script or CSS.
2. **Settings → Manage addons… → Install from a folder…**, pick the folder.
3. Tick **On in this profile** and allow its permissions.
4. After editing your files, install the folder again to pick up the
   changes.

To see errors from a script, run tend in development (`npm run tauri dev`,
see [DEVELOPING.md](DEVELOPING.md)) and open the web inspector.

## What's not here yet

This is basic addon support. Not done yet: a place to browse and share
addons, automatic updates, settings pages for addons, and addons on Android
(they install there, but there's no folder picker yet, so only the samples
can be installed).
