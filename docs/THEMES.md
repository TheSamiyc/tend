# Themes

tend's look comes from one place: a **theme**, plus the changes you make on top
of it. You can change both without code on **Settings → Change the
appearance…**, or write a theme file by hand (or ask Claude to). Everything the
Appearance page can do, a theme file can do too, and **Save as theme** turns
what you picked into a file.

- Built-in themes: **Minimal** (the default), **Paper**, **Slate** and
  **High contrast**.
- Your themes live in the `themes` folder in tend's data folder
  (**Open themes folder** on the Appearance page). Each one is a `.json` file.
- **Import…** copies a theme file into that folder; **Export…** saves the look
  you have now as a file to share.

## How the pieces fit

```
tend's defaults  ←  the theme you chose  ←  your changes  ←  theme addons' CSS
```

Each layer only sets what it wants; the rest comes from the layer underneath.
Your changes are kept in `appearance.json` in tend's data folder:

```json
{
  "tend_appearance": 1,
  "base": "minimal",
  "changes": { "font": { "size": 16 }, "density": "roomy" }
}
```

`base` is a built-in theme (`minimal`, `paper`, `slate`, `contrast`) or one of
your files (`file:my-theme` for `themes/my-theme.json`). `changes` uses the
same format as a theme file, without `tend_theme`. tend also writes `updated`
(when it last changed), so the newest look wins when it syncs.

A profile can have **a look of its own** (Appearance, "Whose look"). It is kept
in that profile's layout file (`layouts/<profile id>.json`) as `look`, in the
same `{ base, changes }` form, and is used instead of `appearance.json` while
that profile is open.

**Sync.** For every synced profile, tend keeps the look and that profile's
layouts in its sync folder, encrypted with the profile's sync password like
your planner data. Layouts merge part by part (the Dashboard, Today, the
sidebar, the bottom bar and the task details choice, for each kind of device):
each part keeps the newest change, so arranging the Dashboard on one device and
the sidebar on another keeps both. A theme file the look uses travels with it;
if you already have a different theme with that name, the synced one is saved
as `<name>-synced` instead of replacing yours.

Choosing another theme replaces any **colors** you changed; your other changes
(text size, spacing, layout and so on) stay. **Clear my changes to this theme**
removes all of them, and **Reset to default** goes back to Minimal with no
changes. None of these touch your tasks, profiles or other settings, and
**Undo** steps back through them.

Theme addons (an addon with a `styles` CSS file, see
[ADDONS.md](ADDONS.md#themes)) still load last, so their CSS wins over the
theme. They can do anything CSS can; theme files can't break tend.

## The format

A theme file is a JSON object. Every part except `tend_theme` is optional.
[`theme.schema.json`](theme.schema.json) describes it for editors that check
JSON.

```json
{
  "$schema": "https://raw.githubusercontent.com/TheSamiyc/tend/main/docs/theme.schema.json",
  "tend_theme": 1,
  "name": "Evening",
  "author": "Sam",
  "description": "Warm and dark.",
  "mode": "dark",
  "colors": {
    "light": { "bg": "#fbf8f1", "panel": "#f2ede1", "line": "#e5ddcc", "text": "#2a2620", "muted": "#685f52", "danger": "#b3361f" },
    "dark":  { "bg": "#1d1b17", "panel": "#25221d", "line": "#37332b", "text": "#eee7da", "muted": "#a59c8c", "danger": "#ff7a5c" }
  },
  "accent": null,
  "font": { "family": "serif", "size": 15 },
  "shape": { "radius": 10 },
  "density": "comfortable",
  "layout": { "sidebar": "left", "start": "dashboard" }
}
```

| Part | Values | Default |
| --- | --- | --- |
| `tend_theme` | The format version: `1`. Required. | |
| `name`, `author`, `description` | Text (60, 80 and 300 characters at most). | |
| `mode` | `"light"`, `"dark"` or `"system"` (follow the system). | `"system"` |
| `colors.light`, `colors.dark` | Any of `bg`, `panel`, `line`, `text`, `muted`, `danger`, as `#rrggbb` or `#rgb`. A theme that gives only one mode's colors uses them in both modes. | Minimal's |
| `accent` | A color for buttons and highlights everywhere, or `null` to use each profile's own color. | `null` |
| `font.family` | `"system"`, `"legible"`, `"serif"`, `"rounded"`, `"mono"`, or the name of a font installed on the device, like `"Inter"` (letters, digits, spaces, dots and dashes). | `"system"` |
| `font.size` | Body text in pixels, 12 to 22. Every other size follows it. | `14` |
| `shape.radius` | Roundness of cards, buttons and fields in pixels, 0 to 20. | `8` |
| `density` | `"compact"`, `"comfortable"` or `"roomy"`: how much space there is between things. | `"comfortable"` |
| `layout.sidebar` | `"left"` or `"right"`. | `"left"` |
| `layout.start` | The page tend opens to: `dashboard`, `today`, `upcoming`, `all`, `calendar`, `habits`, `goals`, `notes`, `time`, `insights` or `assistant`. | `dashboard` |
| `elements.<kind>` | How one kind of element differs, everywhere: `headings`, `sidebar`, `tasks` (task and habit rows), `widgets` (widgets and cards) or `buttons`. Each may have `font` (as `font.family`), `size` (percent of the base text size, 80 to 160), `color` (its text, as hex; not for buttons) and `radius` (0 to 20; not for headings). Edit mode's Restyle writes these. | none |

### Layouts in a theme

A theme can also say where things are, with `layouts`: per kind of device
(`desktop`, `phone`), any of `dashboard` and `today` (lists of blocks),
`nav` (`order`, `hidden`, `names`), `bottom` (up to 5 view ids) and
`details` (`popup` or `panel`), in the same form as a profile's layout file.
A part the profile has arranged itself wins; the theme's is used for the
rest, and **Reset the layout** goes back to the theme's. **Save as theme**
can include the open profile's layout.

```json
"layouts": {
  "desktop": {
    "dashboard": [
      { "id": "q", "type": "quick-add", "size": "l" },
      { "id": "m", "type": "month", "size": "m" }
    ],
    "nav": { "order": ["dashboard", "calendar", "today"], "hidden": ["insights"] }
  }
}
```

Every part is checked when it is used, like a profile's own: a widget type
that doesn't exist shows as "not available", and a part that makes no sense
falls back to tend's default.

An element's own color goes through the same check as the theme's colors: if
it wouldn't read on the background and panels, tend darkens or lightens it, in
each mode.

What the colors are for: `bg` is the page, `panel` the sidebar and quiet areas,
`line` the dividers, `text` and `muted` the main and secondary text, and
`danger` warnings and delete buttons. Everything else (field borders, hover,
selected items, the accent's shades) is worked out from these; see
[DESIGN.md](DESIGN.md#colors).

## What tend checks

A theme can't make tend unusable, whoever wrote it:

- **Not a theme:** a file that isn't JSON, isn't an object, or has no
  `"tend_theme"` is refused with a message.
- **Parts it can't use** (a color that isn't hex, an unknown key, a text size
  of 99) are left out or brought into range, and tend lists them when you
  import the file or open the Appearance page.
- **Readable colors:** `text`, `muted` and `danger` must have a contrast of at
  least 4.5:1 (WCAG AA) with both `bg` and `panel`. If they don't, tend moves
  them toward black or white just enough, and says which ones it changed.
  Field borders are kept at 3:1. The accent always gets readable text on it.
- **Controls stay big enough:** at least 32px tall with a mouse and 44px on a
  touch screen, whatever the text size or density.
- **Newer files:** a theme made for a newer tend (`"tend_theme": 2`) loads
  what this version understands and says the rest was left out.
- **Size:** theme and appearance files can be at most 512 KB.

Because only plain values are accepted (never CSS), a theme file can't hide or
reword anything on screen. That's what theme addons are for, with the warning
that comes with installing one.
