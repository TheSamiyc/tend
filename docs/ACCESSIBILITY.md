# Accessibility

tend should be easy to use however you use it: mouse, touch, keyboard, larger
text, high contrast or a screen reader. This page says what is in place, what
the tests check on every change, and what has not been tried with real
assistive technology yet.

## What is in place

- **Keyboard.** Every control is reachable with Tab. The first Tab stop is
  "Skip to main content". When a page redraws, the keyboard stays on the same
  control (or the nearest sensible one) instead of jumping to the top.
- **Command bar (Ctrl+K).** Search and run anything: go to a view, list,
  filter, tag, goal or addon view; create a task, event, habit, goal or note;
  start or stop a timer; change the mode, theme or text size; open settings.
  It is a combobox with a list of options, read out as you move.
- **Shortcuts.** Ctrl+N new task, Ctrl+= / Ctrl+- / Ctrl+0 text size, and a
  "Keyboard shortcuts" list in the command bar. On a Mac, ⌘ instead of Ctrl.
- **Edit mode without dragging.** Ctrl+E turns it on and off. Every block
  and sidebar view can be moved with the arrow keys or its Move buttons,
  widgets resized with Shift+arrows or their size button, and removed with
  Delete; "Restyle…" reaches every style box. A long press starts Edit mode on
  a touch screen.
- **Calendar without dragging.** On a focused calendar item, Alt+Left/Right
  moves it a day; Alt+Up/Down moves a timed item 15 minutes, or a week in the
  month view.
- **Where you are.** The current item in the sidebar is marked
  (`aria-current`), the window title names the page, and changing page is
  announced.
- **Text and spacing.** Text from 12 to 22px and three spacing levels, set
  in Appearance or with the shortcuts. Controls grow with the text and keep
  their minimum size (32px on desktop, 44px on touch).
- **Contrast.** Themes and custom colors are corrected to at least 4.5:1 (see
  [THEMES.md](THEMES.md)). The High contrast theme and Windows contrast themes
  (`forced-colors`) are supported.
- **Reduced motion** stops all transitions.
- **Safe mode.** If a theme, layout or addon makes tend hard to use, "Restart
  in safe mode" (command bar, or Appearance → Start over) starts tend with the
  default look and layout and no addons, without changing anything on disk.
  tend also starts in safe mode by itself after two starts that didn't finish.
- **Addon widgets** are frames with the widget's name as their title. What is
  inside is the addon's, so its accessibility depends on the addon.

## What the tests check

`npm run test:ui` runs these on every pull request:

- axe-core (WCAG 2.1 A and AA rules) on every view and every dialog, in light
  and dark mode, on a desktop and a phone-sized screen, and on the command bar.
- Nothing spills off a 1200px or 390px screen with the largest text and Roomy
  spacing.
- Tap targets on a phone are at least 44px.
- Edit mode: axe on the page and the style box; moving, resizing and
  removing by keyboard, mouse and touch; Undo and Reset.
- Keyboard focus survives a redraw; the command bar works from the keyboard
  alone; shortcuts work; calendar items move with Alt+arrows.

## Not verified yet

These have **not** been tried with real assistive technology. Automated checks
catch missing names and roles, not whether the experience is good:

- Screen readers: NVDA and Narrator on Windows, TalkBack on Android.
- Windows Magnifier and Android font scaling beyond the in-app sizes.
- Voice control (Windows Voice Access, Android Voice Access).
- Switch access on Android.

Reports from people who use these are very welcome.
