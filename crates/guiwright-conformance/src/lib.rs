//! The adapter conformance kit (proposal R3, docs/prod-ready.md P4):
//! a battery of dump-driven checks any [`FrameworkAdapter`] can run
//! against itself to earn its tier, without the adapter author writing
//! a test harness first.
//!
//! [`check_adapter`] takes a factory (a fresh adapter per check —
//! checks must not observe each other's mutations), drives each one
//! through a real [`Session`], and records per-check verdicts:
//! `Passed`, `Failed`, or `Skipped` (the adapter honestly reports the
//! capability as unsupported — a tier fact, not a failure). Probes are
//! derived from the adapter's own tree dump (first named node, first
//! button, a text matching 2+ nodes), so the same battery runs against
//! a mock, a first-party adapter, or a third-party one — no fixture
//! assumptions.
//!
//! ```no_run
//! use guiwright_conformance::check_adapter;
//! # use guiwright_core::test_util::Fixture;
//! # use guiwright_driver::mock::MockAdapter;
//! let report = check_adapter(|| MockAdapter::with_fixture(&Fixture::buttons()));
//! assert!(report.is_clean(), "{report:?}");
//! ```

#![forbid(unsafe_code)]

use std::time::Duration;

use guiwright_core::{CoreError, Selector, TextMatch};
use guiwright_driver::adapter::{FrameworkAdapter, SemAction};
use guiwright_driver::session::{ActionOpts, Session};

/// One check's verdict. `Skipped` is the honest-unsupported outcome
/// (the adapter said so itself) — a tier fact, never a failure.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CheckStatus {
    Passed,
    Failed,
    Skipped,
}

/// One check's row: its stable name, verdict, and the evidence line
/// (counts, error text) a human needs to act on it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CheckResult {
    pub name: &'static str,
    pub status: CheckStatus,
    pub detail: String,
}

impl CheckResult {
    fn passed(name: &'static str, detail: impl Into<String>) -> Self {
        Self {
            name,
            status: CheckStatus::Passed,
            detail: detail.into(),
        }
    }

    fn failed(name: &'static str, detail: impl Into<String>) -> Self {
        Self {
            name,
            status: CheckStatus::Failed,
            detail: detail.into(),
        }
    }

    fn skipped(name: &'static str, detail: impl Into<String>) -> Self {
        Self {
            name,
            status: CheckStatus::Skipped,
            detail: detail.into(),
        }
    }
}

/// The battery's outcome: one row per check, in battery order.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ConformanceReport {
    pub checks: Vec<CheckResult>,
}

impl ConformanceReport {
    /// True when nothing failed (skips allowed — unsupported
    /// capabilities are tier facts, reported per check).
    pub fn is_clean(&self) -> bool {
        self.checks.iter().all(|c| c.status != CheckStatus::Failed)
    }

    /// The failing rows, for the one-line CI summary.
    pub fn failures(&self) -> impl Iterator<Item = &CheckResult> {
        self.checks
            .iter()
            .filter(|c| c.status == CheckStatus::Failed)
    }

    /// One-line-per-check rendering (the tier badge's evidence).
    pub fn render(&self) -> String {
        use std::fmt::Write as _;
        let mut out = String::new();
        for c in &self.checks {
            let tag = match c.status {
                CheckStatus::Passed => "PASS",
                CheckStatus::Failed => "FAIL",
                CheckStatus::Skipped => "SKIP",
            };
            let _ = writeln!(out, "{tag} {} — {}", c.name, c.detail);
        }
        out
    }

    /// Test-helper assertion: panic with the full rendered report when
    /// any check failed. The one-liner a third-party adapter's CI runs.
    pub fn assert_clean(&self) {
        assert!(self.is_clean(), "conformance failures:\n{}", self.render());
    }
}

/// The first named dump row — the probe most checks feed on.
fn first_named<A: FrameworkAdapter>(session: &mut Session<A>) -> Option<(String, String)> {
    // (role Debug name, accessible name)
    session
        .tree_dump()
        .nodes
        .into_iter()
        .find_map(|n| Some((n.role, n.name?)))
        .filter(|(_, name)| !name.trim().is_empty())
}

/// The first dump row a Playwright-shaped suite would click: a
/// `Button` (or checkbox-family) role carrying a name.
fn first_clickable<A: FrameworkAdapter>(session: &mut Session<A>) -> Option<String> {
    session.tree_dump().nodes.into_iter().find_map(|n| {
        if matches!(
            n.role.as_str(),
            "Button" | "CheckBox" | "RadioButton" | "Switch"
        ) {
            n.name.filter(|name| !name.trim().is_empty())
        } else {
            None
        }
    })
}

fn unsupported(err: &CoreError) -> bool {
    matches!(err, CoreError::Unsupported(_) | CoreError::ClockPaused(_))
}

/// `metadata` — the adapter names itself (no session needed).
fn check_metadata<A: FrameworkAdapter>(make: &impl Fn() -> A) -> CheckResult {
    let adapter = make();
    let meta = adapter.meta();
    if !meta.name.trim().is_empty() && !meta.framework.trim().is_empty() {
        CheckResult::passed(
            "metadata",
            format!("adapter `{}` on framework `{}`", meta.name, meta.framework),
        )
    } else {
        CheckResult::failed(
            "metadata",
            format!(
                "empty identity: name={:?} framework={:?}",
                meta.name, meta.framework
            ),
        )
    }
}

/// `tree_present` — a pump yields a non-empty dump.
fn check_tree_present<A: FrameworkAdapter>(make: &impl Fn() -> A) -> CheckResult {
    let mut session = Session::new(make());
    let dump = session.tree_dump();
    if dump.node_count > 0 {
        CheckResult::passed(
            "tree_present",
            format!("{} node(s) after pump", dump.node_count),
        )
    } else {
        CheckResult::failed("tree_present", "pump produced an empty tree dump")
    }
}

/// `resolve_named` + `describe_resolved` — a dump-derived probe
/// resolves in-tree, and the resolved node describes with a role.
fn check_resolve_and_describe<A: FrameworkAdapter>(
    make: &impl Fn() -> A,
) -> (CheckResult, CheckResult) {
    let probe_name = {
        let mut session = Session::new(make());
        first_named(&mut session).map(|(_, name)| name)
    };
    let Some(name) = probe_name else {
        return (
            CheckResult::skipped("resolve_named", "no named node in the tree to probe with"),
            CheckResult::skipped(
                "describe_resolved",
                "no named node in the tree to probe with",
            ),
        );
    };
    let mut session = Session::new(make());
    let resolved = match session.resolve(&Selector::text(TextMatch::exact(name.as_str()))) {
        Ok(resolved) => resolved,
        Err(err) => {
            return (
                CheckResult::failed(
                    "resolve_named",
                    format!("text {name:?} from the adapter's own dump did not resolve: {err}"),
                ),
                CheckResult::skipped("describe_resolved", "no resolvable node to describe"),
            );
        }
    };
    let resolved_row = CheckResult::passed(
        "resolve_named",
        format!("text {name:?} resolved to {:?}", resolved.key),
    );
    let describe_row = match session.describe(&resolved.key, resolved.generation) {
        Ok(desc) if !desc.role.is_empty() => CheckResult::passed(
            "describe_resolved",
            format!("role={} name={:?}", desc.role, desc.name),
        ),
        Ok(_) => CheckResult::failed("describe_resolved", "described node carried an empty role"),
        Err(err) => CheckResult::failed("describe_resolved", format!("describe failed: {err}")),
    };
    (resolved_row, describe_row)
}

/// `strict_mode` — a probe matching 2+ nodes is refused as ambiguous
/// (the error every new user meets first must be copy-paste correct).
fn check_strict_mode<A: FrameworkAdapter>(make: &impl Fn() -> A) -> CheckResult {
    let mut session = Session::new(make());
    let names: Vec<String> = session
        .tree_dump()
        .nodes
        .into_iter()
        .filter_map(|n| n.name)
        .filter(|name| !name.trim().is_empty())
        .collect();
    for name in &names {
        let selector = Selector::text(TextMatch::new(name.as_str()));
        if let Ok(matches) = session.resolve_all(&selector) {
            if matches.len() >= 2 {
                return match session.resolve(&selector) {
                    Err(CoreError::Ambiguous { matches: got, .. }) => CheckResult::passed(
                        "strict_mode",
                        format!(
                            "{name:?} matched {} nodes; strict resolve refused with {} candidates",
                            matches.len(),
                            got.len()
                        ),
                    ),
                    Err(other) => CheckResult::failed(
                        "strict_mode",
                        format!("multi-match probe errored wrong: {other}"),
                    ),
                    Ok(_) => CheckResult::failed(
                        "strict_mode",
                        format!("multi-match probe {name:?} resolved without narrowing"),
                    ),
                };
            }
        }
    }
    CheckResult::skipped("strict_mode", "no text probe in this tree matches 2+ nodes")
}

/// `click_action` — the first named button accepts a semantic click.
fn check_click<A: FrameworkAdapter>(make: &impl Fn() -> A) -> CheckResult {
    let mut session = Session::new(make());
    let Some(name) = first_clickable(&mut session) else {
        return CheckResult::skipped("click_action", "no named button-family node in the tree");
    };
    let opts = ActionOpts {
        timeout: Duration::from_secs(2),
        force: false,
    };
    match session.perform_action(
        &Selector::text(TextMatch::exact(name.as_str())),
        SemAction::Click,
        &opts,
    ) {
        Ok(outcome) => CheckResult::passed(
            "click_action",
            format!(
                "clicked {name:?} at frame {} ({})",
                outcome.applied_at_frame, outcome.detail
            ),
        ),
        Err(err) if unsupported(&err) => CheckResult::skipped(
            "click_action",
            format!("click unsupported by this adapter: {err}"),
        ),
        Err(err) => CheckResult::failed("click_action", format!("click on {name:?} failed: {err}")),
    }
}

/// `screenshot` — a window frame renders.
fn check_screenshot<A: FrameworkAdapter>(make: &impl Fn() -> A) -> CheckResult {
    let mut session = Session::new(make());
    match session.screenshot_window() {
        Ok(shot) => CheckResult::passed(
            "screenshot",
            format!(
                "{}x{} frame, {} byte(s)",
                shot.width,
                shot.height,
                shot.png.len()
            ),
        ),
        Err(err) if unsupported(&err) => CheckResult::skipped(
            "screenshot",
            format!("screenshots unsupported by this adapter: {err}"),
        ),
        Err(err) => CheckResult::failed("screenshot", format!("window screenshot failed: {err}")),
    }
}

/// `clock_fast_forward` — the virtual clock advances.
fn check_clock<A: FrameworkAdapter>(make: &impl Fn() -> A) -> CheckResult {
    let mut session = Session::new(make());
    match session.clock_fast_forward(Duration::from_millis(16)) {
        Ok(()) => CheckResult::passed("clock_fast_forward", "virtual clock advanced 16ms"),
        Err(err) if unsupported(&err) => CheckResult::skipped(
            "clock_fast_forward",
            format!("clock unsupported by this adapter: {err}"),
        ),
        Err(err) => {
            CheckResult::failed("clock_fast_forward", format!("fast-forward failed: {err}"))
        }
    }
}

/// Run the conformance battery against fresh adapters from `make`.
///
/// Checks, in order: `metadata` (name/framework declared),
/// `tree_present` (a pump yields a non-empty dump), `resolve_named`
/// (a dump-derived text probe resolves in-tree), `describe_resolved`
/// (the resolved node describes with a role), `strict_mode` (a probe
/// matching 2+ nodes is refused as ambiguous), `click_action` (the
/// first named button accepts a semantic click), `screenshot` (a
/// window frame renders), `clock_fast_forward` (the virtual clock
/// advances). Capability-shaped checks skip (never fail) when the
/// adapter reports the capability unsupported.
pub fn check_adapter<A, F>(make: F) -> ConformanceReport
where
    A: FrameworkAdapter,
    F: Fn() -> A,
{
    let (resolve_row, describe_row) = check_resolve_and_describe(&make);
    ConformanceReport {
        checks: vec![
            check_metadata(&make),
            check_tree_present(&make),
            resolve_row,
            describe_row,
            check_strict_mode(&make),
            check_click(&make),
            check_screenshot(&make),
            check_clock(&make),
        ],
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use guiwright_core::test_util::Fixture;
    use guiwright_driver::mock::MockAdapter;

    #[test]
    fn the_mock_fixture_is_clean() {
        let report = check_adapter(|| MockAdapter::with_fixture(&Fixture::buttons()));
        assert_eq!(report.checks.len(), 8, "{}", report.render());
        report.assert_clean();
        let by_name = |n: &str| {
            report
                .checks
                .iter()
                .find(|c| c.name == n)
                .unwrap_or_else(|| panic!("check {n} present"))
                .status
        };
        assert_eq!(by_name("metadata"), CheckStatus::Passed);
        assert_eq!(by_name("tree_present"), CheckStatus::Passed);
        assert_eq!(by_name("resolve_named"), CheckStatus::Passed);
        assert_eq!(by_name("describe_resolved"), CheckStatus::Passed);
        assert_eq!(by_name("click_action"), CheckStatus::Passed);
        assert_eq!(by_name("clock_fast_forward"), CheckStatus::Passed);
        // screenshot/strict_mode verdicts are tier facts of the mock
        // fixture; they must never be failures.
        assert_ne!(
            by_name("screenshot"),
            CheckStatus::Failed,
            "{}",
            report.render()
        );
        assert_ne!(
            by_name("strict_mode"),
            CheckStatus::Failed,
            "{}",
            report.render()
        );
    }
}
