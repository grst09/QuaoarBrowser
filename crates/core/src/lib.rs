//! Quaoar: UI-agnostic browser model.
//!
//! Everything the sidebar, command bar and window chrome need to know lives
//! here, independent of Chromium. The shell crate owns the actual web views
//! and maps [`TabId`]s to them.

mod command;
mod model;
mod moves;
mod persist;
mod workspace;

pub use command::{CommandBarItem, CommandKind, fuzzy_score};
pub use model::{
    ArchivedTab, Folder, FolderId, Node, Space, SpaceId, SplitOrientation, SplitView, Tab, TabId,
    TabSection, Timestamp,
};
pub use moves::{DropTarget, NodeRef, Section};
pub use persist::{load, save};
pub use workspace::{Error, MAX_ICON_CHARS, MAX_NAME_CHARS, Settings, Workspace};
