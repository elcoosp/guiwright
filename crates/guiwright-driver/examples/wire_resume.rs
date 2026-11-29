//! The §7 resume vocabulary consumer (the m18 record's remaining-gaps
//! list — *"the session-side resume vocabulary (a `Subscribe` replay
//! cursor) stays a §7 follow-on"*, shipped as `SubscribeV1::Resume`):
//! a reconnecting viewer re-attaches with the seqs its previous
//! connection last saw, and the session replays the *position* past the
//! cursor — one coalesced event, never the missed history (§15.6). A
//! cursor already naming the current position replays nothing, so the
//! re-attach skips the re-dump it used to bill unconditionally.
//!
//! ```text
//! cargo run -p guiwright-driver --example wire_resume
//! # prints the first feed's cursor, the replayed position and the live
//! # stream that follows it
//! ```
//!
//! The app side scripts tree diffs through the shared-script channel —
//! the mock adapter's stand-in for "a real app mutated its UI while no
//! viewer was attached". The same conversation works over TCP and from
//! any other-language client speaking `SubscribeV1::Resume`.

use std::sync::{Arc, Mutex};
use std::time::Duration;

use accesskit::{Node, NodeId, Role, TreeUpdate};
use guiwright_core::test_util::Fixture;
use guiwright_driver::mock::MockAdapter;
use guiwright_driver::spawn_session_server;
use guiwright_proto::schema::{
    EventKindV1, EventV1, GwpEvent, RequestV1, ResponseV1, ResumeCursorV1, SubscribeV1,
};
use guiwright_proto::uds::Client;

/// One scripted rename: the Save button's label moves to the next
/// version — the tree diff the session publishes as a `TreeChanged`.
fn rename_save(version: u32) -> TreeUpdate {
    let mut save = Node::new(Role::Button);
    save.set_label(format!("Save (v{version})"));
    save.set_bounds(accesskit::Rect {
        x0: 16.0,
        y0: 16.0,
        x1: 136.0,
        y1: 48.0,
    });
    TreeUpdate {
        nodes: vec![(NodeId(2), save)],
        tree: None,
        tree_id: accesskit::TreeId::ROOT,
        focus: accesskit::NodeId(2),
    }
}

async fn next_tree_seq(client: &mut Client, what: &str) -> u64 {
    let event = tokio::time::timeout(Duration::from_secs(5), client.next_event())
        .await
        .unwrap_or_else(|_| panic!("{what}: timed out"))
        .unwrap_or_else(|e| panic!("{what}: event frame failed: {e:?}"));
    let GwpEvent::V1(EventV1::TreeChanged { seq }) = event else {
        panic!("{what}: expected a tree event, got {event:?}");
    };
    seq
}

fn main() {
    let socket =
        std::env::temp_dir().join(format!("guiwright-resume-demo-{}.sock", std::process::id()));
    let _ = std::fs::remove_file(&socket);
    let scripts: Arc<Mutex<Vec<TreeUpdate>>> = Arc::new(Mutex::new(Vec::new()));

    let runtime = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .expect("demo runtime");
    runtime.block_on(async move {
        let scripts_for_session = Arc::clone(&scripts);
        let handle = spawn_session_server(socket.clone(), move || {
            MockAdapter::with_fixture(&Fixture::buttons())
                .with_shared_scripts(Arc::clone(&scripts_for_session))
        })
        .expect("server binds");

        // --- Feed one: subscribe, see one change, disconnect. The seq it
        // saw is the cursor its successor resumes from — the m18 shape
        // ("the feed is one-shot per connection").
        let mut client = Client::connect(&socket)
            .await
            .expect("first client connects");
        let adapter = client
            .handshake("wire-resume-demo/0.1")
            .await
            .expect("handshake");
        println!("attached to {} ({})", adapter.name, adapter.framework);
        client
            .subscribe(&[EventKindV1::TreeChanged])
            .await
            .expect("subscribe");
        scripts.lock().expect("script lock").push(rename_save(1));
        let seen = next_tree_seq(&mut client, "the first feed's change").await;
        println!("first feed saw tree_changed seq={seen} — disconnecting");
        let cursor = ResumeCursorV1 {
            tree_seq: seen,
            frame_seq: 0,
        };
        drop(client);

        // --- The app moves on while nobody is attached: the change the
        // reconnecting viewer missed. (The pause lets the session's pump
        // apply it — the replay is the position, not the missed event.)
        std::thread::sleep(Duration::from_millis(120));
        scripts.lock().expect("script lock").push(rename_save(2));
        std::thread::sleep(Duration::from_millis(120));

        // --- Feed two: resume from the cursor. The session answers with
        // the coalesced current position pushed ahead of the ack, then
        // the live stream continues — no re-dump, no polling.
        let mut client = Client::connect(&socket)
            .await
            .expect("second client connects");
        client
            .handshake("wire-resume-demo/0.1")
            .await
            .expect("handshake");
        let ack = client
            .request(RequestV1::Subscribe(SubscribeV1::Resume {
                kinds: vec![EventKindV1::TreeChanged],
                cursor,
            }))
            .await
            .expect("resume subscribes");
        let ResponseV1::Subscribed { kinds } = ack else {
            panic!("expected the Subscribed ack, got {ack:?}");
        };
        println!(
            "resumed from cursor tree_seq={} (kinds {kinds:?})",
            cursor.tree_seq
        );

        let replayed = next_tree_seq(&mut client, "the replayed position").await;
        println!(
            "replayed position: tree_changed seq={replayed} (past the cursor: {})",
            replayed > cursor.tree_seq
        );

        scripts.lock().expect("script lock").push(rename_save(3));
        let live = next_tree_seq(&mut client, "the live stream").await;
        println!("live stream continues: tree_changed seq={live}");

        let _ = client.request(RequestV1::Bye).await;
        handle.shutdown();
    });
}
