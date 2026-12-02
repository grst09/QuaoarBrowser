//! The command bar: one fuzzy search box over open tabs, archived tabs,
//! spaces and browser actions, with "open as URL / search" fallbacks.

use crate::model::{SpaceId, TabId};
use crate::workspace::Workspace;

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum CommandKind {
    SwitchToTab(TabId),
    RestoreArchived(usize),
    SwitchToSpace(SpaceId),
    Action(&'static str),
    OpenUrl(String),
    Search(String),
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CommandBarItem {
    pub title: String,
    pub subtitle: String,
    pub kind: CommandKind,
    pub score: i64,
}

/// Built-in actions: (id, label). The shell maps ids to behaviour.
const ACTIONS: &[(&str, &str)] = &[
    ("new-tab", "New Tab"),
    ("new-space", "New Space"),
    ("toggle-sidebar", "Toggle Sidebar"),
    ("split-view", "Add Split View"),
    ("split-direction", "Flip Split Direction"),
    ("unsplit", "Close Split View"),
    ("copy-url", "Copy URL"),
    ("pin-tab", "Pin Tab"),
    ("archive-now", "Archive Idle Tabs"),
    ("show-archive", "Show Archive"),
    ("devtools", "Open Developer Tools"),
    ("settings", "Settings"),
];

/// Subsequence fuzzy match. Returns `None` if `query` is not a subsequence of
/// `text` (case-insensitive); higher scores are better. Rewards consecutive
/// runs, word starts and early matches.
pub fn fuzzy_score(query: &str, text: &str) -> Option<i64> {
    let query: Vec<char> = query
        .to_lowercase()
        .chars()
        .filter(|c| !c.is_whitespace())
        .collect();
    if query.is_empty() {
        return Some(0);
    }
    let text: Vec<char> = text.to_lowercase().chars().collect();
    let mut score = 0i64;
    let mut qi = 0;
    let mut prev_match: Option<usize> = None;
    for (ti, &c) in text.iter().enumerate() {
        if qi == query.len() {
            break;
        }
        if c != query[qi] {
            continue;
        }
        score += 1;
        if prev_match == Some(ti.wrapping_sub(1)) {
            score += 5;
        }
        if ti == 0 || !text[ti - 1].is_alphanumeric() {
            score += 8;
        }
        if qi == 0 {
            score -= ti.min(20) as i64 / 2;
        }
        prev_match = Some(ti);
        qi += 1;
    }
    (qi == query.len()).then_some(score)
}

fn looks_like_url(q: &str) -> bool {
    let q = q.trim();
    !q.contains(' ')
        && (q.contains("://")
            || q.starts_with("localhost")
            || (q.contains('.') && !q.starts_with('.') && !q.ends_with('.')))
}

/// Local development hosts usually don't speak TLS, so typed addresses for
/// them get `http://` instead of `https://`.
fn is_local_host(q: &str) -> bool {
    let host = q.split(['/', '?', '#']).next().unwrap_or("");
    let host = host.rsplit_once(':').map_or(host, |(h, port)| {
        if port.chars().all(|c| c.is_ascii_digit()) {
            h
        } else {
            host
        }
    });
    host == "localhost"
        || host.ends_with(".localhost")
        || host.parse::<std::net::Ipv4Addr>().is_ok()
}

impl Workspace {
    /// Ranked command-bar results for `query`, best first, at most `limit`.
    pub fn command_bar(&self, query: &str, limit: usize) -> Vec<CommandBarItem> {
        let q = query.trim();
        // Nothing typed yet: no suggestions (tabs and spaces are already in
        // the sidebar).
        if q.is_empty() {
            return Vec::new();
        }
        let mut items = Vec::new();

        // `subtitle_matches`: whether typing the subtitle finds the item. True
        // for tab URLs; false for labels like "Space" or "Action", which would
        // otherwise match every space or action at once.
        let mut push = |title: String,
                        subtitle: String,
                        kind: CommandKind,
                        bonus: i64,
                        subtitle_matches: bool| {
            let best = fuzzy_score(q, &title)
                .into_iter()
                .chain(
                    fuzzy_score(q, &subtitle)
                        .filter(|_| subtitle_matches)
                        .map(|s| s - 3),
                )
                .max();
            if let Some(score) = best {
                items.push(CommandBarItem {
                    title,
                    subtitle,
                    kind,
                    score: score + bonus,
                });
            }
        };

        for tab in self.all_tabs() {
            push(
                tab.display_title().into(),
                tab.url.clone(),
                CommandKind::SwitchToTab(tab.id),
                4,
                true,
            );
        }
        for space in &self.spaces {
            push(
                format!("{} {}", space.icon, space.name),
                "Space".into(),
                CommandKind::SwitchToSpace(space.id),
                2,
                false,
            );
        }
        for &(id, label) in ACTIONS {
            push(
                label.into(),
                "Action".into(),
                CommandKind::Action(id),
                1,
                false,
            );
        }
        if !q.is_empty() {
            for (i, a) in self.archive.iter().enumerate() {
                let title = if a.title.is_empty() {
                    a.url.clone()
                } else {
                    a.title.clone()
                };
                push(
                    title,
                    format!("Archived · {}", a.url),
                    CommandKind::RestoreArchived(i),
                    0,
                    true,
                );
            }
        }

        // Stable sort keeps workspace order among equal scores.
        items.sort_by_key(|i| std::cmp::Reverse(i.score));
        items.truncate(limit);

        if !q.is_empty() {
            let fallback = if looks_like_url(q) {
                let url = if q.contains("://") {
                    q.to_string()
                } else if is_local_host(q) {
                    format!("http://{q}")
                } else {
                    format!("https://{q}")
                };
                CommandBarItem {
                    title: url.clone(),
                    subtitle: "Open URL".into(),
                    kind: CommandKind::OpenUrl(url),
                    score: i64::MIN,
                }
            } else {
                CommandBarItem {
                    title: q.to_string(),
                    subtitle: "Search the web".into(),
                    kind: CommandKind::Search(q.to_string()),
                    score: i64::MIN,
                }
            };
            // URLs typed in full should win over fuzzy tab matches.
            if looks_like_url(q) {
                items.insert(0, fallback);
            } else {
                items.push(fallback);
            }
        }
        items
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn fuzzy_basics() {
        assert!(fuzzy_score("gh", "GitHub").is_some());
        assert!(fuzzy_score("xyz", "GitHub").is_none());
        assert_eq!(fuzzy_score("", "anything"), Some(0));
        // Consecutive, word-start matches beat scattered ones.
        assert!(
            fuzzy_score("doc", "Docs.rs").unwrap() > fuzzy_score("doc", "random dsco c").unwrap()
        );
    }

    #[test]
    fn finds_tabs_by_title_and_url() {
        let mut ws = Workspace::new();
        let a = ws.open_tab("https://docs.rs/cef", 0);
        ws.update_tab(a, "https://docs.rs/cef", "cef - Rust")
            .unwrap();
        ws.open_tab("https://news.example", 0);

        let results = ws.command_bar("cef", 5);
        assert_eq!(results[0].kind, CommandKind::SwitchToTab(a));
        let by_url = ws.command_bar("docs.rs", 5);
        assert_eq!(
            by_url[0].kind,
            CommandKind::OpenUrl("https://docs.rs".into())
        );
        assert!(by_url.iter().any(|r| r.kind == CommandKind::SwitchToTab(a)));
    }

    #[test]
    fn fallbacks() {
        let ws = Workspace::new();
        let r = ws.command_bar("rust borrow checker", 5);
        assert_eq!(
            r.last().unwrap().kind,
            CommandKind::Search("rust borrow checker".into())
        );
        let r = ws.command_bar("localhost:3000", 5);
        assert_eq!(
            r[0].kind,
            CommandKind::OpenUrl("http://localhost:3000".into())
        );
        let r = ws.command_bar("127.0.0.1:8765/b.html", 5);
        assert_eq!(
            r[0].kind,
            CommandKind::OpenUrl("http://127.0.0.1:8765/b.html".into())
        );
        let r = ws.command_bar("example.com:8443/x", 5);
        assert_eq!(
            r[0].kind,
            CommandKind::OpenUrl("https://example.com:8443/x".into())
        );
        assert!(
            ws.command_bar("", 50)
                .iter()
                .all(|i| !matches!(i.kind, CommandKind::Search(_) | CommandKind::OpenUrl(_)))
        );
    }

    #[test]
    fn empty_query_suggests_nothing_and_labels_do_not_match() {
        let mut ws = Workspace::new();
        ws.add_space("Work", "💼", "#0090ff");
        ws.open_tab("https://a.example", 0);
        assert!(ws.command_bar("", 50).is_empty());
        assert!(ws.command_bar("   ", 50).is_empty());
        // "space" matches no space by its "Space" label, only by name.
        let r = ws.command_bar("space", 50);
        assert!(
            r.iter()
                .all(|i| !matches!(i.kind, CommandKind::SwitchToSpace(_))),
            "{r:?}"
        );
        let r = ws.command_bar("work", 50);
        assert!(matches!(r[0].kind, CommandKind::SwitchToSpace(_)));
        // "action" doesn't list every action either.
        assert!(
            ws.command_bar("action", 50)
                .iter()
                .all(|i| !matches!(i.kind, CommandKind::Action(_)))
        );
    }

    #[test]
    fn archived_tabs_and_actions_are_searchable() {
        let mut ws = Workspace::new();
        let a = ws.open_tab("https://old.example", 0);
        ws.update_tab(a, "https://old.example", "Old Article")
            .unwrap();
        ws.close_tab(a, 1).unwrap();
        assert!(
            ws.command_bar("old art", 5)
                .iter()
                .any(|r| r.kind == CommandKind::RestoreArchived(0))
        );
        assert_eq!(
            ws.command_bar("split", 5)[0].kind,
            CommandKind::Action("split-view")
        );
    }
}
