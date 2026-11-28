//! The seam's editable/read-only assertions (m28's deferred half, the
//! m54/m59/m62/m73 pattern carried to the last uncovered kit assertion
//! family). The m28 record's honest list draws the line this pass pays:
//!
//! > "No wire domain / REPL row — the assertion vocabulary stays
//! > client-side by design (the standing deferred-half shape of the
//! > assertion milestones; the wire's `Resolve`/`Action` domains never
//! > carried `expect`)."
//!
//! The m54-family stream cashed that shape family by family — content
//! (m54), count (m59), identity (m62/m64), the state three (m73) — and
//! the editable/read-only pair is the one member it never reached. The
//! kit's `to_be_editable` / `to_be_readonly` rows (M28: the consumer's
//! effective read-only state — the AccessKit `read_only` flag, the role
//! rules, the unsupported roles) ride the appended
//! `DescribeAllEditable` / `DescribedAllEditable` domain (the m64
//! payload-reuse rule: the M68 row rides per match, the editable fact
//! beside it), and [`ClientConn::expect_editable`] /
//! [`ClientConn::expect_readonly`] compose the m54 wake loop over that
//! walk — a remote suite waits the effective state exactly like the
//! kit's assertions. Driven here over the in-process door with the
//! M28 read-only fixture and the shared-script channel standing in for
//! app-side UI changes.

use std::sync::{Arc, Mutex};
use std::time::Duration;

use accesskit::{NodeId, TreeUpdate};
use guiwright_core::test_util::Fixture;
use guiwright_driver::mock::MockAdapter;
use guiwright_driver::server::GwpServerHandle;
use guiwright_proto::client::ClientConn;
use guiwright_proto::duplex::DuplexConnect;
use guiwright_proto::schema::{SelectorV1, TextMatchV1};
use guiwright_proto::{DuplexClient, GwpError};

fn named_input(name: &str) -> SelectorV1 {
    SelectorV1::Role {
        role: "TextInput".into(),
        name: Some(TextMatchV1 {
            text: name.into(),
            exact: true,
            ignore_case: false,
        }),
    }
}

fn named_button(name: &str) -> SelectorV1 {
    SelectorV1::Role {
        role: "Button".into(),
        name: Some(TextMatchV1 {
            text: name.into(),
            exact: true,
            ignore_case: false,
        }),
    }
}

async fn connected(connect: &DuplexConnect) -> DuplexClient {
    let mut client = DuplexClient::connect(connect)
        .await
        .expect("client connects");
    client
        .handshake("wire-assert-editable-test/0.1")
        .await
        .expect("handshake");
    client
}

/// The M28 read-only fixture behind a shared script channel — the Bio
/// input is effectively editable, the Serial input carries the AccessKit
/// `read_only` flag, and the base's buttons are read-only by the role
/// rules; updates pushed from another thread land on the session's next
/// pump, exactly like app-side UI changes riding a real adapter (the
/// m42 scripted harness, restated at effective-state width).
fn spawn_scripted() -> (GwpServerHandle, DuplexConnect, Arc<Mutex<Vec<TreeUpdate>>>) {
    let scripts: Arc<Mutex<Vec<TreeUpdate>>> = Arc::new(Mutex::new(Vec::new()));
    let scripts_for_app = Arc::clone(&scripts);
    let (handle, connect) = GwpServerHandle::spawn_inprocess(
        move || {
            MockAdapter::with_fixture(&Fixture::with_readonly())
                .with_shared_scripts(scripts_for_app)
        },
        guiwright_driver::SeamRegistry::new(),
    )
    .expect("in-process server starts");
    (handle, connect, scripts)
}

/// The satisfying row is the dump-row handle (M11): node + generation
/// directly usable as the `Action` handle, the m73 rule carried over.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn expect_editable_is_satisfied_on_entry() {
    let (handle, connect, _scripts) = spawn_scripted();
    let mut client = connected(&connect).await;

    let row = client
        .expect_editable(named_input("Bio"), true, Duration::from_secs(1))
        .await
        .expect("Bio is editable from the start");
    assert!(row.editable, "the fact the satisfying row carries");
    assert_eq!(row.name.as_deref(), Some("Bio"));
    assert!(row.enabled, "the effective state rides the M68 row");
    assert_eq!(
        row.checked,
        guiwright_proto::schema::CheckedStateV1::NotCheckable
    );
    assert_eq!(row.role, "TextInput");

    handle.shutdown();
}

/// The flag arm: the AccessKit `read_only` flag decides — Serial carries
/// it from the start, so the readonly demand satisfies on entry and the
/// editable demand answers the typed timeout naming both sides.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn the_read_only_flag_decides_the_fact() {
    let (handle, connect, _scripts) = spawn_scripted();
    let mut client = connected(&connect).await;

    let row = client
        .expect_readonly(named_input("Serial"), Duration::from_secs(1))
        .await
        .expect("Serial carries the read_only flag from the start");
    assert!(!row.editable);
    assert_eq!(row.name.as_deref(), Some("Serial"));
    assert!(
        row.enabled,
        "read-only is the effective state, not the disabled flag"
    );

    let timed_out = client
        .expect_editable(named_input("Serial"), true, Duration::from_millis(300))
        .await
        .expect_err("the flagged input never reads editable");
    match timed_out {
        GwpError::WaitTimeout { state, last, .. } => {
            assert_eq!(state, "be editable");
            assert!(
                last.contains("false") && last.contains("true"),
                "the last evaluation names the fact and the demand: {last}"
            );
        }
        other => panic!("expected the typed WaitTimeout, got {other:?}"),
    }

    handle.shutdown();
}

/// The role-default arm: a button is read-only by the consumer's role
/// rules (`should_have_read_only_state_by_default`) — no flag, the
/// effective state still reads read-only (the M28 rule).
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_button_reads_read_only_by_the_role_rules() {
    let (handle, connect, _scripts) = spawn_scripted();
    let mut client = connected(&connect).await;

    let row = client
        .expect_readonly(named_button("Save"), Duration::from_secs(1))
        .await
        .expect("Save is read-only by the role rules");
    assert!(!row.editable);
    assert_eq!(row.role, "Button");

    handle.shutdown();
}

/// The flip: the app clears Serial's `read_only` flag a moment after
/// attach — the assertion evaluates (read-only — pending), subscribes,
/// and wakes on the pushed TreeChanged, event-driven, no polling (the
/// m54 loop's edges at effective-state width).
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn expect_editable_waits_for_the_flag_to_clear() {
    let (handle, connect, scripts) = spawn_scripted();
    let mut client = connected(&connect).await;

    let scripts_for_push = Arc::clone(&scripts);
    std::thread::spawn(move || {
        std::thread::sleep(Duration::from_millis(120));
        if let Some(update) = Fixture::with_readonly().input_readonly_update(NodeId(13), false) {
            scripts_for_push.lock().expect("script lock").push(update);
        }
    });

    let row = client
        .expect_editable(named_input("Serial"), true, Duration::from_secs(3))
        .await
        .expect("the flag clears inside the budget");
    assert!(row.editable);
    assert_eq!(row.name.as_deref(), Some("Serial"));

    handle.shutdown();
}

/// The set read (the m70 shape at effective-state width): one round trip
/// answers the effective fact per row, document order — Bio editable,
/// Serial read-only — the M68 row riding beside the fact.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn the_set_read_answers_the_effective_fact_per_row() {
    let (handle, connect, _scripts) = spawn_scripted();
    let mut client = connected(&connect).await;

    let inputs = SelectorV1::Role {
        role: "TextInput".into(),
        name: None,
    };
    let rows = client
        .describe_all_editable(inputs)
        .await
        .expect("the set read enumerates");
    assert_eq!(
        rows.len(),
        3,
        "the base's Email rides beside Bio and Serial, document order"
    );
    let facts: Vec<_> = rows
        .iter()
        .map(|row| (row.name.as_deref(), row.editable))
        .collect();
    assert_eq!(
        facts,
        vec![
            (Some("Email"), true),
            (Some("Bio"), true),
            (Some("Serial"), false),
        ],
        "the effective fact rides per row beside the M68 row"
    );

    handle.shutdown();
}

/// Absence stays waitable, never an error (the m54 empty-content rule's
/// shape): an empty set is pending until the budget expires, and the
/// typed timeout says so.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn an_empty_set_stays_pending_until_the_budget_expires() {
    let (handle, connect, _scripts) = spawn_scripted();
    let mut client = connected(&connect).await;

    let absent = SelectorV1::Role {
        role: "ComboBox".into(),
        name: None,
    };
    let timed_out = client
        .expect_editable(absent, true, Duration::from_millis(300))
        .await
        .expect_err("no combobox exists in the fixture");
    match timed_out {
        GwpError::WaitTimeout { last, .. } => {
            assert!(
                last.contains("no match yet"),
                "the empty set names its own pending: {last}"
            );
        }
        other => panic!("expected the typed WaitTimeout, got {other:?}"),
    }

    handle.shutdown();
}
