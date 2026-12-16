# UI, customization and accessibility plan

Agreed with the project owner on 2026-12-16. tend stays **minimal by default
and becomes customizable almost everywhere**: by settings for everyone, and by
theme files (and addons) for people who want to go further. Both write the same
thing, so there is one source of truth for how tend looks.

## Decisions

- **Two linked ways to customize:** the Appearance page and theme files. What
  the page (and later Edit mode) changes is saved as the person's changes on
  top of a theme, and can be saved as a theme file ([THEMES.md](THEMES.md)).
- **Layout in three levels.** 1: navigation (reorder, hide, rename, start
  page, phone bottom bar). 2, the default and fully tested level: Today and the
  Dashboard as blocks, task details as a side panel or popup, sidebar left or
  right. 3, for power users: free-form layouts through theme files and addons,
  with a reset that always works and a safe-mode start.
- **Edit mode:** a pencil button (Ctrl+E, long-press on phones) to drag,
  resize, hide and restyle things, with Undo, Reset and Done; keyboard and
  touch alternatives for every drag.
- **Dashboard:** its own page above Today, and the default start page; a grid
  of widgets (mini calendar, upcoming events, today's tasks, habit tracker,
  timer, goal progress, pinned note, quick add, Insights charts). Addons can
  add widgets, inside their sandbox.
- **Profiles and devices:** one look for the whole app by default, with an
  optional look per profile; Dashboard and Today per profile; layouts per
  device type (desktop, phone); all of it follows the person through sync.
- **Accessibility floor on every screen:** WCAG AA text, 3:1 borders, 44px
  touch and 32px mouse targets, full keyboard use with a Ctrl+K command bar,
  screen reader labels, reduced motion, Windows contrast themes and text
  scaling, checked by automated tests. Specific needs can come later as
  addons.

## Milestones

One pull request each, based on `main`, the next one started after the last
is merged.

- [x] **1. Theme files and the Appearance page.** Theme format with checks and
  readable-color fixes, built-in themes, Appearance page with live preview,
  Undo, save/import/export, reset; light/dark/system; font, text size,
  roundness, spacing; sidebar side; start page.
- [x] **2. Accessibility on every screen and the command bar.** Audit and fix
  every view and dialog; keyboard flow and focus; keyboard alternative to
  calendar drag; text scaling; Ctrl+K command bar with registrable commands;
  tests for all of it.
- [x] **3. Dashboard and widgets.** Dashboard view and start page; widget
  architecture (config, loading, empty and error states, updates only when
  their data changes); widget picker; the built-in widgets; layout saved per
  profile.
- [x] **4. Edit mode.** Pencil button and shortcuts; outlines; drag, resize,
  hide, add; contextual styling per kind of element; Undo, Reset, Done; keyboard
  and touch editing; Today as blocks; task details as panel or popup;
  navigation reorder, hide, rename; phone bottom bar.
- [x] **5. Profiles, devices and sync.** Optional per-profile look; desktop and
  phone layouts; syncing the look and layouts without overwriting changes made
  on two devices.
- [ ] **6. Level 3 hooks.** Theme-defined layouts, addon widgets and interface
  extensions, safe-mode start; documented interfaces.
