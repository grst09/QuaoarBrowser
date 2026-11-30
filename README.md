# Quaoar

Quaoar is a sidebar-first desktop browser written in Rust on top of Chromium (via the
[Chromium Embedded Framework](https://bitbucket.org/chromiumembedded/cef) and the
[`cef`](https://crates.io/crates/cef) crate). Inspired by Arc's workflow: vertical tabs,
spaces, pinned folders, auto-archiving and a command bar — with its own look.

## Status

| Part | State |
|------|-------|
| `crates/core` (`quaoar-core`) — browser model (spaces, tabs, folders, favorites, archive, split view, command bar, session save/load) | Done, 21 unit tests |
| `crates/shell` — CEF window, sidebar UI, web views | Not started — see [`docs/PLAN.md`](docs/PLAN.md) |

## Layout

```
crates/core/   UI-agnostic model; no Chromium dependency, fast to build and test
crates/shell/  (planned) the app: CEF browser views + sidebar/command bar UI
docs/PLAN.md   Feature list, architecture and milestones
```

## Build

Requires Rust 1.85+ (edition 2024).

```bash
cargo test
```

The shell, once added, will download CEF binaries (~300 MB) on first build.
