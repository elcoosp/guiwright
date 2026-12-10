//! `guiwright fuzz` v0 e2e (proposal R3): a seeded campaign against
//! the mock fixture over a real UDS socket — generation from the live
//! tree dump, replay through the runner, and (when the draw lands on
//! the fixture's hidden/disabled buttons) greedy shrink to a minimal
//! reproducing spec. The assertions pin the campaign's contract, not
//! the draw: specs land and parse, failures shrink to even-length
//! subsequences of the generated steps.

#![cfg(unix)]

use std::path::PathBuf;

use guiwright_cli::ConnectTarget;
use guiwright_cli::fuzz::{self, FuzzOptions};
use guiwright_core::test_util::Fixture;
use guiwright_driver::mock::MockAdapter;
use guiwright_driver::server::GwpServerHandle;

/// Leak a temp dir so paths survive until process end (the
/// `runner_e2e` helper pattern — short `/tmp` base for `sun_path`).
fn leak_dir(tag: &str) -> PathBuf {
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

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn fuzz_campaign_generates_runs_and_shrinks() {
    let (sock, _handle) = spawn_server("fuzz-e2e");
    let out_dir = leak_dir("fuzz-out");
    let opts = FuzzOptions {
        seed: 42,
        scenarios: 3,
        steps_per_scenario: 3,
        out: out_dir.clone(),
        // Short deadline: a click on the fixture's hidden/disabled
        // buttons fails by actionability timeout, and the campaign
        // must not spend the 5s default proving it per step.
        timeout_ms: 300,
    };

    let outcome = fuzz::fuzz(&ConnectTarget::Uds(sock), &opts)
        .await
        .expect("campaign runs");

    assert_eq!(outcome.scenarios, 3);
    assert_eq!(outcome.passed + outcome.failures.len(), 3);

    // The generated spec landed and parses under the strict grammar.
    let text = std::fs::read_to_string(&outcome.spec_path).expect("spec written");
    let parsed =
        guiwright_cli::spec::Spec::parse(outcome.spec_path.to_str().expect("utf8 path"), &text)
            .expect("generated spec parses");
    assert_eq!(parsed.scenarios.len(), 3);

    // Every shrunk failure is a minimal pair-aligned subsequence of its
    // generated scenario, written to a spec that also parses.
    for failure in &outcome.failures {
        assert!(
            failure.steps.len() >= 2 && failure.steps.len() % 2 == 0,
            "shrunk steps stay pair-aligned: {:?}",
            failure.steps
        );
        let original = parsed
            .scenarios
            .iter()
            .find(|s| s.name == failure.scenario)
            .expect("scenario in generated spec");
        let mut cursor = 0usize;
        for step in &failure.steps {
            let at = original.steps[cursor..]
                .iter()
                .position(|s| s == step)
                .unwrap_or_else(|| panic!("shrunk step {step:?} not in original order"));
            cursor += at + 1;
        }
        let shrunk_text = std::fs::read_to_string(&failure.spec_path).expect("shrunk spec written");
        let shrunk = guiwright_cli::spec::Spec::parse(
            failure.spec_path.to_str().expect("utf8 path"),
            &shrunk_text,
        )
        .expect("shrunk spec parses");
        assert_eq!(shrunk.scenarios[0].steps, failure.steps);
    }
}
