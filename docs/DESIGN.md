# Design system

tend should look calm and plain and get out of the way. It should work the same
with a mouse on Windows and with a thumb on Android. Everything lives in
[`src/styles.css`](../src/styles.css) (tokens, then components, then views),
[`src/theme.ts`](../src/theme.ts) (accent colors) and
[`src/icons.ts`](../src/icons.ts) (icons). There is no CSS framework and no
icon font.

## Rules

- **Use the tokens.** A new rule takes its colors, spacing, sizes and timing
  from the variables below. Raw values are only for one-off geometry, such as
  the calendar's hour height.
- **Text reads at WCAG AA.** Body text and muted text have a contrast of at
  least 4.5:1 with the background and the panel, in light and dark mode.
  Field borders are at least 3:1. The UI tests check this with axe-core.
- **Controls are big enough to hit.** On a desktop a control is 32px tall. On
  a touch screen (or under 720px wide) it is 44px. The one exception is the
  dense calendar cells, whose buttons are at least 24px (WCAG 2.5.8). The UI
  tests measure this on a phone-sized screen.
- **Focus is always visible** from the keyboard, as a 2px ring in the accent
  color.
- **Motion is short and optional.** Transitions are 160ms. All motion stops
  when the system asks for reduced motion.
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

### Spacing, type and shape

- Spacing on a 4px grid: `--space-1` 4px, `-2` 8, `-3` 12, `-4` 16, `-5` 20,
  `-6` 24, `-8` 32.
- Type: `--text-xs` 12px (meta, labels), `-sm` 13 (hints), `-base` 14 (body),
  `-lg` 16 (quick add), `-xl` 18 (dialog titles), `-2xl` 22 (view titles).
  Fonts are `--font` (the system UI font) and `--mono`.
- Radius: `--radius` 8px for cards and boxes, `--radius-sm` for controls,
  `--radius-lg` for dialogs.
- Sizes: `--control` (32px, or 44px on touch) and `--icon` (18px, or 20px).
- Motion: `--duration` 160ms and `--ease`.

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
| `.field` | A label above an input. `.row` lays several out side by side. |
| `.check`, `.radio` | A label beside a checkbox or radio button. |
| `.hint`, `.chip`, `.empty` | Help text, item metadata, and empty states. |
| `.box` | A bordered group inside a dialog. |
| `dialog` + `.dialog-form` | Dialogs. The actions go last, with the primary action on the right. |
| `.toast` | A short message at the bottom, with an optional action such as Undo. |

Icons come from `icon(name)` in `src/icons.ts`. They are line drawings on a
24px grid that take the text color. To add one, add its path data there.

## Checking a change

`npm run test:ui` runs these checks:

- axe-core on Today, the month and week views and profile settings, in light
  and dark mode.
- Accent contrast for eight profile colors, from white to black.
- Tap target sizes on a 390px phone.

Look at both color schemes and a phone width before you ship a visual change.
