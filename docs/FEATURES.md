# Engram features

Engram is a desktop workspace for AI agent sessions. It groups Claude Code sessions into
**workspaces → products → sessions → sub-sessions**, gives each group its own memory, and talks to
agents over ACP (the Agent Client Protocol). This page lists what Engram does today and what comes next.

## Built (desktop, macOS)

### Organising work
- **Workspaces**, one per organisation, switched from the top bar (⌘K).
- **Products**: a code folder each, inside a workspace. Sessions in a product work in that folder.
- **Sessions and sub-sessions**: a sub-session lives where its parent lives and starts in its parent's mode.
  Sessions with no product work in a scratch folder of their own until you move them into a product.
- **Free sessions** belong to no workspace.
- **One kanban board** per place: To do, Running, Needs you, Review, Done. To-dos and sessions share the columns.
- Rename, move and delete workspaces, products and sessions. Folders and memory notes on disk are always kept.

### Sessions
- Claude Code runs through its ACP adapter, using your own Claude Code login.
- **Modes**: Ask before changes, Accept edits, Plan, Auto. Bypassing permissions is left out on purpose.
- **Permission cards**: when Claude wants to use a tool, the session moves to Needs you and shows the request.
- **Diffs** of every file change, and a Review column for turns that changed files.
- **Stop** a running turn at any time.
- **Moving a session** into a product restarts Claude there with the conversation so far.
- **Resuming**: a session carries on in the same Claude Code conversation. If Claude Code has deleted
  that conversation (it removes old ones after 30 days by default), Engram hands the new Claude the
  conversation so far.

### Memory
- Markdown notes per workspace and per product, kept in the workspace's folder.
- Every session gets a memory tool (list, read, search, write) and the current notes at its start.
- A memory editor in the app to read, edit and delete notes.

### Chief
- One pinned coordinator session in a right panel (⌘J). It plans work and runs it through other sessions.
- **Chief's tools**: overview, start a session, message a session, read a session, stop a session,
  read memory, create a workspace, and move a session between workspaces, products and Free sessions.
- Engram, not Claude, watches the sessions Chief started and wakes Chief when one finishes or needs
  you, at most 5 times in a row before it waits for you.
- Chief can't answer permission prompts and can't start sessions in a mode that skips them.

### Importing sessions
- **Import from Claude Code and Codex** (+ menu → Import sessions), grouped by the folder each worked in.
- **Full history**: every message, and every tool call (with diffs for Claude Code edits).
- **Claude Code sessions** imported into the product for their own folder carry on in Claude Code itself.
- **Every other import**, including all Codex sessions, hands the conversation to Claude with your next message.
- Engram's own sessions are not offered, and nothing is imported twice.

### Alerts, to-dos and reminders
- A macOS banner and a Dock bounce when a session finishes or needs you while you are in another app,
  with reminders while it keeps waiting.
- To-dos on the board with an optional due time; a banner when one is due.

### Dictation
- Speak instead of typing in any message box. Whisper runs on this Mac (whisper.cpp with Metal); nothing
  leaves the machine.
- The speech model (147 MB) is downloaded once from Settings and checked against its known checksum.
- A recording stops growing after 10 minutes.

### Viewer pane (⌘L)
- **A browser** for web pages and DuckDuckGo search, beside your sessions.
- **PDFs and images** shown in the browser; **Markdown, text and Word documents** drawn by Engram.
- Links and file paths in Claude's replies open here.
- Files are served under random per-file addresses, and served files never run scripts.

### Settings
- Your name and what Claude should call you.
- Light, dark or system theme.
- **Connectors**: MCP servers every session gets, by web address or by command. Their tokens and
  environment values live in the macOS Keychain, never in a file.

## Next

### Mobile app
- An **Expo** (React Native) app for iPhone and Android: the board, sessions, permission answers and Chief.
- Dictation on the phone uses the phone's own on-device speech recognition.

### Sync
- **Supabase** keeps workspaces, products, sessions, to-dos and memory in step between the desktop and the phone.

### Cloud runner
- The same Rust core, run headless in the cloud, so sessions keep working while the Mac is off.

## Known limits
- macOS only for now: agents start through a zsh login shell, and downloads use the system's `curl` and `shasum`.
- The app is signed ad hoc and has no automatic updates.
- Codex sessions continue in Claude Code: Engram runs Claude Code only.
- An imported Claude Code session continues in its original folder only when it is imported into the
  product for that folder; anywhere else, Claude gets the conversation but works in Engram's folder.
