# Plan

Agreed on 2026-12-14. Windows and Android first.

## Stack

- **Tauri 2** for one app on Windows and Android, with small installers
- **TypeScript** for the interface, so addons are easy to write
- **SQLite**, one database file per profile
- **MIT** license

## v1 roadmap

### 1. Core app with profiles
- Repo and Tauri app set up
- Profiles: each one is its own data file with its own tasks, calendar and addon settings. Switch from a menu
- Tasks: due dates, priorities, lists, subtasks, tags, repeating tasks
- Calendar: day, week and month views, repeating events, `.ics` import and export
- Done when it runs on Windows

### 2. Notifications, sync and Android
- Reminders through system notifications on Windows and Android
- Per-profile sync switch:
  - **Local only**: data never leaves the device (unless the person turns on the AI assistant or Claude Desktop for it)
  - **Synced**: through a folder the user picks (Google Drive, Syncthing, ...), encrypted with a password the user chooses
- Offline edits on two devices are merged, not overwritten
- Build and test on Android

### 3. Claude through MCP
- A local MCP server (desktop only in v1) that can list, add, edit and complete tasks and events
- The user chooses which profiles Claude can see
- Changes Claude makes reach the phone through sync
- Done when Claude Desktop can "add a task for Friday" and it shows up in the app

### 4. Addon support
- Addon API for features, themes and integrations with other apps
- Permission prompts (internet, read tasks, ...) approved per profile
- Addons are turned on per profile
- Polished addon tooling and sample addons come after v1

## After v1 (done)
- Habits, and a history of completed tasks
- Time tracking and focus sessions
- Goals with milestones, and Markdown notes
- Insights: counts of what got done, with charts you choose
- In-app Claude chat with your own API key, opt-in per profile
- Release notes from `CHANGELOG.md`, one version across all files, and a check of each published release

## Later
- Final app name
- A dedicated sync service
