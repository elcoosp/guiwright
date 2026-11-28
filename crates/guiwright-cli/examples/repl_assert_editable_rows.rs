//! The REPL editable-assertion rows (m28's deferred half's prompt face):
//! the client-seam editable/read-only assertions' interactive half —
//! `assert editable <get-args…> is editable|readonly` / `assert readonly
//! <get-args…>` riding the [`guiwright_proto::client::ClientConn`] seam
//! rows with the `timeout <ms>` budget, event-driven re-reads (no
//! polling), the M28 effective fact demanded as the one word the pair
//! speaks (a button answers read-only by the role rules — the flag is
//! never read alone), and the typed timeout naming the seam's state word
//! and the fact the last evaluation found.
//!
//! ```text
//! cargo run -p guiwright-cli --example repl_assert_editable_rows
//! # prints the editable fact asserted on entry (the Bio input answers
//! # `editable`, the flagged Serial input and the role-rule read-only
//! # buttons answer `readonly`), the read-only flip arriving on a
//! # scripted update (the wake-and-re-read loop), and the typed timeout
//! # naming `be editable` and the fact the last evaluation found
//! ```

use std::sync::{Arc, Mutex};
use std::time::Duration;

use accesskit::{NodeId, TreeUpdate};
use guiwright_cli::{ConnectTarget, Repl};
use guiwright_core::test_util::Fixture;
use guiwright_driver::mock::MockAdapter;

fn main() {
    // The app's UI "changes" a moment after attach (a real app would be
    // painting; the scripted adapter pushes the update onto the next
    // pump): the fixture's "Bio" input flips read-only, and the pending
    // readonly assertion below wakes on the tree event.
    let scripts: Arc<Mutex<Vec<TreeUpdate>>> = Arc::new(Mutex::new(Vec::new()));
    let scripts_for_push = Arc::clone(&scripts);
    std::thread::spawn(move || {
        std::thread::sleep(Duration::from_millis(250));
        if let Some(update) = Fixture::with_readonly().input_readonly_update(NodeId(12), true) {
            scripts_for_push.lock().expect("script lock").push(update);
        }
    });

    let dir = tempfile::tempdir().expect("demo tmpdir");
    let path = dir.path().join("repl-assert-editable.sock");

    let runtime = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .expect("demo runtime");
    runtime.block_on(async move {
        let handle = guiwright_driver::spawn_session_server_with(
            path.clone(),
            move || {
                MockAdapter::with_fixture(&Fixture::with_readonly()).with_shared_scripts(scripts)
            },
            guiwright_driver::ServerOptions {
                log_tail: true,
                ..guiwright_driver::ServerOptions::default()
            },
        )
        .expect("demo server binds");

        let mut repl = Repl::connect(&ConnectTarget::Uds(path))
            .await
            .expect("repl attaches");

        // The budget the assertions ride (the `timeout <ms>` row, m43's
        // rule): four seconds for the waitable conversation below.
        step(&mut repl, "timeout 4000").await;

        // The effective fact asserted on entry: the `Bio` input answers
        // `editable`, the satisfying row renders the m68 facts with the
        // editable fact named.
        step(&mut repl, "assert editable role TextInput Bio is editable").await;

        // The inverted word answers the flagged `Serial` input through
        // the same row kind (one kind, two words — the pair's spellings).
        step(
            &mut repl,
            "assert editable role TextInput Serial is readonly",
        )
        .await;

        // The pair-member spelling: the fact itself is the demand, the
        // role-rule read-only buttons answering without any flag (the
        // M28 rule — a button has no editable value).
        step(&mut repl, "assert readonly role TextInput Serial").await;
        step(&mut repl, "assert readonly role Button Save").await;

        // Pending until the scripted update lands: the assertion rides
        // the seam's wake loop — tree event, re-read, answered.
        step(&mut repl, "assert editable role TextInput Bio is readonly").await;

        // A spent budget prints the typed timeout — `be editable`, the
        // locator, the fact the last evaluation found — and the session
        // survives it (the debugging tool outlives its failures).
        step(&mut repl, "timeout 150").await;
        step(&mut repl, "assert editable role TextInput Bio is editable").await;
        step(&mut repl, "ping").await;

        // The conversation's end (the §7 lifecycle).
        step(&mut repl, "bye").await;

        handle.shutdown();
    });
}

/// One REPL step, rendered the way the interactive front-end prints it
/// (errors carry the `error:` prefix, events flush ahead of the answer).
async fn step(repl: &mut Repl, line: &str) {
    let outcome = repl.step(line).await;
    println!("> {line}");
    for line in &outcome.lines {
        println!("  {}", line.render());
    }
}
