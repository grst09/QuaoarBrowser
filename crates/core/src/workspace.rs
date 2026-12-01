use serde::{Deserialize, Serialize};

use crate::model::*;

#[derive(Debug, thiserror::Error, PartialEq, Eq)]
pub enum Error {
    #[error("no tab with id {0:?}")]
    NoSuchTab(TabId),
    #[error("no space with id {0:?}")]
    NoSuchSpace(SpaceId),
    #[error("no folder with id {0:?}")]
    NoSuchFolder(FolderId),
    #[error("the last space cannot be removed")]
    LastSpace,
    #[error("a split view needs between 2 and 4 distinct tabs")]
    InvalidSplit,
    #[error("that item cannot be dropped there")]
    InvalidMove,
    #[error("names cannot be empty")]
    EmptyName,
    #[error("a space icon must be 1 to {MAX_ICON_CHARS} characters")]
    InvalidIcon,
    #[error("colours must look like #rrggbb")]
    InvalidColor,
    #[error("invalid setting: {0}")]
    InvalidSetting(&'static str),
    #[error("no archived tab at index {0}")]
    NoSuchArchived(usize),
}

pub type Result<T> = std::result::Result<T, Error>;

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
// Fields missing from older session files take their defaults.
#[serde(default)]
pub struct Settings {
    /// Unpinned tabs idle for longer than this are archived. `None` disables
    /// auto-archive.
    pub archive_after_secs: Option<u64>,
    /// How many archived tabs to keep.
    pub archive_limit: usize,
    pub new_tab_url: String,
    /// Web search URL with `%s` where the query goes.
    pub search_url: String,
    /// Show the sidebar on the right-hand side of the window.
    pub sidebar_right: bool,
}

impl Settings {
    pub const MIN_ARCHIVE_LIMIT: usize = 10;
    pub const MAX_ARCHIVE_LIMIT: usize = 10_000;
    /// Shortest auto-archive delay: one minute.
    pub const MIN_ARCHIVE_AFTER_SECS: u64 = 60;
}

impl Default for Settings {
    fn default() -> Self {
        Self {
            archive_after_secs: Some(12 * 60 * 60),
            archive_limit: 500,
            new_tab_url: "about:blank".into(),
            search_url: "https://duckduckgo.com/?q=%s".into(),
            sidebar_right: false,
        }
    }
}

/// The whole browser state for one profile: spaces, favorites, archive, splits.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Workspace {
    pub settings: Settings,
    /// Favorites are shared by every space (the icon row above the sidebar).
    pub favorites: Vec<Tab>,
    pub spaces: Vec<Space>,
    pub active_space: SpaceId,
    pub active_tab: Option<TabId>,
    /// Newest first.
    pub archive: Vec<ArchivedTab>,
    pub splits: Vec<SplitView>,
    next_id: u64,
}

impl Default for Workspace {
    fn default() -> Self {
        Self::new()
    }
}

impl Workspace {
    pub fn new() -> Self {
        let mut ws = Self {
            settings: Settings::default(),
            favorites: Vec::new(),
            spaces: Vec::new(),
            active_space: SpaceId(0),
            active_tab: None,
            archive: Vec::new(),
            splits: Vec::new(),
            next_id: 1,
        };
        ws.active_space = ws.add_space("Personal", "🏠", "#6e56cf");
        ws
    }

    fn next(&mut self) -> u64 {
        let id = self.next_id;
        self.next_id += 1;
        id
    }

    // -------------------------------------------------------------- settings

    /// Replaces the settings after checking them. A smaller archive limit
    /// trims the oldest archived tabs.
    pub fn update_settings(&mut self, new: Settings) -> Result<()> {
        if new
            .archive_after_secs
            .is_some_and(|s| s < Settings::MIN_ARCHIVE_AFTER_SECS)
        {
            return Err(Error::InvalidSetting("archive delay is under a minute"));
        }
        if !(Settings::MIN_ARCHIVE_LIMIT..=Settings::MAX_ARCHIVE_LIMIT).contains(&new.archive_limit)
        {
            return Err(Error::InvalidSetting("archive size is out of range"));
        }
        let url = new.search_url.trim();
        let web = url.starts_with("https://") || url.starts_with("http://");
        if !web || url.matches("%s").count() != 1 || url.contains(char::is_whitespace) {
            return Err(Error::InvalidSetting(
                "search URL must be an http(s) address containing %s once",
            ));
        }
        self.archive.truncate(new.archive_limit);
        self.settings = Settings {
            search_url: url.to_string(),
            ..new
        };
        Ok(())
    }

    /// The web search URL for a query.
    pub fn search_url(&self, query: &str) -> String {
        self.settings
            .search_url
            .replacen("%s", &percent_encode(query), 1)
    }

    // ---------------------------------------------------------------- spaces

    pub fn add_space(&mut self, name: &str, icon: &str, color: &str) -> SpaceId {
        let id = SpaceId(self.next());
        self.spaces.push(Space {
            id,
            name: name.into(),
            icon: icon.into(),
            color: color.into(),
            pinned: Vec::new(),
            today: Vec::new(),
            own_profile: false,
        });
        id
    }

    pub fn space(&self, id: SpaceId) -> Result<&Space> {
        self.spaces
            .iter()
            .find(|s| s.id == id)
            .ok_or(Error::NoSuchSpace(id))
    }

    pub fn space_mut(&mut self, id: SpaceId) -> Result<&mut Space> {
        self.spaces
            .iter_mut()
            .find(|s| s.id == id)
            .ok_or(Error::NoSuchSpace(id))
    }

    pub fn active_space(&self) -> &Space {
        self.space(self.active_space)
            .expect("active space always exists")
    }

    pub fn switch_space(&mut self, id: SpaceId) -> Result<()> {
        self.space(id)?;
        self.active_space = id;
        // Keep the active tab only if it is visible from the new space.
        if let Some(tab) = self.active_tab {
            match self.locate(tab) {
                Some(TabSection::Favorite) => {}
                Some(TabSection::Pinned(s) | TabSection::Today(s)) if s == id => {}
                _ => self.active_tab = None,
            }
        }
        Ok(())
    }

    /// Renames a space. Surrounding whitespace is trimmed and long names are
    /// cut to [`MAX_NAME_CHARS`].
    pub fn rename_space(&mut self, id: SpaceId, name: &str) -> Result<()> {
        let name = clean_name(name)?;
        self.space_mut(id)?.name = name;
        Ok(())
    }

    /// Removes a space. All of its tabs, pinned ones included, go to the
    /// archive so they can be restored. Returns the removed tabs' ids so the
    /// shell can drop their web views.
    pub fn remove_space(&mut self, id: SpaceId, now: Timestamp) -> Result<Vec<TabId>> {
        if self.spaces.len() == 1 {
            return Err(Error::LastSpace);
        }
        let idx = self
            .spaces
            .iter()
            .position(|s| s.id == id)
            .ok_or(Error::NoSuchSpace(id))?;
        let space = self.spaces.remove(idx);
        let mut tabs = drain_tabs(space.pinned);
        tabs.extend(space.today);
        let gone = self.archive_all(tabs, space.id, now);
        if self.active_space == id {
            self.active_space = self.spaces[0].id;
        }
        Ok(gone)
    }

    /// Changes a space's icon (a short glyph, usually one emoji) and colour
    /// (`#rrggbb`). Both are validated before either is applied.
    pub fn set_space_style(&mut self, id: SpaceId, icon: &str, color: &str) -> Result<()> {
        let icon = icon.trim();
        if icon.is_empty() || icon.chars().count() > MAX_ICON_CHARS {
            return Err(Error::InvalidIcon);
        }
        let valid_color = color.len() == 7
            && color.starts_with('#')
            && color[1..].chars().all(|c| c.is_ascii_hexdigit());
        if !valid_color {
            return Err(Error::InvalidColor);
        }
        let space = self.space_mut(id)?;
        space.icon = icon.to_string();
        space.color = color.to_ascii_lowercase();
        Ok(())
    }

    /// Gives a space its own browser profile (cookies, logins, storage) or
    /// puts it back on the shared one. Returns whether anything changed.
    pub fn set_space_profile(&mut self, id: SpaceId, own: bool) -> Result<bool> {
        let space = self.space_mut(id)?;
        let changed = space.own_profile != own;
        space.own_profile = own;
        Ok(changed)
    }

    /// The space a tab belongs to for profile purposes. Favorites are shared
    /// by all spaces, so they have none and use the shared profile.
    pub fn profile_space_of(&self, tab: TabId) -> Option<SpaceId> {
        match self.locate(tab)? {
            TabSection::Pinned(s) | TabSection::Today(s) => self
                .space(s)
                .ok()
                .filter(|sp| sp.own_profile)
                .map(|sp| sp.id),
            TabSection::Favorite => None,
        }
    }

    fn archive_all(&mut self, tabs: Vec<Tab>, space: SpaceId, now: Timestamp) -> Vec<TabId> {
        // Oldest first, so the archive (newest first) keeps the sidebar order.
        tabs.iter()
            .rev()
            .for_each(|t| self.push_archive(t, space, now));
        let ids: Vec<TabId> = tabs.iter().map(|t| t.id).collect();
        for &id in &ids {
            self.forget(id);
        }
        ids
    }

    // ------------------------------------------------------------------ tabs

    /// Opens a new unpinned tab at the top of the active space and focuses it.
    pub fn open_tab(&mut self, url: &str, now: Timestamp) -> TabId {
        let id = TabId(self.next());
        let tab = Tab {
            id,
            url: url.into(),
            title: String::new(),
            favicon_url: None,
            home_url: None,
            last_active: now,
        };
        let space = self.active_space;
        self.space_mut(space)
            .expect("active space")
            .today
            .insert(0, tab);
        self.active_tab = Some(id);
        id
    }

    pub fn tab(&self, id: TabId) -> Result<&Tab> {
        self.all_tabs()
            .find(|t| t.id == id)
            .ok_or(Error::NoSuchTab(id))
    }

    pub fn tab_mut(&mut self, id: TabId) -> Result<&mut Tab> {
        if let Some(t) = self.favorites.iter_mut().find(|t| t.id == id) {
            return Ok(t);
        }
        for space in &mut self.spaces {
            if let Some(t) = space.today.iter_mut().find(|t| t.id == id) {
                return Ok(t);
            }
            if let Some(t) = find_in_nodes_mut(&mut space.pinned, id) {
                return Ok(t);
            }
        }
        Err(Error::NoSuchTab(id))
    }

    /// Every tab in the workspace: favorites, then each space's pinned and
    /// today sections.
    pub fn all_tabs(&self) -> impl Iterator<Item = &Tab> {
        let mut out: Vec<&Tab> = self.favorites.iter().collect();
        for space in &self.spaces {
            collect_tabs(&space.pinned, &mut out);
            out.extend(space.today.iter());
        }
        out.into_iter()
    }

    pub fn locate(&self, id: TabId) -> Option<TabSection> {
        if self.favorites.iter().any(|t| t.id == id) {
            return Some(TabSection::Favorite);
        }
        for space in &self.spaces {
            if space.today.iter().any(|t| t.id == id) {
                return Some(TabSection::Today(space.id));
            }
            let mut ids = Vec::new();
            collect_tab_ids(&space.pinned, &mut ids);
            if ids.contains(&id) {
                return Some(TabSection::Pinned(space.id));
            }
        }
        None
    }

    /// Focuses a tab, switching to its space if needed.
    pub fn activate_tab(&mut self, id: TabId, now: Timestamp) -> Result<()> {
        let section = self.locate(id).ok_or(Error::NoSuchTab(id))?;
        if let TabSection::Pinned(s) | TabSection::Today(s) = section {
            self.active_space = s;
        }
        self.tab_mut(id)?.last_active = now;
        self.active_tab = Some(id);
        Ok(())
    }

    /// Records a navigation reported by the engine.
    pub fn update_tab(&mut self, id: TabId, url: &str, title: &str) -> Result<()> {
        let tab = self.tab_mut(id)?;
        tab.url = url.into();
        tab.title = title.into();
        Ok(())
    }

    pub fn set_favicon(&mut self, id: TabId, favicon_url: Option<String>) -> Result<()> {
        self.tab_mut(id)?.favicon_url = favicon_url;
        Ok(())
    }

    /// Closes a tab. Unpinned tabs are removed and archived; pinned tabs and
    /// favorites stay in the sidebar and are reset to their home URL (the
    /// shell should unload their web view).
    pub fn close_tab(&mut self, id: TabId, now: Timestamp) -> Result<()> {
        match self.locate(id).ok_or(Error::NoSuchTab(id))? {
            TabSection::Today(space) => {
                let tab = self.take_tab(id)?;
                self.push_archive(&tab, space, now);
                self.forget(id);
            }
            TabSection::Pinned(_) | TabSection::Favorite => {
                let tab = self.tab_mut(id)?;
                if let Some(home) = tab.home_url.clone() {
                    tab.url = home;
                }
                if self.active_tab == Some(id) {
                    self.active_tab = None;
                }
            }
        }
        Ok(())
    }

    /// Deletes a tab outright from any section, without archiving it.
    pub fn remove_tab(&mut self, id: TabId) -> Result<()> {
        self.take_tab(id)?;
        self.forget(id);
        Ok(())
    }

    /// Moves an unpinned tab into the pinned section of its space.
    pub fn pin_tab(&mut self, id: TabId) -> Result<()> {
        let space = match self.locate(id).ok_or(Error::NoSuchTab(id))? {
            TabSection::Today(s) => s,
            TabSection::Pinned(_) => return Ok(()),
            TabSection::Favorite => self.active_space,
        };
        let mut tab = self.take_tab(id)?;
        tab.home_url.get_or_insert_with(|| tab.url.clone());
        self.space_mut(space)?.pinned.push(Node::Tab(tab));
        Ok(())
    }

    /// Moves a pinned tab or favorite back to the top of the today section.
    pub fn unpin_tab(&mut self, id: TabId) -> Result<()> {
        let space = match self.locate(id).ok_or(Error::NoSuchTab(id))? {
            TabSection::Today(_) => return Ok(()),
            TabSection::Pinned(s) => s,
            TabSection::Favorite => self.active_space,
        };
        let mut tab = self.take_tab(id)?;
        tab.home_url = None;
        self.space_mut(space)?.today.insert(0, tab);
        Ok(())
    }

    pub fn add_favorite(&mut self, id: TabId) -> Result<()> {
        if self.locate(id) == Some(TabSection::Favorite) {
            return Ok(());
        }
        let mut tab = self.take_tab(id)?;
        tab.home_url.get_or_insert_with(|| tab.url.clone());
        self.favorites.push(tab);
        Ok(())
    }

    /// Moves a tab to another space, keeping its section kind (pinned stays
    /// pinned at the top level, today stays today).
    pub fn move_tab_to_space(&mut self, id: TabId, to: SpaceId) -> Result<()> {
        self.space(to)?;
        let section = self.locate(id).ok_or(Error::NoSuchTab(id))?;
        let tab = self.take_tab(id)?;
        let space = self.space_mut(to)?;
        match section {
            TabSection::Pinned(_) => space.pinned.push(Node::Tab(tab)),
            TabSection::Today(_) | TabSection::Favorite => space.today.insert(0, tab),
        }
        Ok(())
    }

    /// Reorders a tab within the today section of its space.
    pub fn move_today_tab(&mut self, id: TabId, to_index: usize) -> Result<()> {
        let Some(TabSection::Today(s)) = self.locate(id) else {
            return Err(Error::NoSuchTab(id));
        };
        let today = &mut self.space_mut(s)?.today;
        let from = today.iter().position(|t| t.id == id).expect("located");
        let tab = today.remove(from);
        today.insert(to_index.min(today.len()), tab);
        Ok(())
    }

    // --------------------------------------------------------------- folders

    /// Creates a folder in a space's pinned section, optionally nested.
    pub fn create_folder(
        &mut self,
        space: SpaceId,
        name: &str,
        parent: Option<FolderId>,
    ) -> Result<FolderId> {
        let id = FolderId(self.next());
        let folder = Node::Folder(Folder {
            id,
            name: name.into(),
            collapsed: false,
            children: Vec::new(),
        });
        let space = self.space_mut(space)?;
        match parent {
            None => space.pinned.push(folder),
            Some(p) => find_folder_mut(&mut space.pinned, p)
                .ok_or(Error::NoSuchFolder(p))?
                .children
                .push(folder),
        }
        Ok(id)
    }

    /// Moves a tab (pinning it if necessary) into a folder.
    pub fn move_tab_to_folder(&mut self, id: TabId, folder: FolderId) -> Result<()> {
        let space = self
            .spaces
            .iter()
            .find(|s| contains_folder(&s.pinned, folder))
            .map(|s| s.id)
            .ok_or(Error::NoSuchFolder(folder))?;
        let mut tab = self.take_tab(id)?;
        tab.home_url.get_or_insert_with(|| tab.url.clone());
        let space = self.space_mut(space)?;
        find_folder_mut(&mut space.pinned, folder)
            .expect("found above")
            .children
            .push(Node::Tab(tab));
        Ok(())
    }

    /// Renames a folder. Surrounding whitespace is trimmed and long names are
    /// cut to [`MAX_NAME_CHARS`].
    pub fn rename_folder(&mut self, folder: FolderId, name: &str) -> Result<()> {
        let name = clean_name(name)?;
        for space in &mut self.spaces {
            if let Some(f) = find_folder_mut(&mut space.pinned, folder) {
                f.name = name;
                return Ok(());
            }
        }
        Err(Error::NoSuchFolder(folder))
    }

    /// Deletes a folder and any folders inside it. Its tabs go to the archive
    /// so they can be restored; their ids are returned so the shell can drop
    /// their web views.
    pub fn delete_folder(&mut self, folder: FolderId, now: Timestamp) -> Result<Vec<TabId>> {
        for i in 0..self.spaces.len() {
            if let Some(f) = take_folder(&mut self.spaces[i].pinned, folder) {
                let space = self.spaces[i].id;
                return Ok(self.archive_all(drain_tabs(f.children), space, now));
            }
        }
        Err(Error::NoSuchFolder(folder))
    }

    pub fn toggle_folder(&mut self, folder: FolderId) -> Result<bool> {
        for space in &mut self.spaces {
            if let Some(f) = find_folder_mut(&mut space.pinned, folder) {
                f.collapsed = !f.collapsed;
                return Ok(f.collapsed);
            }
        }
        Err(Error::NoSuchFolder(folder))
    }

    // --------------------------------------------------------------- archive

    /// Archives unpinned tabs idle for longer than the configured threshold.
    /// The active tab and tabs shown in a split view are never archived.
    /// Returns the archived tab ids so the shell can drop their web views.
    pub fn archive_idle(&mut self, now: Timestamp) -> Vec<TabId> {
        let Some(after) = self.settings.archive_after_secs else {
            return Vec::new();
        };
        let protected: Vec<TabId> = self
            .splits
            .iter()
            .flat_map(|s| s.tabs.iter().copied())
            .chain(self.active_tab)
            .collect();
        let mut stale = Vec::new();
        for space in &self.spaces {
            for tab in &space.today {
                if now.saturating_sub(tab.last_active) >= after && !protected.contains(&tab.id) {
                    stale.push((tab.id, space.id));
                }
            }
        }
        for &(id, space) in &stale {
            let tab = self.take_tab(id).expect("listed above");
            self.push_archive(&tab, space, now);
        }
        stale.into_iter().map(|(id, _)| id).collect()
    }

    /// Reopens an archived tab in its original space (or the active one if
    /// that space is gone) and focuses it.
    pub fn restore_archived(&mut self, index: usize, now: Timestamp) -> Result<TabId> {
        if index >= self.archive.len() {
            return Err(Error::NoSuchArchived(index));
        }
        let entry = self.archive.remove(index);
        if self.space(entry.space).is_ok() {
            self.active_space = entry.space;
        }
        let id = self.open_tab(&entry.url, now);
        self.tab_mut(id)?.title = entry.title;
        Ok(id)
    }

    /// Removes one archived tab for good.
    pub fn delete_archived(&mut self, index: usize) -> Result<ArchivedTab> {
        if index >= self.archive.len() {
            return Err(Error::NoSuchArchived(index));
        }
        Ok(self.archive.remove(index))
    }

    pub fn clear_archive(&mut self) {
        self.archive.clear();
    }

    /// Index of an archived tab, checked against its URL. The sidebar sends
    /// both, so an entry that shifted (e.g. auto-archive added one in front of
    /// it) is still found.
    pub fn find_archived(&self, index: usize, url: &str) -> Option<usize> {
        match self.archive.get(index) {
            Some(a) if a.url == url => Some(index),
            _ => self.archive.iter().position(|a| a.url == url),
        }
    }

    fn push_archive(&mut self, tab: &Tab, space: SpaceId, now: Timestamp) {
        if tab.url.is_empty() || tab.url == "about:blank" {
            return;
        }
        self.archive.insert(
            0,
            ArchivedTab {
                url: tab.url.clone(),
                title: tab.title.clone(),
                space,
                archived_at: now,
            },
        );
        self.archive.truncate(self.settings.archive_limit);
    }

    // ----------------------------------------------------------------- split

    pub fn create_split(&mut self, tabs: &[TabId], orientation: SplitOrientation) -> Result<usize> {
        let mut uniq = Vec::with_capacity(tabs.len());
        for &t in tabs {
            if !uniq.contains(&t) {
                uniq.push(t);
            }
        }
        if !(SplitView::MIN_TABS..=SplitView::MAX_TABS).contains(&uniq.len())
            || uniq.len() != tabs.len()
        {
            return Err(Error::InvalidSplit);
        }
        for &t in &uniq {
            self.tab(t)?;
        }
        // A tab can only be in one split at a time.
        for &t in &uniq {
            self.remove_from_splits(t);
        }
        self.splits.push(SplitView {
            tabs: uniq,
            orientation,
        });
        Ok(self.splits.len() - 1)
    }

    pub fn split_containing(&self, id: TabId) -> Option<&SplitView> {
        self.splits.iter().find(|s| s.tabs.contains(&id))
    }

    /// Adds `other` next to `anchor`: joins `anchor`'s split if it has one
    /// (up to [`SplitView::MAX_TABS`]), otherwise makes a new side-by-side split.
    pub fn add_to_split(&mut self, anchor: TabId, other: TabId) -> Result<()> {
        if anchor == other {
            return Err(Error::InvalidSplit);
        }
        self.tab(anchor)?;
        self.tab(other)?;
        let Some(i) = self.splits.iter().position(|s| s.tabs.contains(&anchor)) else {
            self.create_split(&[anchor, other], SplitOrientation::Horizontal)?;
            return Ok(());
        };
        if self.splits[i].tabs.contains(&other) {
            return Ok(());
        }
        if self.splits[i].tabs.len() >= SplitView::MAX_TABS {
            return Err(Error::InvalidSplit);
        }
        // Leaving another split may dissolve it and shift indices: look again.
        self.remove_from_splits(other);
        let split = self
            .splits
            .iter_mut()
            .find(|s| s.tabs.contains(&anchor))
            .expect("anchor's split survives");
        let at = split
            .tabs
            .iter()
            .position(|&t| t == anchor)
            .expect("in split")
            + 1;
        split.tabs.insert(at, other);
        Ok(())
    }

    /// Takes a tab out of its split; a split left with one tab dissolves.
    pub fn leave_split(&mut self, id: TabId) {
        self.remove_from_splits(id);
    }

    pub fn set_split_orientation(
        &mut self,
        id: TabId,
        orientation: SplitOrientation,
    ) -> Result<()> {
        let split = self
            .splits
            .iter_mut()
            .find(|s| s.tabs.contains(&id))
            .ok_or(Error::InvalidSplit)?;
        split.orientation = orientation;
        Ok(())
    }

    pub fn dissolve_split(&mut self, id: TabId) {
        self.splits.retain(|s| !s.tabs.contains(&id));
    }

    fn remove_from_splits(&mut self, id: TabId) {
        for split in &mut self.splits {
            split.tabs.retain(|&t| t != id);
        }
        self.splits.retain(|s| s.tabs.len() >= SplitView::MIN_TABS);
    }

    // --------------------------------------------------------------- helpers

    /// Detaches a tab from wherever it lives and returns it.
    pub(crate) fn take_tab(&mut self, id: TabId) -> Result<Tab> {
        if let Some(i) = self.favorites.iter().position(|t| t.id == id) {
            return Ok(self.favorites.remove(i));
        }
        for space in &mut self.spaces {
            if let Some(i) = space.today.iter().position(|t| t.id == id) {
                return Ok(space.today.remove(i));
            }
            if let Some(t) = take_from_nodes(&mut space.pinned, id) {
                return Ok(t);
            }
        }
        Err(Error::NoSuchTab(id))
    }

    /// Clears references to a tab that no longer exists.
    fn forget(&mut self, id: TabId) {
        if self.active_tab == Some(id) {
            self.active_tab = None;
        }
        self.remove_from_splits(id);
    }
}

fn collect_tabs<'a>(nodes: &'a [Node], out: &mut Vec<&'a Tab>) {
    for node in nodes {
        match node {
            Node::Tab(t) => out.push(t),
            Node::Folder(f) => collect_tabs(&f.children, out),
        }
    }
}

/// Encodes a search query for a URL (form encoding: spaces become `+`).
fn percent_encode(s: &str) -> String {
    s.bytes()
        .map(|b| match b {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'_' | b'.' | b'~' => {
                (b as char).to_string()
            }
            b' ' => "+".into(),
            _ => format!("%{b:02X}"),
        })
        .collect()
}

/// Longest space icon, in characters (enough for emoji with modifiers).
pub const MAX_ICON_CHARS: usize = 8;

/// Removes a folder from a pinned tree and returns it.
fn take_folder(nodes: &mut Vec<Node>, id: FolderId) -> Option<Folder> {
    if let Some(i) = nodes
        .iter()
        .position(|n| matches!(n, Node::Folder(f) if f.id == id))
    {
        let Node::Folder(f) = nodes.remove(i) else {
            unreachable!()
        };
        return Some(f);
    }
    nodes.iter_mut().find_map(|n| match n {
        Node::Folder(f) => take_folder(&mut f.children, id),
        Node::Tab(_) => None,
    })
}

/// All tabs in a pinned tree, in sidebar order.
fn drain_tabs(nodes: Vec<Node>) -> Vec<Tab> {
    let mut out = Vec::new();
    for n in nodes {
        match n {
            Node::Tab(t) => out.push(t),
            Node::Folder(f) => out.extend(drain_tabs(f.children)),
        }
    }
    out
}

/// Longest space or folder name, in characters.
pub const MAX_NAME_CHARS: usize = 60;

fn clean_name(name: &str) -> Result<String> {
    let name: String = name.trim().chars().take(MAX_NAME_CHARS).collect();
    let name = name.trim_end().to_string();
    if name.is_empty() {
        Err(Error::EmptyName)
    } else {
        Ok(name)
    }
}

pub(crate) fn collect_tab_ids(nodes: &[Node], out: &mut Vec<TabId>) {
    let mut tabs = Vec::new();
    collect_tabs(nodes, &mut tabs);
    out.extend(tabs.into_iter().map(|t| t.id));
}

fn find_in_nodes_mut(nodes: &mut [Node], id: TabId) -> Option<&mut Tab> {
    for node in nodes {
        match node {
            Node::Tab(t) if t.id == id => return Some(t),
            Node::Folder(f) => {
                if let Some(t) = find_in_nodes_mut(&mut f.children, id) {
                    return Some(t);
                }
            }
            _ => {}
        }
    }
    None
}

pub(crate) fn find_folder_mut(nodes: &mut [Node], id: FolderId) -> Option<&mut Folder> {
    for node in nodes {
        if let Node::Folder(f) = node {
            if f.id == id {
                return Some(f);
            }
            if let Some(found) = find_folder_mut(&mut f.children, id) {
                return Some(found);
            }
        }
    }
    None
}

pub(crate) fn contains_folder(nodes: &[Node], id: FolderId) -> bool {
    nodes.iter().any(|n| match n {
        Node::Folder(f) => f.id == id || contains_folder(&f.children, id),
        Node::Tab(_) => false,
    })
}

fn take_from_nodes(nodes: &mut Vec<Node>, id: TabId) -> Option<Tab> {
    if let Some(i) = nodes
        .iter()
        .position(|n| matches!(n, Node::Tab(t) if t.id == id))
    {
        let Node::Tab(t) = nodes.remove(i) else {
            unreachable!()
        };
        return Some(t);
    }
    nodes.iter_mut().find_map(|n| match n {
        Node::Folder(f) => take_from_nodes(&mut f.children, id),
        Node::Tab(_) => None,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    const HOUR: u64 = 3600;

    #[test]
    fn new_workspace_has_one_active_space() {
        let ws = Workspace::new();
        assert_eq!(ws.spaces.len(), 1);
        assert_eq!(ws.active_space().name, "Personal");
        assert!(ws.active_tab.is_none());
    }

    #[test]
    fn open_tab_goes_to_top_of_today_and_activates() {
        let mut ws = Workspace::new();
        let a = ws.open_tab("https://a.example", 0);
        let b = ws.open_tab("https://b.example", 1);
        let today: Vec<_> = ws.active_space().today.iter().map(|t| t.id).collect();
        assert_eq!(today, vec![b, a]);
        assert_eq!(ws.active_tab, Some(b));
    }

    #[test]
    fn pin_and_unpin_round_trip() {
        let mut ws = Workspace::new();
        let a = ws.open_tab("https://a.example", 0);
        ws.pin_tab(a).unwrap();
        let space = ws.active_space;
        assert_eq!(ws.locate(a), Some(TabSection::Pinned(space)));
        assert_eq!(
            ws.tab(a).unwrap().home_url.as_deref(),
            Some("https://a.example")
        );

        ws.unpin_tab(a).unwrap();
        assert_eq!(ws.locate(a), Some(TabSection::Today(space)));
        assert!(ws.tab(a).unwrap().home_url.is_none());
    }

    #[test]
    fn closing_pinned_tab_resets_to_home_and_keeps_it() {
        let mut ws = Workspace::new();
        let a = ws.open_tab("https://mail.example", 0);
        ws.pin_tab(a).unwrap();
        ws.update_tab(a, "https://mail.example/thread/42", "Thread")
            .unwrap();
        ws.close_tab(a, 10).unwrap();
        assert_eq!(ws.tab(a).unwrap().url, "https://mail.example");
        assert!(ws.archive.is_empty());
        assert!(ws.active_tab.is_none());
    }

    #[test]
    fn closing_today_tab_archives_it() {
        let mut ws = Workspace::new();
        let a = ws.open_tab("https://a.example", 0);
        ws.update_tab(a, "https://a.example", "A").unwrap();
        ws.close_tab(a, 5).unwrap();
        assert!(ws.tab(a).is_err());
        assert_eq!(ws.archive[0].title, "A");
        assert_eq!(ws.archive[0].archived_at, 5);
    }

    #[test]
    fn blank_tabs_are_not_archived() {
        let mut ws = Workspace::new();
        let a = ws.open_tab("about:blank", 0);
        ws.close_tab(a, 1).unwrap();
        assert!(ws.archive.is_empty());
    }

    #[test]
    fn idle_today_tabs_are_archived_but_pinned_active_and_split_are_not() {
        let mut ws = Workspace::new();
        let idle = ws.open_tab("https://idle.example", 0);
        let pinned = ws.open_tab("https://pinned.example", 0);
        ws.pin_tab(pinned).unwrap();
        let s1 = ws.open_tab("https://s1.example", 0);
        let s2 = ws.open_tab("https://s2.example", 0);
        ws.create_split(&[s1, s2], SplitOrientation::Horizontal)
            .unwrap();
        let active = ws.open_tab("https://active.example", 0);

        let archived = ws.archive_idle(13 * HOUR);
        assert_eq!(archived, vec![idle]);
        for id in [pinned, s1, s2, active] {
            assert!(ws.tab(id).is_ok());
        }
    }

    #[test]
    fn recently_used_tabs_survive_archiving() {
        let mut ws = Workspace::new();
        let a = ws.open_tab("https://a.example", 0);
        ws.open_tab("https://b.example", 0);
        ws.activate_tab(a, 11 * HOUR).unwrap();
        ws.open_tab("https://c.example", 11 * HOUR); // takes focus away from a
        assert!(ws.archive_idle(12 * HOUR).len() == 1);
        assert!(ws.tab(a).is_ok());
    }

    #[test]
    fn archive_disabled() {
        let mut ws = Workspace::new();
        ws.settings.archive_after_secs = None;
        ws.open_tab("https://a.example", 0);
        ws.open_tab("https://b.example", 0);
        assert!(ws.archive_idle(1000 * HOUR).is_empty());
    }

    #[test]
    fn restore_archived_reopens_in_original_space() {
        let mut ws = Workspace::new();
        let personal = ws.active_space;
        let work = ws.add_space("Work", "💼", "#0090ff");
        let a = ws.open_tab("https://a.example", 0);
        ws.close_tab(a, 1).unwrap();
        ws.switch_space(work).unwrap();

        let restored = ws.restore_archived(0, 2).unwrap();
        assert_eq!(ws.active_space, personal);
        assert_eq!(ws.locate(restored), Some(TabSection::Today(personal)));
        assert!(ws.archive.is_empty());
        assert_eq!(ws.restore_archived(0, 3), Err(Error::NoSuchArchived(0)));
    }

    #[test]
    fn spaces_keep_tabs_separate() {
        let mut ws = Workspace::new();
        let a = ws.open_tab("https://a.example", 0);
        let work = ws.add_space("Work", "💼", "#0090ff");
        ws.switch_space(work).unwrap();
        assert!(
            ws.active_tab.is_none(),
            "tab from another space is not shown"
        );
        let b = ws.open_tab("https://b.example", 0);
        assert_eq!(ws.active_space().today.len(), 1);

        ws.activate_tab(a, 1).unwrap();
        assert_ne!(
            ws.active_space, work,
            "activating a tab switches to its space"
        );

        ws.move_tab_to_space(b, ws.active_space).unwrap();
        assert_eq!(ws.active_space().today.len(), 2);
    }

    #[test]
    fn favorites_are_visible_from_every_space() {
        let mut ws = Workspace::new();
        let fav = ws.open_tab("https://cal.example", 0);
        ws.add_favorite(fav).unwrap();
        let work = ws.add_space("Work", "💼", "#0090ff");
        ws.switch_space(work).unwrap();
        assert_eq!(ws.active_tab, Some(fav));
        assert_eq!(ws.locate(fav), Some(TabSection::Favorite));
    }

    #[test]
    fn remove_space_archives_all_its_tabs_and_rejects_last_space() {
        let mut ws = Workspace::new();
        let personal = ws.active_space;
        let work = ws.add_space("Work", "💼", "#0090ff");
        ws.switch_space(work).unwrap();
        let today = ws.open_tab("https://w.example", 0);
        let pinned = ws.open_tab("https://pinned.example", 0);
        ws.pin_tab(pinned).unwrap();
        let gone = ws.remove_space(work, 5).unwrap();
        assert_eq!(gone, vec![pinned, today]);
        assert_eq!(ws.active_space, personal);
        // Pinned tabs are archived too, and the archive keeps sidebar order.
        let urls: Vec<_> = ws.archive.iter().map(|a| a.url.as_str()).collect();
        assert_eq!(urls, vec!["https://pinned.example", "https://w.example"]);
        assert!(ws.active_tab.is_none());
        assert_eq!(ws.remove_space(personal, 6), Err(Error::LastSpace));
    }

    #[test]
    fn nested_folders() {
        let mut ws = Workspace::new();
        let space = ws.active_space;
        let outer = ws.create_folder(space, "Projects", None).unwrap();
        let inner = ws.create_folder(space, "Browser", Some(outer)).unwrap();
        let a = ws.open_tab("https://docs.rs", 0);
        ws.move_tab_to_folder(a, inner).unwrap();

        assert_eq!(ws.locate(a), Some(TabSection::Pinned(space)));
        assert!(ws.toggle_folder(inner).unwrap());
        ws.update_tab(a, "https://docs.rs/cef", "cef").unwrap();
        assert_eq!(ws.tab(a).unwrap().title, "cef");

        ws.remove_tab(a).unwrap();
        assert!(ws.tab(a).is_err());
        assert_eq!(
            ws.create_folder(space, "x", Some(FolderId(999))),
            Err(Error::NoSuchFolder(FolderId(999)))
        );
    }

    #[test]
    fn renaming_spaces_and_folders() {
        let mut ws = Workspace::new();
        let space = ws.active_space;
        let outer = ws.create_folder(space, "New Folder", None).unwrap();
        let inner = ws.create_folder(space, "New Folder", Some(outer)).unwrap();

        ws.rename_space(space, "  Home  ").unwrap();
        assert_eq!(ws.active_space().name, "Home");
        ws.rename_folder(inner, "Reading list").unwrap();
        let Node::Folder(f) = &ws.active_space().pinned[0] else {
            panic!()
        };
        let Node::Folder(g) = &f.children[0] else {
            panic!()
        };
        assert_eq!(
            (f.name.as_str(), g.name.as_str()),
            ("New Folder", "Reading list")
        );

        // Empty names are refused and leave the old name in place.
        assert_eq!(ws.rename_space(space, "   "), Err(Error::EmptyName));
        assert_eq!(ws.rename_folder(outer, ""), Err(Error::EmptyName));
        assert_eq!(ws.active_space().name, "Home");

        // Long names are cut, without trailing spaces left at the cut.
        let long = format!("{} {}", "a".repeat(59), "b".repeat(10));
        ws.rename_space(space, &long).unwrap();
        assert_eq!(ws.active_space().name, "a".repeat(59));
        // Multi-byte characters are counted as characters, not bytes.
        ws.rename_folder(outer, &"🪐".repeat(70)).unwrap();
        let Node::Folder(f) = &ws.active_space().pinned[0] else {
            panic!()
        };
        assert_eq!(f.name.chars().count(), MAX_NAME_CHARS);

        assert_eq!(
            ws.rename_space(SpaceId(999), "x"),
            Err(Error::NoSuchSpace(SpaceId(999)))
        );
        assert_eq!(
            ws.rename_folder(FolderId(999), "x"),
            Err(Error::NoSuchFolder(FolderId(999)))
        );
    }

    #[test]
    fn delete_folder_archives_everything_inside() {
        let mut ws = Workspace::new();
        let space = ws.active_space;
        let outer = ws.create_folder(space, "Outer", None).unwrap();
        let inner = ws.create_folder(space, "Inner", Some(outer)).unwrap();
        let keep = ws.create_folder(space, "Keep", None).unwrap();
        let a = ws.open_tab("https://a.example", 0);
        let b = ws.open_tab("https://b.example", 0);
        let c = ws.open_tab("https://c.example", 0);
        ws.move_tab_to_folder(a, outer).unwrap();
        ws.move_tab_to_folder(b, inner).unwrap();
        ws.move_tab_to_folder(c, keep).unwrap();
        let d = ws.open_tab("https://d.example", 0);
        ws.create_split(&[a, d], SplitOrientation::Horizontal)
            .unwrap();
        ws.activate_tab(b, 1).unwrap();

        let gone = ws.delete_folder(outer, 9).unwrap();
        assert_eq!(gone, vec![b, a], "sidebar order: Inner (b) comes before a");
        assert!(ws.tab(a).is_err() && ws.tab(b).is_err());
        assert_eq!(ws.archive.len(), 2);
        assert!(
            ws.splits.is_empty(),
            "split with a deleted tab is dissolved"
        );
        assert!(ws.active_tab.is_none());
        assert!(ws.tab(c).is_ok(), "other folders are untouched");
        assert_eq!(ws.toggle_folder(inner), Err(Error::NoSuchFolder(inner)));

        // Empty folders just disappear.
        ws.delete_folder(keep, 10).unwrap();
        assert_eq!(ws.archive.len(), 3);
        assert_eq!(ws.delete_folder(keep, 11), Err(Error::NoSuchFolder(keep)));
    }

    #[test]
    fn space_style_is_validated() {
        let mut ws = Workspace::new();
        let id = ws.active_space;
        ws.set_space_style(id, " 🚀 ", "#FF8800").unwrap();
        assert_eq!(
            (
                ws.active_space().icon.as_str(),
                ws.active_space().color.as_str()
            ),
            ("🚀", "#ff8800")
        );
        // Emoji with modifiers are several chars but still one icon.
        ws.set_space_style(id, "👩🏽‍💻", "#000000").unwrap();
        for (icon, color, err) in [
            ("", "#000000", Error::InvalidIcon),
            ("too long icon", "#000000", Error::InvalidIcon),
            ("🚀", "red", Error::InvalidColor),
            ("🚀", "#12345", Error::InvalidColor),
            ("🚀", "#12345g", Error::InvalidColor),
        ] {
            assert_eq!(ws.set_space_style(id, icon, color), Err(err));
        }
        assert_eq!(
            ws.active_space().icon,
            "👩🏽‍💻",
            "rejected changes apply nothing"
        );
        assert_eq!(
            ws.set_space_style(SpaceId(99), "🚀", "#000000"),
            Err(Error::NoSuchSpace(SpaceId(99)))
        );
    }

    #[test]
    fn archive_entries_can_be_found_deleted_and_cleared() {
        let mut ws = Workspace::new();
        for (i, url) in [
            "https://a.example",
            "https://b.example",
            "https://c.example",
        ]
        .iter()
        .enumerate()
        {
            let id = ws.open_tab(url, 0);
            ws.close_tab(id, i as u64).unwrap();
        }
        // Newest first: c, b, a.
        assert_eq!(ws.find_archived(1, "https://b.example"), Some(1));
        // Shifted entry is found by URL; a missing one is not found.
        assert_eq!(ws.find_archived(0, "https://a.example"), Some(2));
        assert_eq!(ws.find_archived(0, "https://gone.example"), None);

        assert_eq!(ws.delete_archived(1).unwrap().url, "https://b.example");
        assert_eq!(ws.archive.len(), 2);
        assert_eq!(ws.delete_archived(5), Err(Error::NoSuchArchived(5)));
        ws.clear_archive();
        assert!(ws.archive.is_empty());
    }

    #[test]
    fn splits_grow_to_four_and_shrink() {
        let mut ws = Workspace::new();
        let t: Vec<TabId> = (0..6)
            .map(|i| ws.open_tab(&format!("https://{i}.example"), 0))
            .collect();
        assert_eq!(
            ws.create_split(&[t[0], t[1], t[0]], SplitOrientation::Horizontal),
            Err(Error::InvalidSplit),
            "non-adjacent duplicates are refused too"
        );

        ws.add_to_split(t[0], t[1]).unwrap();
        ws.add_to_split(t[0], t[2]).unwrap(); // lands right after the anchor
        ws.add_to_split(t[2], t[3]).unwrap();
        assert_eq!(
            ws.split_containing(t[0]).unwrap().tabs,
            vec![t[0], t[2], t[3], t[1]]
        );
        assert_eq!(
            ws.add_to_split(t[0], t[4]),
            Err(Error::InvalidSplit),
            "max 4"
        );
        ws.add_to_split(t[0], t[1]).unwrap(); // already there: no-op
        assert_eq!(ws.add_to_split(t[0], t[0]), Err(Error::InvalidSplit));

        ws.set_split_orientation(t[3], SplitOrientation::Vertical)
            .unwrap();
        assert_eq!(
            ws.split_containing(t[0]).unwrap().orientation,
            SplitOrientation::Vertical
        );
        assert_eq!(
            ws.set_split_orientation(t[5], SplitOrientation::Vertical),
            Err(Error::InvalidSplit)
        );

        // Pulling a tab from a two-tab split into another dissolves the first.
        ws.add_to_split(t[4], t[5]).unwrap();
        ws.leave_split(t[1]);
        ws.leave_split(t[2]);
        ws.add_to_split(t[0], t[5]).unwrap();
        assert_eq!(ws.splits.len(), 1);
        assert_eq!(
            ws.split_containing(t[0]).unwrap().tabs,
            vec![t[0], t[5], t[3]]
        );
        ws.leave_split(t[0]);
        ws.leave_split(t[5]);
        assert!(ws.splits.is_empty());
    }

    #[test]
    fn settings_are_validated_and_applied() {
        let mut ws = Workspace::new();
        assert_eq!(
            ws.search_url("rust & cef"),
            "https://duckduckgo.com/?q=rust+%26+cef"
        );

        for i in 0..20 {
            let id = ws.open_tab(&format!("https://{i}.example"), 0);
            ws.close_tab(id, i).unwrap();
        }
        let good = Settings {
            archive_after_secs: None,
            archive_limit: 10,
            search_url: " https://www.google.com/search?q=%s ".into(),
            sidebar_right: true,
            ..Settings::default()
        };
        ws.update_settings(good.clone()).unwrap();
        assert_eq!(ws.archive.len(), 10, "archive trimmed to the new limit");
        assert_eq!(ws.archive[0].url, "https://19.example", "newest kept");
        assert_eq!(ws.search_url("a b"), "https://www.google.com/search?q=a+b");
        assert!(ws.settings.sidebar_right);

        for bad in [
            Settings {
                archive_after_secs: Some(5),
                ..good.clone()
            },
            Settings {
                archive_limit: 3,
                ..good.clone()
            },
            Settings {
                search_url: "https://example.com/?q=".into(),
                ..good.clone()
            },
            Settings {
                search_url: "javascript:alert(%s)".into(),
                ..good.clone()
            },
            Settings {
                search_url: "https://e.com/?q=%s&r=%s".into(),
                ..good.clone()
            },
        ] {
            assert!(matches!(
                ws.update_settings(bad),
                Err(Error::InvalidSetting(_))
            ));
        }
        assert!(
            ws.settings.sidebar_right,
            "rejected settings change nothing"
        );
    }

    #[test]
    fn old_sessions_without_new_settings_load_with_defaults() {
        let json = r#"{"archive_after_secs":3600,"archive_limit":500,"new_tab_url":"about:blank"}"#;
        let s: Settings = serde_json::from_str(json).unwrap();
        assert_eq!(s.archive_after_secs, Some(3600));
        assert_eq!(s.search_url, Settings::default().search_url);
        assert!(!s.sidebar_right);
    }

    #[test]
    fn spaces_can_have_their_own_profile() {
        let mut ws = Workspace::new();
        let home = ws.active_space;
        let work = ws.add_space("Work", "💼", "#0090ff");
        let a = ws.open_tab("https://a.example", 0);
        let fav = ws.open_tab("https://fav.example", 0);
        ws.add_favorite(fav).unwrap();
        assert_eq!(ws.profile_space_of(a), None, "shared profile by default");

        assert!(ws.set_space_profile(home, true).unwrap());
        assert!(!ws.set_space_profile(home, true).unwrap(), "no change");
        assert_eq!(ws.profile_space_of(a), Some(home));
        assert_eq!(ws.profile_space_of(fav), None, "favorites stay shared");
        ws.move_tab_to_space(a, work).unwrap();
        assert_eq!(ws.profile_space_of(a), None, "follows the tab's space");
        assert_eq!(
            ws.set_space_profile(SpaceId(99), true),
            Err(Error::NoSuchSpace(SpaceId(99)))
        );

        // Older session files without the field load as shared.
        let json =
            r##"{"id":7,"name":"Old","icon":"🏠","color":"#000000","pinned":[],"today":[]}"##;
        let space: crate::Space = serde_json::from_str(json).unwrap();
        assert!(!space.own_profile);
    }

    #[test]
    fn split_view_rules() {
        let mut ws = Workspace::new();
        let a = ws.open_tab("https://a.example", 0);
        let b = ws.open_tab("https://b.example", 0);
        let c = ws.open_tab("https://c.example", 0);

        assert_eq!(
            ws.create_split(&[a], SplitOrientation::Vertical),
            Err(Error::InvalidSplit)
        );
        assert_eq!(
            ws.create_split(&[a, a], SplitOrientation::Vertical),
            Err(Error::InvalidSplit)
        );

        ws.create_split(&[a, b], SplitOrientation::Vertical)
            .unwrap();
        // Re-splitting b with c pulls b out of the first split, which dissolves.
        ws.create_split(&[b, c], SplitOrientation::Horizontal)
            .unwrap();
        assert_eq!(ws.splits.len(), 1);
        assert!(ws.split_containing(a).is_none());

        // Closing a member dissolves a two-tab split.
        ws.close_tab(c, 1).unwrap();
        assert!(ws.splits.is_empty());
    }

    #[test]
    fn reorder_today() {
        let mut ws = Workspace::new();
        let a = ws.open_tab("https://a.example", 0);
        let b = ws.open_tab("https://b.example", 0);
        let c = ws.open_tab("https://c.example", 0);
        ws.move_today_tab(c, 99).unwrap();
        let order: Vec<_> = ws.active_space().today.iter().map(|t| t.id).collect();
        assert_eq!(order, vec![b, a, c]);
    }
}
