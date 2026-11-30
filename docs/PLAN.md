# Quaoar plan

## Features

Core workflow (model already in `crates/core`):

- **Vertical sidebar** — tabs live on the left; the top bar is gone. Toggle to full-screen content.
- **Spaces** — separate sets of tabs, each with a name, icon and theme colour; swipe/shortcut to switch.
- **Favorites** — a row of icon tabs shared by every space.
- **Pinned tabs & folders** — per-space, nestable folders; closing a pinned tab unloads it and
  resets it to its home URL instead of removing it.
- **Today tabs** — unpinned tabs, newest first, **auto-archived** after 12 h idle (configurable).
- **Archive** — searchable list of closed/archived tabs, one click to restore into the original space.
- **Split view** — 2–4 tabs side by side, horizontal or vertical.
- **Command bar** — one fuzzy search over open tabs, archive, spaces and actions; falls back to
  "open URL" or "search the web".
- **Session restore** — atomic JSON save of the whole workspace.

Shell features (planned):

- **Peek / mini window** — links opened from other apps or pinned tabs open in a small floating
  window that can be promoted to a full tab.
- **Profiles per space** — separate cookie/cache stores via CEF `RequestContext`s.
- **Page tools** — copy URL, picture-in-picture, reader mode, per-site zoom, built-in ad blocking.
- **Little extras** — tab previews on hover, Easels/notes (later), keyboard-first everything.

## Architecture

```
┌────────────── shell (bin) ──────────────────────────────┐
│ CEF Views window                                         │
│ ┌──────────┐ ┌────────────────────────────────────────┐ │
│ │ sidebar  │ │ content area: 1 BrowserView, or a       │ │
│ │ (BrowserView │ split of 2–4 BrowserViews            │ │
│ │  rendering a │                                       │ │
│ │  local HTML  │                                       │ │
│ │  UI)         │                                       │ │
│ └──────────┘ └────────────────────────────────────────┘ │
│        ▲  JS ⇄ Rust via CEF message router                │
│        ▼                                                  │
│   quaoar_core::Workspace   ── save/load ──▶ session.json  │
└──────────────────────────────────────────────────────────┘
```

- The sidebar and command bar are a small local web UI (HTML/CSS/TS) loaded in their own CEF
  `BrowserView`, talking to Rust through CEF's message router. This keeps the chrome
  cross-platform and easy to style.
- The shell keeps a `HashMap<TabId, BrowserView>`; `quaoar-core` is the single source of truth
  for what exists, the shell only creates/destroys/places views. Unloaded pinned tabs have no view.
- CEF callbacks (`on_address_change`, `on_title_change`, `on_favicon_urlchange`) feed
  `Workspace::update_tab` / `set_favicon`; a timer calls `archive_idle` and drops returned views.

## Milestones

1. **Shell skeleton** — port the `cefsimple` example from `cef-rs`; one window, one tab, `--url`.
   Bundling helper processes on macOS via `cef`'s `bundle-cef-app`.
2. **Sidebar + tabs** — local HTML sidebar, open/close/switch tabs backed by `Workspace`,
   session restore.
3. **Spaces, pinning, folders, favorites** — drag and drop in the sidebar.
4. **Command bar** — `Cmd/Ctrl+T` overlay over `Workspace::command_bar`.
5. **Auto-archive + archive view.**
6. **Split view.**
7. **Peek window, profiles per space.**
8. **Packaging** — signed `.app`, AppImage/`.deb`, Windows installer.
