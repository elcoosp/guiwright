//! The effective read-only fact at set width (m28's deferred half — the
//! m54-family pattern's last uncovered assertion family): the m28
//! record's honest list drew the line — "No wire domain / REPL row — the
//! assertion vocabulary stays client-side by design (the standing
//! deferred-half shape of the assertion milestones)" — and the
//! m54/m59/m62/m73 stream cashed that shape for content, count, identity
//! and the state three. This demo closes the family: the appended
//! `DescribeAllEditable` / `DescribedAllEditable` domain answers the
//! kit's `to_be_editable` / `to_be_readonly` fact (the AccessKit
//! `read_only` flag, the role rules and the unsupported-roles set folded
//! into one boolean) beside the M68 identity-state row, and
//! [`ClientConn::expect_editable`] / [`ClientConn::expect_readonly`]
//! wait it over the m54 wake loop.
//!
//! ```text
//! cargo run -p guiwright-driver --example wire_client_editable
//! # prints the input walk answering the effective fact per row in
//! # document order (Bio editable, Serial read-only by the flag), the
//! # role-default arm (a button reads read-only with no flag), and the
//! # waitable assertions answering over the in-process door
//! ```

use guiwright_core::test_util::Fixture;
use guiwright_driver::mock::MockAdapter;
use guiwright_driver::server::GwpServerHandle;
use guiwright_proto::DuplexClient;
use guiwright_proto::client::ClientConn;
use guiwright_proto::schema::{SelectorV1, TextMatchV1};
use std::time::Duration;

/// One named row of one role — a narrowed set whose head is that row
/// alone (the m68 demo's shape, at effective-state width).
fn named_row(role: &str, name: &str) -> SelectorV1 {
    SelectorV1::Role {
        role: role.into(),
        name: Some(TextMatchV1 {
            text: name.into(),
            exact: true,
            ignore_case: false,
        }),
    }
}

fn main() {
    let runtime = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .expect("demo runtime");
    runtime.block_on(async move {
        let (handle, connect) = GwpServerHandle::spawn_inprocess(
            || MockAdapter::with_fixture(&Fixture::with_readonly()),
            guiwright_driver::SeamRegistry::new(),
        )
        .expect("in-process server starts");

        let mut client = DuplexClient::connect(&connect)
            .await
            .expect("client connects");
        client
            .handshake("wire-client-editable-demo/0.1")
            .await
            .expect("handshake");

        // The whole text-input match set rides one round trip, document
        // order — the M68 row plus the effective editable fact per match
        // (the base's Email beside the M28 read-only pair).
        let rows = client
            .describe_all_editable(SelectorV1::Role {
                role: "TextInput".into(),
                name: None,
            })
            .await
            .expect("the set read enumerates");
        println!(
            "describe_all_editable(TextInput) — {} rows, document order:",
            rows.len()
        );
        for row in &rows {
            println!(
                "  {} {:?} editable {} enabled {}",
                row.role,
                row.name.as_deref().unwrap_or_default(),
                row.editable,
                row.enabled
            );
        }

        // The role-default arm: a button carries no read_only flag and
        // still reads read-only — the consumer's role rules decide (the
        // M28 rule), the demand never the raw flag alone.
        let rows = client
            .describe_all_editable(named_row("Button", "Save"))
            .await
            .expect("the set read enumerates");
        let row = rows.first().expect("the button resolves");
        println!(
            "describe_all_editable(Save) — editable {} (read-only by the role rules)",
            row.editable
        );

        // The waitable assertions: the kit's to_be_editable /
        // to_be_readonly vocabulary over the door — the m54 wake loop
        // composed over the appended walk, the satisfying M68 row
        // handed back as the dump-row handle (the m73 rule).
        let row = client
            .expect_editable(named_row("TextInput", "Bio"), true, Duration::from_secs(2))
            .await
            .expect("Bio is editable from the start");
        println!(
            "expect_editable(Bio) — satisfied at generation {} (editable {})",
            row.generation, row.editable
        );
        let row = client
            .expect_readonly(named_row("TextInput", "Serial"), Duration::from_secs(2))
            .await
            .expect("Serial carries the read_only flag from the start");
        println!(
            "expect_readonly(Serial) — satisfied at generation {} (editable {})",
            row.generation, row.editable
        );

        // An empty set answers with an empty list — the set read is
        // total, never an error (the m30 rule).
        let rows = client
            .describe_all_editable(named_row("CheckBox", "No such toggle"))
            .await
            .expect("the set read answers");
        println!(
            "describe_all_editable(no match) — {} rows (the honest empty list)",
            rows.len()
        );

        handle.shutdown();
    });
}
