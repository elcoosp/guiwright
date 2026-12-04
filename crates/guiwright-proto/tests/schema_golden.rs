//! Golden pin for the published GWP schema (`guiwright_proto::schemadoc`,
//! §16 "schema-published"). The document is the reviewed contract that
//! other-language clients implement; this test fails the build on any
//! drift — reorders, renames, payload-shape edits — not just on appends.
//!
//! Bless after an intentional schema change:
//!
//! ```text
//! GUIWRIGHT_BLESS=1 cargo test -p guiwright-proto --test schema_golden
//! ```
//!
//! (same env-var flow as the screenshot baselines, §10; a `GUIWRIGHT_BLESS=1`
//! run under cargo-nextest refuses to write — the per-test process fan-out
//! would race the fixed repo path — so bless via plain `cargo test`), then re-publish
//! the copy the TypeScript client vendors: copy the printed path's file to
//! `clients/typescript/gwp-schema.json`.

mod common;

use guiwright_proto::schema::{ClockV1, EventKindV1, InspectV1, MockV1, SnapshotV1, SubscribeV1};
use guiwright_proto::{RequestV1, ResponseV1, schemadoc::gwp_schema_json};

const GOLDEN_PATH: &str = concat!(env!("CARGO_MANIFEST_DIR"), "/tests/schema-golden.json");

/// The hand-authored variant tables in `schemadoc` must track the real
/// enums: counts first (a new variant forces both sides to move), then the
/// golden file pins names, order and payloads byte-for-byte.
#[test]
fn published_schema_matches_the_wire_enums() {
    let doc = gwp_schema_json();

    let count = |key: &str| -> usize {
        doc[key]
            .as_array()
            .unwrap_or_else(|| panic!("{key} table missing"))
            .len()
    };
    assert_eq!(count("requests"), request_variants(), "requests table");
    assert_eq!(count("responses"), response_variants(), "responses table");
    assert_eq!(count("events"), 4, "events table");

    let domains = &doc["domains"];
    assert_eq!(
        domains["clock"]["variants"].as_array().unwrap().len(),
        clock_variants()
    );
    assert_eq!(
        domains["mock"]["variants"].as_array().unwrap().len(),
        mock_variants()
    );
    // The M8 overlay half of the Inspect domain rides the published table
    // too (exhaustive probe, not a hardcoded count — the pre-M12 hole).
    assert_eq!(
        domains["inspect"]["variants"].as_array().unwrap().len(),
        inspect_variants()
    );
    assert_eq!(domains["video"]["variants"].as_array().unwrap().len(), 2);
    assert_eq!(domains["trace"]["variants"].as_array().unwrap().len(), 2);
    assert_eq!(domains["window"]["variants"].as_array().unwrap().len(), 2);
    assert_eq!(domains["gesture"]["variants"].as_array().unwrap().len(), 5);
    assert_eq!(
        domains["screenshot"]["variants"].as_array().unwrap().len(),
        screenshot_variants()
    );
    assert_eq!(
        domains["snapshot"]["variants"].as_array().unwrap().len(),
        snapshot_variants()
    );
    assert_eq!(
        domains["subscribe"]["variants"].as_array().unwrap().len(),
        subscribe_variants()
    );
    assert_eq!(
        domains["event_kind"]["variants"].as_array().unwrap().len(),
        event_kind_variants()
    );

    // Wire indices are exactly the enum positions: spot-check the ends of
    // both request/response tables (the append-only frontier).
    assert_eq!(doc["requests"][9]["name"], "Bye");
    assert_eq!(doc["requests"][10]["name"], "Video");
    assert_eq!(doc["requests"][11]["name"], "Window");
    assert_eq!(doc["requests"][12]["name"], "Gesture");
    assert_eq!(doc["requests"][13]["name"], "Screenshot");
    assert_eq!(doc["requests"][14]["name"], "Snapshot");
    assert_eq!(doc["requests"][15]["name"], "Subscribe");
    assert_eq!(doc["requests"][16]["name"], "ResolveAll");
    assert_eq!(doc["requests"][22]["name"], "DescribeIdentityState");
    // The m70 frontier: the state facts' set-width read appends after the
    // m68 handle-width row, reusing the DescribeAll payload.
    assert_eq!(doc["requests"][23]["name"], "DescribeAllIdentityState");
    assert_eq!(doc["responses"][10]["name"], "Bye");
    assert_eq!(doc["responses"][11]["name"], "VideoFile");
    assert_eq!(doc["responses"][12]["name"], "Windows");
    assert_eq!(doc["responses"][13]["name"], "WindowUsed");
    assert_eq!(doc["responses"][14]["name"], "GestureDone");
    assert_eq!(doc["responses"][15]["name"], "Shot");
    assert_eq!(doc["responses"][16]["name"], "TreeDump");
    assert_eq!(doc["responses"][17]["name"], "Event");
    assert_eq!(doc["responses"][18]["name"], "Subscribed");
    assert_eq!(doc["responses"][19]["name"], "ResolvedAll");
    assert_eq!(doc["responses"][25]["name"], "DescribedIdentityState");
    // The m70 frontier reply: the M68 row per match, document order.
    assert_eq!(doc["responses"][26]["name"], "DescribedAllIdentityState");
    // The m97 frontier: the trace domain appends after the describe
    // family — the archive-control Start/Stop arms the M18 Attach arm
    // completes, the `TraceFile` reply carrying the finalized archive.
    assert_eq!(doc["requests"][24]["name"], "Trace");
    assert_eq!(doc["responses"][27]["name"], "TraceFile");

    // The M68 checked vocabulary is its own published domain table (the
    // m67 record's named gap closed as a four-way word).
    assert_eq!(
        domains["checked_state"]["variants"]
            .as_array()
            .unwrap()
            .len(),
        checked_state_variants()
    );

    // The error-code table is flat on the wire: appending UnknownWindow
    // keeps the pre-M6 codes byte-identical.
    assert_eq!(
        doc["error_codes"]
            .as_array()
            .unwrap()
            .last()
            .unwrap()
            .as_str()
            .unwrap(),
        "UnknownWindow"
    );
}

/// Exhaustive matches: adding a variant anywhere below fails compilation
/// here and forces the schemadoc tables + golden to move with the wire.
fn response_variants() -> usize {
    let probe = |r: ResponseV1| match r {
        ResponseV1::Welcome { .. }
        | ResponseV1::Pong
        | ResponseV1::TreeSnapshot { .. }
        | ResponseV1::Resolved { .. }
        | ResponseV1::ActionDone { .. }
        | ResponseV1::InputQueued { .. }
        | ResponseV1::ClockState { .. }
        | ResponseV1::MockDone { .. }
        | ResponseV1::Codegen { .. }
        | ResponseV1::Error { .. }
        | ResponseV1::Bye
        | ResponseV1::VideoFile { .. }
        | ResponseV1::Windows { .. }
        | ResponseV1::WindowUsed { .. }
        | ResponseV1::GestureDone { .. }
        | ResponseV1::Shot { .. }
        | ResponseV1::TreeDump { .. }
        | ResponseV1::Event(_)
        | ResponseV1::Subscribed { .. }
        | ResponseV1::ResolvedAll { .. }
        | ResponseV1::HitTest { .. }
        | ResponseV1::Described(_)
        | ResponseV1::DescribedAll { .. }
        | ResponseV1::DescribedAllIdentity { .. }
        | ResponseV1::DescribedIdentity(_)
        | ResponseV1::DescribedIdentityState(_)
        | ResponseV1::DescribedAllIdentityState { .. }
        | ResponseV1::TraceFile { .. }
        | ResponseV1::DescribedAllEditable { .. } => 29usize,
    };
    probe(ResponseV1::Pong)
}

fn request_variants() -> usize {
    26 + match RequestV1::Ping {
        RequestV1::Hello { .. }
        | RequestV1::Ping
        | RequestV1::TreeSnapshot
        | RequestV1::Resolve { .. }
        | RequestV1::Action { .. }
        | RequestV1::Input { .. }
        | RequestV1::Clock(_)
        | RequestV1::Mock(_)
        | RequestV1::Inspect(_)
        | RequestV1::Bye
        | RequestV1::Video(_)
        | RequestV1::Window(_)
        | RequestV1::Gesture(_)
        | RequestV1::Screenshot(_)
        | RequestV1::Snapshot(_)
        | RequestV1::Subscribe(_)
        | RequestV1::ResolveAll { .. }
        | RequestV1::HitTest { .. }
        | RequestV1::Describe(_)
        | RequestV1::DescribeAll(_)
        | RequestV1::DescribeAllIdentity(_)
        | RequestV1::DescribeIdentity(_)
        | RequestV1::DescribeIdentityState(_)
        | RequestV1::DescribeAllIdentityState(_)
        | RequestV1::DescribeAllEditable(_)
        | RequestV1::Trace(_) => 0,
    }
}

fn inspect_variants() -> usize {
    let probe = |i: InspectV1| match i {
        InspectV1::StartRecording
        | InspectV1::StopRecording
        | InspectV1::EnableOverlay
        | InspectV1::DisableOverlay
        | InspectV1::Highlight { .. } => 5usize,
    };
    probe(InspectV1::StartRecording)
}

fn subscribe_variants() -> usize {
    let probe = |s: SubscribeV1| match s {
        SubscribeV1::On { .. } | SubscribeV1::Off | SubscribeV1::Resume { .. } => 3usize,
    };
    probe(SubscribeV1::Off)
}

fn event_kind_variants() -> usize {
    let probe = |k: EventKindV1| match k {
        EventKindV1::TreeChanged
        | EventKindV1::FramePresented
        | EventKindV1::Log
        | EventKindV1::StateChange => 4usize,
    };
    probe(EventKindV1::StateChange)
}

fn checked_state_variants() -> usize {
    use guiwright_proto::schema::CheckedStateV1;
    let probe = |c: CheckedStateV1| match c {
        CheckedStateV1::NotCheckable
        | CheckedStateV1::Unchecked
        | CheckedStateV1::Checked
        | CheckedStateV1::Mixed => 4usize,
    };
    probe(CheckedStateV1::Mixed)
}

fn screenshot_variants() -> usize {
    use guiwright_proto::schema::ScreenshotV1;
    let probe = |s: ScreenshotV1| match s {
        ScreenshotV1::Window | ScreenshotV1::Element { .. } => 2usize,
    };
    probe(ScreenshotV1::Window)
}

fn snapshot_variants() -> usize {
    let probe = |s: SnapshotV1| match s {
        SnapshotV1::Full | SnapshotV1::Filtered { .. } => 2usize,
    };
    probe(SnapshotV1::Full)
}

fn clock_variants() -> usize {
    let probe = |c: ClockV1| match c {
        ClockV1::InstallVirtual
        | ClockV1::FastForward { .. }
        | ClockV1::RunFor { .. }
        | ClockV1::Pause
        | ClockV1::Resume
        | ClockV1::SetTime { .. }
        | ClockV1::State => 7usize,
    };
    probe(ClockV1::State)
}

fn mock_variants() -> usize {
    let probe = |m: MockV1| match m {
        MockV1::InstallSeam { .. }
        | MockV1::Clear { .. }
        | MockV1::ResetState { .. }
        | MockV1::Call { .. } => 4usize,
    };
    probe(MockV1::Clear { id: String::new() })
}

/// The full document is pinned byte-for-byte against the committed golden.
#[test]
fn gwp_schema_json_matches_golden() {
    let doc = serde_json::to_string_pretty(&gwp_schema_json()).expect("pretty json") + "\n";

    if common::bless_write_permitted(
        std::env::var("GUIWRIGHT_BLESS").ok().as_deref(),
        std::env::var("NEXTEST").ok().as_deref(),
    ) {
        std::fs::write(GOLDEN_PATH, &doc).expect("write golden");
        eprintln!("blessed: {GOLDEN_PATH}");
        return;
    }

    let golden = std::fs::read_to_string(GOLDEN_PATH).unwrap_or_else(|e| {
        panic!("golden missing at {GOLDEN_PATH} (run with GUIWRIGHT_BLESS=1): {e}")
    });
    // Normalize CRLF: a windows checkout (git autocrlf) stores the golden
    // with `\r\n`, while `to_string_pretty` always emits `\n`.
    let golden = golden.replace("\r\n", "\n");
    assert_eq!(
        doc, golden,
        "published GWP schema drifted from the golden; if intentional, re-run with GUIWRIGHT_BLESS=1 and re-vendor clients/typescript/gwp-schema.json"
    );
}
