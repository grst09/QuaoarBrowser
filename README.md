# Quaoar

Quaoar is a sidebar-first desktop browser written in Rust on top of Chromium (via the
[Chromium Embedded Framework](https://bitbucket.org/chromiumembedded/cef) and the
[`cef`](https://crates.io/crates/cef) crate). Inspired by Arc's workflow: vertical tabs,
spaces, pinned folders, auto-archiving and a command bar — with its own look.

![Quaoar with two tabs in split view](docs/images/split-view.png)

## Status

| Part | State |
|------|-------|
| `crates/core` (`quaoar-core`) — browser model (spaces, tabs, folders, favorites, archive, split view, command bar, session save/load) | Done, unit tested |
| `crates/shell` (`quaoar`) — the app: Chromium window, sidebar, command bar, split view, spaces, session restore | Working on Linux; macOS code ported from `cef-rs`'s example but not yet built on a Mac; Windows untested |

What works today:

- Sidebar with pinned tabs and folders, unpinned "today" tabs, favorites and a space switcher
- Drag and drop in the sidebar: reorder tabs and folders, drop tabs into folders, drag between
  today / pinned / favorites (pinning or unpinning on the way), or onto a space to move it there.
  With no favorites yet, the command bar becomes the favorites drop zone while dragging.
- Rename spaces (double-click the space name or its ✎) and folders (✎ on hover); new spaces and
  folders start in rename mode. Enter or clicking away saves, Escape cancels.
- Click a space's icon to pick its icon (or type any emoji) and colour (swatches or hex), or to
  delete it. Folders have a delete button. Deleted tabs go to the archive, so nothing is lost.
- Command bar (`Ctrl/Cmd+T` or `Ctrl/Cmd+L`): fuzzy search over tabs, spaces, archived tabs and
  actions; otherwise opens the URL or searches the web
- Spaces with their own colour, `Ctrl/Cmd+1…9` to switch
- Split view of up to 4 tabs, side by side or stacked; add (◫), remove (⊟ on a tab), flip (⇅) or
  close it; clicking into a pane makes it the active tab
- Links that open new windows become tabs — except from pinned tabs and favorites, where they open
  in a **peek**: a floating preview over the page (Esc closes, Ctrl/Cmd+Enter or "Open as tab" keeps it)
- Per-space profiles: a space can keep its own cookies, logins and storage (space icon → "Separate
  cookies and logins"); its profile folder is removed when the space is deleted
- Right-click menus on tabs (split, duplicate, copy URL, reload, pin/favorite, back to pinned page,
  move to space, close), folders (rename, collapse, move, delete) and space buttons
- Unpinned tabs idle for 12 h are archived; closing a tab archives it; closing a pinned tab unloads it
- Archive panel (click "N archived" or "Show Archive" in the command bar): filter, restore, remove or clear
- Session saved continuously and restored on launch
- Pages with unsaved changes can ask before their tab closes (asked in the sidebar: Stay / Leave)
- Chromium's sandbox is on for Linux when it can run (not as root; on Ubuntu 24.04+ it needs the
  setuid `chrome-sandbox` helper or user namespaces allowed — the app says why if it's off)
- Settings (⚙ in the sidebar footer, or "Settings" in the command bar): auto-archive delay or never,
  archive size, search engine (7 presets or a custom URL with `%s`), sidebar on the left or right

### Keyboard shortcuts

`Ctrl` on Linux/Windows, `Cmd` on macOS.

| Keys | Action |
|------|--------|
| `Ctrl+T` | New tab (type an address or search right away) |
| `Ctrl+L` | Command bar |
| `Ctrl+W` | Close tab (unload if pinned) |
| `Ctrl+D` | Pin / unpin tab |
| `Ctrl+S` | Show / hide sidebar |
| `Ctrl+R` | Reload |
| `Ctrl+[` / `Ctrl+]`, `Alt+←` / `Alt+→` | Back / forward |
| `Ctrl+1…9` | Switch space |
| `F12`, `Ctrl+Shift+I` | Developer tools |

## Layout

```
crates/core/           UI-agnostic model; no Chromium dependency, fast to build and test
crates/shell/          The app: CEF process setup, window, tab views, keyboard shortcuts
crates/shell/src/ui/   The sidebar and command bar (HTML/CSS/JS, embedded in the binary)
docs/PLAN.md           Feature list, architecture and milestones
scripts/run.sh         Build and run on Linux
```

## Build and run

Requires Rust 1.85+ (edition 2024).

```bash
cargo test          # core only; no Chromium download
scripts/run.sh      # Linux: builds the app and launches it
```

The first build of the app downloads Chromium (CEF) binaries, about 2 GB unpacked, into
`$CEF_PATH` (default `~/.local/share/cef`). Pass browser flags after the script, e.g.
`scripts/run.sh --url=https://example.com`. Data is stored in `~/.local/share/quaoar`
(`~/Library/Application Support/Quaoar` on macOS).

On macOS the app must run from its `.app` bundle (it needs its helper processes), so use
`scripts/package-macos.sh` below and open `target/package/Quaoar.app`.

## Packaging

| Platform | Command | Output in `target/package/` |
|----------|---------|-----------------------------|
| Linux | `scripts/package-linux.sh` | `quaoar-<ver>-linux-<arch>.tar.gz` (portable), `quaoar_<ver>_<arch>.deb`, `Quaoar-<ver>-<arch>.AppImage` |
| macOS | `scripts/package-macos.sh` | `Quaoar.app`, `Quaoar-<ver>-macos-<arch>.dmg` |

- **`.deb`** installs to `/opt/quaoar` with a `quaoar` command, a desktop entry (it can be set as
  the default browser) and icons. It sets up Chromium's setuid sandbox helper, so the sandbox also
  works on Ubuntu 24.04+. Install with `sudo apt install ./quaoar_*.deb`.
- **AppImage** needs `appimagetool`, which the script downloads once (skip with `NO_APPIMAGE=1`).
- **macOS** needs Xcode command line tools. Without signing settings the app is signed ad hoc:
  it runs on the Mac that built it; elsewhere, right-click → Open the first time. For distribution
  set `MACOS_SIGN_IDENTITY` (Developer ID) and optionally `NOTARY_PROFILE` to notarize.
- Opening Quaoar while it's already running (e.g. a link from another app) opens the link in a
  new tab of the running window.

GitHub Actions (`.github/workflows/package.yml`) builds and launch-tests the Linux packages and
the macOS app on every push, and attaches them to a GitHub release for `v*` tags.
