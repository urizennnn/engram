# Engram

A desktop workspace for AI agent sessions: Claude Code sessions grouped into workspaces, products and
sub-sessions, with memory per group, a coordinating Chief, a kanban board, reminders, local dictation and
a viewer pane. Built with Tauri 2 (Rust) and React.

- What it does and what comes next: [docs/FEATURES.md](docs/FEATURES.md)
- The app: [engram/](engram/)

## Build

Needs macOS 15 or later, Rust, Node with pnpm, and Claude Code signed in.

```bash
cd engram
pnpm install
pnpm tauri build --bundles app
```

The app is written to `engram/src-tauri/target/release/bundle/macos/Engram.app`. Its data lives in `~/Engram`.

Run the tests with `cargo test` in `engram/src-tauri`.
