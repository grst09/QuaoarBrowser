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
│        ▲  JS ⇄ Rust: console.log("quaoar:…") / JS calls   │
│        ▼                                                  │
│   quaoar_core::Workspace   ── save/load ──▶ session.json  │
└──────────────────────────────────────────────────────────┘
```

- The sidebar and command bar are a small local web UI (`crates/shell/src/ui/sidebar.html`,
  embedded in the binary and loaded as a `data:` URL) in their own CEF `BrowserView`. It sends
  JSON messages to Rust as `console.log("quaoar:{…}")`, which only the sidebar's client
  interprets, and Rust updates it with `execute_java_script`. A move to CEF's message router
  (renderer-side process handler) is planned once the UI grows.
- The shell keeps a `HashMap<TabId, BrowserView>`; `quaoar-core` is the single source of truth
  for what exists, the shell only creates/destroys/places views. Unloaded pinned tabs have no view.
- CEF callbacks (`on_address_change`, `on_title_change`, `on_favicon_urlchange`) feed
  `Workspace::update_tab` / `set_favicon`; a timer calls `archive_idle` and drops returned views.

## Milestones

1. ~~**Shell skeleton**~~ — done: CEF process setup, Views window, `--url`.
2. ~~**Sidebar + tabs**~~ — done: open/close/switch tabs backed by `Workspace`, session restore.
3. ~~**Spaces, pinning, folders, favorites**~~ — done, including sidebar drag and drop and
   renaming, deleting (tabs go to the archive) and a space icon/colour picker.
4. ~~**Command bar**~~ — done.
5. ~~**Auto-archive + archive view**~~ — done: auto-archive, archive panel, restore via panel or
   command bar.
6. ~~**Split view**~~ — done: up to 4 tabs, side by side or stacked. Still to do: drag to resize panes.
7. ~~**Peek window, profiles per space**~~ — done. Peek keyboard input needs a window manager
   on Linux (every desktop has one; bare X servers used for testing don't).
8. ~~**Packaging**~~ — Linux (.tar.gz, .deb, AppImage) and macOS (.app, .dmg) done, built and
   launch-tested in CI. Still to do: Windows (needs the sandbox/bootstrap setup from `cef-rs`),
   auto-update.

Also open: the Chromium sandbox on macOS and Windows (on for Linux), resizing split panes by
dragging, and asking pages with unsaved changes before quitting the app (closing a tab asks;
quitting closes everything).
