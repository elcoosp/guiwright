//! `guiwright fuzz` v0 (proposal R3, docs/product/proposal.html §8):
//! seeded action-sequence generation from the live a11y tree, replayed
//! through the own runner, with greedy shrink to a minimal `gwtest/v1`
//! spec. The facts it rides already shipped: the tree dump (M11) names
//! every actionable node, the runner (M5) executes specs and reports
//! per-scenario failure, and proptest already lives in the workspace
//! dev-graph — but the generator here is a tiny deterministic xorshift
//! instead of a new dependency, because a fuzz campaign must be
//! replayable byte-for-byte from its seed.
//!
//! The loop: connect → dump the tree → keep the named, actionable nodes
//! (clickable roles, text inputs) → generate `scenarios` seeded step
//! sequences in the REPL command language → write one `gwtest/v1` spec
//! → run it → for each failing scenario, greedily delete step pairs
//! (a `get` + its action) while the failure persists, and write the
//! shrunk minimal spec beside the original. Exit 1 when any scenario
//! still fails shrunk — the fuzzer found something; the shrunk spec +
//! `show-trace` on a `--trace` rerun is the bug report.

use std::path::PathBuf;

use guiwright_proto::GwpError;
use guiwright_proto::schema::{RequestV1, ResponseV1, SnapshotNodeV1, SnapshotV1};

use crate::AGENT;
use crate::runner::{self, DiscoveredSpec, TestOptions};
use crate::session::{ConnectTarget, Connection};
use crate::spec::{Scenario, Spec};

/// One fuzz campaign's knobs (the CLI flags' library shape).
#[derive(Clone, Debug)]
pub struct FuzzOptions {
    /// The replay seed: same app tree + same seed = same campaign.
    pub seed: u64,
    /// Scenarios to generate per campaign.
    pub scenarios: usize,
    /// Action pairs (get + verb) per scenario.
    pub steps_per_scenario: usize,
    /// Directory the generated (and shrunk) specs land in.
    pub out: PathBuf,
    /// Per-step deadline override propagated to the runner (ms) — keep
    /// it small against apps whose failing actions must time out to
    /// fail (actionability waits are the honest failure path).
    pub timeout_ms: u64,
}

impl Default for FuzzOptions {
    fn default() -> Self {
        Self {
            seed: 42,
            scenarios: 8,
            steps_per_scenario: 4,
            out: PathBuf::from("guiwright-fuzz"),
            timeout_ms: 5000,
        }
    }
}

/// One shrunk failing scenario: the minimal step list that still
/// reproduces, and the spec file it was written to.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ShrunkFailure {
    /// The originating scenario name (`fuzz-<seed>-<n>`).
    pub scenario: String,
    /// The minimal reproducing steps (get/verb pairs, in order).
    pub steps: Vec<String>,
    /// Where the shrunk `gwtest/v1` spec was written.
    pub spec_path: PathBuf,
}

/// A campaign's outcome: counts the CLI prints, failures the exit code
/// rides.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct FuzzOutcome {
    /// Scenarios generated (== scenarios run).
    pub scenarios: usize,
    /// Scenarios that passed.
    pub passed: usize,
    /// Failing scenarios after shrink (empty = clean campaign).
    pub failures: Vec<ShrunkFailure>,
    /// The generated spec all scenarios were written to.
    pub spec_path: PathBuf,
}

#[derive(Debug, thiserror::Error)]
#[non_exhaustive]
pub enum FuzzError {
    #[error("fuzz: cannot attach to {target:?}: {source}")]
    Connect {
        target: ConnectTarget,
        #[source]
        source: GwpError,
    },
    #[error("fuzz: tree dump failed: {0}")]
    Dump(String),
    #[error("fuzz: the live tree has no actionable named nodes to generate from — nothing to fuzz")]
    NoActionableNodes,
    #[error("fuzz: writing {path}: {source}")]
    Io {
        path: PathBuf,
        #[source]
        source: std::io::Error,
    },
    #[error("fuzz: runner: {0}")]
    Runner(#[from] runner::RunnerError),
}

/// Roles a generated sequence may click (the semantic-action vocabulary
/// the A11y tree actually offers — §8.4's clickables).
const CLICKABLE_ROLES: &[&str] = &[
    "Button",
    "CheckBox",
    "RadioButton",
    "Switch",
    "Tab",
    "Link",
    "MenuItem",
];

/// Roles a generated sequence may fill (the `SetValue` vocabulary).
const FILLABLE_ROLES: &[&str] = &["TextInput"];

/// A node the generator can build a step pair for: named, and either
/// clickable or fillable. Names carrying the REPL chain binder (`>>`),
/// a newline, or nothing but whitespace cannot ride the command
/// grammar honestly and are skipped (the m94 reserved-word trade-off).
fn actionable(node: &SnapshotNodeV1) -> Option<String> {
    let name = node.name.as_deref()?.trim();
    if name.is_empty() || name.contains(">>") || name.contains('\n') {
        return None;
    }
    if CLICKABLE_ROLES.contains(&node.role.as_str()) || FILLABLE_ROLES.contains(&node.role.as_str())
    {
        Some(name.to_string())
    } else {
        None
    }
}

/// Quote one REPL argument (the tokenizer's quoted form): backslash and
/// quote escape, everything else verbatim.
fn quote(arg: &str) -> String {
    let mut out = String::with_capacity(arg.len() + 2);
    out.push('"');
    for ch in arg.chars() {
        if ch == '\\' || ch == '"' {
            out.push('\\');
        }
        out.push(ch);
    }
    out.push('"');
    out
}

/// Escape one TOML basic string (the spec writer's half of quoting).
fn toml_str(s: &str) -> String {
    let mut out = String::from("\"");
    for ch in s.chars() {
        match ch {
            '\\' => out.push_str("\\\\"),
            '"' => out.push_str("\\\""),
            _ => out.push(ch),
        }
    }
    out.push('"');
    out
}

/// xorshift64* — the campaign PRNG: dependency-free, deterministic
/// across platforms (integer-only arithmetic), replayable from the
/// seed alone.
struct Rng(u64);

impl Rng {
    fn next(&mut self) -> u64 {
        let mut x = self.0;
        x ^= x >> 12;
        x ^= x << 25;
        x ^= x >> 27;
        self.0 = x;
        x.wrapping_mul(0x2545_F491_4F6C_DD1D)
    }

    fn below(&mut self, bound: usize) -> usize {
        (self.next() % bound as u64) as usize
    }
}

/// Generate the campaign's scenarios from the actionable nodes: each
/// scenario is `steps_per_scenario` (get, verb) pairs drawn from the
/// seeded stream. Pure — the table the unit tests pin.
fn generate(
    nodes: &[SnapshotNodeV1],
    seed: u64,
    scenarios: usize,
    steps_per_scenario: usize,
) -> Vec<(String, Vec<String>)> {
    let pool: Vec<&SnapshotNodeV1> = nodes.iter().filter(|n| actionable(n).is_some()).collect();
    let mut rng = Rng(seed.max(1));
    let mut out = Vec::with_capacity(scenarios);
    for i in 0..scenarios {
        let mut steps = Vec::with_capacity(steps_per_scenario * 2);
        for _ in 0..steps_per_scenario {
            let node = pool[rng.below(pool.len())];
            let name = actionable(node).expect("pool membership");
            steps.push(format!("get role {} {}", node.role, quote(&name)));
            if FILLABLE_ROLES.contains(&node.role.as_str()) {
                steps.push(format!("fill {}", quote(&format!("fuzz-{seed}"))));
            } else if node.role == "CheckBox" || node.role == "Switch" {
                steps.push("check".to_string());
            } else {
                steps.push("click".to_string());
            }
        }
        out.push((format!("fuzz-{seed}-{i}"), steps));
    }
    out
}

/// Render one `gwtest/v1` spec file holding the given scenarios.
fn render_spec(scenarios: &[(String, Vec<String>)], timeout_ms: u64) -> String {
    let mut text = String::from("timeout_ms = ");
    text.push_str(&timeout_ms.to_string());
    text.push('\n');
    for (name, steps) in scenarios {
        text.push_str("\n[[scenario]]\nname = ");
        text.push_str(&toml_str(name));
        text.push_str("\nsteps = [\n");
        for step in steps {
            text.push_str("  ");
            text.push_str(&toml_str(step));
            text.push_str(",\n");
        }
        text.push_str("]\n");
    }
    text
}

fn write_spec(
    path: &std::path::Path,
    scenarios: &[(String, Vec<String>)],
    timeout_ms: u64,
) -> Result<(), FuzzError> {
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent).map_err(|source| FuzzError::Io {
            path: parent.to_path_buf(),
            source,
        })?;
    }
    std::fs::write(path, render_spec(scenarios, timeout_ms)).map_err(|source| FuzzError::Io {
        path: path.to_path_buf(),
        source,
    })
}

fn test_options(target: &ConnectTarget, timeout_ms: u64) -> TestOptions {
    TestOptions {
        target: Some(target.clone()),
        timeout_ms: Some(timeout_ms),
        ..Default::default()
    }
}

/// Run one scenario (name + steps) against the live target; true when
/// it fails. The shrink loop's oracle — every verdict is a real runner
/// execution over a fresh connection, never a cached guess.
async fn scenario_fails(
    target: &ConnectTarget,
    name: &str,
    steps: &[String],
    timeout_ms: u64,
) -> Result<bool, FuzzError> {
    let spec = Spec {
        target: None,
        timeout_ms: Some(timeout_ms),
        retries: Some(0),
        scenarios: vec![Scenario {
            name: name.to_string(),
            steps: steps.to_vec(),
            timeout_ms: None,
            retries: None,
        }],
    };
    let discovered = DiscoveredSpec {
        path: PathBuf::from("fuzz-shrink.spec.toml"),
        display: "fuzz-shrink.spec.toml".to_string(),
        spec,
    };
    let outcome = runner::run(vec![discovered], &test_options(target, timeout_ms), None).await?;
    Ok(outcome
        .report
        .scenarios
        .iter()
        .any(|r| r.name == name && r.status == crate::report::ScenarioStatus::Failed))
}

/// Greedy pair-deletion shrink: while removing one (get, verb) pair
/// still reproduces the failure, the pair goes. Deterministic (left
/// to right), and every accepted deletion is re-proven by a live run —
/// the shrunk spec is minimal w.r.t. single-pair removal, which is the
/// honest v0 claim.
async fn shrink(
    target: &ConnectTarget,
    name: &str,
    steps: &[String],
    timeout_ms: u64,
) -> Result<Vec<String>, FuzzError> {
    let mut current = steps.to_vec();
    let mut i = 0;
    while i + 1 < current.len() {
        let mut candidate = current.clone();
        candidate.remove(i + 1);
        candidate.remove(i);
        if candidate.is_empty() {
            i += 2;
            continue;
        }
        if scenario_fails(target, name, &candidate, timeout_ms).await? {
            current = candidate;
        } else {
            i += 2;
        }
    }
    Ok(current)
}

/// Run one fuzz campaign against a live session (see the module docs
/// for the loop). The generated spec always lands in `opts.out` —
/// failures or not — so a clean campaign still leaves replayable
/// artifacts; shrunk failures land beside it as
/// `fuzz-<scenario>.shrunk.spec.toml`.
pub async fn fuzz(target: &ConnectTarget, opts: &FuzzOptions) -> Result<FuzzOutcome, FuzzError> {
    // 1. Attach and read the live tree — generation feeds on facts.
    let mut conn = Connection::connect(target)
        .await
        .map_err(|source| FuzzError::Connect {
            target: target.clone(),
            source,
        })?;
    conn.handshake(AGENT)
        .await
        .map_err(|source| FuzzError::Connect {
            target: target.clone(),
            source,
        })?;
    let nodes = match conn
        .request(RequestV1::Snapshot(SnapshotV1::Full))
        .await
        .map_err(|e| FuzzError::Dump(e.to_string()))?
    {
        ResponseV1::TreeDump { nodes, .. } => nodes,
        other => return Err(FuzzError::Dump(format!("expected TreeDump, got {other:?}"))),
    };
    if nodes.iter().all(|n| actionable(n).is_none()) {
        return Err(FuzzError::NoActionableNodes);
    }
    drop(conn);

    // 2. Generate, write, run.
    let scenarios = generate(&nodes, opts.seed, opts.scenarios, opts.steps_per_scenario);
    let spec_path = opts.out.join("fuzz.spec.toml");
    write_spec(&spec_path, &scenarios, opts.timeout_ms)?;
    let discovered = runner::discover(std::slice::from_ref(&spec_path))?;
    let outcome = runner::run(discovered, &test_options(target, opts.timeout_ms), None).await?;
    let passed = outcome
        .report
        .scenarios
        .iter()
        .filter(|r| r.status == crate::report::ScenarioStatus::Passed)
        .count();

    // 3. Shrink every failure to its minimal reproducing spec.
    let mut failures = Vec::new();
    for record in &outcome.report.scenarios {
        if record.status != crate::report::ScenarioStatus::Failed {
            continue;
        }
        let Some((_, steps)) = scenarios.iter().find(|(name, _)| name == &record.name) else {
            continue;
        };
        let minimal = shrink(target, &record.name, steps, opts.timeout_ms).await?;
        let shrunk_path = opts.out.join(format!("{}.shrunk.spec.toml", record.name));
        write_spec(
            &shrunk_path,
            &[(record.name.clone(), minimal.clone())],
            opts.timeout_ms,
        )?;
        failures.push(ShrunkFailure {
            scenario: record.name.clone(),
            steps: minimal,
            spec_path: shrunk_path,
        });
    }

    Ok(FuzzOutcome {
        scenarios: scenarios.len(),
        passed,
        failures,
        spec_path,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use guiwright_proto::schema::NodeKeyV1;

    fn node(role: &str, name: Option<&str>) -> SnapshotNodeV1 {
        SnapshotNodeV1 {
            key: NodeKeyV1::Logical {
                adapter: "test".to_string(),
                id: 1,
            },
            role: role.to_string(),
            name: name.map(str::to_string),
            value: None,
            bounds: None,
            children: 0,
        }
    }

    fn fixture() -> Vec<SnapshotNodeV1> {
        vec![
            node("Window", Some("Demo")),
            node("Button", Some("Save")),
            node("Button", Some("Cancel changes")),
            node("TextInput", Some("Email")),
            node("CheckBox", Some("Dark mode")),
            node("StaticText", Some("Welcome")),
            node("Button", None),
            node("Button", Some("a >> b")),
        ]
    }

    #[test]
    fn generation_is_seeded_deterministic_and_actionable_only() {
        let nodes = fixture();
        let a = generate(&nodes, 7, 4, 3);
        let b = generate(&nodes, 7, 4, 3);
        assert_eq!(a, b, "same seed + same tree = same campaign");
        assert_eq!(a.len(), 4);
        for (name, steps) in &a {
            assert!(name.starts_with("fuzz-7-"), "{name}");
            assert_eq!(steps.len(), 6, "3 pairs per scenario: {steps:?}");
            for pair in steps.chunks(2) {
                assert!(pair[0].starts_with("get role "), "{}", pair[0]);
                // Only the actionable pool may be targeted: quoted names
                // ride verbatim, so an excluded name can never appear.
                for banned in ["\"Welcome\"", "\"a >> b\"", "Window"] {
                    assert!(!pair[0].contains(banned), "{} leaks {banned}", pair[0]);
                }
                assert!(
                    ["click", "check"].contains(&pair[1].as_str()) || pair[1].starts_with("fill "),
                    "{}",
                    pair[1]
                );
            }
        }
        // Multi-word names ride quoted (the tokenizer's form).
        let joined: String = a
            .iter()
            .flat_map(|(_, s)| s.clone())
            .collect::<Vec<_>>()
            .join("\n");
        assert!(
            joined.contains("\"Cancel changes\"") || !joined.contains("Cancel"),
            "{joined}"
        );
    }

    #[test]
    fn a_different_seed_draws_a_different_campaign() {
        let nodes = fixture();
        assert_ne!(generate(&nodes, 1, 4, 4), generate(&nodes, 2, 4, 4));
    }

    #[test]
    fn rendered_spec_parses_back_through_the_strict_grammar() {
        let nodes = fixture();
        let scenarios = generate(&nodes, 3, 3, 2);
        let text = render_spec(&scenarios, 250);
        let dir = tempfile::tempdir().expect("tmpdir");
        let path = dir.path().join("fuzz.spec.toml");
        std::fs::write(&path, &text).expect("write");
        let parsed = crate::spec::Spec::parse(path.to_str().expect("utf8 path"), &text)
            .expect("spec parses");
        assert_eq!(parsed.scenarios.len(), 3);
        assert_eq!(parsed.timeout_ms, Some(250));
        for (scenario, (_, steps)) in parsed.scenarios.iter().zip(&scenarios) {
            assert_eq!(&scenario.steps, steps);
        }
    }

    #[test]
    fn quoting_escapes_quotes_and_backslashes() {
        assert_eq!(
            quote("Save \"All\" \\ now"),
            "\"Save \\\"All\\\" \\\\ now\""
        );
        assert_eq!(toml_str("a\"b"), "\"a\\\"b\"");
    }
}
