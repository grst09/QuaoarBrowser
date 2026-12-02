//! Browser-process state: the [`Workspace`] plus the CEF views that show it.
//!
//! Everything here runs on CEF's UI thread, so the state lives in a
//! thread-local. CEF calls that can synchronously re-enter our handlers
//! (closing a browser) are queued and run after the state borrow is released.

use std::{
    cell::RefCell,
    collections::HashMap,
    path::PathBuf,
    time::{SystemTime, UNIX_EPOCH},
};

use cef::*;
use quaoar_core::{
    CommandKind, DropTarget, FolderId, Node, NodeRef, Section, SpaceId, SplitOrientation, Tab,
    TabId, TabSection, Workspace,
};
use serde::Deserialize;
use serde_json::{Value, json};

use crate::handlers::{self, ArchiveTick};

const SIDEBAR_HTML: &str = include_str!("ui/sidebar.html");
const SIDEBAR_WIDTH: i32 = 260;
const ARCHIVE_TICK_MS: i64 = 60_000;

struct Shell {
    ws: Workspace,
    session_path: PathBuf,
    window: Option<Window>,
    content: Option<Panel>,
    sidebar: Option<BrowserView>,
    sidebar_visible: bool,
    /// Live web views; unloaded pinned tabs and favorites have none.
    views: HashMap<TabId, BrowserView>,
    /// Tabs currently placed in the content panel.
    shown: Vec<TabId>,
    live_browsers: usize,
    closing: bool,
    /// Browser profiles of spaces that keep their own cookies and storage.
    contexts: HashMap<SpaceId, RequestContext>,
    /// The floating preview, if one is open.
    peek: Option<Peek>,
    /// Tabs asked to close that are waiting for their page (it may ask
    /// "leave site?"); they leave the workspace once the browser is gone.
    closing_tabs: std::collections::HashSet<TabId>,
    /// A page's "leave site?" question waiting for the user's answer.
    unload_prompt: Option<(TabId, JsdialogCallback)>,
}

/// A page previewed over the current tab (links opened from pinned tabs
/// and favorites). It isn't part of the workspace until promoted to a tab.
struct Peek {
    view: BrowserView,
    overlay: Option<OverlayController>,
    url: String,
    title: String,
}

thread_local! {
    static SHELL: RefCell<Option<Shell>> = const { RefCell::new(None) };
    static PENDING_CLOSE: RefCell<Vec<BrowserView>> = const { RefCell::new(Vec::new()) };
    /// Work that calls into CEF in ways that can re-enter our handlers
    /// synchronously; run once the state borrow is released.
    static PENDING_AFTER: RefCell<Vec<Box<dyn FnOnce()>>> = const { RefCell::new(Vec::new()) };
    /// Browsers to close whose view may already be gone (the peek's).
    static PENDING_CLOSE_BROWSERS: RefCell<Vec<Browser>> = const { RefCell::new(Vec::new()) };
}

/// Runs `f` against the shell state, then performs any queued browser closes.
fn after(f: impl FnOnce() + 'static) {
    PENDING_AFTER.with(|p| p.borrow_mut().push(Box::new(f)));
}

fn with<R>(f: impl FnOnce(&mut Shell) -> R) -> Option<R> {
    let out = SHELL.with(|cell| {
        let mut guard = cell.try_borrow_mut().ok()?;
        guard.as_mut().map(f)
    });
    let pending: Vec<_> = PENDING_CLOSE.with(|p| p.borrow_mut().drain(..).collect());
    let browsers = pending
        .into_iter()
        .filter_map(|v| v.browser())
        .chain(PENDING_CLOSE_BROWSERS.with(|p| p.borrow_mut().drain(..).collect::<Vec<_>>()));
    for browser in browsers {
        if let Some(host) = browser.host() {
            host.close_browser(1);
        }
    }
    let after: Vec<_> = PENDING_AFTER.with(|p| p.borrow_mut().drain(..).collect());
    for f in after {
        f();
    }
    out
}

fn now() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0)
}

pub fn data_dir() -> PathBuf {
    let home = || {
        std::env::var_os("HOME")
            .map(PathBuf::from)
            .unwrap_or_else(std::env::temp_dir)
    };
    if cfg!(target_os = "macos") {
        home().join("Library/Application Support/Quaoar")
    } else if cfg!(target_os = "windows") {
        std::env::var_os("APPDATA")
            .map(PathBuf::from)
            .unwrap_or_else(home)
            .join("Quaoar")
    } else {
        std::env::var_os("XDG_DATA_HOME")
            .map(PathBuf::from)
            .unwrap_or_else(|| home().join(".local/share"))
            .join("quaoar")
    }
}

pub fn save_session() {
    with(|s| s.save());
}

/// Creates the main window. Called once CEF's context is ready.
pub fn start(url: Option<String>) {
    let session_path = data_dir().join("session.json");
    let ws = quaoar_core::load(&session_path).unwrap_or_else(|e| {
        eprintln!(
            "quaoar: could not read {}: {e}; starting fresh",
            session_path.display()
        );
        Workspace::new()
    });
    SHELL.with(|cell| {
        *cell.borrow_mut() = Some(Shell {
            ws,
            session_path,
            window: None,
            content: None,
            sidebar: None,
            sidebar_visible: true,
            views: HashMap::new(),
            shown: Vec::new(),
            live_browsers: 0,
            closing: false,
            contexts: HashMap::new(),
            peek: None,
            closing_tabs: Default::default(),
            unload_prompt: None,
        })
    });
    with(|s| s.remove_stale_profiles());

    let sidebar = browser_view_create(
        Some(&mut handlers::SidebarClient::new()),
        Some(&CefString::from(
            data_uri(SIDEBAR_HTML, "text/html").as_str(),
        )),
        Some(&BrowserSettings::default()),
        None,
        None,
        Some(&mut handlers::FixedWidthViewDelegate::new(SIDEBAR_WIDTH)),
    );
    let content = panel_create(None);
    with(|s| {
        s.sidebar = sidebar;
        s.content = content;
    });
    window_create_top_level(Some(&mut handlers::MainWindowDelegate::new()));

    with(|s| match url {
        Some(url) => s.open_url(&url),
        None => s.show_fallback(),
    });

    let mut tick = ArchiveTick::new();
    post_delayed_task(ThreadId::UI, Some(&mut tick), ARCHIVE_TICK_MS);
}

/// Lays out the window once it exists: sidebar on the left, content on the right.
pub fn on_window_created(window: &mut Window) {
    with(|s| {
        window.set_title(Some(&CefString::from("Quaoar")));
        s.window = Some(window.clone());
        s.layout_window();
        window.show();
        s.place_views();
    });
}

/// Called when the user tries to close the window. Saves and closes every
/// browser; the message loop quits once the last one is gone.
pub fn on_window_close_requested() -> bool {
    with(|s| {
        if !s.closing {
            s.closing = true;
            s.save();
            s.close_peek();
            if let Some((_, callback)) = s.unload_prompt.take() {
                after(move || callback.cont(1, None));
            }
            let views: Vec<_> = s
                .views
                .drain()
                .map(|(_, v)| v)
                .chain(s.sidebar.clone())
                .collect();
            PENDING_CLOSE.with(|p| p.borrow_mut().extend(views));
        }
        s.live_browsers == 0
    })
    .unwrap_or(true)
}

/// A browser finished creating. `tab` is its tab (`None` for the sidebar
/// and the peek); the active tab and a new peek get keyboard focus.
pub fn on_browser_created(tab: Option<TabId>, is_peek: bool, browser: Option<Browser>) {
    with(|s| {
        s.live_browsers += 1;
        // The peek isn't focused: keys sent to its overlay get lost on Linux,
        // so focus stays on the page below, whose Escape closes the peek.
        let _ = is_peek;
        let wants_focus = tab.is_some() && tab == s.ws.active_tab && s.peek.is_none();
        if wants_focus && let Some(host) = browser.and_then(|b| b.host()) {
            host.set_focus(1);
        }
    });
}

pub fn on_browser_closed(tab: Option<TabId>, browser: Option<Browser>) {
    let quit = with(|s| {
        s.live_browsers = s.live_browsers.saturating_sub(1);
        if let Some(tab) = tab {
            // Only forget the view if it's this browser's: a tab can get a new
            // view (e.g. after a profile switch) before the old one finishes.
            let same = |v: &BrowserView| match (v.browser(), &browser) {
                (Some(a), Some(b)) => a.identifier() == b.identifier(),
                _ => false,
            };
            if s.views.get(&tab).is_some_and(same) {
                s.views.remove(&tab);
            }
            if s.closing_tabs.remove(&tab) && !s.closing {
                s.finish_close(tab);
                s.render();
            }
        }
        s.closing && s.live_browsers == 0
    });
    if quit.unwrap_or(false) {
        quit_message_loop();
    }
}

/// A tab's browser is ready to close (its page agreed to leave). Returns
/// true to keep CEF from closing the whole window, which is its default for
/// a browser still attached to it; we finish the close by taking the tab's
/// view out of the layout instead. During app quit the default applies.
pub fn tab_do_close(tab: TabId) -> bool {
    with(|s| {
        if s.closing {
            return false;
        }
        if s.closing_tabs.remove(&tab) {
            s.finish_close(tab);
            s.render();
        } else if s.shown.contains(&tab) {
            s.shown.retain(|&t| t != tab);
            s.place_views();
        }
        true
    })
    .unwrap_or(false)
}

/// A page wants to confirm leaving (it has a `beforeunload` handler). Asks
/// in the sidebar; returns true because the answer comes later.
pub fn on_before_unload(tab: TabId, is_reload: bool, callback: Option<JsdialogCallback>) -> bool {
    let Some(callback) = callback else {
        return false;
    };
    with(|s| {
        if let Some((_, old)) = s.unload_prompt.take() {
            after(move || old.cont(0, None));
        }
        let title =
            s.ws.tab(tab)
                .map(|t| t.display_title().to_string())
                .unwrap_or_default();
        s.unload_prompt = Some((tab, callback));
        s.sidebar_js(&format!(
            "quaoar.confirmLeave({})",
            json!({ "title": title, "reload": is_reload })
        ));
    })
    .is_some()
}

pub fn on_address_change(tab: TabId, url: &str) {
    with(|s| {
        let title = s.ws.tab(tab).map(|t| t.title.clone()).unwrap_or_default();
        if s.ws.update_tab(tab, url, &title).is_ok() {
            s.render();
        }
    });
}

pub fn on_title_change(tab: TabId, title: &str) {
    with(|s| {
        let url = s.ws.tab(tab).map(|t| t.url.clone()).unwrap_or_default();
        if s.ws.update_tab(tab, &url, title).is_ok() {
            if s.ws.active_tab == Some(tab) {
                s.set_window_title(title);
            }
            s.render();
        }
    });
}

/// A page in a split got keyboard/mouse focus: make it the active tab so the
/// sidebar and shortcuts follow the pane being used.
pub fn on_tab_focused(tab: TabId) {
    with(|s| {
        if s.ws.active_tab != Some(tab)
            && s.shown.contains(&tab)
            && s.ws.activate_tab(tab, now()).is_ok()
        {
            if let Some(title) = s.ws.tab(tab).ok().map(|t| t.display_title().to_string()) {
                s.set_window_title(&title);
            }
            s.render();
        }
    });
}

pub fn on_favicon(tab: TabId, url: Option<String>) {
    with(|s| {
        if s.ws.set_favicon(tab, url).is_ok() {
            s.render();
        }
    });
}

/// A page asked for a popup or new window: open it as a tab instead.
/// Quaoar was started again while running: open its link (if any) in a
/// new tab and bring the window to the front.
pub fn relaunched(url: Option<String>) {
    with(|s| {
        if let Some(url) = url {
            s.open_url(&url);
        }
        if let Some(window) = &s.window {
            window.show();
            window.activate();
        }
    });
}

/// A page asked for a popup or new window. Links from pinned tabs and
/// favorites open in a peek; everything else becomes a regular tab.
pub fn open_popup(from: Option<TabId>, url: &str) {
    with(|s| {
        let peek = from.is_some_and(|t| {
            matches!(
                s.ws.locate(t),
                Some(TabSection::Pinned(_) | TabSection::Favorite)
            )
        });
        if peek {
            let profile = from.and_then(|t| s.ws.profile_space_of(t));
            s.open_peek(url, profile);
        } else {
            s.open_url(url);
        }
    });
}

pub fn on_peek_change(url: Option<String>, title: Option<String>) {
    with(|s| {
        if let Some(peek) = &mut s.peek {
            if let Some(url) = url {
                peek.url = url;
            }
            if let Some(title) = title {
                peek.title = title;
            }
            s.render();
        }
    });
}

pub fn close_peek() {
    with(|s| s.close_peek());
}

/// Escape closes an open peek from anywhere; otherwise pages get the key.
pub fn escape() -> bool {
    with(|s| {
        let open = s.peek.is_some();
        s.close_peek();
        open
    })
    .unwrap_or(false)
}

pub fn promote_peek() {
    with(|s| s.promote_peek());
}

pub fn on_window_resized() {
    with(|s| s.position_peek());
}

pub fn archive_tick() {
    with(|s| {
        let archived = s.ws.archive_idle(now());
        if !archived.is_empty() {
            for id in archived {
                s.unload(id);
            }
            s.render();
        }
    });
    let mut tick = ArchiveTick::new();
    post_delayed_task(ThreadId::UI, Some(&mut tick), ARCHIVE_TICK_MS);
}

/// Keyboard shortcuts shared by the sidebar and web content. Returns true if
/// the key was handled.
pub fn shortcut(key_code: i32, primary: bool, shift: bool, alt: bool) -> bool {
    const VK_LEFT: i32 = 0x25;
    const VK_RIGHT: i32 = 0x27;
    const VK_F12: i32 = 0x7B;
    const VK_OEM_4: i32 = 0xDB; // [
    const VK_OEM_6: i32 = 0xDD; // ]

    let action = match (primary, shift, alt, key_code) {
        (true, false, false, k) if k == 'T' as i32 => "new-tab",
        (true, false, false, k) if k == 'L' as i32 => "focus-command",
        (true, false, false, k) if k == 'W' as i32 => "close-tab",
        (true, false, false, k) if k == 'D' as i32 => "toggle-pin",
        (true, false, false, k) if k == 'S' as i32 => "toggle-sidebar",
        (true, false, false, k) if k == 'R' as i32 => "reload",
        (true, false, false, VK_OEM_4) | (false, false, true, VK_LEFT) => "back",
        (true, false, false, VK_OEM_6) | (false, false, true, VK_RIGHT) => "forward",
        (true, true, false, k) if k == 'I' as i32 => "devtools",
        (_, _, _, VK_F12) => "devtools",
        (true, false, false, k) if ('1' as i32..='9' as i32).contains(&k) => {
            let index = (k - '1' as i32) as usize;
            return with(|s| {
                let id = s.ws.spaces.get(index).map(|sp| sp.id)?;
                s.switch_space(id);
                Some(())
            })
            .flatten()
            .is_some();
        }
        _ => return false,
    };
    with(|s| s.action(action));
    true
}

/// Handles a message posted by the sidebar UI (see `ui/sidebar.html`).
pub fn sidebar_message(raw: &str) {
    let msg: SidebarMsg = match serde_json::from_str(raw) {
        Ok(m) => m,
        Err(e) => {
            eprintln!("quaoar: bad sidebar message {raw:?}: {e}");
            return;
        }
    };
    with(|s| s.handle(msg));
}

#[derive(Deserialize)]
#[serde(tag = "cmd", rename_all = "snake_case")]
enum SidebarMsg {
    Ready,
    Activate {
        id: u64,
    },
    Close {
        id: u64,
    },
    Pin {
        id: u64,
    },
    Unpin {
        id: u64,
    },
    Favorite {
        id: u64,
    },
    Split {
        id: u64,
    },
    Space {
        id: u64,
    },
    NewSpace,
    ToggleFolder {
        id: u64,
    },
    NewFolder,
    RenameSpace {
        id: u64,
        name: String,
    },
    RenameFolder {
        id: u64,
        name: String,
    },
    DeleteFolder {
        id: u64,
    },
    DeleteSpace {
        id: u64,
    },
    SpaceStyle {
        id: u64,
        icon: String,
        color: String,
    },
    ArchiveList,
    RestoreArchived {
        index: usize,
        url: String,
    },
    DeleteArchived {
        index: usize,
        url: String,
    },
    ClearArchive,
    LeaveSplit {
        id: u64,
    },
    /// Per-tab actions from the context menu.
    TabAction {
        id: u64,
        name: String,
    },
    /// Switch to a space, then open its rename box or style panel.
    SpaceEdit {
        id: u64,
        what: String,
    },
    /// The sidebar selected text to copy (see `quaoar.copy`).
    CopySelection,
    SettingsGet,
    /// The answer to a page's "leave site?" question.
    LeaveAnswer {
        leave: bool,
    },
    Peek {
        action: String,
    },
    SpaceProfile {
        id: u64,
        own: bool,
    },
    SettingsSave {
        settings: quaoar_core::Settings,
    },
    Query {
        q: String,
    },
    Choose {
        q: String,
        index: usize,
    },
    Action {
        name: String,
    },
    Move {
        item: DragItem,
        target: DropMsg,
    },
}

#[derive(Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
enum DragItem {
    Tab { id: u64 },
    Folder { id: u64 },
}

/// A drop position as the sidebar describes it.
#[derive(Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
enum DropMsg {
    Before { node: NodeMsg },
    After { node: NodeMsg },
    Into { folder: u64 },
    End { section: SectionMsg },
    Space { id: u64 },
}

#[derive(Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
enum NodeMsg {
    Tab { id: u64 },
    Folder { id: u64 },
}

#[derive(Deserialize)]
#[serde(rename_all = "snake_case")]
enum SectionMsg {
    Favorites,
    Pinned,
    Today,
}

impl From<NodeMsg> for NodeRef {
    fn from(n: NodeMsg) -> Self {
        match n {
            NodeMsg::Tab { id } => NodeRef::Tab(TabId(id)),
            NodeMsg::Folder { id } => NodeRef::Folder(FolderId(id)),
        }
    }
}

impl From<DropMsg> for DropTarget {
    fn from(d: DropMsg) -> Self {
        match d {
            DropMsg::Before { node } => DropTarget::Before(node.into()),
            DropMsg::After { node } => DropTarget::After(node.into()),
            DropMsg::Into { folder } => DropTarget::IntoFolder(FolderId(folder)),
            DropMsg::End { section } => DropTarget::EndOf(match section {
                SectionMsg::Favorites => Section::Favorites,
                SectionMsg::Pinned => Section::Pinned,
                SectionMsg::Today => Section::Today,
            }),
            DropMsg::Space { id } => DropTarget::Space(SpaceId(id)),
        }
    }
}

impl Shell {
    fn handle(&mut self, msg: SidebarMsg) {
        let t = now();
        match msg {
            SidebarMsg::Ready => {}
            SidebarMsg::Activate { id } => self.show(TabId(id)),
            SidebarMsg::Close { id } => self.close(TabId(id)),
            SidebarMsg::Pin { id } => drop(self.ws.pin_tab(TabId(id))),
            SidebarMsg::Unpin { id } => drop(self.ws.unpin_tab(TabId(id))),
            SidebarMsg::Favorite { id } => drop(self.ws.add_favorite(TabId(id))),
            SidebarMsg::Split { id } => self.split_with(TabId(id)),
            SidebarMsg::Space { id } => self.switch_space(SpaceId(id)),
            SidebarMsg::NewSpace => {
                let n = self.ws.spaces.len() + 1;
                let colors = [
                    "#6e56cf", "#0090ff", "#30a46c", "#e5484d", "#f76b15", "#d6409f",
                ];
                let icons = ["🪐", "🌙", "🚀", "🌿", "🔥", "💫"];
                let id = self.ws.add_space(
                    &format!("Space {n}"),
                    icons[n % icons.len()],
                    colors[n % colors.len()],
                );
                self.switch_space(id);
                // Start with the new space's name ready to type over.
                self.render();
                self.sidebar_js("quaoar.editSpace()");
                return;
            }
            SidebarMsg::ToggleFolder { id } => drop(self.ws.toggle_folder(FolderId(id))),
            SidebarMsg::NewFolder => {
                let space = self.ws.active_space;
                if let Ok(id) = self.ws.create_folder(space, "New Folder", None) {
                    self.render();
                    self.sidebar_js(&format!("quaoar.editFolder({})", id.0));
                    return;
                }
            }
            SidebarMsg::RenameSpace { id, name } => {
                if let Err(e) = self.ws.rename_space(SpaceId(id), &name) {
                    eprintln!("quaoar: rename rejected: {e}");
                }
            }
            SidebarMsg::RenameFolder { id, name } => {
                if let Err(e) = self.ws.rename_folder(FolderId(id), &name) {
                    eprintln!("quaoar: rename rejected: {e}");
                }
            }
            SidebarMsg::DeleteFolder { id } => match self.ws.delete_folder(FolderId(id), t) {
                Ok(gone) => self.after_delete(gone),
                Err(e) => eprintln!("quaoar: delete rejected: {e}"),
            },
            SidebarMsg::DeleteSpace { id } => match self.ws.remove_space(SpaceId(id), t) {
                Ok(gone) => {
                    self.after_delete(gone);
                    // The active space may have changed: show its tabs.
                    self.ws.active_tab = None;
                    self.show_fallback();
                }
                Err(e) => eprintln!("quaoar: delete rejected: {e}"),
            },
            SidebarMsg::ArchiveList => {
                self.send_archive();
                return;
            }
            SidebarMsg::RestoreArchived { index, url } => {
                if let Some(i) = self.ws.find_archived(index, &url)
                    && let Ok(id) = self.ws.restore_archived(i, t)
                {
                    self.show(id);
                }
                self.send_archive();
            }
            SidebarMsg::DeleteArchived { index, url } => {
                if let Some(i) = self.ws.find_archived(index, &url) {
                    drop(self.ws.delete_archived(i));
                }
                self.send_archive();
            }
            SidebarMsg::LeaveSplit { id } => self.leave_split(TabId(id)),
            SidebarMsg::TabAction { id, name } => self.tab_action(TabId(id), &name),
            SidebarMsg::SpaceEdit { id, what } => {
                self.switch_space(SpaceId(id));
                self.render();
                match what.as_str() {
                    "rename" => self.sidebar_js("quaoar.editSpace()"),
                    _ => self.sidebar_js("quaoar.spaceSettings()"),
                }
                return;
            }
            SidebarMsg::Peek { action } => match action.as_str() {
                "promote" => self.promote_peek(),
                _ => self.close_peek(),
            },
            SidebarMsg::SpaceProfile { id, own } => self.set_space_profile(SpaceId(id), own),
            SidebarMsg::LeaveAnswer { leave } => {
                if let Some((tab, callback)) = self.unload_prompt.take() {
                    if !leave {
                        self.closing_tabs.remove(&tab);
                    }
                    after(move || callback.cont(leave as i32, None));
                }
                return;
            }
            SidebarMsg::SettingsGet => {
                self.send_settings();
                return;
            }
            SidebarMsg::SettingsSave { settings } => {
                let side_changed = settings.sidebar_right != self.ws.settings.sidebar_right;
                match self.ws.update_settings(settings) {
                    Ok(()) => {
                        if side_changed {
                            self.layout_window();
                        }
                        self.send_settings();
                        self.sidebar_js("quaoar.toast('Settings saved')");
                    }
                    Err(e) => {
                        self.sidebar_js(&format!("quaoar.settingsError({})", json!(e.to_string())))
                    }
                }
            }
            SidebarMsg::CopySelection => {
                // Chromium's own copy command works where the async clipboard
                // API doesn't (the sidebar is a data: page, not a secure context).
                if let Some(frame) = self.sidebar_frame() {
                    frame.copy();
                }
                self.sidebar_js("quaoar.copied()");
                // Give keyboard focus back to the page.
                if let Some(host) = self
                    .ws
                    .active_tab
                    .and_then(|id| self.views.get(&id))
                    .and_then(|v| v.browser())
                    .and_then(|b| b.host())
                {
                    host.set_focus(1);
                }
                return;
            }
            SidebarMsg::ClearArchive => {
                self.ws.clear_archive();
                self.send_archive();
            }
            SidebarMsg::SpaceStyle { id, icon, color } => {
                if let Err(e) = self.ws.set_space_style(SpaceId(id), &icon, &color) {
                    eprintln!("quaoar: style rejected: {e}");
                }
            }
            SidebarMsg::Query { q } => {
                let results: Vec<Value> = self
                    .ws
                    .command_bar(&q, 8)
                    .into_iter()
                    .map(|i| json!({ "title": i.title, "subtitle": i.subtitle }))
                    .collect();
                self.sidebar_js(&format!("quaoar.results({})", json!(results)));
                return;
            }
            SidebarMsg::Choose { q, index } => {
                let items = self.ws.command_bar(&q, 8);
                let Some(item) = items.into_iter().nth(index) else {
                    return;
                };
                match item.kind {
                    CommandKind::SwitchToTab(id) => self.show(id),
                    CommandKind::RestoreArchived(i) => {
                        if let Ok(id) = self.ws.restore_archived(i, t) {
                            self.show(id);
                        }
                    }
                    CommandKind::SwitchToSpace(id) => self.switch_space(id),
                    CommandKind::Action(a) => self.action(a),
                    CommandKind::OpenUrl(url) => self.go(&url),
                    CommandKind::Search(q) => {
                        let url = self.ws.search_url(&q);
                        self.go(&url)
                    }
                }
            }
            SidebarMsg::Action { name } => self.action(&name),
            SidebarMsg::Move { item, target } => {
                let result = match item {
                    DragItem::Tab { id } => self.ws.move_tab(TabId(id), target.into()),
                    DragItem::Folder { id } => self.ws.move_folder(FolderId(id), target.into()),
                };
                if let Err(e) = result {
                    eprintln!("quaoar: move rejected: {e}");
                }
                // A tab dragged to another space leaves this one: show something else.
                let space = self.ws.active_space;
                let _ = self.ws.switch_space(space);
                if self.ws.active_tab.is_none() {
                    self.show_fallback();
                }
            }
        }
        self.render();
    }

    fn action(&mut self, name: &str) {
        let active = self.ws.active_tab;
        match name {
            "new-tab" => {
                // Reuse a blank tab that's already showing instead of piling
                // up empty ones.
                let blank = active
                    .and_then(|id| self.ws.tab(id).ok())
                    .is_some_and(|t| t.is_blank());
                if !blank {
                    let id = self.ws.open_tab("about:blank", now());
                    self.show(id);
                }
                return self.action("focus-command");
            }
            "focus-command" => {
                if !self.sidebar_visible {
                    self.toggle_sidebar();
                }
                if let Some(host) = self
                    .sidebar
                    .as_ref()
                    .and_then(|v| v.browser())
                    .and_then(|b| b.host())
                {
                    host.set_focus(1);
                }
                self.sidebar_js("quaoar.focusCommand()");
            }
            "close-tab" => {
                if let Some(id) = active {
                    self.close(id);
                }
            }
            "toggle-pin" | "pin-tab" => {
                if let Some(id) = active {
                    match self.ws.locate(id) {
                        Some(TabSection::Today(_)) => drop(self.ws.pin_tab(id)),
                        Some(_) => drop(self.ws.unpin_tab(id)),
                        None => {}
                    }
                }
            }
            "toggle-sidebar" => self.toggle_sidebar(),
            "new-space" => return self.handle(SidebarMsg::NewSpace),
            "split-view" => {
                // Add the most recently used tab that isn't already alongside.
                let beside: Vec<TabId> = active
                    .and_then(|id| self.ws.split_containing(id))
                    .map(|s| s.tabs.clone())
                    .unwrap_or_default();
                let other = self
                    .ws
                    .all_tabs()
                    .filter(|t| Some(t.id) != active && !beside.contains(&t.id))
                    .max_by_key(|t| t.last_active)
                    .map(|t| t.id);
                if let Some(other) = other {
                    self.split_with(other);
                }
            }
            "unsplit" => {
                if let Some(id) = active {
                    self.ws.dissolve_split(id);
                    self.show(id);
                }
                return;
            }
            "split-direction" => {
                if let Some(id) = active
                    && let Some(split) = self.ws.split_containing(id)
                {
                    let flipped = match split.orientation {
                        SplitOrientation::Horizontal => SplitOrientation::Vertical,
                        SplitOrientation::Vertical => SplitOrientation::Horizontal,
                    };
                    drop(self.ws.set_split_orientation(id, flipped));
                    self.place_views();
                }
            }
            "archive-now" => {
                let saved = self.ws.settings.archive_after_secs.replace(0);
                let archived = self.ws.archive_idle(now());
                self.ws.settings.archive_after_secs = saved;
                for id in archived {
                    self.unload(id);
                }
            }
            "settings" => {
                self.sidebar_js("quaoar.openSettings()");
                return;
            }
            "show-archive" => {
                self.sidebar_js("quaoar.openArchive()");
                return;
            }
            "copy-url" => {
                if let Some(tab) = active.and_then(|id| self.ws.tab(id).ok()) {
                    self.sidebar_js(&format!("quaoar.copy({})", json!(tab.url)));
                }
            }
            "back" | "forward" | "reload" | "devtools" => {
                let Some(browser) = active
                    .and_then(|id| self.views.get(&id))
                    .and_then(|v| v.browser())
                else {
                    return;
                };
                match name {
                    "back" => browser.go_back(),
                    "forward" => browser.go_forward(),
                    "reload" => browser.reload(),
                    _ => {
                        if let Some(host) = browser.host() {
                            host.show_dev_tools(
                                Some(&WindowInfo::default()),
                                None,
                                Some(&BrowserSettings::default()),
                                None,
                            );
                        }
                    }
                }
                return;
            }
            _ => eprintln!("quaoar: action {name:?} is not implemented yet"),
        }
        self.render();
    }

    /// Sends the archive list to the sidebar's archive panel.
    fn send_archive(&self) {
        let items: Vec<Value> = self
            .ws
            .archive
            .iter()
            .map(|a| {
                let space = self.ws.space(a.space).ok();
                json!({
                    "title": if a.title.is_empty() { &a.url } else { &a.title },
                    "url": a.url,
                    "at": a.archived_at,
                    "space": space.map(|s| format!("{} {}", s.icon, s.name)),
                })
            })
            .collect();
        self.sidebar_js(&format!("quaoar.archive({}, {})", json!(items), now()));
    }

    /// Drops the web views of deleted tabs and shows something else if the
    /// active tab was among them.
    fn after_delete(&mut self, gone: Vec<TabId>) {
        let was_showing = gone.iter().any(|id| self.shown.contains(id));
        for id in gone {
            self.unload(id);
        }
        if was_showing {
            self.show_fallback();
        }
    }

    /// Loads a typed address or search: into the active tab if it's a blank
    /// new tab, otherwise into a new tab.
    fn go(&mut self, url: &str) {
        let Some(id) = self
            .ws
            .active_tab
            .filter(|&id| self.ws.tab(id).is_ok_and(|t| t.is_blank()))
        else {
            return self.open_url(url);
        };
        drop(self.ws.update_tab(id, url, ""));
        let frame = self
            .views
            .get(&id)
            .and_then(|v| v.browser())
            .and_then(|b| b.main_frame());
        match frame {
            Some(frame) => frame.load_url(Some(&CefString::from(url))),
            // Browser not created yet: recreate the view at the new address.
            None => {
                self.unload(id);
                self.show(id);
            }
        }
        self.focus_active();
    }

    fn open_url(&mut self, url: &str) {
        let id = self.ws.open_tab(url, now());
        self.show(id);
    }

    /// Focuses a tab, creating its web view if it is not loaded.
    fn show(&mut self, id: TabId) {
        if self.ws.activate_tab(id, now()).is_err() {
            return;
        }
        if let Some(split) = self.ws.split_containing(id) {
            self.shown = split.tabs.clone();
        } else {
            self.shown = vec![id];
        }
        for tab in self.shown.clone() {
            self.ensure_view(tab);
        }
        self.place_views();
        if let Some(title) = self.ws.tab(id).ok().map(|t| t.display_title().to_string()) {
            self.set_window_title(&title);
        }
        self.render();
    }

    fn ensure_view(&mut self, id: TabId) {
        if self.views.contains_key(&id) {
            return;
        }
        let Ok(url) = self.ws.tab(id).map(|t| t.url.clone()) else {
            return;
        };
        let mut context = self.context_for(self.ws.profile_space_of(id));
        let view = browser_view_create(
            Some(&mut handlers::TabClient::new(id)),
            Some(&CefString::from(url.as_str())),
            Some(&BrowserSettings::default()),
            None,
            context.as_mut(),
            Some(&mut handlers::TabViewDelegate::new()),
        );
        if let Some(view) = view {
            self.views.insert(id, view);
        }
    }

    /// Puts the shown tab(s) into the content panel.
    fn place_views(&mut self) {
        let Some(content) = self.content.clone() else {
            return;
        };
        content.remove_all_child_views();
        let orientation = self
            .shown
            .first()
            .and_then(|&id| self.ws.split_containing(id))
            .map(|s| s.orientation);
        let layout = content.set_to_box_layout(Some(&BoxLayoutSettings {
            horizontal: (orientation != Some(SplitOrientation::Vertical)) as i32,
            between_child_spacing: if orientation.is_some() { 6 } else { 0 },
            cross_axis_alignment: AxisAlignment::STRETCH,
            ..Default::default()
        }));
        for id in &self.shown {
            if let Some(view) = self.views.get(id) {
                let mut view = View::from(view);
                content.add_child_view(Some(&mut view));
                if let Some(layout) = &layout {
                    layout.set_flex_for_view(Some(&mut view), 1);
                }
            }
        }
        content.layout();
        self.focus_active();
    }

    /// Gives keyboard focus to the active tab's page. Goes through the
    /// browser host rather than `View::request_focus`: the latter is queued,
    /// and Chromium crashes if the view is detached before it runs (as when
    /// switching tabs right after). A tab whose browser doesn't exist yet is
    /// focused once it's created (see `on_browser_created`).
    fn focus_active(&self) {
        if let Some(host) = self
            .ws
            .active_tab
            .and_then(|id| self.views.get(&id))
            .and_then(|v| v.browser())
            .and_then(|b| b.host())
        {
            host.set_focus(1);
        }
    }

    /// Shows the active tab, or something sensible when there is none.
    fn show_fallback(&mut self) {
        let space = self.ws.active_space();
        let next = self
            .ws
            .active_tab
            .or_else(|| space.today.first().map(|t| t.id))
            .or_else(|| first_pinned(&space.pinned))
            .or_else(|| self.ws.favorites.first().map(|t| t.id));
        match next {
            Some(id) => self.show(id),
            None => {
                self.shown.clear();
                self.place_views();
                self.set_window_title("Quaoar");
                self.render();
                self.action("focus-command");
            }
        }
    }

    /// Closes a tab. A loaded page is asked first (it may want to confirm
    /// leaving); the tab goes once its browser has closed.
    fn close(&mut self, id: TabId) {
        if !self.closing
            && let Some(browser) = self.views.get(&id).and_then(|v| v.browser())
        {
            if self.closing_tabs.insert(id) {
                after(move || {
                    if let Some(host) = browser.host() {
                        host.close_browser(0);
                    }
                });
            }
            return;
        }
        self.finish_close(id);
    }

    fn finish_close(&mut self, id: TabId) {
        let was_shown = self.shown.contains(&id);
        if self.ws.close_tab(id, now()).is_err() {
            return;
        }
        self.unload(id);
        if was_shown {
            self.ws.active_tab = None;
            self.shown.retain(|&t| t != id);
            self.show_fallback();
        }
    }

    /// Drops a tab's web view (the tab itself may remain, e.g. when pinned).
    fn unload(&mut self, id: TabId) {
        if let Some(view) = self.views.remove(&id) {
            PENDING_CLOSE.with(|p| p.borrow_mut().push(view));
        }
        self.shown.retain(|&t| t != id);
    }

    fn switch_space(&mut self, id: SpaceId) {
        if self.ws.switch_space(id).is_ok() {
            self.show_fallback();
        }
    }

    /// Adds `other` to the active tab's split (making one if needed).
    fn split_with(&mut self, other: TabId) {
        let Some(active) = self.ws.active_tab else {
            return;
        };
        match self.ws.add_to_split(active, other) {
            Ok(()) => self.show(active),
            Err(e) => eprintln!("quaoar: split refused: {e}"),
        }
    }

    /// Takes a tab out of its split and shows the active tab's remaining layout.
    fn leave_split(&mut self, id: TabId) {
        self.ws.leave_split(id);
        if let Some(active) = self.ws.active_tab {
            self.show(active);
        }
    }

    /// The browser profile for a space with its own profile; `None` means the
    /// shared default profile.
    fn context_for(&mut self, space: Option<SpaceId>) -> Option<RequestContext> {
        let space = space?;
        if let Some(context) = self.contexts.get(&space) {
            return Some(context.clone());
        }
        let path = profile_dir(space);
        let settings = RequestContextSettings {
            cache_path: CefString::from(path.to_string_lossy().as_ref()),
            persist_session_cookies: 1,
            ..Default::default()
        };
        let context = request_context_create_context(Some(&settings), None)?;
        self.contexts.insert(space, context.clone());
        Some(context)
    }

    /// Deletes profile folders of spaces that were deleted or went back to
    /// the shared profile, so their cookies don't linger on disk.
    fn remove_stale_profiles(&self) {
        let Ok(entries) = std::fs::read_dir(data_dir().join("profiles")) else {
            return;
        };
        for entry in entries.flatten() {
            let keep = self
                .ws
                .spaces
                .iter()
                .any(|s| s.own_profile && entry.path() == profile_dir(s.id));
            if !keep {
                let _ = std::fs::remove_dir_all(entry.path());
            }
        }
    }

    /// Switches a space between its own and the shared profile, reloading
    /// its open tabs in the new one.
    fn set_space_profile(&mut self, space: SpaceId, own: bool) {
        if !matches!(self.ws.set_space_profile(space, own), Ok(true)) {
            return;
        }
        self.contexts.remove(&space);
        let in_space: Vec<TabId> = self
            .views
            .keys()
            .copied()
            .filter(|&t| {
                matches!(self.ws.locate(t), Some(TabSection::Pinned(s) | TabSection::Today(s)) if s == space)
            })
            .collect();
        let reshow = in_space.iter().any(|t| self.shown.contains(t));
        for id in in_space {
            self.unload(id);
        }
        if reshow && let Some(active) = self.ws.active_tab {
            self.show(active);
        }
    }

    fn open_peek(&mut self, url: &str, profile: Option<SpaceId>) {
        if let Some(peek) = &self.peek {
            if let Some(frame) = peek.view.browser().and_then(|b| b.main_frame()) {
                frame.load_url(Some(&CefString::from(url)));
            }
            return;
        }
        let Some(window) = self.window.clone() else {
            return;
        };
        let mut context = self.context_for(profile);
        let Some(view) = browser_view_create(
            Some(&mut handlers::PeekClient::new()),
            Some(&CefString::from(url)),
            Some(&BrowserSettings::default()),
            None,
            context.as_mut(),
            Some(&mut handlers::TabViewDelegate::new()),
        ) else {
            return;
        };
        let overlay = window.add_overlay_view(Some(&mut View::from(&view)), DockingMode::CUSTOM, 1);
        self.peek = Some(Peek {
            view: view.clone(),
            overlay,
            url: url.into(),
            title: String::new(),
        });
        self.position_peek();
        if let Some(overlay) = self.peek.as_ref().and_then(|p| p.overlay.as_ref()) {
            overlay.set_visible(1);
        }
        // Keep keyboard input on the main window (the overlay can take X input
        // focus on Linux, where its keys then go nowhere): the page below
        // handles Escape / Ctrl+Enter for the peek.
        window.activate();
        self.focus_active();
        self.render();
    }

    /// Centres the peek over the content area, leaving a margin so the page
    /// underneath stays visible.
    fn position_peek(&self) {
        let (Some(peek), Some(content)) = (&self.peek, &self.content) else {
            return;
        };
        let Some(overlay) = &peek.overlay else { return };
        let r = content.bounds();
        let (dx, dy) = (r.width / 12, r.height / 14);
        overlay.set_bounds(Some(&Rect {
            x: r.x + dx,
            y: r.y + dy,
            width: (r.width - 2 * dx).max(100),
            height: (r.height - 2 * dy).max(100),
        }));
    }

    fn close_peek(&mut self) {
        let Some(peek) = self.peek.take() else { return };
        // Take the browser before the overlay goes: destroying it destroys
        // the view, and the view must not be used afterwards.
        let browser = peek.view.browser();
        drop(peek.view);
        if let Some(overlay) = &peek.overlay {
            overlay.set_visible(0);
            overlay.destroy();
        }
        if let Some(browser) = browser {
            PENDING_CLOSE_BROWSERS.with(|p| p.borrow_mut().push(browser));
        }
        self.focus_active();
        self.render();
    }

    fn promote_peek(&mut self) {
        let Some(url) = self.peek.as_ref().map(|p| p.url.clone()) else {
            return;
        };
        self.close_peek();
        self.open_url(&url);
    }

    /// Puts the sidebar and the content panel into the window, sidebar on
    /// the side the settings ask for.
    fn layout_window(&self) {
        let Some(window) = &self.window else { return };
        window.remove_all_child_views();
        let layout = window.set_to_box_layout(Some(&BoxLayoutSettings {
            horizontal: 1,
            cross_axis_alignment: AxisAlignment::STRETCH,
            ..Default::default()
        }));
        let mut sidebar = self.sidebar.as_ref().map(View::from);
        let mut content = self.content.as_ref().map(View::from);
        let order = if self.ws.settings.sidebar_right {
            [&mut content, &mut sidebar]
        } else {
            [&mut sidebar, &mut content]
        };
        for view in order.into_iter().flatten() {
            window.add_child_view(Some(view));
        }
        if let (Some(layout), Some(content)) = (layout, content.as_mut()) {
            layout.set_flex_for_view(Some(content), 1);
        }
        window.layout();
    }

    fn send_settings(&self) {
        self.sidebar_js(&format!("quaoar.settings({})", json!(self.ws.settings)));
    }

    fn toggle_sidebar(&mut self) {
        self.sidebar_visible = !self.sidebar_visible;
        if let Some(sidebar) = &self.sidebar {
            sidebar.set_visible(self.sidebar_visible as i32);
        }
        if let Some(window) = &self.window {
            window.layout();
        }
    }

    fn set_window_title(&self, title: &str) {
        if let Some(window) = &self.window {
            window.set_title(Some(&CefString::from(format!("{title} — Quaoar").as_str())));
        }
    }

    fn sidebar_frame(&self) -> Option<Frame> {
        self.sidebar
            .as_ref()
            .and_then(|v| v.browser())
            .and_then(|b| b.main_frame())
    }

    fn sidebar_js(&self, code: &str) {
        if let Some(frame) = self.sidebar_frame() {
            frame.execute_java_script(Some(&CefString::from(code)), None, 0);
        }
    }

    fn tab_action(&mut self, id: TabId, name: &str) {
        let Ok(tab) = self.ws.tab(id).map(|t| (t.url.clone(), t.title.clone())) else {
            return;
        };
        match name {
            "duplicate" => {
                let copy = self.ws.open_tab(&tab.0, now());
                // Next to the original when it's a today tab; otherwise on top.
                if matches!(self.ws.locate(id), Some(TabSection::Today(_))) {
                    drop(self.ws.move_tab(copy, DropTarget::After(NodeRef::Tab(id))));
                }
                self.show(copy);
            }
            "copy-url" => self.sidebar_js(&format!("quaoar.copy({})", json!(tab.0))),
            "reload" => {
                if let Some(b) = self.views.get(&id).and_then(|v| v.browser()) {
                    b.reload();
                }
            }
            "reset" => {
                // Pinned tab back to its home URL.
                if let Some(home) = self.ws.tab(id).ok().and_then(|t| t.home_url.clone()) {
                    drop(self.ws.update_tab(id, &home, &tab.1));
                    if let Some(frame) = self
                        .views
                        .get(&id)
                        .and_then(|v| v.browser())
                        .and_then(|b| b.main_frame())
                    {
                        frame.load_url(Some(&CefString::from(home.as_str())));
                    }
                }
            }
            _ => eprintln!("quaoar: unknown tab action {name:?}"),
        }
    }

    /// Pushes the current workspace to the sidebar and saves the session.
    fn render(&mut self) {
        let ws = &self.ws;
        let active_split: Vec<TabId> = ws
            .active_tab
            .and_then(|id| ws.split_containing(id))
            .map(|s| s.tabs.clone())
            .unwrap_or_default();
        let tab = |t: &Tab| {
            json!({
                "id": t.id.0,
                "title": t.display_title(),
                "url": t.url,
                "favicon": t.favicon_url,
                "loaded": self.views.contains_key(&t.id),
                "active": ws.active_tab == Some(t.id),
                "split": ws.split_containing(t.id).is_some(),
                "beside": active_split.contains(&t.id),
            })
        };
        fn node(n: &Node, tab: &dyn Fn(&Tab) -> Value) -> Value {
            match n {
                Node::Tab(t) => {
                    let mut v = tab(t);
                    v["type"] = json!("tab");
                    v
                }
                Node::Folder(f) => json!({
                    "type": "folder",
                    "id": f.id.0,
                    "name": f.name,
                    "collapsed": f.collapsed,
                    "children": f.children.iter().map(|c| node(c, tab)).collect::<Vec<_>>(),
                }),
            }
        }
        let space = ws.active_space();
        let model = json!({
            "spaces": ws.spaces.iter().map(|s| json!({
                "id": s.id.0, "name": s.name, "icon": s.icon, "color": s.color,
                "active": s.id == ws.active_space,
            })).collect::<Vec<_>>(),
            "space": {
                "id": space.id.0, "name": space.name, "icon": space.icon, "color": space.color,
                "own_profile": space.own_profile,
            },
            "max_name": quaoar_core::MAX_NAME_CHARS,
            "max_icon": quaoar_core::MAX_ICON_CHARS,
            "favorites": ws.favorites.iter().map(tab).collect::<Vec<_>>(),
            "pinned": space.pinned.iter().map(|n| node(n, &tab)).collect::<Vec<_>>(),
            "today": space.today.iter().map(tab).collect::<Vec<_>>(),
            "archived": ws.archive.len(),
            "peek": self.peek.as_ref().map(|p| json!({
                "title": if p.title.is_empty() { &p.url } else { &p.title },
                "url": p.url,
            })),
            "split": ws.active_tab.and_then(|id| ws.split_containing(id)).map(|s| json!({
                "count": s.tabs.len(),
                "vertical": s.orientation == SplitOrientation::Vertical,
            })),
        });
        self.sidebar_js(&format!("window.quaoar && quaoar.render({model})"));
        self.save();
    }

    fn save(&self) {
        if let Err(e) = quaoar_core::save(&self.ws, &self.session_path) {
            eprintln!("quaoar: could not save session: {e}");
        }
    }
}

fn profile_dir(space: SpaceId) -> PathBuf {
    data_dir()
        .join("profiles")
        .join(format!("space-{}", space.0))
}

fn first_pinned(nodes: &[Node]) -> Option<TabId> {
    nodes.iter().find_map(|n| match n {
        Node::Tab(t) => Some(t.id),
        Node::Folder(f) => first_pinned(&f.children),
    })
}

fn data_uri(content: &str, mime: &str) -> String {
    let encoded = CefString::from(&base64_encode(Some(content.as_bytes())));
    let encoded = CefString::from(&uriencode(Some(&encoded), 0)).to_string();
    format!("data:{mime};base64,{encoded}")
}
