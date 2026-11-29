//! Performance budgets (architecture §15.1) — enforced by
//! `check_budgets` in CI (perf guards fail the build on p95 regressions,
//! §15.7).
//!
//! Canonical storage is `bench/budgets.toml` (§15.7: "budgets from §15.1
//! stored in bench/budgets.toml"); this module parses it and binds every
//! `m0_measurable` row to its sample function. Rows without a sample stay
//! design targets until their milestone binds them.
//!
//! CI headroom: raw-host budgets are 3× the design targets because CI
//! runners are noisy; the guard exists to catch *order-of-magnitude*
//! regressions, not to benchmark hardware (see `CI_HEADROOM`).

use std::sync::OnceLock;
use std::time::Duration;

use serde::Deserialize;

/// Budget table (in-crate copy of the canonical `bench/budgets.toml`,
/// shipped this way so the packaged/published crate compiles; equality
/// with the canonical file is enforced by [`tests::crate_copy_matches_canonical`]).
const BUDGETS_TOML: &str = include_str!("budgets.toml");

/// CI noise factor (documented, not hidden).
pub const CI_HEADROOM: u32 = 3;

/// One budget row of the §15.1 table (the subset that is measurable without
/// a GPU at M0).
#[derive(Clone, Debug)]
pub struct Budget {
    pub name: String,
    /// Design target p50 (§15.1 table).
    pub p50: Duration,
    /// Design target p95 (§15.1 table).
    pub p95: Duration,
    /// Measured sample function — the guard runs it N times and compares
    /// the median/p95 against `p50 × CI_HEADROOM` / `p95 × CI_HEADROOM`.
    pub sample: fn() -> Duration,
}

impl Budget {
    /// Run one measured sample.
    pub fn run_sample(&self) -> Duration {
        (self.sample)()
    }
}

/// A row of `bench/budgets.toml`.
#[derive(Debug, Deserialize)]
struct BudgetRow {
    id: String,
    name: String,
    p50_us: f64,
    p95_us: f64,
    m0_measurable: bool,
    sample: Option<String>,
}

#[derive(Debug, Deserialize)]
struct BudgetFile {
    schema: String,
    budget: Vec<BudgetRow>,
}

/// Sample registry: `budgets.toml` names a sample, this maps the name to
/// the implementation. A measurable row without a registry entry is a
/// configuration error (caught by the test below and at load time).
type SampleFn = fn() -> Duration;

const SAMPLES: &[(&str, SampleFn)] = &[
    ("resolve_cached_index", crate::samples::resolve_cached_index),
    ("tree_diff_apply_1k", crate::samples::tree_diff_apply_1k),
    ("snapshot_serialize", crate::samples::snapshot_serialize),
    ("diff_blob_lz4", crate::samples::diff_blob_lz4),
    ("frame_digest", crate::samples::frame_digest),
    ("codec_roundtrip", crate::samples::codec_roundtrip),
    (
        "trace_write_amplification",
        crate::samples::trace_write_amplification,
    ),
    (
        "trace_frame_webp_encode",
        crate::samples::trace_frame_webp_encode,
    ),
    (
        "element_screenshot_crop",
        crate::samples::element_screenshot_crop,
    ),
    ("resolve_remote_uds", crate::samples::resolve_remote_uds),
    (
        "viewer_timeline_replay",
        crate::samples::viewer_timeline_replay,
    ),
    ("resolve_remote_tcp", crate::samples::resolve_remote_tcp),
    ("video_frame_dedup", crate::samples::video_frame_dedup),
    (
        "window_scoped_video_push",
        crate::samples::window_scoped_video_push,
    ),
    ("gesture_synthesis", crate::samples::gesture_synthesis),
    ("kit_input_click", crate::samples::kit_input_click),
    ("inspect_overlay_plan", crate::samples::inspect_overlay_plan),
    (
        "locator_element_screenshot",
        crate::samples::locator_element_screenshot,
    ),
    (
        "expect_screenshot_retry",
        crate::samples::expect_screenshot_retry,
    ),
    (
        "wire_screenshot_window",
        crate::samples::wire_screenshot_window,
    ),
    ("tree_dump_walk", crate::samples::tree_dump_walk),
    ("wire_event_delivery", crate::samples::wire_event_delivery),
    ("tree_dump_filtered", crate::samples::tree_dump_filtered),
    ("log_tail_batch", crate::samples::log_tail_batch),
    ("ws_ping_roundtrip", crate::samples::ws_ping_roundtrip),
    (
        "inprocess_ping_roundtrip",
        crate::samples::inprocess_ping_roundtrip,
    ),
    ("wire_action_click", crate::samples::wire_action_click),
    ("viewer_live_sync", crate::samples::viewer_live_sync),
    ("overlay_replay_plan", crate::samples::overlay_replay_plan),
    ("checked_assert", crate::samples::checked_assert),
    ("count_assert", crate::samples::count_assert),
    ("not_assert", crate::samples::not_assert),
    ("count_compare", crate::samples::count_compare),
    ("locator_all", crate::samples::locator_all),
    ("editable_assert", crate::samples::editable_assert),
    ("empty_assert", crate::samples::empty_assert),
    ("text_contents", crate::samples::text_contents),
    (
        "kit_window_scoped_resolve",
        crate::samples::kit_window_scoped_resolve,
    ),
    ("wire_window_targets", crate::samples::wire_window_targets),
    ("resolve_all_wire", crate::samples::resolve_all_wire),
    ("all_values", crate::samples::all_values),
    ("content_getter_read", crate::samples::content_getter_read),
    ("hit_test_wire", crate::samples::hit_test_wire),
    ("drag_to", crate::samples::drag_to),
    ("locator_filter", crate::samples::locator_filter),
    ("locator_has_filter", crate::samples::locator_has_filter),
    ("node_describe", crate::samples::node_describe),
    ("identity_assert", crate::samples::identity_assert),
    ("describe_all_wire", crate::samples::describe_all_wire),
    (
        "client_wait_satisfied",
        crate::samples::client_wait_satisfied,
    ),
    ("client_text_contents", crate::samples::client_text_contents),
    ("client_resolve_act", crate::samples::client_resolve_act),
    ("client_gesture", crate::samples::client_gesture),
    ("client_tree_dump", crate::samples::client_tree_dump),
    ("client_screenshot", crate::samples::client_screenshot),
    ("client_clock", crate::samples::client_clock),
    ("client_mock", crate::samples::client_mock),
    ("client_inspect", crate::samples::client_inspect),
    ("client_assert", crate::samples::client_assert),
    ("client_video", crate::samples::client_video),
    ("client_input", crate::samples::client_input),
    ("client_tree_snapshot", crate::samples::client_tree_snapshot),
    ("client_bye", crate::samples::client_bye),
    ("client_count_assert", crate::samples::client_count_assert),
    ("shm_ring_frame_hop", crate::samples::shm_ring_frame_hop),
    (
        "remote_to_self_resolve",
        crate::samples::remote_to_self_resolve,
    ),
];

fn parse_budgets() -> Vec<Budget> {
    let file: BudgetFile =
        toml::from_str(BUDGETS_TOML).expect("bench/budgets.toml must parse as gw-budgets/v1");
    // The schema stamp is load-bearing: a drifted file is a config error,
    // not a silently-empty guard (the equal-rows check below would pass).
    assert_eq!(
        file.schema, "gw-budgets/v1",
        "bench/budgets.toml schema stamp drifted"
    );
    file.budget
        .into_iter()
        .filter(|row| row.m0_measurable)
        .map(|row| {
            let sample_name = row.sample.as_deref().unwrap_or_else(|| {
                panic!("budget `{}` is m0_measurable but names no sample", row.id)
            });
            let sample = SAMPLES
                .iter()
                .find(|(name, _)| *name == sample_name)
                .unwrap_or_else(|| {
                    panic!("budget `{}` names unknown sample `{sample_name}`", row.id)
                })
                .1;
            Budget {
                name: row.name,
                // Design targets are non-negative µs; the try_from keeps
                // the float→µs conversion sign-honest (a negative row is
                // a config bug and degrades to a 0 budget — visibly
                // failing the guard, never silently negative).
                p50: Duration::from_micros(u64::try_from(row.p50_us.round() as i64).unwrap_or(0)),
                p95: Duration::from_micros(u64::try_from(row.p95_us.round() as i64).unwrap_or(0)),
                sample,
            }
        })
        .collect()
}

/// The enforced (M0-measurable) subset of the §15.1 table.
pub fn budgets() -> &'static [Budget] {
    static BUDGETS: OnceLock<Vec<Budget>> = OnceLock::new();
    BUDGETS.get_or_init(parse_budgets)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_measurable_row_binds_a_known_sample() {
        let budgets = budgets();
        let file: BudgetFile = toml::from_str(BUDGETS_TOML).expect("parse budgets.toml");
        let measurable = file.budget.iter().filter(|row| row.m0_measurable).count();
        assert_eq!(budgets.len(), measurable, "all measurable rows loaded");
        assert!(measurable >= 5, "the §15.1 core rows must stay enforced");
    }

    #[test]
    fn s15_1_core_rows_are_present() {
        let file: BudgetFile = toml::from_str(BUDGETS_TOML).expect("parse budgets.toml");
        for id in [
            "resolve_cached_index",
            "tree_diff_apply",
            "snapshot_serialize",
            "diff_blob_lz4",
        ] {
            assert!(
                file.budget.iter().any(|row| row.id == id),
                "missing §15.1 row `{id}`"
            );
        }
    }

    /// §15.7's macro leg is two surfaces: "scripted 200-action session on
    /// the egui demo app **and a synthetic masonry app (1 k nodes)**". The
    /// egui rows shipped with the m97 stream; the masonry rows complete
    /// the pair — design targets riding the egui rows' rule
    /// (`m0_measurable = false`, no sample binding, the bench leg measures
    /// them) until the framework runtime matrix lands in the CI guard.
    #[test]
    fn s15_7_macro_rows_cover_both_surfaces() {
        let file: BudgetFile = toml::from_str(BUDGETS_TOML).expect("parse budgets.toml");
        for id in [
            "macro_egui_action",
            "macro_egui_assert_suite",
            "macro_masonry_action",
            "macro_masonry_assert_suite",
        ] {
            let row = file
                .budget
                .iter()
                .find(|row| row.id == id)
                .unwrap_or_else(|| panic!("missing §15.7 macro row `{id}`"));
            assert!(
                !row.m0_measurable,
                "`{id}` is a design target until the framework runtime matrix lands in the \
                 CI guard (the `iced_tree_readback` row's rule)"
            );
            assert!(
                row.sample.is_none(),
                "`{id}` binds no sample (m0_measurable = false, the bench leg measures it)"
            );
        }
    }

    /// Repo-only test: the packaged crate ships its own `budgets.toml`
    /// copy (`include_str!` cannot escape the package root); the canonical
    /// file stays `bench/budgets.toml` (§15.7) and must never drift.
    #[test]
    fn crate_copy_matches_canonical() {
        let canonical = std::fs::read_to_string(concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/../../bench/budgets.toml"
        ))
        .expect("canonical bench/budgets.toml (present in the repository)");
        assert_eq!(BUDGETS_TOML, canonical, "budgets.toml copies drifted");
    }

    #[test]
    fn targets_survive_the_roundtrip() {
        let budgets = budgets();
        let resolve = budgets
            .iter()
            .find(|b| b.name.contains("Resolve locator, cached"))
            .expect("resolve row");
        assert_eq!(resolve.p50, Duration::from_micros(50));
        assert_eq!(resolve.p95, Duration::from_micros(300));
    }
}
