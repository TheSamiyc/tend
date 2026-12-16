# Changes

Each version's section is what its release says and what the update prompt
shows. Write the next version's section before running the Release workflow;
the workflow refuses a version that has no section here.

## Unreleased

- **Appearance.** A new page in Settings to change how tend looks, with every change showing at once: light, dark or the same as your system; the font and text size; one accent color everywhere or each profile's own; the theme's colors; roundness; Compact, Comfortable or Roomy spacing; the sidebar on the left or right; and the page tend opens to. Undo steps back through your changes, and Reset goes back to the default look without touching anything else.
- **Themes.** Four built-in themes (Minimal, Paper, Slate and High contrast), and your own: save the look you made as a theme file, import one, or export it to share. Theme files are plain JSON you can edit by hand (see docs/THEMES.md). tend checks every theme and quietly fixes colors that would be hard to read, and says what it changed.
- **Dashboard.** tend now opens to a Dashboard of small widgets: quick add, today's tasks, upcoming events, a month calendar, habits to check off, a timer, goal progress, a pinned note and an Insights chart. Add widgets, make them small, medium or wide, move them, change their settings or remove them from each widget's ⋯ button. Each profile has its own Dashboard. To open to Today as before, choose it under Appearance, "Open tend to".
- **Edit mode.** Press the pencil (or Ctrl+E, or long-press on a phone) to arrange tend your way, then Done. Drag widgets to move them and their corner to resize them, or use the arrow keys. Reorder, rename and hide the sidebar's views. Today is now made of blocks too: add habits, events or any widget to it, or take away the quick-add box. Tap a heading, the sidebar, a row, a widget or a button to change its font, size, color or roundness everywhere. Undo steps back, and Reset puts things as they were.
- **Your layout, your way.** On a phone, a bottom bar holds the views you use most (choose them in Appearance). Task details can open in a side panel instead of a popup.
- **A look for each profile, and your look on every device.** A profile can have a look of its own (Appearance, "Whose look"), say dark for Work and light for Personal. Synced profiles now carry the look and their layouts to your other devices, encrypted like the rest of the profile. When the Dashboard is arranged on one device and the sidebar on another, both changes are kept. Computers and phones keep separate layouts, and Appearance can copy one to the other.
- **Go further.** Theme files can arrange the Dashboard, Today, the sidebar and the bottom bar, and "Save as theme" can include your layout. Addons can add Dashboard widgets (each in its own sandbox, marked with the addon's name) and command bar entries (see docs/ADDONS.md).
- **Safe mode.** If a theme, layout or addon gets in the way, "Restart in safe mode" starts tend with its default look and no addons, without changing anything. tend also starts in safe mode by itself if it didn't finish starting twice in a row.
- **Command bar.** Press Ctrl+K (⌘K on a Mac), or the button next to search, to find and run anything: go to a view, list or tag, add a task or event, start a timer, switch profile, change the theme or text size.
- **Keyboard.** Ctrl+N adds a task, Ctrl+= and Ctrl+- change the text size, and Ctrl+0 resets it. The keyboard now stays where it was when the page updates, the first Tab skips to the page, and calendar items move with Alt and the arrow keys. See every shortcut under "Keyboard shortcuts" in the command bar.

## 0.3.1

- **More AI services for the assistant.** Besides Claude, connect ChatGPT (OpenAI), any model on OpenRouter, or your own OpenAI-compatible server such as Ollama or LM Studio. Save as many connections as you like and switch between them in one tap from the chat, without typing a key again. Each key stays in Windows Credential Manager or the Android Keystore on that device. Your Claude key from 0.3 carries over.
- **Sync an AI key to your other devices, if you want to.** Off unless you turn it on for a connection. The connection and its key then travel only inside a synced profile's sync folder, encrypted with that profile's sync password like your planner data, and land in each device's own key store. Changing it on one device updates the others; removing it removes it everywhere.

## 0.3.0

- **Time tracking and focus.** Start a timer from any task or type in time spent, and see the week's log. Focus sessions with breaks (25/5 by default, or your own lengths), with a notification when each one ends, on Android too.
- **Goals** with milestones and a target date. Tasks and habits can count toward a goal, and its progress bar fills as they get done.
- **Notes** in Markdown with checklists and links, pinned or about a goal, and found by search. If two devices change the same note at once, both versions are kept.
- **Insights**: tasks done, time tracked, focus sessions and habits kept over a week, a month, 12 weeks or a year, next to the period before. You choose which charts show, and every chart has a table view.
- **Claude in tend.** Chat with Claude inside the app using your own Anthropic API key, kept in Windows Credential Manager or the Android Keystore. It is off until you turn it on for a profile, it only sees the profiles you allow, and it asks before it changes anything.
- Claude Desktop (MCP) can work with time entries, goals and notes, and read the Insights counts.
- Hovered buttons keep readable text in every profile color.

## 0.2.0

The first release with installers.

- **Tasks** with subtasks, tags, start and due dates, deadlines, estimates, priorities and repeats, sorting, saved filters, templates, changing many at once, and search across tasks and events.
- **Calendar** with day, week, month and agenda views, repeating events, optional time zones, drag to reschedule, and `.ics` import and export.
- **Reminders** through system notifications, up to five per item, with snooze, the day's list, and a summary of what you missed while tend was closed.
- **Habits** to check off, count or time, each on its own schedule, with streaks that only count the days a habit is due.
- **Profiles**, each local only or synced (encrypted) through a folder you choose, with keys kept in the system's key store.
- **Claude via MCP** for Claude Desktop, limited to the profiles you choose.
- **Addons** with permissions you approve per profile.
- Automatic updates on Windows, and update prompts on Android.
