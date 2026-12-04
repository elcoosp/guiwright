//! M5 end-to-end: the own runner over real sockets (§16 v0.5 "own runner"
//! and §5.2 "nextest/report glue, sharding"). The M4 pattern repeats — the
//! framework-free mock adapter + a real socket is the launch-mode contract.
//!
//! Covered: discovery (files, recursive directories, strict spec errors),
//! a green run over UDS, failure semantics + spec-level timeouts, retry
//! counting, list mode (no live app needed), shard filtering, workers > 1,
//! CLI target override over the spec target, and the report files.

#![cfg(unix)]

use std::path::{Path, PathBuf};

use guiwright_cli::ConnectTarget;
use guiwright_cli::report::{ReportKind, ScenarioStatus};
use guiwright_cli::runner::{self, RunOutcome, RunnerError, TestOptions};
use guiwright_core::test_util::Fixture;
use guiwright_driver::mock::MockAdapter;
use guiwright_driver::server::GwpServerHandle;

/// Leak a temp dir so paths survive until process end (the `repl_e2e`
/// helper pattern).
fn leak_dir(tag: &str) -> PathBuf {
    // Bind the UDS socket under a SHORT base: macOS's default TMPDIR
    // (`/var/folders/...`) is long enough that `<tmp>/<tag>/<tag>.sock`
    // blows past `sun_path`'s 104-byte SUN_LEN. `/tmp` keeps the path
    // short on unix; windows (no SUN_LEN, named-pipe-like semantics) and
    // hosts without `/tmp` fall back to the default temp dir.
    #[cfg(unix)]
    let tmp = tempfile::Builder::new()
        .tempdir_in("/tmp")
        .unwrap_or_else(|_| tempfile::tempdir().expect("tmpdir"));
    #[cfg(not(unix))]
    let tmp = tempfile::tempdir().expect("tmpdir");
    let dir = Box::leak(Box::new(tmp));
    let path = dir.path().join(tag);
    std::fs::create_dir_all(&path).expect("mkdir");
    path
}

fn write_spec(dir: &Path, name: &str, body: &str) {
    std::fs::write(dir.join(name), body).expect("write spec");
}

fn spawn_server(tag: &str) -> (PathBuf, GwpServerHandle) {
    let dir = leak_dir(tag);
    let path = dir.join(format!("{tag}.sock"));
    let handle = GwpServerHandle::spawn_with_seams(
        path.clone(),
        || MockAdapter::with_fixture(&Fixture::buttons()),
        guiwright_driver::SeamRegistry::new(),
    )
    .expect("server binds");
    (path, handle)
}

/// The `spawn_server` shape with a scripted render surface (`wire_screenshot`'s
/// `with_frame_pixels` contract) — the report test's `screenshot` step needs
/// a frame to pull; every other suite runs on the bare fixture.
fn spawn_shot_server(tag: &str) -> (PathBuf, GwpServerHandle) {
    let gradient_rgba = |w: u32, h: u32| -> Vec<u8> {
        (0..h)
            .flat_map(|y| (0..w).map(move |x| (x, y)))
            .flat_map(|(x, y)| [(x & 0xff) as u8, (y & 0xff) as u8, 99u8, 255u8])
            .collect()
    };
    let dir = leak_dir(tag);
    let path = dir.join(format!("{tag}.sock"));
    let handle = GwpServerHandle::spawn_with_seams(
        path.clone(),
        move || {
            MockAdapter::with_fixture(&Fixture::buttons()).with_frame_pixels(
                48,
                24,
                gradient_rgba(48, 24),
            )
        },
        guiwright_driver::SeamRegistry::new(),
    )
    .expect("server binds");
    (path, handle)
}

fn uds_opts(path: &Path) -> TestOptions {
    TestOptions {
        target: Some(ConnectTarget::Uds(path.to_path_buf())),
        ..TestOptions::default()
    }
}

const LOGIN_SPEC: &str = r#"
[[scenario]]
name = "save the document"
steps = [
    "get role button Save",
    "click",
    "expect role label \"Welcome, Ada\"",
]

[[scenario]]
name = "email value"
steps = ["get value ada@example.dev"]
"#;

const SMOKE_SPEC: &str = r#"
[[scenario]]
name = "ping"
steps = ["ping"]

[[scenario]]
name = "clock state"
steps = ["clock state"]
"#;

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn runs_discovered_specs_to_green_over_uds() {
    let dir = leak_dir("runner-green");
    write_spec(&dir, "login.spec.toml", LOGIN_SPEC);
    write_spec(&dir, "smoke.spec.toml", SMOKE_SPEC);
    let (path, _server) = spawn_server("runner-green");

    let specs = runner::discover(std::slice::from_ref(&dir)).expect("discovery finds both files");
    assert_eq!(specs.len(), 2);

    let outcome = runner::run(specs, &uds_opts(&path), None)
        .await
        .expect("run completes");
    assert!(!outcome.failed);
    assert!(outcome.listed.is_none());
    let scenarios = &outcome.report.scenarios;
    assert_eq!(scenarios.len(), 4);
    // Discovery order: sorted files, then in-file scenario order.
    assert!(
        scenarios[0].file.ends_with("login.spec.toml"),
        "{:?}",
        scenarios[0].file
    );
    assert_eq!(scenarios[0].name, "save the document");
    assert_eq!(scenarios[1].name, "email value");
    assert!(
        scenarios[2].file.ends_with("smoke.spec.toml"),
        "{:?}",
        scenarios[2].file
    );
    assert_eq!(scenarios[2].name, "ping");
    assert_eq!(scenarios[3].name, "clock state");
    for record in scenarios {
        assert_eq!(record.status, ScenarioStatus::Passed, "{record:?}");
        assert_eq!(record.attempts, 1);
        assert!(record.error.is_none(), "{record:?}");
        assert!(record.duration_ms < 5_000, "{record:?}");
    }
    assert_eq!(outcome.report.workers, 1);
    assert!(outcome.report.shard.is_none());
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn failing_scenario_reports_expectation_and_respects_spec_timeout() {
    let dir = leak_dir("runner-fail");
    write_spec(
        &dir,
        "fail.spec.toml",
        r#"
timeout_ms = 150

[[scenario]]
name = "missing button"
steps = ["expect role button Nope"]
"#,
    );
    let (path, _server) = spawn_server("runner-fail");

    let specs = runner::discover(&[dir]).expect("discovery");
    let started = std::time::Instant::now();
    let outcome = runner::run(specs, &uds_opts(&path), None)
        .await
        .expect("run completes");
    let wall = started.elapsed();
    assert!(outcome.failed);
    let record = &outcome.report.scenarios[0];
    assert_eq!(record.status, ScenarioStatus::Failed);
    assert_eq!(record.attempts, 1);
    let error = record.error.as_deref().expect("failure message");
    assert!(error.contains("expectation failed"), "{error}");
    assert!(error.contains("Nope"), "{error}");
    // The spec's 150 ms deadline was honored (not the 5000 ms default).
    assert!(
        record.duration_ms < 2_000,
        "record {record:?}, wall {wall:?}"
    );
    assert!(wall.as_millis() < 4_000, "{wall:?}");
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn retries_rerun_failed_scenarios_and_count_attempts() {
    let dir = leak_dir("runner-retries");
    write_spec(
        &dir,
        "flaky.spec.toml",
        r#"
retries = 2

[[scenario]]
name = "always missing"
timeout_ms = 100
steps = ["expect role button Nope"]
"#,
    );
    let (path, _server) = spawn_server("runner-retries");

    let specs = runner::discover(&[dir]).expect("discovery");
    let outcome = runner::run(specs, &uds_opts(&path), None)
        .await
        .expect("run completes");
    assert!(outcome.failed);
    let record = &outcome.report.scenarios[0];
    assert_eq!(record.status, ScenarioStatus::Failed);
    // retries = 2 → three attempts.
    assert_eq!(record.attempts, 3, "{record:?}");
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn error_step_fails_the_scenario_with_the_repl_message() {
    let dir = leak_dir("runner-action-error");
    write_spec(
        &dir,
        "action.spec.toml",
        r#"
[[scenario]]
name = "click without a node"
steps = ["click"]
"#,
    );
    let (path, _server) = spawn_server("runner-action-error");

    let specs = runner::discover(&[dir]).expect("discovery");
    let outcome = runner::run(specs, &uds_opts(&path), None)
        .await
        .expect("run completes");
    assert!(outcome.failed);
    let record = &outcome.report.scenarios[0];
    assert_eq!(record.status, ScenarioStatus::Failed);
    let error = record.error.as_deref().expect("failure message");
    assert!(error.contains("no node resolved"), "{error}");
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn list_mode_needs_no_live_app_and_is_shard_aware() {
    let dir = leak_dir("runner-list");
    write_spec(&dir, "login.spec.toml", LOGIN_SPEC);
    write_spec(&dir, "smoke.spec.toml", SMOKE_SPEC);

    // No server spawned on purpose: list mode must not touch the wire.
    let specs = runner::discover(std::slice::from_ref(&dir)).expect("discovery");
    let opts = TestOptions {
        list: true,
        ..TestOptions::default()
    };
    let outcome = runner::run(specs, &opts, None).await.expect("list run");
    let listed = outcome.listed.expect("list mode returns ids");
    assert_eq!(listed.len(), 4);
    assert!(listed[0].ends_with(":: save the document"), "{listed:?}");
    assert_eq!(outcome.report.scenarios.len(), 0);
    assert!(!outcome.failed);

    // Shard 2/2 lists the interleaved second half, deterministically.
    let specs = runner::discover(&[dir]).expect("discovery");
    let opts = TestOptions {
        list: true,
        shard: Some((2, 2)),
        ..TestOptions::default()
    };
    let outcome = runner::run(specs, &opts, None).await.expect("list run");
    let listed = outcome.listed.expect("list mode returns ids");
    assert_eq!(listed.len(), 2);
    assert!(listed[0].ends_with(":: email value"), "{listed:?}");
    assert!(listed[1].ends_with(":: clock state"), "{listed:?}");
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn workers_run_scenarios_in_parallel() {
    let dir = leak_dir("runner-workers");
    write_spec(&dir, "login.spec.toml", LOGIN_SPEC);
    write_spec(&dir, "smoke.spec.toml", SMOKE_SPEC);
    let (path, _server) = spawn_server("runner-workers");

    let specs = runner::discover(&[dir]).expect("discovery");
    let opts = TestOptions {
        workers: 2,
        ..uds_opts(&path)
    };
    let RunOutcome { report, failed, .. } = runner::run(specs, &opts, None)
        .await
        .expect("run completes");
    assert!(!failed);
    assert_eq!(report.scenarios.len(), 4);
    assert!(
        report
            .scenarios
            .iter()
            .all(|r| r.status == ScenarioStatus::Passed)
    );
    assert_eq!(report.workers, 2);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn cli_target_overrides_the_spec_target() {
    let dir = leak_dir("runner-target-override");
    // The spec points at a socket that does not exist — inside the leaked
    // temp dir, so the connect-failure path carries no `/`-rooted literal
    // (nextest friendliness: nothing outside the test's own tree).
    write_spec(
        &dir,
        "wrong.spec.toml",
        &format!(
            r#"
target = "uds://{}/never-bound.sock"

[[scenario]]
name = "ping"
steps = ["ping"]
"#,
            dir.display()
        ),
    );
    // …but the CLI target wins, so the run is green.
    let (path, _server) = spawn_server("runner-target-override");
    let specs = runner::discover(&[dir]).expect("discovery");
    let outcome = runner::run(specs, &uds_opts(&path), None)
        .await
        .expect("run completes");
    assert!(!outcome.failed, "{:?}", outcome.report.scenarios);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn run_without_any_target_is_a_config_error() {
    let dir = leak_dir("runner-no-target");
    write_spec(
        &dir,
        "x.spec.toml",
        r#"
[[scenario]]
name = "ping"
steps = ["ping"]
"#,
    );
    let specs = runner::discover(&[dir]).expect("discovery");
    let err = runner::run(specs, &TestOptions::default(), None)
        .await
        .expect_err("missing target is a config error");
    assert!(err.to_string().contains("target"), "{err}");
}

#[test]
fn strict_spec_errors_surface_as_config_errors() {
    let dir = leak_dir("runner-strict");
    write_spec(
        &dir,
        "dup.spec.toml",
        r#"
[[scenario]]
name = "same"
steps = ["ping"]

[[scenario]]
name = "same"
steps = ["ping"]
"#,
    );
    let err = runner::discover(&[dir]).expect_err("duplicate scenario rejected");
    assert!(matches!(err, RunnerError::Config(_)), "{err:?}");
    assert!(err.to_string().contains("dup.spec.toml"), "{err}");
    assert!(err.to_string().contains("`same`"), "{err}");
}

#[test]
fn discovery_scans_directories_recursively_and_ignores_other_toml() {
    let root = leak_dir("runner-discovery");
    let nested = root.join("nested");
    std::fs::create_dir_all(&nested).expect("mkdir");
    write_spec(&root, "a.spec.toml", SMOKE_SPEC);
    write_spec(&nested, "b.spec.toml", SMOKE_SPEC);
    write_spec(&root, "not-a-spec.toml", "x = 1");

    let specs = runner::discover(std::slice::from_ref(&root)).expect("discovery");
    let names: Vec<String> = specs.iter().map(|s| s.display.clone()).collect();
    assert_eq!(names.len(), 2, "{names:?}");
    // Deterministic order.
    assert!(names[0].ends_with("a.spec.toml"), "{names:?}");
    assert!(names[1].ends_with("b.spec.toml"), "{names:?}");

    // No specs at all → config error naming the root.
    let empty = leak_dir("runner-discovery-empty");
    let err = runner::discover(std::slice::from_ref(&empty)).expect_err("empty discovery");
    assert!(err.to_string().contains("no *.spec.toml"), "{err}");
    assert!(
        err.to_string().contains(empty.to_string_lossy().as_ref()),
        "{err}"
    );
}

/// M82 (the m81 deferral closed): the runner harvests the artifact paths
/// its own steps write (`shot: <path>` / `video: <path>` Ok lines) into
/// each scenario record, the JSON report carries them as an `artifacts`
/// array, and the HTML report links them — without owning emission (the
/// REPL command language already writes the files; the runner only reads
/// the paths back out of the step outcomes).
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn report_files_are_written_for_json_junit_and_html() {
    let dir = leak_dir("runner-reports");
    let artifact = leak_dir("runner-reports-artifacts").join("window.png");
    write_spec(
        &dir,
        "mixed.spec.toml",
        &format!(
            r#"
timeout_ms = 150

[[scenario]]
name = "green"
steps = ["ping"]

[[scenario]]
name = "shots"
steps = ["screenshot {}"]

[[scenario]]
name = "red"
steps = ["expect role button Nope"]
"#,
            artifact.display()
        ),
    );
    let (path, _server) = spawn_shot_server("runner-reports");
    let out_dir = leak_dir("runner-reports-out");

    let specs = runner::discover(&[dir]).expect("discovery");
    let opts = TestOptions {
        reports: vec![ReportKind::Json, ReportKind::Junit, ReportKind::Html],
        out: Some(out_dir.clone()),
        ..uds_opts(&path)
    };
    let outcome = runner::run(specs, &opts, None)
        .await
        .expect("run completes");
    assert!(outcome.failed);

    let written =
        runner::write_reports(&outcome.report, &opts.reports, &out_dir).expect("reports write");
    assert_eq!(written.len(), 3);
    let junit = std::fs::read_to_string(out_dir.join("junit.xml")).expect("junit file");
    assert!(junit.contains("tests=\"3\""), "{junit}");
    assert!(junit.contains("failures=\"1\""), "{junit}");
    assert!(junit.contains("expectation failed"), "{junit}");
    let json = std::fs::read_to_string(out_dir.join("report.json")).expect("json file");
    assert!(json.contains("\"schema\": \"gwrun/v1\""), "{json}");
    let html = std::fs::read_to_string(out_dir.join("report.html")).expect("html file");
    assert!(html.contains("guiwright run report"), "{html}");

    // The screenshot step's artifact: the REPL wrote the PNG (the step is
    // the emission), the record carries the path, JSON and HTML surface it.
    let artifact_str = artifact.to_string_lossy().into_owned();
    assert!(
        artifact.exists(),
        "the screenshot step wrote {artifact_str}"
    );
    let shots = outcome
        .report
        .scenarios
        .iter()
        .find(|s| s.name == "shots")
        .expect("shot scenario record");
    assert_eq!(shots.status, ScenarioStatus::Passed, "{shots:?}");
    assert_eq!(shots.artifacts, vec![artifact_str.clone()], "{shots:?}");
    let value: serde_json::Value =
        serde_json::from_str(&json).expect("the gwrun/v1 document parses");
    assert_eq!(
        value["scenarios"][1]["artifacts"],
        serde_json::json!([artifact_str]),
        "{json}"
    );
    let green_empty = &value["scenarios"][0]["artifacts"];
    assert_eq!(green_empty, &serde_json::json!([]), "{json}");
    assert!(
        html.contains(&format!("href=\"{artifact_str}\"")),
        "the html links the artifact: {html}"
    );
}

/// M6 (§16 v0.4 multi-window): a spec step re-aims its connection at a
/// window target — the REPL command language works verbatim in specs (the
/// M5 promise), so `window use` + scoped locators are declarative too.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn window_steps_run_in_specs() {
    use guiwright_cli::report::ScenarioStatus::*;
    use guiwright_core::test_util::MultiWindowFixture;

    let fx = MultiWindowFixture::new();
    let scripted = fx.clone();
    let dir = leak_dir("runner-window");
    write_spec(
        &dir,
        "unscoped.spec.toml",
        r#"
[[scenario]]
name = "unscoped strict violation"
steps = ["get role button Save"]
"#,
    );
    write_spec(
        &dir,
        "editor.spec.toml",
        &format!(
            r#"
[[scenario]]
name = "editor window targeting"
steps = [
    "window use {}",
    "get role button Save",
    "expect role label \"Preview text\"",        # only in the preview window
]
"#,
            fx.w1.0
        ),
    );
    write_spec(
        &dir,
        "preview.spec.toml",
        &format!(
            r#"
[[scenario]]
name = "preview window targeting"
steps = [
    "window use {}",
    "get role button Save",
]
"#,
            fx.w2.0
        ),
    );

    let server = GwpServerHandle::spawn_with_seams(
        dir.join("window.sock"),
        move || MockAdapter::with_multi_window(&scripted),
        guiwright_driver::SeamRegistry::new(),
    )
    .expect("server binds");

    let specs = runner::discover(std::slice::from_ref(&dir)).expect("discovery");
    assert_eq!(specs.len(), 3);

    let outcome = runner::run(specs, &uds_opts(&dir.join("window.sock")), None)
        .await
        .expect("run completes");
    let status_of = |name: &str| {
        outcome
            .report
            .scenarios
            .iter()
            .find(|s| s.name == name)
            .unwrap_or_else(|| panic!("scenario {name} missing"))
            .status
    };
    // Unscoped, the two same-named Saves stay a strict-mode violation.
    assert_eq!(status_of("unscoped strict violation"), Failed);
    // Scoped to the editor: its Save resolves; the preview-only label
    // stays invisible (the scope hides other windows from every selector).
    assert_eq!(status_of("editor window targeting"), Failed);
    // Scoped to the preview: its Save resolves inside the target.
    assert_eq!(status_of("preview window targeting"), Passed);

    server.shutdown();
}

/// M7 (§9): the gesture vocabulary works verbatim as `gwtest/v1` steps —
/// the runner drives the same `Repl::step` core, so raw input needs no
/// spec-format change (the M5 design).
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn gesture_steps_run_in_specs() {
    let (path, server) = spawn_server("runner-gestures");
    let dir = leak_dir("runner-gestures-specs");
    write_spec(
        &dir,
        "gestures.spec.toml",
        r#"
[[scenario]]
name = "raw input vocabulary"
steps = [
    "mouse move 5 6",
    "mouse click 10 20",
    "mouse dblclick 4 8",
    "mouse drag 0 0 100 0",
    "mouse wheel 0 -120",
    "key Enter",
    "text héllo",
]
"#,
    );

    let specs = runner::discover(std::slice::from_ref(&dir)).expect("discovery");
    assert_eq!(specs.len(), 1);
    let outcome = runner::run(specs, &uds_opts(&path), None)
        .await
        .expect("run completes");
    assert!(!outcome.failed, "{:?}", outcome.report.scenarios);
    let scenarios = &outcome.report.scenarios;
    assert_eq!(scenarios.len(), 1);
    assert_eq!(scenarios[0].name, "raw input vocabulary");
    assert_eq!(scenarios[0].status, ScenarioStatus::Passed, "{scenarios:?}");
    assert_eq!(scenarios[0].attempts, 1);

    server.shutdown();
}

/// M5 §3's "retries → flaky classification" as a wire fact: a stateful
/// seam gate rejects its first call and accepts afterwards (the gate
/// counter lives in the registry closure, so it survives the fresh
/// adapter each attempt spawns). Attempt 1 fails, the spec's retry
/// passes, and the record lands `Flaky` with `attempts == 2` — the
/// "retries eventually pass a flaky test" half of the §1 runner row.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn retries_eventually_pass_a_flaky_scenario() {
    use std::sync::atomic::{AtomicUsize, Ordering};

    let gate = std::sync::Arc::new(AtomicUsize::new(0));
    let gate_for_seam = std::sync::Arc::clone(&gate);
    let mut seams = guiwright_driver::SeamRegistry::new();
    seams.register("flaky_gate", move |_ctx, _scope| {
        if gate_for_seam.fetch_add(1, Ordering::SeqCst) == 0 {
            Err("gate shut on the first call".into())
        } else {
            Ok("gate open".into())
        }
    });

    let dir = leak_dir("runner-flaky-pass");
    write_spec(
        &dir,
        "flaky.spec.toml",
        r#"
retries = 1

[[scenario]]
name = "opens on the retry"
steps = ["mock call flaky_gate"]
"#,
    );
    let (path, server) = (
        dir.join("flaky.sock"),
        GwpServerHandle::spawn_with_seams(
            dir.join("flaky.sock"),
            // The gate ignores the runner context; the mock only needs
            // state attached for `run_in` to execute the seam task.
            || MockAdapter::with_fixture(&Fixture::buttons()).with_state(()),
            seams,
        )
        .expect("server binds"),
    );

    let specs = runner::discover(&[dir]).expect("discovery");
    let outcome = runner::run(specs, &uds_opts(&path), None)
        .await
        .expect("run completes");
    // Flaky does not fail the run (exit 0 — the M5 exit-code contract).
    assert!(!outcome.failed, "{:?}", outcome.report.scenarios);
    let record = &outcome.report.scenarios[0];
    assert_eq!(record.status, ScenarioStatus::Flaky, "{record:?}");
    assert_eq!(record.attempts, 2, "{record:?}");
    assert_eq!(record.error, None, "{record:?}");
    assert_eq!(
        gate.load(Ordering::SeqCst),
        2,
        "the gate saw exactly the two attempts"
    );

    server.shutdown();
}

/// The run-path half of the sharding promise (§11 "multiple apps per
/// host"): two `1/2` + `2/2` runs over the same app partition the
/// discovered suite exactly — every scenario green, the union complete,
/// no overlap, and the shard record riding each report.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn shard_runs_partition_the_suite_exactly() {
    let dir = leak_dir("runner-shard-run");
    write_spec(&dir, "login.spec.toml", LOGIN_SPEC);
    write_spec(&dir, "smoke.spec.toml", SMOKE_SPEC);
    let (path, _server) = spawn_server("runner-shard-run");

    let mut seen: Vec<(String, String)> = Vec::new();
    for shard in [(1u32, 2u32), (2, 2)] {
        let specs = runner::discover(std::slice::from_ref(&dir)).expect("discovery");
        let opts = TestOptions {
            shard: Some(shard),
            ..uds_opts(&path)
        };
        let outcome = runner::run(specs, &opts, None)
            .await
            .expect("shard run completes");
        assert!(
            !outcome.failed,
            "shard {shard:?}: {:?}",
            outcome.report.scenarios
        );
        assert_eq!(outcome.report.shard, Some(shard), "{shard:?}");
        for record in &outcome.report.scenarios {
            assert_eq!(record.status, ScenarioStatus::Passed, "{record:?}");
            seen.push((record.file.clone(), record.name.clone()));
        }
    }
    assert_eq!(seen.len(), 4, "{seen:?}");
    let unique: std::collections::BTreeSet<String> = seen
        .iter()
        .map(|(file, name)| format!("{file}::{name}"))
        .collect();
    assert_eq!(unique.len(), 4, "no overlap across shards: {seen:?}");
}

/// The m5 §4 deferral, closed end-to-end: `--trace` makes the runner own
/// per-scenario trace emission — the M18 feed rides a second connection
/// while the steps run on the first, the last attempt finalizes as the
/// M23 scrubber HTML beside the reports, and the file name rides the
/// record's artifacts so every renderer deep-links it. Without the flag
/// no trace rides home (the default run stays lean).
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn trace_emission_deep_links_the_per_scenario_scrubber() {
    let dir = leak_dir("runner-trace");
    write_spec(
        &dir,
        "traced.spec.toml",
        r#"
[[scenario]]
name = "save click"
steps = [
    "get role button Save",
    "click",
    "expect role label \"Welcome, Ada\"",
]

[[scenario]]
name = "plain"
steps = ["ping"]
"#,
    );
    let (path, _server) = spawn_server("runner-trace");
    let out_dir = leak_dir("runner-trace-out");

    let specs = runner::discover(std::slice::from_ref(&dir)).expect("discovery");
    let opts = TestOptions {
        trace: true,
        reports: vec![ReportKind::Json, ReportKind::Html],
        out: Some(out_dir.clone()),
        ..uds_opts(&path)
    };
    let outcome = runner::run(specs, &opts, None)
        .await
        .expect("run completes");
    assert!(!outcome.failed);
    runner::write_reports(&outcome.report, &opts.reports, &out_dir).expect("reports write");

    // Each scenario owns a trace file beside the reports; the file name
    // rides the record's artifacts (the sanitized `<stem>.<name>` form).
    let save = outcome
        .report
        .scenarios
        .iter()
        .find(|s| s.name == "save click")
        .expect("the save record");
    let plain = outcome
        .report
        .scenarios
        .iter()
        .find(|s| s.name == "plain")
        .expect("the plain record");
    assert_eq!(save.status, ScenarioStatus::Passed, "{save:?}");
    let save_trace = save.artifacts.last().expect("the trace rides home");
    let plain_trace = plain.artifacts.last().expect("the trace rides home");
    assert_eq!(save_trace, "traced.save-click.trace.html", "{save:?}");
    assert_eq!(plain_trace, "traced.plain.trace.html", "{plain:?}");

    // The trace is the M23 emitter's output: the live stamp, the
    // scenario id in the header, the adapter name, and the captured
    // fixture tree (the attach dump + the post-click re-sync).
    let save_html = std::fs::read_to_string(out_dir.join(save_trace)).expect("trace file");
    assert!(save_html.contains("gwtrace/v1 (live)"), "the live stamp");
    assert!(
        save_html.contains("traced.spec.toml :: save click"),
        "the scenario id is the emitter's test label: {}",
        &save_html[..200.min(save_html.len())]
    );
    assert!(
        save_html.contains("mock"),
        "the adapter name is in the header"
    );
    assert!(
        save_html.contains("Save"),
        "the captured tree rides the payload"
    );

    // Every report renderer deep-links the trace file by name.
    let html = std::fs::read_to_string(out_dir.join("report.html")).expect("html report");
    assert!(
        html.contains(r#"<a href="traced.save-click.trace.html">"#),
        "{html}"
    );
    let json = std::fs::read_to_string(out_dir.join("report.json")).expect("json report");
    assert!(json.contains("\"traced.save-click.trace.html\""), "{json}");

    // The default run carries no trace: the flag is the emission's only
    // switch, the lean run stays lean.
    let specs = runner::discover(std::slice::from_ref(&dir)).expect("discovery");
    let lean = runner::run(specs, &uds_opts(&path), None)
        .await
        .expect("lean run completes");
    for record in &lean.report.scenarios {
        assert!(record.artifacts.is_empty(), "{record:?}");
    }
}
