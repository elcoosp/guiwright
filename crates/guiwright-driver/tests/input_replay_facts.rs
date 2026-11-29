//! The §12 input-replay facts (the ghost cursor/keys' data half): the
//! driver's gesture synthesis and raw-input batches record **structured**
//! pointer/key facts into the archive's `events.ndjson` — one row per
//! input event, the detail string riding beside them for the events
//! panel. The viewer's ghost replay consumes the facts, never the human
//! strings.
//!
//! ```text
//! §12 "input replay overlay (ghost cursor/keys)"  (docs/architecture.md)
//! ```

use std::io::Read as _;

use guiwright_core::test_util::Fixture;
use guiwright_driver::mock::MockAdapter;
use guiwright_driver::server::GwpServerHandle;
use guiwright_proto::DuplexClient;
use guiwright_proto::client::ClientConn;
use guiwright_proto::schema::{GestureV1, PointerButtonV1, TraceOptsV1, TraceV1};

async fn connected(connect: &guiwright_proto::duplex::DuplexConnect) -> DuplexClient {
    let mut client = DuplexClient::connect(connect)
        .await
        .expect("client connects");
    client
        .handshake("wire-input-replay/0.1")
        .await
        .expect("handshake");
    client
}

fn spawn() -> (GwpServerHandle, guiwright_proto::duplex::DuplexConnect) {
    GwpServerHandle::spawn_inprocess(
        || MockAdapter::with_fixture(&Fixture::buttons()),
        guiwright_driver::SeamRegistry::new(),
    )
    .expect("in-process server starts")
}

/// Collect the archive's `events.ndjson` rows for assertions.
fn event_lines(path: &std::path::Path) -> Vec<serde_json::Value> {
    let zip = std::fs::File::open(path).expect("archive exists");
    let mut zip = zip::ZipArchive::new(zip).expect("zip opens");
    let mut row = zip.by_name("events.ndjson").expect("events row");
    let mut text = String::new();
    row.read_to_string(&mut text).expect("utf8");
    text.lines()
        .map(|l| serde_json::from_str(l).expect("ndjson"))
        .collect()
}

/// A click gesture records the pointer path the ghost replay draws: the
/// synthesized move/down/up land as fact rows at the click point, the
/// pressed flag naming the down/up halves.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_click_gesture_records_its_pointer_facts() {
    let (handle, connect) = spawn();
    let dir = tempfile::tempdir().expect("tmpdir");
    let mut client = connected(&connect).await;

    client
        .trace(TraceV1::Start(TraceOptsV1 {
            test: "click_facts".into(),
            dir: Some(dir.path().display().to_string()),
        }))
        .await
        .expect("the start acks");

    client
        .gesture(GestureV1::Click {
            x: 30.0,
            y: 40.0,
            button: PointerButtonV1::Primary,
            count: 1,
        })
        .await
        .expect("the click applies");

    let stopped = client.trace(TraceV1::Stop).await.expect("the stop");
    let file = match stopped {
        guiwright_proto::client::TraceReply::File(file) => file,
        other => panic!("expected the File arm, got {other:?}"),
    };

    let lines = event_lines(std::path::Path::new(&file.path));
    let pointers: Vec<&serde_json::Value> = lines
        .iter()
        .filter(|l| l.get("pointer").is_some())
        .collect();
    assert!(
        pointers.len() >= 3,
        "the synthesized move/down/up each carry facts: {pointers:?}"
    );
    let first = pointers[0]["pointer"].clone();
    assert_eq!(first["x"], 30.0);
    assert_eq!(first["y"], 40.0);
    let pressed: Vec<bool> = pointers
        .iter()
        .map(|l| l["pointer"]["pressed"].as_bool().expect("pressed flag"))
        .collect();
    assert!(
        pressed.contains(&true) && pressed.contains(&false),
        "the down/up halves ride their pressed flags: {pressed:?}"
    );

    handle.shutdown();
}

/// A key gesture records the key fact the ghost keycap renders.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_key_gesture_records_its_key_fact() {
    let (handle, connect) = spawn();
    let dir = tempfile::tempdir().expect("tmpdir");
    let mut client = connected(&connect).await;

    client
        .trace(TraceV1::Start(TraceOptsV1 {
            test: "key_facts".into(),
            dir: Some(dir.path().display().to_string()),
        }))
        .await
        .expect("the start acks");

    client
        .gesture(GestureV1::Key {
            key: "Enter".into(),
            modifiers: vec![],
        })
        .await
        .expect("the press applies");

    let stopped = client.trace(TraceV1::Stop).await.expect("the stop");
    let file = match stopped {
        guiwright_proto::client::TraceReply::File(file) => file,
        other => panic!("expected the File arm, got {other:?}"),
    };

    let lines = event_lines(std::path::Path::new(&file.path));
    let keys: Vec<&serde_json::Value> = lines.iter().filter(|l| l.get("key").is_some()).collect();
    assert!(
        !keys.is_empty(),
        "the press lands a key fact row: {lines:?}"
    );
    assert_eq!(keys[0]["key"]["key"], "Enter");

    handle.shutdown();
}
