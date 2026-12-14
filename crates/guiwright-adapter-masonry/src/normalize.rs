//! Tree-update normalization for masonry 0.5 (retired shim).
//!
//! History: masonry 0.4 pinned accesskit 0.21 while the core dialect
//! was 0.25, so this module translated every node property-by-property
//! into the core dialect. Masonry 0.5 moved to accesskit 0.25.2 — the
//! exact pin the workspace core uses — so both dialects are now the
//! same crate version and the translation is the identity. The shim
//! is deleted, as its original scope note promised ("deleted when
//! masonry bumps its accesskit dependency"). What remains is the
//! name-from-content fixup masonry still needs.

use accesskit as ak25;
use masonry_core::accesskit as ak21;

/// Accessible-name-from-content fixup for masonry.
///
/// Masonry's accessibility pass emits interactive widgets (buttons,
/// text areas…) with an **empty** label and their text in a descendant
/// `Label`/`TextRun` node — the recon's "kittest integration is an
/// upstream TODO" gap (§4.2). Playwright computes a control's
/// accessible name from its content, so this pass propagates the
/// first non-empty descendant text into the node's label. Deleted
/// when masonry emits names natively.
pub fn fixup_accessible_names(nodes: &mut [(ak21::NodeId, ak21::Node)]) {
    // Recurse from `id` down the a11y tree (mirrors the widget tree) for the
    // first non-empty descendant text (§4.2 name-from-content).
    fn descendant_text(
        id: ak21::NodeId,
        children_of: &std::collections::HashMap<ak21::NodeId, Vec<ak21::NodeId>>,
        text_of: &std::collections::HashMap<ak21::NodeId, String>,
    ) -> Option<String> {
        for child in children_of.get(&id)? {
            if let Some(text) = text_of.get(child) {
                if !text.trim().is_empty() {
                    return Some(text.clone());
                }
            }
            if let Some(found) = descendant_text(*child, children_of, text_of) {
                return Some(found);
            }
        }
        None
    }

    // children map for descendant walks (a11y tree mirrors the widget tree).
    let children_of: std::collections::HashMap<ak21::NodeId, Vec<ak21::NodeId>> = nodes
        .iter()
        .map(|(id, node)| (*id, node.children().to_vec()))
        .collect();
    let text_of: std::collections::HashMap<ak21::NodeId, String> = nodes
        .iter()
        .map(|(id, node)| (*id, node.value().map(String::from).unwrap_or_default()))
        .collect();

    let ids: Vec<ak21::NodeId> = nodes.iter().map(|(id, _)| *id).collect();
    let mut labels: std::collections::HashMap<ak21::NodeId, Option<String>> = nodes
        .iter()
        .map(|(id, node)| (*id, node.label().map(String::from)))
        .collect();

    for id in ids {
        let is_empty = labels
            .get(&id)
            .and_then(|l| l.as_deref())
            .is_none_or(|l| l.trim().is_empty());
        if !is_empty {
            continue;
        }
        if let Some(text) = descendant_text(id, &children_of, &text_of) {
            labels.insert(id, Some(text));
        }
    }
    for (id, node) in nodes.iter_mut() {
        if let Some(label) = labels.get(id) {
            match label {
                Some(text) if !text.trim().is_empty() => node.set_label(text.clone()),
                Some(_) | None => node.clear_label(),
            }
        }
    }
}

/// Pass a masonry tree update through as the core dialect.
///
/// Identity since masonry 0.5: `masonry_core::accesskit` is accesskit
/// 0.25.2, the same pin the core consumer speaks, so no per-node
/// translation remains. Kept as the named seam (and its tests) in
/// case a future masonry pins a different accesskit major again.
pub fn normalize_update(update: ak21::TreeUpdate) -> ak25::TreeUpdate {
    update
}

#[cfg(test)]
mod tests {
    use super::*;
    use masonry_core::accesskit as ak21;

    #[test]
    fn empty_label_inherits_first_descendant_text() {
        let mut button = ak21::Node::new(ak21::Role::Button);
        button.set_children([ak21::NodeId(7)]);
        let mut text = ak21::Node::new(ak21::Role::Label);
        text.set_value("Save");
        let mut nodes = vec![(ak21::NodeId(3), button), (ak21::NodeId(7), text)];

        fixup_accessible_names(&mut nodes);

        assert_eq!(nodes[0].1.label(), Some("Save"));
    }

    #[test]
    fn named_nodes_keep_their_label() {
        let mut button = ak21::Node::new(ak21::Role::Button);
        button.set_label("OK");
        button.set_children([ak21::NodeId(7)]);
        let mut text = ak21::Node::new(ak21::Role::Label);
        text.set_value("Save");
        let mut nodes = vec![(ak21::NodeId(3), button), (ak21::NodeId(7), text)];

        fixup_accessible_names(&mut nodes);

        assert_eq!(nodes[0].1.label(), Some("OK"));
    }

    #[test]
    fn update_structure_passes_through() {
        let mut root = ak21::Node::new(ak21::Role::Window);
        root.set_children([ak21::NodeId(1)]);
        let mut child = ak21::Node::new(ak21::Role::Button);
        child.set_label("OK");
        child.add_action(ak21::Action::Click);
        let update = ak21::TreeUpdate {
            nodes: vec![(ak21::NodeId(0), root), (ak21::NodeId(1), child)],
            tree: Some(ak21::TreeInfo::new(ak21::NodeId(0))),
            tree_id: ak21::TreeId::ROOT,
            focus: ak21::NodeId(1),
        };
        let out = normalize_update(update);
        assert_eq!(out.focus, ak25::NodeId(1));
        assert_eq!(out.tree_id, ak25::TreeId::ROOT);
        assert_eq!(out.nodes.len(), 2);
        assert_eq!(out.nodes[1].1.label(), Some("OK"));
        assert!(out.nodes[1].1.supports_action(ak25::Action::Click));
        let tree = out.tree.expect("tree info");
        assert_eq!(tree.root, ak25::NodeId(0));
    }
}
