//! The accessibility description of the shell, step 0 of
//! `docs/a11y/provider-plan.md`.
//!
//! Pure values only: no COM, no window, no GPUI. The render builds one tree
//! from the same state and visibility rules it paints, and publishes it into a
//! snapshot with a version. The later provider steps read that snapshot; they
//! do not describe the interface a second time.

use std::sync::Arc;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Role {
    Window,
    Group,
    Button,
    Edit,
    List,
    ListItem,
    Slider,
    Text,
    Image,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Node {
    pub id: String,
    pub role: Role,
    pub name: String,
    pub value: Option<String>,
    /// The keyboard stop that focuses this node, when it is one.
    pub stop: Option<String>,
    /// True for a status line whose changes a reader should hear.
    pub live: bool,
    pub children: Vec<Node>,
}

impl Node {
    pub(crate) fn new(id: &str, role: Role, name: impl Into<String>) -> Self {
        Self {
            id: id.to_string(),
            role,
            name: name.into(),
            value: None,
            stop: None,
            live: false,
            children: Vec::new(),
        }
    }

    pub(crate) fn value(mut self, value: impl Into<String>) -> Self {
        self.value = Some(value.into());
        self
    }

    pub(crate) fn stop(mut self, key: impl Into<String>) -> Self {
        self.stop = Some(key.into());
        self
    }

    pub(crate) fn live(mut self) -> Self {
        self.live = true;
        self
    }

    pub(crate) fn child(mut self, child: Node) -> Self {
        self.children.push(child);
        self
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Tree {
    pub root: Node,
}

#[cfg(test)]
impl Tree {
    /// Every node in the tree, root first, depth first.
    pub(crate) fn nodes(&self) -> Vec<&Node> {
        fn walk<'a>(node: &'a Node, out: &mut Vec<&'a Node>) {
            out.push(node);
            for child in &node.children {
                walk(child, out);
            }
        }
        let mut out = Vec::new();
        walk(&self.root, &mut out);
        out
    }

    pub(crate) fn node(&self, id: &str) -> Option<&Node> {
        self.nodes().into_iter().find(|node| node.id == id)
    }

    pub(crate) fn focused(&self, key: &str) -> Vec<&Node> {
        self.nodes()
            .into_iter()
            .filter(|node| node.stop.as_deref() == Some(key))
            .collect()
    }
}

/// The shell pieces the render already knows. A piece that is not on screen is
/// left out, so the tree offers the same controls the Tab order visits.
#[derive(Debug, Clone, Default)]
pub(crate) struct Description {
    pub title: String,
    pub channel_field: Option<Node>,
    pub top_bar: Vec<Node>,
    pub player: Vec<Node>,
    pub quality: Vec<Node>,
    pub followed: Option<Node>,
    pub chat: Option<Node>,
    pub composer: Vec<Node>,
    pub status: Option<Node>,
    pub video: Option<Node>,
}

pub(crate) fn tree(description: &Description) -> Tree {
    let title = if description.title.is_empty() {
        "Spectate".to_string()
    } else {
        description.title.clone()
    };
    let mut root = Node::new("window", Role::Window, title);
    if let Some(field) = &description.channel_field {
        root = root.child(field.clone());
    }
    if !description.top_bar.is_empty() {
        let mut group = Node::new("top-bar", Role::Group, "Top bar");
        for item in &description.top_bar {
            group = group.child(item.clone());
        }
        root = root.child(group);
    }
    if !description.player.is_empty() {
        let mut group = Node::new("player", Role::Group, "Player");
        for item in &description.player {
            group = group.child(item.clone());
        }
        root = root.child(group);
    }
    if !description.quality.is_empty() {
        let mut group = Node::new("quality", Role::Group, "Quality");
        for item in &description.quality {
            group = group.child(item.clone());
        }
        root = root.child(group);
    }
    if let Some(followed) = &description.followed {
        root = root.child(followed.clone());
    }
    if let Some(chat) = &description.chat {
        root = root.child(chat.clone());
    }
    if !description.composer.is_empty() {
        let mut group = Node::new("composer", Role::Group, "Message");
        for item in &description.composer {
            group = group.child(item.clone());
        }
        root = root.child(group);
    }
    if let Some(status) = &description.status {
        root = root.child(status.clone());
    }
    if let Some(video) = &description.video {
        root = root.child(video.clone());
    }
    Tree { root }
}

/// The one published snapshot. A frame that describes the same tree keeps the
/// version, so a provider raises no event for an unchanged frame.
#[derive(Debug, Default)]
pub(crate) struct Snapshot {
    version: u64,
    tree: Option<Arc<Tree>>,
}

impl Snapshot {
    /// Publish a tree. Returns true when the version advanced.
    pub(crate) fn publish(&mut self, tree: Tree) -> bool {
        if self.tree.as_deref() == Some(&tree) {
            return false;
        }
        self.version = self.version.wrapping_add(1);
        self.tree = Some(Arc::new(tree));
        true
    }

    #[cfg(test)]
    pub(crate) fn version(&self) -> u64 {
        self.version
    }

    #[cfg(test)]
    pub(crate) fn tree(&self) -> Option<&Tree> {
        self.tree.as_deref()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn description() -> Description {
        Description {
            title: "chan - Spectate".to_string(),
            channel_field: Some(
                Node::new("channel-field", Role::Edit, "Channel name or URL")
                    .value("chan")
                    .stop("field"),
            ),
            top_bar: vec![
                Node::new("shell-watch", Role::Button, "Watch").stop("shell-watch"),
                Node::new("shell-history", Role::Button, "History").stop("shell-history"),
            ],
            player: vec![
                Node::new("player-pause", Role::Button, "Pause").stop("player-pause"),
                Node::new("volume", Role::Slider, "Volume")
                    .value("80")
                    .stop("shell-volume"),
            ],
            quality: vec![
                Node::new("quality-toggle", Role::Button, "Quality").stop("quality-toggle"),
                Node::new("quality-chip-0", Role::Button, "Best available").stop("chip-0"),
            ],
            followed: Some(
                Node::new("followed", Role::List, "Followed channels")
                    .stop("followed")
                    .child(
                        Node::new("followed-1", Role::ListItem, "one, live, Game")
                            .value("selected"),
                    ),
            ),
            chat: Some(Node::new("chat", Role::List, "Chat")),
            composer: vec![
                Node::new("composer-field", Role::Edit, "Message")
                    .value("hello")
                    .stop("chat"),
                Node::new("emotes", Role::Button, "Emotes").stop("shell-emote-picker"),
                Node::new("send", Role::Button, "Send").stop("shell-send-chat"),
            ],
            status: Some(
                Node::new("status", Role::Text, "Status")
                    .value("Live")
                    .live(),
            ),
            video: Some(Node::new("video", Role::Image, "Video")),
        }
    }

    #[test]
    fn the_tree_keeps_the_ids_roles_names_and_values() {
        let tree = tree(&description());

        assert_eq!(tree.root.id, "window");
        assert_eq!(tree.root.role, Role::Window);
        assert_eq!(tree.root.name, "chan - Spectate");

        let field = tree.node("channel-field").expect("the channel field");
        assert_eq!(field.role, Role::Edit);
        assert_eq!(field.name, "Channel name or URL");
        assert_eq!(field.value.as_deref(), Some("chan"));
        assert_eq!(field.stop.as_deref(), Some("field"));

        let volume = tree.node("volume").expect("the volume slider");
        assert_eq!(volume.role, Role::Slider);
        assert_eq!(volume.value.as_deref(), Some("80"));

        let status = tree.node("status").expect("the status line");
        assert_eq!(status.role, Role::Text);
        assert!(status.live);

        let item = tree.node("followed-1").expect("a followed item");
        assert_eq!(item.role, Role::ListItem);
        assert_eq!(item.name, "one, live, Game");
        assert_eq!(item.value.as_deref(), Some("selected"));

        // The groups carry the pieces the render painted, in one place each.
        let ids: Vec<&str> = tree.nodes().iter().map(|node| node.id.as_str()).collect();
        assert_eq!(ids.iter().filter(|id| **id == "player-pause").count(), 1);
        assert_eq!(tree.focused("chip-0").len(), 1);
    }

    #[test]
    fn an_empty_description_is_still_a_window() {
        let tree = tree(&Description::default());
        assert_eq!(tree.root.name, "Spectate");
        assert_eq!(tree.nodes().len(), 1);
    }

    #[test]
    fn the_snapshot_version_rises_only_when_the_tree_changes() {
        let mut snapshot = Snapshot::default();
        assert_eq!(snapshot.version(), 0);
        assert!(snapshot.publish(tree(&description())));
        assert_eq!(snapshot.version(), 1);
        assert!(!snapshot.publish(tree(&description())));
        assert_eq!(snapshot.version(), 1);

        let mut changed = description();
        changed.status = Some(Node::new("status", Role::Text, "Status").value("Reconnecting"));
        assert!(snapshot.publish(tree(&changed)));
        assert_eq!(snapshot.version(), 2);
        assert_eq!(
            snapshot
                .tree()
                .and_then(|tree| tree.node("status"))
                .and_then(|node| node.value.as_deref()),
            Some("Reconnecting")
        );
    }
}
