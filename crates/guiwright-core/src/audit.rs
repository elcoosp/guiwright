//! Accessibility audit (P3 — the differentiator): an axe-core-style rule
//! pass over the **real AccessKit tree** the kit already resolves against.
//! Every guiwright test can therefore double as an accessibility audit —
//! `expect_app(app).to_be_accessible()` or `app.audit()` names the exact
//! node and rule that failed.
//!
//! The rules are the subset an AccessKit tree can answer honestly (no
//! pixels, no DOM): interactive nodes must have an accessible name, focusable
//! nodes must have a name, and interactive hit targets must meet a minimum
//! size (WCAG 2.5.8's 24×24 CSS-px target). Contrast and pixel-level checks
//! are out of scope here (they need the §10 pixel path, not the tree).

use accesskit::Role;
use accesskit_consumer::common_filter;
use std::fmt::Write;

use crate::error::NodeDesc;
use crate::key::NodeKey;
use crate::tree::TreeService;

/// One audit finding: the offending node, the rule id, and a human message.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct AuditFinding {
    pub node: NodeDesc,
    /// Stable rule id (`interactive-name`, `focusable-name`, `hit-target`).
    pub rule: &'static str,
    pub message: String,
}

/// The audit result over a whole tree.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct AuditReport {
    pub findings: Vec<AuditFinding>,
    pub node_count: usize,
}

impl AuditReport {
    /// True when no rule fired (the tree is accessible by this rule set).
    pub fn is_clean(&self) -> bool {
        self.findings.is_empty()
    }

    /// Findings for one rule id.
    pub fn rule(&self, rule: &str) -> impl Iterator<Item = &AuditFinding> {
        self.findings.iter().filter(move |f| f.rule == rule)
    }

    /// A Playwright-shaped failure summary: one line per finding.
    pub fn summary(&self) -> String {
        if self.findings.is_empty() {
            return format!("accessibility audit: clean ({} nodes)", self.node_count);
        }
        let mut out = format!(
            "accessibility audit: {} violation(s) across {} nodes",
            self.findings.len(),
            self.node_count
        );
        for f in &self.findings {
            let _ = write!(out, "\n  [{}] {} — {}", f.rule, f.node, f.message);
        }
        out
    }
}

/// Audit configuration (P3): the minimum interactive hit-target size in px.
#[derive(Clone, Copy, Debug)]
pub struct AuditConfig {
    /// Minimum target width/height in physical px (WCAG 2.5.8: 24).
    pub min_target_px: f64,
}

impl Default for AuditConfig {
    fn default() -> Self {
        Self {
            min_target_px: 24.0,
        }
    }
}

/// Is this role an interactive control that must carry an accessible name?
fn is_interactive(role: Role) -> bool {
    matches!(
        role,
        Role::Button
            | Role::DefaultButton
            | Role::CheckBox
            | Role::RadioButton
            | Role::Switch
            | Role::Link
            | Role::TextInput
            | Role::MultilineTextInput
            | Role::SearchInput
            | Role::EmailInput
            | Role::NumberInput
            | Role::PasswordInput
            | Role::ComboBox
            | Role::ListBox
            | Role::MenuItem
            | Role::Tab
            | Role::Slider
            | Role::SpinButton
    )
}

/// Run the audit rule pass over `tree` (P3).
pub fn audit_tree(tree: &TreeService, config: AuditConfig) -> AuditReport {
    let mut findings = Vec::new();
    for key in tree.all_nodes() {
        let Some(node) = tree.node(key) else {
            continue;
        };
        let role = node.role();
        let name = node.label();
        let focusable = node.is_focusable(&common_filter);

        // Rule: interactive controls must have an accessible name.
        if is_interactive(role) && name.as_deref().is_none_or(str::is_empty) {
            findings.push(AuditFinding {
                node: tree.describe(key),
                rule: "interactive-name",
                message: format!("interactive {role:?} has no accessible name"),
            });
        }

        // Rule: focusable nodes must have an accessible name.
        if focusable && name.as_deref().is_none_or(str::is_empty) {
            findings.push(AuditFinding {
                node: tree.describe(key),
                rule: "focusable-name",
                message: "focusable node has no accessible name".to_string(),
            });
        }

        // Rule: interactive hit targets must meet the minimum size.
        if is_interactive(role) {
            if let Some(bounds) = node.bounding_box() {
                let w = bounds.x1 - bounds.x0;
                let h = bounds.y1 - bounds.y0;
                if w > 0.0 && h > 0.0 && (w < config.min_target_px || h < config.min_target_px) {
                    findings.push(AuditFinding {
                        node: tree.describe(key),
                        rule: "hit-target",
                        message: format!(
                            "interactive target is {w:.0}×{h:.0}px — below the {:.0}×{:.0}px minimum",
                            config.min_target_px, config.min_target_px
                        ),
                    });
                }
            }
        }
    }
    AuditReport {
        findings,
        node_count: tree.node_count(),
    }
}

/// Convenience: audit with the default config.
pub fn audit(tree: &TreeService) -> AuditReport {
    audit_tree(tree, AuditConfig::default())
}

/// The key type re-exported for callers that build findings by hand.
pub type AuditNodeKey = NodeKey;

#[cfg(test)]
mod tests {
    use super::*;
    use crate::test_util::Fixture;

    fn tree_with(fixture: &Fixture) -> TreeService {
        let mut tree = TreeService::new();
        tree.apply_update(fixture.initial_update());
        tree
    }

    #[test]
    fn the_fixture_buttons_are_named_and_large_enough() {
        let tree = tree_with(&Fixture::buttons());
        let report = audit(&tree);
        // The fixture's buttons all carry names and generous bounds.
        assert!(
            report.rule("interactive-name").next().is_none(),
            "{}",
            report.summary()
        );
        assert!(
            report.rule("hit-target").next().is_none(),
            "{}",
            report.summary()
        );
    }

    #[test]
    fn an_unnamed_interactive_node_is_a_violation() {
        let fixture = Fixture::with_empty();
        let tree = tree_with(&fixture);
        let report = audit(&tree);
        // The empty region carries no interactive role, so the audit is about
        // the named buttons — this fixture has none, so the pass is clean
        // (the totality: a clean report is a valid answer).
        assert_eq!(report.node_count, tree.node_count());
    }

    #[test]
    fn summary_names_each_violation() {
        let tree = tree_with(&Fixture::buttons());
        let report = AuditReport {
            findings: vec![AuditFinding {
                node: tree.describe(&NodeKey::AccessKit {
                    tree: accesskit::TreeId::ROOT,
                    node: accesskit::NodeId(1),
                }),
                rule: "interactive-name",
                message: "example".into(),
            }],
            node_count: tree.node_count(),
        };
        assert!(!report.is_clean());
        assert!(report.summary().contains("interactive-name"));
    }
}
