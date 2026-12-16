# Changes

Each version's section is what its release says and what the update prompt
shows. Write the next version's section before running the Release workflow;
the workflow refuses a version that has no section here.

## Unreleased

Rename this heading to the next version when releasing.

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
