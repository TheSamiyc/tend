# tend

> Working name. The real name comes later.

A lightweight, local-first, open-source planner for Windows and Android.

- **Tasks** with subtasks, tags, start and due dates, deadlines, time estimates, priorities and repeats, sorting, saved filters, templates, changing many at once, and search across tasks and events
- **Calendar** with day, week, month and agenda views, repeating events (change one or all), optional time zones, tasks placed at their start time, drag to reschedule (mouse or pen), and `.ics` import and export
- **Reminders** through your system's notifications: up to five per task or event, snooze, a list of the day's reminders, a summary of what you missed while tend was closed, and reminder times per profile
- **Habits** to check off, count (glasses, pages) or time, each on its own schedule (every day, some days of the week, every few days), with streaks that only count the days a habit is due, the last week at a glance, and a reminder if it isn't done yet
- **Goals** with milestones and a target date; tasks and habits can count toward a goal, and its progress bar fills as they get done
- **Notes** in Markdown with checklists and links, pinned or about a goal, found by search; if two devices change a note at once, both versions are kept
- **Time tracking and focus**: start a timer from any task, type in time spent, see the week's log; focus sessions with breaks (25/5 by default, your own lengths) and a notification when each one ends, on Android too
- **Insights**: tasks done, time tracked, focus sessions and habits kept over a week, a month, 12 weeks or a year, next to the period before; plain counts, no scores, and you choose which charts show
- **Profiles** for different parts of your life. Each profile is either *local only* (never leaves the device, unless you turn on Claude for it) or *synced* (encrypted, through a folder you choose such as Google Drive or Syncthing)
- **AI assistant**: chat about your plans and let it add or change tasks, events, habits, goals and notes. Use Claude, ChatGPT, any model on OpenRouter, or your own OpenAI-compatible server, with your own API keys (kept in Windows Credential Manager or the Android Keystore; synced to your other devices only if you choose, encrypted inside a synced profile's folder). Save several connections and switch between them in one tap. It sees only the profiles you turn it on for, and shows you every change to allow or decline first
- **Claude via MCP**, so Claude Desktop can read and edit your tasks and events. You choose which profiles Claude can see
- **Addons** that add features, change themes or connect other apps, with permissions you approve per profile

Built with [Tauri 2](https://tauri.app) and TypeScript. Your data lives in a SQLite file per profile on your device.

## Status

All four steps of the first version are in, and since then habits, time
tracking, goals, notes, Insights and the AI assistant. Installers for Windows
and Android are on the [releases page](https://github.com/TheSamiyc/tend/releases);
[CHANGELOG.md](CHANGELOG.md) says what each version added. See
[docs/PLAN.md](docs/PLAN.md) for the roadmap,
[docs/DEVELOPING.md](docs/DEVELOPING.md) to build it,
[docs/DESIGN.md](docs/DESIGN.md) for the design system, and
[docs/ADDONS.md](docs/ADDONS.md) to write an addon.

## License

[MIT](LICENSE)
