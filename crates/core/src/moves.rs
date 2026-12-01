//! Drag-and-drop moves: put a tab or folder before/after another sidebar
//! item, into a folder, at the end of a section, or into another space.
//!
//! A tab takes on the kind of the place it lands in: dropping it among
//! favorites or pinned items pins it (remembering its current URL as home),
//! dropping it among today tabs unpins it.

use crate::model::{Folder, FolderId, Node, SpaceId, Tab, TabId, TabSection};
use crate::workspace::{Error, Workspace, collect_tab_ids, contains_folder, find_folder_mut};

type Result<T> = std::result::Result<T, Error>;

/// A sidebar item used as a drop anchor.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum NodeRef {
    Tab(TabId),
    Folder(FolderId),
}

/// A sidebar section of the active space (favorites are shared by all spaces).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Section {
    Favorites,
    Pinned,
    Today,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DropTarget {
    Before(NodeRef),
    After(NodeRef),
    /// At the end of a folder.
    IntoFolder(FolderId),
    /// At the end of a section of the active space.
    EndOf(Section),
    /// Into another space, keeping the item's kind (pinned stays pinned).
    Space(SpaceId),
}

/// Where an anchor lives.
enum Slot {
    Favorite(usize),
    Today(SpaceId, usize),
    /// Somewhere in a space's pinned tree.
    Pinned(SpaceId),
}

impl Workspace {
    /// Moves a tab to a drop target. Dropping a tab onto itself is a no-op.
    pub fn move_tab(&mut self, id: TabId, target: DropTarget) -> Result<()> {
        let from = self.locate(id).ok_or(Error::NoSuchTab(id))?;
        match target {
            DropTarget::Before(NodeRef::Tab(a)) | DropTarget::After(NodeRef::Tab(a)) if a == id => {
                return Ok(());
            }
            DropTarget::Before(anchor) | DropTarget::After(anchor) => {
                self.slot_of(anchor).ok_or(Error::InvalidMove)?;
            }
            DropTarget::IntoFolder(f) => {
                self.folder_space(f).ok_or(Error::NoSuchFolder(f))?;
            }
            DropTarget::Space(s) => {
                self.space(s)?;
            }
            DropTarget::EndOf(_) => {}
        }

        let tab = self.take_tab(id)?;
        let active = self.active_space;
        match target {
            DropTarget::EndOf(Section::Favorites) => self.favorites.push(pinned(tab)),
            DropTarget::EndOf(Section::Pinned) => {
                self.space_mut(active)?.pinned.push(Node::Tab(pinned(tab)))
            }
            DropTarget::EndOf(Section::Today) => self.space_mut(active)?.today.push(unpinned(tab)),
            DropTarget::IntoFolder(f) => {
                let space = self.folder_space(f).expect("checked above");
                find_folder_mut(&mut self.space_mut(space)?.pinned, f)
                    .expect("checked above")
                    .children
                    .push(Node::Tab(pinned(tab)));
            }
            DropTarget::Space(s) => {
                let space = self.space_mut(s)?;
                match from {
                    TabSection::Pinned(_) => space.pinned.push(Node::Tab(tab)),
                    TabSection::Today(_) | TabSection::Favorite => {
                        space.today.insert(0, unpinned(tab))
                    }
                }
            }
            DropTarget::Before(anchor) | DropTarget::After(anchor) => {
                let after = matches!(target, DropTarget::After(_)) as usize;
                match self.slot_of(anchor).expect("checked above") {
                    Slot::Favorite(i) => self.favorites.insert(i + after, pinned(tab)),
                    Slot::Today(s, i) => self.space_mut(s)?.today.insert(i + after, unpinned(tab)),
                    Slot::Pinned(s) => {
                        let (list, i) = parent_of(&mut self.space_mut(s)?.pinned, anchor)
                            .expect("checked above");
                        list.insert(i + after, Node::Tab(pinned(tab)));
                    }
                }
            }
        }
        Ok(())
    }

    /// Moves a folder (with its contents) within the pinned trees. Folders
    /// cannot go among favorites or today tabs, or inside themselves.
    pub fn move_folder(&mut self, id: FolderId, target: DropTarget) -> Result<()> {
        let from = self.folder_space(id).ok_or(Error::NoSuchFolder(id))?;
        let inside_self = |ws: &Workspace, anchor: NodeRef| -> bool {
            let space = ws.space(from).expect("folder's space exists");
            let Some(folder) = find_folder(&space.pinned, id) else {
                return false;
            };
            match anchor {
                NodeRef::Folder(f) => f == id || contains_folder(&folder.children, f),
                NodeRef::Tab(t) => {
                    let mut ids = Vec::new();
                    collect_tab_ids(&folder.children, &mut ids);
                    ids.contains(&t)
                }
            }
        };
        let to_space = match target {
            DropTarget::Before(anchor) | DropTarget::After(anchor) => {
                if anchor == NodeRef::Folder(id) {
                    return Ok(());
                }
                match self.slot_of(anchor) {
                    Some(Slot::Pinned(s)) if !inside_self(self, anchor) => s,
                    _ => return Err(Error::InvalidMove),
                }
            }
            DropTarget::IntoFolder(f) => {
                if inside_self(self, NodeRef::Folder(f)) {
                    return Err(Error::InvalidMove);
                }
                self.folder_space(f).ok_or(Error::NoSuchFolder(f))?
            }
            DropTarget::EndOf(Section::Pinned) => self.active_space,
            DropTarget::Space(s) => {
                self.space(s)?;
                s
            }
            DropTarget::EndOf(Section::Favorites | Section::Today) => {
                return Err(Error::InvalidMove);
            }
        };

        let (list, i) = parent_of(&mut self.space_mut(from)?.pinned, NodeRef::Folder(id))
            .expect("folder located above");
        let folder = list.remove(i);
        let pinned = &mut self.space_mut(to_space)?.pinned;
        match target {
            DropTarget::Before(anchor) | DropTarget::After(anchor) => {
                let after = matches!(target, DropTarget::After(_)) as usize;
                let (list, i) = parent_of(pinned, anchor).expect("checked above");
                list.insert(i + after, folder);
            }
            DropTarget::IntoFolder(f) => find_folder_mut(pinned, f)
                .expect("checked above")
                .children
                .push(folder),
            _ => pinned.push(folder),
        }
        Ok(())
    }

    fn folder_space(&self, id: FolderId) -> Option<SpaceId> {
        self.spaces
            .iter()
            .find(|s| contains_folder(&s.pinned, id))
            .map(|s| s.id)
    }

    fn slot_of(&self, anchor: NodeRef) -> Option<Slot> {
        match anchor {
            NodeRef::Folder(f) => self.folder_space(f).map(Slot::Pinned),
            NodeRef::Tab(t) => match self.locate(t)? {
                TabSection::Favorite => self
                    .favorites
                    .iter()
                    .position(|x| x.id == t)
                    .map(Slot::Favorite),
                TabSection::Today(s) => {
                    let i = self.space(s).ok()?.today.iter().position(|x| x.id == t)?;
                    Some(Slot::Today(s, i))
                }
                TabSection::Pinned(s) => Some(Slot::Pinned(s)),
            },
        }
    }
}

fn pinned(mut tab: Tab) -> Tab {
    tab.home_url.get_or_insert_with(|| tab.url.clone());
    tab
}

fn unpinned(mut tab: Tab) -> Tab {
    tab.home_url = None;
    tab
}

fn matches_ref(node: &Node, r: NodeRef) -> bool {
    match (node, r) {
        (Node::Tab(t), NodeRef::Tab(id)) => t.id == id,
        (Node::Folder(f), NodeRef::Folder(id)) => f.id == id,
        _ => false,
    }
}

/// The list holding `r` in a pinned tree, and its index there.
fn parent_of(nodes: &mut Vec<Node>, r: NodeRef) -> Option<(&mut Vec<Node>, usize)> {
    if let Some(i) = nodes.iter().position(|n| matches_ref(n, r)) {
        return Some((nodes, i));
    }
    nodes.iter_mut().find_map(|n| match n {
        Node::Folder(f) => parent_of(&mut f.children, r),
        Node::Tab(_) => None,
    })
}

fn find_folder(nodes: &[Node], id: FolderId) -> Option<&Folder> {
    nodes.iter().find_map(|n| match n {
        Node::Folder(f) if f.id == id => Some(f),
        Node::Folder(f) => find_folder(&f.children, id),
        Node::Tab(_) => None,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::TabSection;

    fn today_ids(ws: &Workspace) -> Vec<TabId> {
        ws.active_space().today.iter().map(|t| t.id).collect()
    }

    fn pinned_refs(nodes: &[Node]) -> Vec<NodeRef> {
        nodes
            .iter()
            .map(|n| match n {
                Node::Tab(t) => NodeRef::Tab(t.id),
                Node::Folder(f) => NodeRef::Folder(f.id),
            })
            .collect()
    }

    /// Workspace with today tabs [c, b, a] (newest first).
    fn three_tabs() -> (Workspace, TabId, TabId, TabId) {
        let mut ws = Workspace::new();
        let a = ws.open_tab("https://a.example", 0);
        let b = ws.open_tab("https://b.example", 0);
        let c = ws.open_tab("https://c.example", 0);
        (ws, a, b, c)
    }

    #[test]
    fn reorder_within_today() {
        let (mut ws, a, b, c) = three_tabs();
        ws.move_tab(c, DropTarget::After(NodeRef::Tab(a))).unwrap();
        assert_eq!(today_ids(&ws), vec![b, a, c]);
        ws.move_tab(a, DropTarget::Before(NodeRef::Tab(b))).unwrap();
        assert_eq!(today_ids(&ws), vec![a, b, c]);
        // Onto itself: nothing changes.
        ws.move_tab(b, DropTarget::After(NodeRef::Tab(b))).unwrap();
        assert_eq!(today_ids(&ws), vec![a, b, c]);
    }

    #[test]
    fn dragging_between_sections_pins_and_unpins() {
        let (mut ws, a, b, c) = three_tabs();
        let space = ws.active_space;
        ws.move_tab(a, DropTarget::EndOf(Section::Pinned)).unwrap();
        assert_eq!(ws.locate(a), Some(TabSection::Pinned(space)));
        assert_eq!(
            ws.tab(a).unwrap().home_url.as_deref(),
            Some("https://a.example")
        );

        ws.move_tab(b, DropTarget::Before(NodeRef::Tab(a))).unwrap();
        assert_eq!(
            pinned_refs(&ws.active_space().pinned),
            vec![NodeRef::Tab(b), NodeRef::Tab(a)]
        );

        ws.move_tab(c, DropTarget::EndOf(Section::Favorites))
            .unwrap();
        assert_eq!(ws.locate(c), Some(TabSection::Favorite));

        ws.move_tab(a, DropTarget::After(NodeRef::Tab(c))).unwrap();
        assert_eq!(
            ws.favorites.iter().map(|t| t.id).collect::<Vec<_>>(),
            vec![c, a]
        );

        ws.move_tab(c, DropTarget::EndOf(Section::Today)).unwrap();
        assert_eq!(ws.locate(c), Some(TabSection::Today(space)));
        assert!(ws.tab(c).unwrap().home_url.is_none());
    }

    #[test]
    fn folders_accept_tabs_and_move_around() {
        let (mut ws, a, b, _c) = three_tabs();
        let space = ws.active_space;
        let docs = ws.create_folder(space, "Docs", None).unwrap();
        let work = ws.create_folder(space, "Work", None).unwrap();

        ws.move_tab(a, DropTarget::IntoFolder(docs)).unwrap();
        ws.move_tab(b, DropTarget::After(NodeRef::Tab(a))).unwrap();
        let Node::Folder(f) = &ws.active_space().pinned[0] else {
            panic!()
        };
        assert_eq!(
            pinned_refs(&f.children),
            vec![NodeRef::Tab(a), NodeRef::Tab(b)]
        );

        // Folder order, then nesting.
        ws.move_folder(work, DropTarget::Before(NodeRef::Folder(docs)))
            .unwrap();
        assert_eq!(
            pinned_refs(&ws.active_space().pinned),
            vec![NodeRef::Folder(work), NodeRef::Folder(docs)]
        );
        ws.move_folder(docs, DropTarget::IntoFolder(work)).unwrap();
        assert_eq!(
            pinned_refs(&ws.active_space().pinned),
            vec![NodeRef::Folder(work)]
        );
        // A tab inside a nested folder is still a pinned tab of the space.
        assert_eq!(ws.locate(a), Some(TabSection::Pinned(space)));
    }

    #[test]
    fn folders_cannot_go_inside_themselves_or_outside_pinned() {
        let (mut ws, a, b, _c) = three_tabs();
        let space = ws.active_space;
        let outer = ws.create_folder(space, "Outer", None).unwrap();
        let inner = ws.create_folder(space, "Inner", Some(outer)).unwrap();
        ws.move_tab(a, DropTarget::IntoFolder(inner)).unwrap();

        for target in [
            DropTarget::IntoFolder(outer),
            DropTarget::IntoFolder(inner),
            DropTarget::Before(NodeRef::Folder(inner)),
            DropTarget::After(NodeRef::Tab(a)),
            DropTarget::EndOf(Section::Today),
            DropTarget::EndOf(Section::Favorites),
            DropTarget::Before(NodeRef::Tab(b)), // b is a today tab
        ] {
            assert_eq!(
                ws.move_folder(outer, target),
                Err(Error::InvalidMove),
                "{target:?}"
            );
        }
        // Nothing was lost along the way.
        assert!(ws.tab(a).is_ok());
        assert_eq!(
            pinned_refs(&ws.active_space().pinned),
            vec![NodeRef::Folder(outer)]
        );
    }

    #[test]
    fn dropping_on_a_space_moves_the_item_there() {
        let (mut ws, a, b, _c) = three_tabs();
        let home = ws.active_space;
        let work = ws.add_space("Work", "💼", "#0090ff");
        ws.pin_tab(a).unwrap();
        let folder = ws.create_folder(home, "Refs", None).unwrap();

        ws.move_tab(a, DropTarget::Space(work)).unwrap();
        ws.move_tab(b, DropTarget::Space(work)).unwrap();
        ws.move_folder(folder, DropTarget::Space(work)).unwrap();
        assert_eq!(ws.locate(a), Some(TabSection::Pinned(work)));
        assert_eq!(ws.locate(b), Some(TabSection::Today(work)));
        assert!(ws.space(home).unwrap().pinned.is_empty());
        assert_eq!(ws.space(work).unwrap().pinned.len(), 2);
    }

    #[test]
    fn bad_targets_leave_the_tab_in_place() {
        let (mut ws, a, _b, _c) = three_tabs();
        let before = ws.clone();
        assert_eq!(
            ws.move_tab(a, DropTarget::Before(NodeRef::Tab(TabId(999)))),
            Err(Error::InvalidMove)
        );
        assert_eq!(
            ws.move_tab(a, DropTarget::IntoFolder(FolderId(999))),
            Err(Error::NoSuchFolder(FolderId(999)))
        );
        assert_eq!(
            ws.move_tab(TabId(999), DropTarget::EndOf(Section::Today)),
            Err(Error::NoSuchTab(TabId(999)))
        );
        assert_eq!(ws, before);
    }
}
