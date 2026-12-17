# Design system

tend should look calm and plain and get out of the way, and let people make it
their own. It should work the same with a mouse on Windows and with a thumb on
Android. Everything lives in
[`src/styles.css`](../src/styles.css) (tokens, then components, then views),
[`src/theme-file.ts`](../src/theme-file.ts) (themes: their format, checks and
the CSS variables they set), [`src/appearance.ts`](../src/appearance.ts) (the
look in use), [`src/theme.ts`](../src/theme.ts) (accent colors) and
[`src/icons.ts`](../src/icons.ts) (icons). There is no CSS framework and no
icon font.

**Minimal by default, changeable everywhere.** The default look is the Minimal
theme. People change fonts, text size, colors, roundness, spacing and layout on
the Appearance page or in a theme file ([THEMES.md](THEMES.md)). So a new rule
must take every size from the tokens below: a hard-coded `14px` won't follow
the person's text size, and a hard-coded `12px` gap won't follow their
spacing.

## Rules

- **Use the tokens.** A new rule takes its colors, spacing, sizes and timing
  from the variables below. Raw values are only for one-off geometry, such as
  the calendar's hour height, and hairlines (1px borders).
- **Every look must keep these rules.** Themes and the person's own colors go
  through the same checks: text is moved until it reads (see THEMES.md), and
  controls keep their minimum size at any density or text size.
- **Text reads at WCAG AA.** Body text and muted text have a contrast of at
  least 4.5:1 with the background and the panel, in light and dark mode.
  Field borders are at least 3:1. The UI tests check this with axe-core.
- **Controls are big enough to hit.** On a desktop a control is at least 32px
  tall. On a touch screen (or under 720px wide) it is at least 44px. Larger
  text and Roomy spacing make them taller, never shorter. The one exception is the
  dense calendar cells, whose buttons are at least 24px (WCAG 2.5.8). The UI
  tests measure this on a phone-sized screen.
- **Focus is always visible** from the keyboard, as a 2px ring in the accent
  color.
- **Focus never gets lost.** Views redraw on every change, so `render()` keeps
  the focused control (see `keepFocus` in `src/dom.ts`). Give a repeated
  control a `data-key` or `aria-label` so it can be found again.
- **Everything can be done from the keyboard.** Anything done by dragging has a
  key alternative. Actions people look for go in the command bar: register them
  with `registerCommands(source, () => commands)` from `src/commands.ts`.
- See [ACCESSIBILITY.md](ACCESSIBILITY.md) for what is tested and what is not.
- **Motion is short and optional.** Hovers and changes take 160ms; things
  that travel (another view, the phone's menu, dialogs) take 240ms. All motion
  stops when the system asks for reduced motion.
- **Redraws are smooth.** `render()` runs inside a view transition, so the old
  frame stays up until the new one is built: no blank flash. Showing another
  view fades it in; any other redraw swaps in place and keeps every scroll
  position. Since views are rebuilt on each redraw, use CSS transitions for
  state changes and keep keyframe animations for one-off moments (a class
  added with `play()` from `src/dom.ts`), or they replay on every redraw.
- **Windows contrast themes work.** Under `forced-colors`, selected items use
  the system's highlight colors.

## Tokens

### Colors

Themes can override the public colors (see [ADDONS.md](ADDONS.md#themes)):

| Variable | Use | Light | Dark |
| --- | --- | --- | --- |
| `--bg` | Page background | `#fbfbfa` | `#18181a` |
| `--panel` | Sidebar, quiet areas | `#f3f3f1` | `#202023` |
| `--line` | Dividers | `#e4e4e0` | `#2f2f33` |
| `--text` | Text | `#1d1d1b` | `#ececea` |
| `--muted` | Secondary text | `#696963` | `#9a9a94` |
| `--danger` | Destructive actions, overdue | `#c8372d` | `#ff6b5e` |
| `--accent` | The open profile's color | per profile | per profile |

Drawn from those, never set by a theme:

| Variable | Use |
| --- | --- |
| `--accent-fill`, `--on-accent` | Main buttons, selected items, today. `theme.ts` uses the profile color as it is when white text reads on it. A light color (such as yellow) gets dark text instead. A middle color is darkened just enough for white text. |
| `--accent-text` | The accent as text (tags) and focus rings. It moves toward `--text` until it reads on `--bg`. |
| `--accent-soft` | Selected nav item, calendar events (16% accent). |
| `--hover` | Hover background (7% text). |
| `--line-strong` | Field borders (42% text, 3:1). |
| `--danger-soft` | Hover behind a destructive button. |
| `--priority-1..3` | Task priority rings: green, amber, red. |
| `--scrim`, `--shadow-sm`, `--shadow-lg` | Behind dialogs, and elevation. |

`theme.ts` runs again on every render, and whenever light or dark mode or the
theme changes, because its result depends on the background.

The light and dark values of the public colors, and of `--series-*`,
`--priority-1..2`, `--scrim` and the shadows, are set by the theme in use
(`src/theme-file.ts` writes them into a `<style id="tend-theme">`). The values
in `styles.css` are only what shows before tend has started. Light or dark is
on `<html data-mode>`, chosen by the person (Light, Dark or Same as system).

### Spacing, type and shape

These are the values at the default size and spacing. Use the variable, never
the number: each one moves with the person's settings.

- Spacing on a 4px grid, times `--density` (0.75 Compact, 1 Comfortable,
  1.25 Roomy): `--space-1` 4px, `-2` 8, `-3` 12, `-4` 16, `-5` 20, `-6` 24,
  `-8` 32.
- Type, all drawn from `--font-size` (14px, set by the theme from 12 to 22):
  `--text-2xs` 11px (calendar hours), `--text-xs` 12 (meta, labels), `-sm` 13
  (hints), `-base` 14 (body), `-lg` 16 (quick add, section titles), `-xl` 18
  (dialog titles), `-2xl` 22 (view titles), `--text-display` 48 (the focus
  clock). Fonts are `--font` (from the theme; the system UI font by default)
  and `--mono`.
- Radius: `--radius` (8px, from the theme, 0 to 20) for cards and boxes,
  `--radius-sm` for controls, `--radius-lg` for dialogs.
- Sizes: `--control` is the larger of `--control-min` (32px, or 44px on touch)
  and `--control-size` (32px at 14px text, more with larger text or Roomy).
  `--icon` is 18px (20px on touch) and grows with the text. `--sidebar-width`
  is 240px.
- Motion: `--duration` 160ms, `--duration-slow` 240ms, `--ease` (entering,
  changing) and `--ease-out` (leaving).

## Components

| Class | What it is |
| --- | --- |
| `button` | Bare and text-like. Use it for list rows and inline actions. |
| `button.ghost` | An outlined button, for secondary actions. |
| `button.primary` | Filled with the accent. Use one per view or dialog. |
| `.danger` | Red text. Combine it with `.ghost` for an outlined destructive button. |
| `.icon` | A square button holding an icon. It always needs an `aria-label`. |
| `button.square` | A square `.ghost`, used for the arrows. |
| `.segmented` | A choice between a few views (Day, Week, Month). |
| `choiceGroup()` (`.choice`) | A setting with a few options, drawn like `.segmented` but made of radio buttons (arrow keys move, screen readers say "1 of 3"). In `src/dom.ts`. |
| `rangeField()` | A labeled slider with its value beside it. In `src/dom.ts`. |
| `.settings-section` | A titled group on a settings page such as Appearance. |
| `.notice` | An inline message that needs attention (a file that couldn't be read, colors that were adjusted). |
| `.field` | A label above an input. `.row` lays several out side by side. |
| `.check`, `.radio` | A label beside a checkbox or radio button. |
| `.hint`, `.chip`, `.empty` | Help text, item metadata, and empty states. |
| `.box` | A bordered group inside a dialog. |
| `dialog` + `.dialog-form` | Dialogs. The actions go last, with the primary action on the right. |
| `.toast` | A short message at the bottom, with an optional action such as Undo. |

Icons come from `icon(name)` in `src/icons.ts`. They are line drawings on a
24px grid that take the text color. To add one, add its path data there.

## Dashboard widgets

The Dashboard (`src/dashboard.ts`) is a grid of widgets. A widget type is
registered with `registerWidget({ type, title, description, size, load, view })`:

- `load(config, id)` fetches what it shows. If it rejects, the widget shows its
  error and a Try again button; the other widgets are not affected.
- `view(data, ctx)` draws it. It handles "nothing here" itself, with a line
  that says what to do.
- A widget is drawn again only when its data, size or settings changed, so a
  widget keeps its place, scroll and keyboard focus while the rest updates.
- Optional: `settings(config)` for fields in the widget's options, `defaults`,
  `sizes` (Small, Medium and Wide; one column on a phone) and `heading(config)`.

The layout (which widgets, their order, size and settings) is saved per
profile in `layouts/<profile id>.json` in the app's data folder, with one
Dashboard per kind of device (`desktop`, `phone`). Widgets of an unknown type
(an addon that is off) are kept in the file and shown as unavailable.

## Edit mode and layouts

The pencil (Ctrl+E; a long press on a touch screen) turns Edit mode on and off
(`src/editmode.ts`). While it is on:

- The Dashboard's widgets, Today's blocks and the sidebar's views have an
  outline and their own controls. Everything that can be dragged can also be
  done with buttons and keys: arrow keys move a focused block or view,
  Shift+arrows resize a widget, Delete removes it.
- A widget's insides are `inert`, so a click can't tick a task by accident.
- A click on a part of the page (a heading, the sidebar, a row, a widget, a
  button) opens a small style box for that kind of element (font, size, color,
  roundness), saved as the look's `elements` (see THEMES.md). "Restyle…" in
  the bar opens the same from the keyboard.
- Every change is saved at once; Undo in the bar steps back through layout and
  style changes together, and Reset puts the layout, the styles or both back.

Where things are is kept per profile and device type in the layout file
(`src/layout.ts`): the Dashboard, Today's blocks, the sidebar's order, hidden
views and names, the phone's bottom bar, and whether task details open as a
popup or a side panel. A part that can't be read falls back to its default.
The file also holds the profile's own look, if it has one, and `stamps`: when
each part (`desktop.dashboard`, `phone.nav`, `look`…) last changed. Sync
(`src-tauri/src/appearance.rs`, `follow`) merges the file with other devices'
part by part, newest stamp first, and tells the window with `layout-changed`
or `look-changed`. A computer and a phone have separate layouts; Appearance
offers to copy the other one's.

## Level 3: themes, addons and safe mode

Beyond the Appearance page and Edit mode:

- A theme file can carry `layouts` (see THEMES.md). They sit under the
  profile's own parts: `src/layout.ts` (`setThemeLayouts`, `deviceLayout`)
  layers them, and `changeLayout` only saves a part that differs from the
  theme's or that the profile already had.
- Addons can add widgets and command bar entries (`src/addons.ts`, see
  ADDONS.md). A widget is a sandboxed frame like the addon's own page, with
  the same permission checks; tend draws its heading and a "From the addon"
  line.
- Safe mode (`src/safemode.ts`) starts without addons, theme files, the saved
  look and the layouts, and doesn't write any of them. It is asked for from
  the command bar or Appearance, or chosen by itself after two starts in a row
  that didn't finish drawing the first page.

## Checking a change

`npm run test:ui` runs these checks:

- axe-core on every main view and the Appearance page, in light and dark mode,
  and the Appearance page under each built-in theme.
- The theme checks: bad files refused, bad parts left out, unreadable colors
  fixed, and the built-in themes needing no fixes.
- Accent contrast for eight profile colors, from white to black.
- Tap target sizes on a 390px phone.

Look at both color schemes, a phone width, a large text size (20px) and Roomy
spacing before you ship a visual change.
