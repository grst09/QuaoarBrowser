use serde::{Deserialize, Serialize};

/// Seconds since the Unix epoch. Passed in by the caller so the model stays
/// deterministic and testable.
pub type Timestamp = u64;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
pub struct TabId(pub u64);

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
pub struct SpaceId(pub u64);

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
pub struct FolderId(pub u64);

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Tab {
    pub id: TabId,
    pub url: String,
    pub title: String,
    pub favicon_url: Option<String>,
    /// For pinned tabs and favorites: the URL the tab "belongs" to. Navigating
    /// away is allowed; resetting the tab returns here.
    pub home_url: Option<String>,
    pub last_active: Timestamp,
}

impl Tab {
    /// The page title, or the URL while there is none. A blank tab is
    /// "New Tab".
    pub fn display_title(&self) -> &str {
        if self.is_blank() && (self.title.is_empty() || self.title == self.url) {
            "New Tab"
        } else if self.title.is_empty() {
            &self.url
        } else {
            &self.title
        }
    }

    /// A tab that hasn't been pointed anywhere yet.
    pub fn is_blank(&self) -> bool {
        self.url.is_empty() || self.url == "about:blank"
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Folder {
    pub id: FolderId,
    pub name: String,
    pub collapsed: bool,
    pub children: Vec<Node>,
}

/// An entry in a space's pinned section: either a tab or a (nestable) folder.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub enum Node {
    Tab(Tab),
    Folder(Folder),
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Space {
    pub id: SpaceId,
    pub name: String,
    /// Short glyph (usually an emoji) shown in the space switcher.
    pub icon: String,
    /// Theme colour as `#rrggbb`.
    pub color: String,
    /// Pinned tabs and folders; never auto-archived.
    pub pinned: Vec<Node>,
    /// Unpinned "today" tabs, newest first; auto-archived when idle.
    pub today: Vec<Tab>,
    /// Keep this space's cookies, logins and storage separate from the
    /// other spaces (its own browser profile).
    #[serde(default)]
    pub own_profile: bool,
}

/// Where a tab lives inside the workspace.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TabSection {
    Favorite,
    Pinned(SpaceId),
    Today(SpaceId),
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ArchivedTab {
    pub url: String,
    pub title: String,
    pub space: SpaceId,
    pub archived_at: Timestamp,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum SplitOrientation {
    Horizontal,
    Vertical,
}

/// Two to four tabs shown side by side in one window.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SplitView {
    pub tabs: Vec<TabId>,
    pub orientation: SplitOrientation,
}

impl SplitView {
    pub const MIN_TABS: usize = 2;
    pub const MAX_TABS: usize = 4;
}
