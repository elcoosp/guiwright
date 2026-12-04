//! End-to-end REPL conversations over real sockets (architecture §13
//! interactive session + §16 v0.4 REPL row). The M2 pattern repeats: the
//! framework-free mock adapter + a real socket is the launch-mode
//! contract — the same commands drive every adapter, GPUI included.
//!
//! The UDS test walks the full command surface (locators → actions →
//! clock → mock seams → codegen → errors → bye); the TCP test asserts
//! transport parity on the same conversation; the video test exercises
//! the §10 domain end-to-end.

#![cfg(unix)]

use std::sync::{Arc, Mutex};
use std::time::Duration;

use accesskit::TreeUpdate;
use guiwright_cli::{ConnectTarget, Line, Repl};
use guiwright_core::test_util::{Fixture, MultiWindowFixture};
use guiwright_driver::mock::MockAdapter;
use guiwright_driver::server::GwpServerHandle;
use guiwright_driver::spawn_session_server;

fn socket_path(tag: &str) -> std::path::PathBuf {
    let dir = Box::leak(Box::new(tempfile::tempdir().expect("tmpdir")));
    dir.path().join(tag)
}

/// Rendered output of one step (what the front-end would print).
fn rendered(outcome: &guiwright_cli::StepOutcome) -> Vec<String> {
    outcome
        .lines
        .iter()
        .map(guiwright_cli::Line::render)
        .collect()
}

fn ok_line(outcome: &guiwright_cli::StepOutcome) -> &str {
    match outcome.lines.first() {
        Some(Line::Ok(text)) => text,
        other => panic!("expected an ok line first, got {other:?}"),
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn full_repl_session_over_uds() {
    #[derive(Debug, Default)]
    struct ReplState {
        rows: usize,
        fixture: Option<String>,
    }
    let mut seams = guiwright_driver::SeamRegistry::new();
    seams.register("reset_state", |ctx, scope| {
        let state = ctx
            .downcast_mut::<ReplState>()
            .ok_or("wrong runner context type")?;
        state.rows = 0;
        state.fixture = Some(scope.to_string());
        Ok(format!("state reset to {scope}"))
    });
    seams.register("seed_users", |ctx, _scope| {
        let state = ctx
            .downcast_mut::<ReplState>()
            .ok_or("wrong runner context type")?;
        state.rows = 3;
        Ok("3 users seeded".into())
    });

    let path = socket_path("repl-uds.sock");
    let handle = GwpServerHandle::spawn_with_seams(
        path.clone(),
        || {
            MockAdapter::with_fixture(&Fixture::buttons()).with_state(ReplState {
                rows: 9,
                fixture: None,
            })
        },
        seams,
    )
    .expect("server binds");

    // Attach + handshake (§7): the adapter identity rides `Welcome`.
    let mut repl = Repl::connect(&ConnectTarget::Uds(path))
        .await
        .expect("repl attaches");
    assert_eq!(repl.adapter().name, "mock");
    assert_eq!(repl.adapter().framework, "fixture");

    // Blank lines and comments produce no output.
    let empty = repl.step("   ").await;
    assert_eq!(empty.lines.len(), 0);
    let comment = repl.step("# a comment").await;
    assert_eq!(comment.lines.len(), 0);

    // Liveness.
    assert_eq!(rendered(&repl.step("ping").await), vec!["pong"]);

    // Snapshot: the fixture tree settled at attach (§6.3).
    let snapshot = repl.step("snapshot").await;
    assert_eq!(snapshot.lines.len(), 1);
    let line = ok_line(&snapshot);
    assert!(line.ends_with("8 nodes"), "{line}");
    assert!(line.starts_with("tree @"), "{line}");

    // Unknown commands are single error lines; the session survives.
    let unknown = repl.step("frobnicate").await;
    assert_eq!(
        rendered(&unknown),
        vec!["error: unknown command `frobnicate` — type `help` for the command list"]
    );
    assert_eq!(rendered(&repl.step("ping").await), vec!["pong"]);

    // Actions before a resolve fail with a hint, not a panic.
    let no_node = repl.step("hover").await;
    assert_eq!(
        rendered(&no_node),
        vec!["error: no node resolved — run `get …` first"]
    );

    // Locator + action surface (§8/§15.4), clock + mock domains (§14).
    locator_and_action_surface(&mut repl).await;
    clock_and_mock_domains(&mut repl).await;

    // Codegen recording (§13, M4 + the §13-over-§9 gesture vocabulary).
    codegen_recording(&mut repl).await;

    // Timeout path (§8.2): a short deadline surfaces the server-side
    // auto-wait failure as one error line.
    let _ = repl.step("timeout 100").await;
    let missing = repl.step("get testid does-not-exist").await;
    assert_eq!(missing.lines.len(), 1);
    assert!(
        rendered(&missing)[0].starts_with("error: timeout:"),
        "{:?}",
        rendered(&missing)
    );

    // Inspector overlay session (§13, M8): enable, highlight, clear, off
    // (after the short timeout so the missing-node strict failure is fast).
    inspect_overlay_session(&mut repl).await;

    // Malformed arguments are single error lines.
    assert_eq!(
        rendered(&repl.step("clock ff").await),
        vec!["error: a millisecond value is required"]
    );
    assert_eq!(
        rendered(&repl.step("clock ff soon").await),
        vec!["error: not a millisecond value: soon"]
    );
    assert_eq!(
        rendered(&repl.step("get frob x").await),
        vec!["error: unknown locator `frob` — role | text | label | testid | value"]
    );
    assert_eq!(
        rendered(&repl.step(r#"fill "unterminated"#).await),
        vec!["error: unterminated quoted argument"]
    );

    // Clean close (§7 `Bye`).
    let bye = repl.step("bye").await;
    assert_eq!(rendered(&bye), vec!["session closed"]);
    assert!(bye.exit, "bye requests the loop exit");

    handle.shutdown();
}

/// Transport parity (§7): the same conversation over TCP.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn repl_conversation_over_tcp() {
    let handle = GwpServerHandle::spawn_tcp(
        std::net::SocketAddr::from(([127, 0, 0, 1], 0)),
        || MockAdapter::with_fixture(&Fixture::buttons()),
        guiwright_driver::SeamRegistry::new(),
    )
    .expect("tcp server binds");
    let addr = match handle.endpoint() {
        guiwright_driver::server::Endpoint::Tcp(addr) => *addr,
        guiwright_driver::server::Endpoint::Uds(_)
        | guiwright_driver::server::Endpoint::Ws(_)
        | guiwright_driver::server::Endpoint::InProcess => panic!("expected TCP endpoint"),
    };

    let mut repl = Repl::connect(&ConnectTarget::Tcp(addr.to_string()))
        .await
        .expect("repl attaches over tcp");
    assert_eq!(repl.adapter().name, "mock");

    assert_eq!(rendered(&repl.step("ping").await), vec!["pong"]);
    assert!(ok_line(&repl.step("snapshot").await).ends_with("8 nodes"));
    assert_eq!(
        ok_line(&repl.step("get role button Save").await),
        "resolved Button \"Save\" (generation 0) rect=[16,16 → 136,48]"
    );
    let click = repl.step("click").await;
    assert!(
        ok_line(&click).starts_with(r#"Button "Save": clicked (frame "#),
        "{:?}",
        rendered(&click)
    );
    let bye = repl.step("exit").await;
    assert!(bye.exit);

    handle.shutdown();
}

/// Transport parity (§7, M15): the same conversation over WebSocket — the
/// RFC 6455 door the REPL reaches with `--ws ws://host:port`.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn repl_conversation_over_ws() {
    let handle = GwpServerHandle::spawn_ws(
        std::net::SocketAddr::from(([127, 0, 0, 1], 0)),
        || MockAdapter::with_fixture(&Fixture::buttons()),
        guiwright_driver::SeamRegistry::new(),
    )
    .expect("ws server binds");
    let addr = match handle.endpoint() {
        guiwright_driver::server::Endpoint::Ws(addr) => *addr,
        other => panic!("expected WS endpoint, got {other:?}"),
    };

    let mut repl = Repl::connect(&ConnectTarget::Ws(addr.to_string()))
        .await
        .expect("repl attaches over ws");
    assert_eq!(repl.adapter().name, "mock");

    assert_eq!(rendered(&repl.step("ping").await), vec!["pong"]);
    assert!(ok_line(&repl.step("snapshot").await).ends_with("8 nodes"));
    assert_eq!(
        ok_line(&repl.step("get role button Save").await),
        "resolved Button \"Save\" (generation 0) rect=[16,16 → 136,48]"
    );
    let click = repl.step("click").await;
    assert!(
        ok_line(&click).starts_with(r#"Button "Save": clicked (frame "#),
        "{:?}",
        rendered(&click)
    );
    let bye = repl.step("exit").await;
    assert!(bye.exit);

    handle.shutdown();
}

/// The §10 video domain through the REPL: start → drive → stop returns a
/// finalized artifact (PNG-sequence fallback encoder, no ffmpeg needed).
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn repl_video_domain() {
    let dir = tempfile::tempdir().expect("tmpdir");
    let path = socket_path("repl-video.sock");
    let handle = spawn_session_server(path.clone(), || {
        MockAdapter::with_fixture(&Fixture::buttons()).with_frame_pixels(
            24,
            12,
            vec![64; 24 * 12 * 4],
        )
    })
    .expect("server binds");

    let mut repl = Repl::connect(&ConnectTarget::Uds(path))
        .await
        .expect("repl attaches");
    assert_eq!(
        rendered(
            &repl
                .step(&format!("video start 25 {}", dir.path().display()))
                .await
        ),
        vec!["video: recording started"]
    );
    // Drive the session: the resolve pumps, frames feed the recorder.
    let _ = repl.step("get role Button Save").await;
    let stop = repl.step("video stop").await;
    let line = ok_line(&stop);
    assert!(line.starts_with("video: "), "{line}");
    // `video: <path> (N frames, D dropped, Ms)` — the §10 summary; the
    // hash-equality dedup means a static UI records at least one frame.
    assert!(line.contains(" frames, "), "{line}");
    assert!(line.contains(" dropped, "), "{line}");
    assert!(line.ends_with("ms)"), "{line}");
    let artifact = line
        .trim_start_matches("video: ")
        .split(" (")
        .next()
        .unwrap_or("");
    assert!(
        std::path::Path::new(artifact).exists(),
        "artifact exists at {artifact}"
    );

    // Stop without a running recording is a clean error.
    let stop_again = repl.step("video stop").await;
    assert_eq!(stop_again.lines.len(), 1);
    assert!(rendered(&stop_again)[0].starts_with("error:"));

    handle.shutdown();
}

/// The connection's window scope scopes the recording (the m6 §5/m7 §4
/// deferred half at the prompt): `window use <handle>` then `video start`
/// pins the recording to that window's subtree, and the start row names
/// the stream it will record. The multi-window fixture supplies a second
/// target so the scope is real.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn repl_video_start_names_its_window_scope() {
    let fx = MultiWindowFixture::new();
    let scripted = fx.clone();
    let dir = tempfile::tempdir().expect("tmpdir");
    let path = socket_path("repl-video-scoped.sock");
    let handle = spawn_session_server(path.clone(), move || {
        MockAdapter::with_multi_window(&scripted).with_frame_pixels(24, 12, vec![64; 24 * 12 * 4])
    })
    .expect("server binds");

    let mut repl = Repl::connect(&ConnectTarget::Uds(path))
        .await
        .expect("repl attaches");

    let w1_handle = fx.w1.0.to_string();
    let out = rendered(&repl.step(&format!("window use {w1_handle}")).await);
    assert_eq!(out, vec![format!("now targeting {w1_handle} (Editor)")]);

    let out = rendered(
        &repl
            .step(&format!("video start 25 {}", dir.path().display()))
            .await,
    );
    assert_eq!(
        out,
        vec![format!("video: recording started (window {w1_handle})")],
        "the scoped start names the stream it will record: {out:?}"
    );

    let stop = repl.step("video stop").await;
    assert!(ok_line(&stop).starts_with("video: "), "{}", ok_line(&stop));

    handle.shutdown();
}

/// The §7 render domain through the REPL (M10): `screenshot [path]` pulls
/// the window PNG onto the client's filesystem — the client owns the
/// artifact path (Playwright parity), the summary line carries the
/// dimensions and the frame the pixels came from.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn repl_screenshot_domain() {
    let dir = tempfile::tempdir().expect("tmpdir");
    let path = socket_path("repl-shot.sock");
    let handle = spawn_session_server(path.clone(), || {
        MockAdapter::with_fixture(&Fixture::buttons()).with_frame_pixels(
            24,
            12,
            vec![64; 24 * 12 * 4],
        )
    })
    .expect("server binds");

    let mut repl = Repl::connect(&ConnectTarget::Uds(path))
        .await
        .expect("repl attaches");

    let artifact = dir.path().join("window.png");
    let out = rendered(
        &repl
            .step(&format!("screenshot {}", artifact.display()))
            .await,
    );
    assert_eq!(out.len(), 1, "{out:?}");
    // `shot: <path> (W×H, frame N)` — the frame number rides the session's
    // pump history (handshake + attach already presented frames), so the
    // shape is pinned, not the exact value.
    let line = &out[0];
    let rest = line
        .strip_prefix(&format!("shot: {} (", artifact.display()))
        .unwrap_or_else(|| panic!("shot line shape: {line}"));
    assert!(
        rest.starts_with("24×12, frame ") && rest.ends_with(')'),
        "{line}"
    );
    // The artifact is a real PNG with the scripted dimensions.
    let bytes = std::fs::read(&artifact).expect("shot written");
    let image = guiwright_shot::codec::decode_png(&bytes).expect("valid PNG");
    assert_eq!((image.width, image.height), (24, 12));
    assert_eq!(image.pixel(3, 5), [64, 64, 64, 64]);

    // An adapter without a pixel path is an honest error, not a file.
    let bare = socket_path("repl-shot-bare.sock");
    let bare_handle = spawn_session_server(bare.clone(), || {
        MockAdapter::with_fixture(&Fixture::buttons())
    })
    .expect("server binds");
    let mut bare_repl = Repl::connect(&ConnectTarget::Uds(bare))
        .await
        .expect("repl attaches");
    let miss = rendered(&bare_repl.step("screenshot").await);
    assert_eq!(miss.len(), 1, "{miss:?}");
    assert!(
        miss[0].starts_with("error:") && miss[0].contains("unsupported"),
        "{miss:?}"
    );
    bare_handle.shutdown();

    handle.shutdown();
}

/// The §7 tree-dump domain through the REPL (M11): `snapshot full` renders
/// the whole tree depth-first, indented by the children counts, the
/// focused node marked.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn repl_snapshot_full_dump() {
    let path = socket_path("repl-dump.sock");
    let handle = spawn_session_server(path.clone(), || {
        MockAdapter::with_fixture(&Fixture::buttons())
    })
    .expect("server binds");
    let mut repl = Repl::connect(&ConnectTarget::Uds(path))
        .await
        .expect("repl attaches");

    // The summary form is unchanged (the M0 reply).
    assert_eq!(rendered(&repl.step("snapshot").await).len(), 1);

    let out = rendered(&repl.step("snapshot full").await);
    // Header + 8 rows: window, group, six fixture children — the group's
    // six children all at one indent level under it. The window root
    // carries the focus marker and (like the fixture laid it out) no
    // bounds; the hidden "Invisible" button has bounds too.
    assert_eq!(out.len(), 9, "{out:?}");
    assert!(out[0].ends_with("nodes (full)"), "{out:?}");
    assert_eq!(out[1], "Window \"Test App\" (focus)", "{out:?}");
    assert_eq!(out[2], "  Group", "{out:?}");
    assert_eq!(out[3], "    Button \"Save\" @ [16,16 → 136,48]", "{out:?}");
    assert_eq!(
        out[6], "    TextInput \"Email\" = ada@example.dev @ [16,128 → 256,156]",
        "{out:?}"
    );
    assert_eq!(out[7], "    Button \"Invisible\"", "{out:?}");
    assert_eq!(
        out[8], "    Button \"Confirm\" @ [16,164 → 136,196]",
        "{out:?}"
    );

    handle.shutdown();
}

/// The hit-test read through the REPL (M32): `hit <x> <y>` answers which
/// node occupies the point (physical px, the same space `get`'s rects
/// print), stores it as the current node (so `last` and the actions aim
/// at it — the click-what-you-see debugging loop), and a miss is an info
/// line, never an error.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn repl_hit_test_read() {
    let path = socket_path("repl-hit.sock");
    let handle = spawn_session_server(path.clone(), || {
        MockAdapter::with_fixture(&Fixture::buttons())
    })
    .expect("server binds");
    let mut repl = Repl::connect(&ConnectTarget::Uds(path))
        .await
        .expect("repl attaches");

    // The Save button's center: identity + generation + bounds, in the
    // same shape `last` renders. The M37 pass renders the role/name
    // beside the handle — one `Describe` round trip behind the hit (the
    // m32 record's named rendering gap, closed).
    let out = rendered(&repl.step("hit 76 32").await);
    assert_eq!(out.len(), 1, "{out:?}");
    assert!(
        out[0].starts_with("hit (76, 32) → Button \"Save\" (accesskit#2)"),
        "{out:?}"
    );
    assert!(out[0].contains("(generation 0)"), "{out:?}");
    assert!(out[0].contains("rect=[16,16 → 136,48]"), "{out:?}");

    // The hit stored the current node: `last` shows it and the action
    // vocabulary aims at it — no second resolve.
    assert!(ok_line(&repl.step("last").await).contains("accesskit#2"));
    let click = repl.step("click").await;
    assert!(
        ok_line(&click).starts_with("accesskit#2: clicked (frame "),
        "{click:?}"
    );

    // A miss is an info line (the read is total), and it does not disturb
    // the current node.
    let miss = rendered(&repl.step("hit 400 220").await);
    assert_eq!(miss, vec!["nothing at (400, 220)"], "{miss:?}");
    assert!(ok_line(&repl.step("last").await).contains("accesskit#2"));

    handle.shutdown();
}

/// The REPL read-vocabulary pass (M35 — the m30 record's named REPL gap:
/// "`get`, `count` does not exist either; a REPL row lands with the
/// REPL's own read-vocabulary pass"): `count <get-args…>` answers the
/// set size and `all <get-args…>` enumerates the set rows — both reads
/// over the M30 `ResolveAll` domain, strict mode never consulted, the
/// current node untouched (a read, not a resolve-store), an empty set a
/// valid answer (the snapshot rule, never an error).
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn repl_read_vocabulary_count_and_all() {
    let path = socket_path("repl-reads.sock");
    let handle = spawn_session_server(path.clone(), || {
        MockAdapter::with_fixture(&Fixture::buttons())
    })
    .expect("server binds");
    let mut repl = Repl::connect(&ConnectTarget::Uds(path))
        .await
        .expect("repl attaches");

    // count: the set size in one line — the fixture's four buttons (the
    // set read is non-strict: hidden + disabled included), singular and
    // empty forms included.
    assert_eq!(
        rendered(&repl.step("count role Button").await),
        vec!["4 matches (Button)"],
    );
    assert_eq!(
        rendered(&repl.step("count role Button Save").await),
        vec!["1 match (Button \"Save\")"],
    );
    assert_eq!(
        rendered(&repl.step("count role Button Ghost").await),
        vec!["0 matches (Button \"Ghost\")"],
    );

    // all: one row per match, document order — the M39 enrichment (the
    // m37 record's standing gap): one DescribeAll round trip carries the
    // identity facts beside the generation and rect, the describe row's
    // rendering at set width.
    let out = rendered(&repl.step("all role Button").await);
    assert_eq!(out.len(), 4, "{out:?}");
    assert_eq!(
        out[0], "Button \"Save\" (generation 0) rect=[16,16 → 136,48]",
        "document order: Save first (node 2), facts at row width"
    );
    assert!(
        out[1].starts_with("Button \"Cancel\" (generation 0)"),
        "{out:?}"
    );
    assert!(
        out[2].starts_with("Button \"Invisible\" (generation 0)"),
        "{out:?}"
    );
    assert!(
        out[3].starts_with("Button \"Confirm\" (generation 0)"),
        "{out:?}"
    );

    // An empty set is one info line (the read is total, never an error).
    assert_eq!(
        rendered(&repl.step("all role Button Ghost").await),
        vec!["no matches"],
    );

    // A read, not a resolve-store: `last` keeps the node `get` aimed at
    // (the get's selector describe, not the reads' set rows).
    let get = repl.step("get role Button Save").await;
    assert!(ok_line(&get).starts_with("resolved "), "{get:?}");
    assert_eq!(
        rendered(&repl.step("count role Button").await),
        vec!["4 matches (Button)"],
    );
    assert!(ok_line(&repl.step("last").await).contains("\"Save\""));

    // The help lists the new reads (the vocabulary is discoverable).
    let help_text: Vec<String> = rendered(&repl.step("help").await);
    assert!(
        help_text.iter().any(|l| l.contains("count <get-args")),
        "{help_text:?}"
    );
    assert!(
        help_text.iter().any(|l| l.contains("all <get-args")),
        "{help_text:?}"
    );

    handle.shutdown();
}

/// The REPL bulk-read rows (M40 — the m35 record's named follow-up: "a
/// `texts <get-args…>` row lands when a debugging session asks for it —
/// one more client-side rendering over the same domain"): `texts` and
/// `values` read the set's *content* through the M39 `DescribeAll`
/// domain — the m29/m31 kit readers' REPL half, one round trip instead
/// of the m35 batch note's one `Describe` per row. Both are reads in the
/// M35 discipline (no resolve-store), with the kit readers' source
/// orders: `texts` reads label-first (what the text locators match),
/// `values` reads value-first (what the form carries) — the fixture's
/// Email input answers `"Email"` to one and `"ada@example.dev"` to the
/// other, so the two reads can never silently agree on the wrong datum.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn repl_bulk_read_rows_texts_and_values() {
    let path = socket_path("repl-bulk-reads.sock");
    let handle = spawn_session_server(path.clone(), || {
        MockAdapter::with_fixture(&Fixture::buttons())
    })
    .expect("server binds");
    let mut repl = Repl::connect(&ConnectTarget::Uds(path))
        .await
        .expect("repl attaches");

    // The source orders on the same set: the Email input carries both a
    // label and a value, so `texts` answers the label (what the text
    // locators match, the m29 read) and `values` answers the value (what
    // the form carries, the m31 read).
    assert_eq!(
        rendered(&repl.step("texts role TextInput").await),
        vec![r#"accesskit#5 "Email""#],
        "texts reads label-first",
    );
    assert_eq!(
        rendered(&repl.step("values role TextInput").await),
        vec![r#"accesskit#5 "ada@example.dev""#],
        "values reads value-first",
    );

    // The button set walks in document order — hidden and disabled
    // included (the non-strict set semantics, the m30 rule), each row
    // carrying the handle form the action vocabulary aims with.
    let out = rendered(&repl.step("texts role Button").await);
    assert_eq!(out.len(), 4, "{out:?}");
    assert_eq!(out[0], r#"accesskit#2 "Save""#, "{out:?}");
    assert_eq!(out[1], r#"accesskit#3 "Cancel""#, "{out:?}");
    assert_eq!(out[2], r#"accesskit#6 "Invisible""#, "{out:?}");
    assert_eq!(out[3], r#"accesskit#7 "Confirm""#, "{out:?}");

    // An empty set is one info line (the read is total, never an error).
    assert_eq!(
        rendered(&repl.step("values role CheckBox").await),
        vec!["no matches"],
    );

    // A read, not a resolve-store: `last` keeps the node `get` aimed at
    // (the M35 read rule, unchanged for the bulk rows).
    let get = repl.step("get role Button Save").await;
    assert!(ok_line(&get).starts_with("resolved "), "{get:?}");
    rendered(&repl.step("texts role Button").await);
    assert!(ok_line(&repl.step("last").await).contains("\"Save\""));

    // The help lists the new rows (the vocabulary is discoverable).
    let help_text: Vec<String> = rendered(&repl.step("help").await);
    assert!(
        help_text.iter().any(|l| l.contains("texts <get-args")),
        "{help_text:?}"
    );
    assert!(
        help_text.iter().any(|l| l.contains("values <get-args")),
        "{help_text:?}"
    );

    handle.shutdown();
}

/// The bulk-read rows over a set where every input carries both a label
/// and a value (the M28 extension band): the walk stays 1:1 with the
/// document order — three inputs, three rows — and the two source orders
/// disagree on every labelled input, which is the point.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn repl_bulk_read_rows_source_orders_on_labelled_inputs() {
    let path = socket_path("repl-bulk-reads-labelled.sock");
    let handle = spawn_session_server(path.clone(), || {
        MockAdapter::with_fixture(&Fixture::with_readonly())
    })
    .expect("server binds");
    let mut repl = Repl::connect(&ConnectTarget::Uds(path))
        .await
        .expect("repl attaches");

    let texts = rendered(&repl.step("texts role TextInput").await);
    assert_eq!(
        texts,
        vec![
            r#"accesskit#5 "Email""#,
            r#"accesskit#12 "Bio""#,
            r#"accesskit#13 "Serial""#,
        ],
        "label-first, document order (5, 12, 13)"
    );
    let values = rendered(&repl.step("values role TextInput").await);
    assert_eq!(
        values,
        vec![
            r#"accesskit#5 "ada@example.dev""#,
            r#"accesskit#12 "hello""#,
            r#"accesskit#13 "GW-001""#,
        ],
        "value-first, document order (5, 12, 13)"
    );

    handle.shutdown();
}

/// The node-describe REPL pass (M37 — the m32/m36 records' named REPL
/// consumer: "the REPL renders the hit as the handle (`accesskit#2`) +
/// rect — role/name would ride a node-describe domain"): the `describe`
/// command reads one node's identity facts through the M36 `Describe`
/// domain, and the `hit` row renders the role/name beside the handle.
/// Both are reads in the M35 discipline: `last` and the action
/// vocabulary keep aiming where `get`/`hit` aimed.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn repl_describe_read() {
    let path = socket_path("repl-describe.sock");
    let handle = spawn_session_server(path.clone(), || {
        MockAdapter::with_fixture(&Fixture::buttons())
    })
    .expect("server binds");
    let mut repl = Repl::connect(&ConnectTarget::Uds(path))
        .await
        .expect("repl attaches");

    // The identity facts in one row — the dump row's facts, one node
    // instead of a walk (the M36 domain's REPL row), plus the state
    // three the m68 ladder answers (state facts are total: an unfocused
    // node is a fact, not a missing one).
    assert_eq!(
        rendered(&repl.step("describe role Button Save").await),
        vec![
            r#"Button "Save" (generation 0) rect=[16,16 → 136,48] state unfocused enabled not checkable"#
        ],
        "{:?}",
        rendered(&repl.step("describe role Button Save").await),
    );

    // The value an input carries rides the same read (the fact the
    // `value` locator vocabulary matches).
    assert_eq!(
        rendered(&repl.step("describe role TextInput Email").await),
        vec![
            r#"TextInput "Email" value "ada@example.dev" (generation 0) rect=[16,128 → 256,156] state unfocused enabled not checkable"#
        ],
    );

    // A read, not a resolve-store: `describe` never re-aims the current
    // node (the M35 read rule, unchanged for the M37 rows).
    let get = repl.step("get role Button Save").await;
    assert!(ok_line(&get).starts_with("resolved "), "{get:?}");
    rendered(&repl.step("describe role TextInput Email").await);
    assert!(ok_line(&repl.step("last").await).contains("\"Save\""));

    // A missing match is the strict-mode error (the same surface `get`
    // speaks), never a partial row.
    let miss = rendered(&repl.step("describe role Button Ghost").await);
    assert!(miss[0].starts_with("error:"), "{miss:?}");
    assert!(miss[0].contains("no node matches"), "{miss:?}");

    // The help lists the row (the vocabulary is discoverable).
    let help_text: Vec<String> = rendered(&repl.step("help").await);
    assert!(
        help_text.iter().any(|l| l.contains("describe <get-args")),
        "{help_text:?}"
    );

    handle.shutdown();
}

/// `help` lists every command family; `timeout` round-trips.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn help_and_timeout() {
    let path = socket_path("repl-help.sock");
    let handle = spawn_session_server(path.clone(), || {
        MockAdapter::with_fixture(&Fixture::buttons())
    })
    .expect("server binds");
    let mut repl = Repl::connect(&ConnectTarget::Uds(path))
        .await
        .expect("repl attaches");

    let help = repl.step("help").await;
    let help_text: Vec<String> = rendered(&help);
    assert!(help_text.len() >= 15, "{help_text:?}");
    assert_eq!(help_text[0], "commands:");
    // Every command line is indented; the intro and the footer are not.
    assert!(
        help_text[1..help_text.len() - 1]
            .iter()
            .all(|l| l.starts_with("  ")),
        "{help_text:?}"
    );
    assert!(help_text.iter().any(|l| l.contains("codegen start")));
    assert!(help_text.iter().any(|l| l.contains("clock install")));

    assert_eq!(
        rendered(&repl.step("timeout 250").await),
        vec!["timeout = 250 ms"]
    );
    assert_eq!(repl.timeout_ms(), 250);

    handle.shutdown();
}

/// M6 (§16 v0.4 multi-window): `window list` / `window use` aim the REPL's
/// connection at one window target — the same commands the runner's spec
/// steps use (the runner drives `Repl::step`).
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn repl_window_domain() {
    let fx = MultiWindowFixture::new();
    let scripted = fx.clone();
    let path = socket_path("repl-window.sock");
    let handle = spawn_session_server(path.clone(), move || {
        MockAdapter::with_multi_window(&scripted)
    })
    .expect("server binds");

    let mut repl = Repl::connect(&ConnectTarget::Uds(path))
        .await
        .expect("repl attaches");

    // List: both targets with titles, none marked active yet.
    let out = rendered(&repl.step("window list").await);
    assert_eq!(out.len(), 3, "{out:?}");
    assert!(out[0].starts_with("window targets"), "{out:?}");
    let w1_handle = fx.w1.0.to_string();
    let w2_handle = fx.w2.0.to_string();
    let w1_line = out
        .iter()
        .find(|l| l.contains(&w1_handle))
        .expect("w1 line");
    assert!(w1_line.contains("Editor"), "{w1_line}");
    let w2_line = out
        .iter()
        .find(|l| l.contains(&w2_handle))
        .expect("w2 line");
    assert!(w2_line.contains("Preview"), "{w2_line}");
    assert!(
        !out.iter().any(|l| l.starts_with('*')),
        "no active target yet: {out:?}"
    );

    // Use: the connection is aimed at the editor window.
    let out = rendered(&repl.step(&format!("window use {w1_handle}")).await);
    assert_eq!(out, vec![format!("now targeting {w1_handle} (Editor)")]);

    // The list marks the active target.
    let out = rendered(&repl.step("window list").await);
    let active = out
        .iter()
        .find(|l| l.starts_with('*'))
        .expect("active mark");
    assert!(active.contains(&w1_handle), "{out:?}");

    // Locator commands now see ONLY the editor window: "Save" is unique
    // there (strict mode would fire on the unscoped two-window surface).
    // The two windows' Save buttons live at different rects — the resolved
    // rect identifies which window's node was found.
    let out = rendered(&repl.step("get role button Save").await);
    assert!(out[0].starts_with("resolved"), "{out:?}");
    assert!(out[0].contains("rect=[16,16"), "{out:?}");

    // Unknown handles fail clean and change nothing.
    let out = rendered(&repl.step("window use no-such-window").await);
    assert_eq!(out.len(), 1);
    assert!(out[0].starts_with("error:"), "{out:?}");
    assert!(out[0].contains("no window"), "{out:?}");

    // The active target is unchanged — re-aim at the preview window.
    let out = rendered(&repl.step(&format!("window use {w2_handle}")).await);
    assert_eq!(out, vec![format!("now targeting {w2_handle} (Preview)")]);
    let out = rendered(&repl.step("get role button Save").await);
    assert!(out[0].contains("rect=[12,416"), "{out:?}");

    // Usage errors.
    let out = rendered(&repl.step("window").await);
    assert!(out[0].starts_with("error:"), "{out:?}");
    let out = rendered(&repl.step("window frobnicate").await);
    assert!(out[0].starts_with("error:"), "{out:?}");

    handle.shutdown();
}

/// M7 (§9 input pipeline): `mouse` / `key` / `text` — the raw-input and
/// gesture vocabulary. Coordinates are relative to the connection's active
/// window target (the M6 `window use` story feeds straight in); the
/// session synthesizes the raw batch driver-side (per-adapter pacing).
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn repl_input_and_gestures() {
    let path = socket_path("repl-gestures.sock");
    let handle = spawn_session_server(path.clone(), || {
        MockAdapter::with_fixture(&Fixture::buttons())
    })
    .expect("server binds");

    let mut repl = Repl::connect(&ConnectTarget::Uds(path))
        .await
        .expect("repl attaches");

    // Gesture click: the synthesized batch (move→down→up) applies inside
    // one frame; the detail names the synthesis.
    let out = rendered(&repl.step("mouse click 10 20").await);
    assert_eq!(out.len(), 1, "{out:?}");
    assert!(
        out[0].starts_with("clicked at (10, 20) — 3 events @ frame "),
        "{out:?}"
    );

    // Double-click (count = 2), a named button, and the drag ratchet
    // (100 px @ 5 px/tick → 20 interpolated moves).
    let out = rendered(&repl.step("mouse dblclick 4 8").await);
    assert!(
        out[0].starts_with("double-clicked at (4, 8) — 5 events @ frame "),
        "{out:?}"
    );
    let out = rendered(&repl.step("mouse click 1 2 right").await);
    assert!(
        out[0].starts_with("clicked at (1, 2) — 3 events @ frame "),
        "{out:?}"
    );
    let out = rendered(&repl.step("mouse drag 0 0 100 0").await);
    assert!(
        out[0].starts_with("dragged (0, 0) → (100, 0) — 22 events @ frame "),
        "{out:?}"
    );

    // Wheel and the keyboard vocabulary.
    let out = rendered(&repl.step("mouse wheel 0 -120").await);
    assert!(
        out[0].starts_with("wheeled (0, -120) — 1 event @ frame "),
        "{out:?}"
    );
    let out = rendered(&repl.step("key Enter").await);
    assert!(
        out[0].starts_with("pressed Enter — 2 events @ frame "),
        "{out:?}"
    );
    let out = rendered(&repl.step("key a ctrl shift").await);
    assert!(
        out[0].starts_with("pressed ctrl+shift+a — 2 events @ frame "),
        "{out:?}"
    );
    let out = rendered(&repl.step("text héllo").await);
    assert!(
        out[0].starts_with("typed 5 chars — 1 event @ frame "),
        "{out:?}"
    );
    // The quoting tokenizer keeps multi-word text one argument.
    let out = rendered(&repl.step("text \"two words\"").await);
    assert!(
        out[0].starts_with("typed 9 chars — 1 event @ frame "),
        "{out:?}"
    );

    // The raw primitive events ride the (pre-M7 dead) `Input` request.
    for cmd in ["mouse move 5 6", "mouse down 1 2", "mouse up 1 2"] {
        let out = rendered(&repl.step(cmd).await);
        assert_eq!(out.len(), 1, "{cmd}: {out:?}");
        assert!(
            out[0].starts_with("input queued @ frame "),
            "{cmd}: {out:?}"
        );
    }

    // Usage errors are single error lines and leave the session usable.
    for cmd in [
        "mouse",
        "mouse frobnicate",
        "mouse click 10",
        "mouse click abc 20",
        "mouse drag 1 2 3",
        "mouse wheel 0",
        "key",
        "text",
    ] {
        let out = rendered(&repl.step(cmd).await);
        assert_eq!(out.len(), 1, "{cmd}: {out:?}");
        assert!(out[0].starts_with("error:"), "{cmd}: {out:?}");
    }
    let out = rendered(&repl.step("ping").await);
    assert_eq!(out, vec!["pong"], "session usable after errors");

    // The help text names the new domains.
    let out = rendered(&repl.step("help").await);
    assert!(out.iter().any(|l| l.contains("mouse click")), "{out:?}");
    assert!(out.iter().any(|l| l.contains("key <key>")), "{out:?}");

    handle.shutdown();
}

/// The §8 locator/action surface over one session: resolution, `last`,
/// frame-boundary actions, strict mode, `fill`, quoted arguments.
async fn locator_and_action_surface(repl: &mut Repl) {
    // Lowercase role canonicalizes; the rect is the fixture's Save button
    // bounds.
    let save = repl.step("get role button Save").await;
    assert_eq!(
        ok_line(&save),
        "resolved Button \"Save\" (generation 0) rect=[16,16 → 136,48]"
    );
    assert!(repl.current().is_some());

    // `last` shows the current handle.
    assert_eq!(
        rendered(&repl.step("last").await),
        vec![r#"Button "Save" (generation 0) rect=[16,16 → 136,48]"#]
    );

    // Actions apply at a frame boundary (§15.4).
    let click = repl.step("click").await;
    let line = ok_line(&click);
    assert!(
        line.starts_with(r#"Button "Save": clicked (frame "#),
        "{line}"
    );
    assert!(line.ends_with(')'), "{line}");

    // Strict-mode violation: two buttons match — a single error line and
    // a usable session (§8.2).
    let ambiguous = repl.step("get role Button").await;
    assert_eq!(ambiguous.lines.len(), 1);
    assert!(
        rendered(&ambiguous)[0].starts_with("error: strict-mode:"),
        "{:?}",
        rendered(&ambiguous)
    );

    // Fill flows through SetValue on the email input.
    let email = repl.step("get role TextInput Email").await;
    assert_eq!(
        ok_line(&email),
        "resolved TextInput \"Email\" (generation 0) rect=[16,128 → 256,156]"
    );
    let fill = repl.step("fill ada@lovelace.dev").await;
    let line = ok_line(&fill);
    assert!(line.starts_with(r#"TextInput "Email": "#), "{line}");
    assert!(line.contains("(frame "), "{line}");

    // Quoted arguments survive spaces.
    let welcome = repl.step(r#"get text "Welcome, Ada""#).await;
    assert_eq!(
        ok_line(&welcome),
        "resolved text \"Welcome, Ada\" (generation 0) rect=[16,96 → 216,120]"
    );
}

/// The §14 clock + mock domains over one session: stepped fast-forward,
/// canned seams → clear → real hook → reset (the M2 spike flow).
async fn clock_and_mock_domains(repl: &mut Repl) {
    // Clock (§14): install + stepped fast-forward, reported in ms.
    assert_eq!(
        rendered(&repl.step("clock install").await),
        vec!["clock: virtual=0ms paused=false steps=0"]
    );
    let ff = repl.step("clock ff 50").await;
    let line = ok_line(&ff);
    // 50ms folds into frame-sized 16.67ms steps and settles between them.
    assert!(
        line.starts_with("clock: virtual=50ms paused=false steps="),
        "{line}"
    );
    assert_ne!(line.chars().last(), Some('0'), "{line}");

    // Mock domain (§14 state seams): canned override → clear → real hook
    // → reset, exactly the M2 spike flow over REPL commands.
    assert_eq!(
        rendered(&repl.step("mock install seed_users canned").await),
        vec!["mock seed_users: seam override installed"]
    );
    assert_eq!(
        rendered(&repl.step("mock call seed_users demo").await),
        vec!["mock seed_users: canned"]
    );
    assert_eq!(
        rendered(&repl.step("mock clear seed_users").await),
        vec!["mock seed_users: seam override cleared"]
    );
    assert_eq!(
        rendered(&repl.step("mock call seed_users demo").await),
        vec!["mock seed_users: 3 users seeded"]
    );
    assert_eq!(
        rendered(&repl.step("mock reset fresh").await),
        vec!["mock fresh: state reset to fresh"]
    );
}

/// The §13 overlay conversation (M8): `inspect on`, `inspect <get-args…>`
/// (resolve + highlight in one step), `inspect clear`, `inspect off` —
/// every step answers `Pong` and the session survives unknown nodes.
async fn inspect_overlay_session(repl: &mut Repl) {
    assert_eq!(
        ok_line(&repl.step("inspect on").await),
        "inspect: overlay on — badges track interactive nodes"
    );

    // `inspect <get-args…>` resolves like `get` and highlights: two ok
    // lines — the resolution + the highlight acknowledgement.
    let highlighted = repl.step("inspect role Button Save").await;
    let lines = rendered(&highlighted);
    assert!(
        lines[0].starts_with("resolved Button \"Save\""),
        "{lines:?}"
    );
    assert_eq!(lines[1], "highlighted Button \"Save\"", "{lines:?}");

    // The outline rides the current node: `last` still knows it (the
    // exact `get` bookkeeping).
    assert!(ok_line(&repl.step("last").await).contains("Save"));

    // Clear keeps the session; off ends it.
    assert_eq!(
        ok_line(&repl.step("inspect clear").await),
        "inspect: outline cleared"
    );
    assert_eq!(
        ok_line(&repl.step("inspect off").await),
        "inspect: overlay off"
    );

    // Highlighting an unknown node is a clean error; the session
    // survives (a debugging tool must survive its user's mistakes).
    let missing = repl.step("inspect role Button Missing").await;
    assert_eq!(missing.lines.len(), 1, "{:?}", rendered(&missing));
    assert!(
        rendered(&missing)[0].starts_with("error: timeout:"),
        "the resolve half fails first (auto-wait deadline), got {:?}",
        rendered(&missing)
    );
    assert_eq!(rendered(&repl.step("ping").await), vec!["pong"]);
}

async fn codegen_recording(repl: &mut Repl) {
    // The §13 codegen surface over one session: locator actions record as
    // kit code, stop-without-recording is a clean error, and the gesture
    // vocabulary (§13 over §9) records as `app.mouse()` / `app.keyboard()`
    // calls.
    // Locator actions record as kit code (§13, M4).
    assert_eq!(
        rendered(&repl.step("codegen start").await).len(),
        1,
        "start acknowledges"
    );
    let _ = repl.step("get role Button Save").await;
    let _ = repl.step("click").await;
    let stop = repl.step("codegen stop").await;
    assert_eq!(
        ok_line(&stop),
        "codegen: 1 line(s), 0 warning(s)",
        "{:?}",
        rendered(&stop)
    );
    assert_eq!(
        rendered(&stop)[1],
        r#"app.get_by_role(Role::Button, "Save").click();"#
    );

    // Codegen stop without a recording is a clean error.
    let stop_again = repl.step("codegen stop").await;
    assert_eq!(
        rendered(&stop_again),
        vec!["error: internal: no codegen recording is active"]
    );

    // The gesture vocabulary records too (§13 over §9): the REPL's mouse /
    // key commands land as kit code while a recording runs.
    assert_eq!(
        rendered(&repl.step("codegen start").await).len(),
        1,
        "start acknowledges"
    );
    let _ = repl.step("mouse click 10 20").await;
    let _ = repl.step("key Enter").await;
    let stop_gestures = repl.step("codegen stop").await;
    assert_eq!(
        ok_line(&stop_gestures),
        "codegen: 2 line(s), 0 warning(s)",
        "{:?}",
        rendered(&stop_gestures)
    );
    assert_eq!(
        rendered(&stop_gestures)[1],
        "app.mouse().click(10.0, 20.0);"
    );
    assert_eq!(
        rendered(&stop_gestures)[2],
        "app.keyboard().press(\"Enter\");"
    );
}

/// M13 (§7 tree domain): `snapshot under <get-args…>` renders only the
/// match's subtree — same rows, same indentation rules, subtree-scoped.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn repl_snapshot_under_dump() {
    let path = socket_path("repl-dump-under.sock");
    let handle = spawn_session_server(path.clone(), || {
        MockAdapter::with_fixture(&Fixture::buttons())
    })
    .expect("server binds");
    let mut repl = Repl::connect(&ConnectTarget::Uds(path))
        .await
        .expect("repl attaches");

    let out = rendered(&repl.step("snapshot under role Group").await);
    // Header + the Group and its six children (the window root excluded).
    assert_eq!(out.len(), 8, "{out:?}");
    assert!(out[0].ends_with("nodes (under Group)"), "{out:?}");
    assert_eq!(out[1], "Group", "{out:?}");
    assert_eq!(out[2], "  Button \"Save\" @ [16,16 → 136,48]", "{out:?}");
    assert_eq!(
        out[5], "  TextInput \"Email\" = ada@example.dev @ [16,128 → 256,156]",
        "{out:?}"
    );

    // A miss is the runner-shaped rejection: with the default timeout it
    // auto-waits and expires as `timeout`; at timeout 0 it fails fast as
    // strict-mode (the same wording `expect` uses).
    assert_eq!(
        rendered(&repl.step("timeout 0").await),
        vec!["timeout = 0 ms"]
    );
    let err = repl.step("snapshot under role TabPanel").await;
    assert!(
        matches!(err.lines.first(), Some(Line::Err(text)) if text.contains("strict-mode")),
        "{err:?}"
    );
    assert_eq!(
        rendered(&repl.step("timeout 5000").await),
        vec!["timeout = 5000 ms"]
    );

    handle.shutdown();
}

/// M12 (§7 event channel) + the log-tail milestone: `events on` subscribes
/// to tree, frame **and** log kinds; tree/frame events and log records
/// flushed between commands print ahead of the next command's output;
/// `events off` stops the flow. The session spawns with the log tail
/// enabled (`ServerOptions::log_tail`) — the driver's opt-in for the
/// `Log` kind.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn repl_events_command_flushes_between_commands() {
    use std::sync::{Arc, Mutex};

    use accesskit::{Node, NodeId, Role, TreeUpdate};
    use guiwright_driver::ServerOptions;

    let path = socket_path("repl-events.sock");
    let shared: Arc<Mutex<Vec<TreeUpdate>>> = Arc::new(Mutex::new(Vec::new()));
    let scripts = Arc::clone(&shared);
    let handle = guiwright_driver::spawn_session_server_with(
        path.clone(),
        move || MockAdapter::with_fixture(&Fixture::buttons()).with_shared_scripts(scripts),
        ServerOptions {
            log_tail: true,
            ..ServerOptions::default()
        },
    )
    .expect("server binds");
    let mut repl = Repl::connect(&ConnectTarget::Uds(path))
        .await
        .expect("repl attaches");

    // Subscribe: the ack names the honored kinds — now including the log
    // tail's records. The drain may already print events ahead of it (the
    // subscribe request's own pump presents a frame — events start flowing
    // immediately, that is the point).
    let out = rendered(&repl.step("events on").await);
    assert!(
        out.iter().any(|l| l
            == "events: subscribed (tree_changed, frame_presented, log) — flushed between commands"),
        "{out:?}"
    );
    // The subscription's own session-thread record (`event subscription
    // registered`) was captured while the command ran, so it flushes with
    // this step — pretty-printed by the drain renderer.
    assert!(
        out.iter().any(|l| l
            == "event log DEBUG guiwright_driver::server: event subscription registered"),
        "the tap's own record flushes with the subscribe step: {out:?}"
    );

    // Script a rename; the events flush with the NEXT command's output
    // (the line-oriented contract — what lands mid-prompt shows up then).
    let mut save = Node::new(Role::Button);
    save.set_label("Save (renamed)");
    save.set_bounds(accesskit::Rect {
        x0: 16.0,
        y0: 16.0,
        x1: 136.0,
        y1: 48.0,
    });
    shared.lock().unwrap().push(TreeUpdate {
        nodes: vec![(NodeId(2), save)],
        tree: None,
        tree_id: accesskit::TreeId::ROOT,
        focus: accesskit::NodeId(2),
    });

    // Give the session thread's frame tick a moment to pump + publish,
    // then run any command: the drain prints ahead of its output.
    tokio::time::sleep(std::time::Duration::from_millis(120)).await;
    let out = rendered(&repl.step("ping").await);
    assert_eq!(out.last(), Some(&"pong".to_string()), "{out:?}");
    let events: Vec<&String> = out.iter().filter(|l| l.starts_with("event ")).collect();
    assert!(
        events.iter().any(|l| l.contains("tree_changed")),
        "the tree event flushed between commands: {out:?}"
    );
    assert!(
        events.iter().any(|l| l.contains("frame_presented")),
        "frame events flush too (one pass per pump): {out:?}"
    );

    // Off: the flow stops.
    assert_eq!(
        rendered(&repl.step("events off").await)[0],
        "events: unsubscribed"
    );
    let out = rendered(&repl.step("ping").await);
    assert_eq!(out, vec!["pong"], "no events after `off`");

    handle.shutdown();
}

/// The REPL wait row (m43 — the m42 client-side wait's interactive half,
/// the m35/m40 one-milestone-per-surface pattern): `wait <state>
/// <get-args…>` rides the `ClientConn::wait_for` seam over a real socket
/// — attached/visible/hidden/stable, the `timeout <ms>` budget, the
/// typed timeout naming the state and the last evaluation, and the
/// `events on` filter restored after the wait's subscription window.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn repl_wait_rows_wait_on_the_client_seam() {
    let path = socket_path("repl-wait.sock");
    // The log tail is on: the `events on` row subscribes the Log kind too
    // (the m14 vocabulary), so the restore check below exercises the real
    // filter the interactive flow carries.
    let handle = guiwright_driver::spawn_session_server_with(
        path.clone(),
        || MockAdapter::with_fixture(&Fixture::buttons()),
        guiwright_driver::ServerOptions {
            log_tail: true,
            ..guiwright_driver::ServerOptions::default()
        },
    )
    .expect("server binds");
    let mut repl = Repl::connect(&ConnectTarget::Uds(path))
        .await
        .expect("repl attaches");

    // A positive state answers one ok line naming the satisfying row —
    // the handle form the action vocabulary aims with.
    let out = rendered(&repl.step("wait visible role Button Save").await);
    assert_eq!(out.len(), 1, "{out:?}");
    assert!(out[0].starts_with("wait visible — "), "{out:?}");
    assert!(out[0].contains(r#"accesskit#2 "Save""#), "{out:?}");

    // Hidden is satisfied by absence (the fixture's "Invisible" button
    // carries no bounds) — the answer says so, not an error.
    let out = rendered(&repl.step("wait hidden role Button Invisible").await);
    assert_eq!(out.len(), 1, "{out:?}");
    assert!(out[0].contains("satisfied by absence"), "{out:?}");

    // A spent budget: the typed timeout — state, locator, last evaluation
    // (the failures-name-names discipline over the REPL surface).
    assert_eq!(
        rendered(&repl.step("timeout 150").await)[0],
        "timeout = 150 ms"
    );
    let out = rendered(&repl.step("wait visible role Button Invisible").await);
    assert_eq!(out.len(), 1, "{out:?}");
    assert!(
        out[0].contains("wait visible timed out after 150 ms"),
        "{out:?}"
    );
    assert!(out[0].contains("no bounds"), "{out:?}");

    // The state word is validated: one error line, the session usable.
    let out = rendered(&repl.step("wait shiny role Button Save").await);
    assert_eq!(out.len(), 1, "{out:?}");

    // The wait owns the event filter for its duration — an `events on`
    // filter keeps flowing after (the row restores it, best effort).
    assert_eq!(
        rendered(&repl.step("timeout 5000").await)[0],
        "timeout = 5000 ms"
    );
    rendered(&repl.step("events on").await);
    rendered(&repl.step("wait visible role Button Save").await);
    // The restored filter arms the server's frame-cadence pump (§7, M12);
    // give it a few ticks so the next drain has something honest to flush.
    tokio::time::sleep(std::time::Duration::from_millis(80)).await;
    let out = rendered(&repl.step("ping").await);
    assert!(
        out.iter().any(|l| l.starts_with("event ")),
        "the `events on` stream keeps flowing after a wait: {out:?}"
    );

    // A read, not a resolve-store: `last` keeps the node `get` aimed at.
    rendered(&repl.step("get role Button Cancel").await);
    rendered(&repl.step("wait visible role Button Save").await);
    assert!(ok_line(&repl.step("last").await).contains("\"Cancel\""));

    // The help lists the row (the vocabulary is discoverable).
    let help_text = rendered(&repl.step("help").await);
    assert!(
        help_text.iter().any(|l| l.contains("wait <state>")),
        "{help_text:?}"
    );

    handle.shutdown();
}

/// The REPL assertion rows (m61 — the m54/m59 client-seam assertions'
/// interactive half, the m43 one-milestone-per-surface pattern):
/// `assert text|value|count <get-args…> is <expected>` rides the
/// `ClientConn::expect_text` / `expect_value` / `expect_count` seam over
/// a real socket — the `timeout <ms>` budget, the satisfying-row /
/// found-count renders, absence answering found 0 on counts, the typed
/// timeout naming the seam's state word and the last evaluation, the
/// wake-and-re-read on a scripted tree update, the `events on` filter
/// restored after the assertion's subscription window, and the
/// read-not-store rule (`last` keeps the node `get` aimed at).
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn repl_assert_rows_wait_on_the_client_seam() {
    // The shared-script channel stands in for app-side UI changes: the
    // late-button update proves the wake-and-re-read below (the m59
    // wire-conversation shape over the interactive surface).
    let scripts: Arc<Mutex<Vec<TreeUpdate>>> = Arc::new(Mutex::new(Vec::new()));
    let scripts_for_app = Arc::clone(&scripts);
    let path = socket_path("repl-assert.sock");
    let handle = guiwright_driver::spawn_session_server_with(
        path.clone(),
        move || MockAdapter::with_fixture(&Fixture::buttons()).with_shared_scripts(scripts_for_app),
        guiwright_driver::ServerOptions {
            log_tail: true,
            ..guiwright_driver::ServerOptions::default()
        },
    )
    .expect("server binds");
    let mut repl = Repl::connect(&ConnectTarget::Uds(path))
        .await
        .expect("repl attaches");

    assert_rows_satisfied_on_entry(&mut repl).await;
    assert_rows_validate_their_grammar(&mut repl).await;
    assert_rows_print_the_typed_timeout(&mut repl).await;
    assert_rows_wake_and_re_read(&mut repl, &scripts).await;
    assert_rows_discoverable_and_append_only(&mut repl).await;

    handle.shutdown();
}

/// The satisfied forms: the content pair's satisfying-row render, the
/// count family's found-count answer, absence answering found 0, and the
/// read-not-store rule (`last` keeps the node `get` aimed at).
async fn assert_rows_satisfied_on_entry(repl: &mut Repl) {
    // A satisfied content assertion answers one ok line naming the row —
    // the m43 satisfying-row form over the m54 seam.
    let out = rendered(&repl.step(r#"assert text role Button Save is "Save""#).await);
    assert_eq!(out.len(), 1, "{out:?}");
    assert!(out[0].starts_with("assert text — "), "{out:?}");
    assert!(
        out[0].contains(r#"Button "Save" (generation 0)"#),
        "{out:?}"
    );

    // The matcher rides the REPL's posture (substring, case-insensitive):
    // `sav` satisfies against "Save".
    let out = rendered(&repl.step(r#"assert text role Button Save is "sav""#).await);
    assert_eq!(out.len(), 1, "{out:?}");
    assert!(out[0].starts_with("assert text — "), "{out:?}");

    // The value row reads the m31 order (the value first): the Email
    // input answers its value here, never its label.
    let out = rendered(
        &repl
            .step(r#"assert value role TextInput Email is "ada@example.dev""#)
            .await,
    );
    assert_eq!(out.len(), 1, "{out:?}");
    assert!(out[0].starts_with("assert value — "), "{out:?}");
    assert!(
        out[0].contains(r#"TextInput "Email" value "ada@example.dev""#),
        "{out:?}"
    );

    // The identity rows (m62 — the m38 vocabulary over the door): the
    // role answers exactly (the AccessKit debug name), the name reads
    // the label-only fact.
    let out = rendered(&repl.step("assert role role Button Save is Button").await);
    assert_eq!(out.len(), 1, "{out:?}");
    assert!(out[0].starts_with("assert role — "), "{out:?}");
    assert!(
        out[0].contains(r#"Button "Save" (generation 0)"#),
        "{out:?}"
    );
    let out = rendered(&repl.step("assert name role TextInput Email is email").await);
    assert_eq!(out.len(), 1, "{out:?}");
    assert!(out[0].starts_with("assert name — "), "{out:?}");
    assert!(out[0].contains(r#"TextInput "Email""#), "{out:?}");

    // The count rows: the exact form and both comparators — the found
    // count is the answer (the m59 fact), the locator echoed in the
    // REPL's describe vocabulary.
    assert_eq!(
        rendered(&repl.step("assert count role Button is 4").await),
        vec!["assert count — found 4 (Button)"],
    );
    assert_eq!(
        rendered(&repl.step("assert count role Button is > 3").await),
        vec!["assert count — found 4 (Button)"],
    );
    assert_eq!(
        rendered(&repl.step("assert count role Button is < 5").await),
        vec!["assert count — found 4 (Button)"],
    );
    // The inclusive comparators (m25's honest-list widening): the bound
    // itself holds, the grammar speaking `>=`/`<=` like the kit's forms.
    assert_eq!(
        rendered(&repl.step("assert count role Button is >= 4").await),
        vec!["assert count — found 4 (Button)"],
    );
    assert_eq!(
        rendered(&repl.step("assert count role Button is <= 5").await),
        vec!["assert count — found 4 (Button)"],
    );
    // The range comparator (m25's honest-list widening, the range shape
    // the same honest list names beside the inclusive pair): the grammar
    // speaks `between <A> and <B>`, both ends inclusive.
    assert_eq!(
        rendered(
            &repl
                .step("assert count role Button is between 3 and 5")
                .await
        ),
        vec!["assert count — found 4 (Button)"],
    );
    assert_eq!(
        rendered(
            &repl
                .step("assert count role Button is between 4 and 4")
                .await
        ),
        vec!["assert count — found 4 (Button)"],
    );

    // Absence is an answer for counts (the m59 parity rule): an empty
    // set satisfies `is 0` — unlike the content pair's pending.
    assert_eq!(
        rendered(&repl.step("assert count testid ghost is 0").await),
        vec![r#"assert count — found 0 (testid "ghost")"#],
    );
    // The empty set holds a zero-bottomed range too (the same absence
    // rule through the range form).
    assert_eq!(
        rendered(
            &repl
                .step("assert count testid ghost is between 0 and 2")
                .await
        ),
        vec![r#"assert count — found 0 (testid "ghost")"#],
    );

    // A read, not a resolve-store: `last` keeps the node `get` aimed at
    // (the m35 read rule the m43 row rides).
    rendered(&repl.step("get role Button Cancel").await);
    rendered(&repl.step("assert count role Button is 4").await);
    assert!(ok_line(&repl.step("last").await).contains("\"Cancel\""));
}

/// The grammar validation: one error line naming the grammar per mistake,
/// the session usable after (the survival rule).
async fn assert_rows_validate_their_grammar(repl: &mut Repl) {
    let out = rendered(&repl.step("assert").await);
    assert_eq!(out.len(), 1, "{out:?}");
    assert!(out[0].contains("text | value | count"), "{out:?}");
    let out = rendered(&repl.step("assert shiny role Button is 1").await);
    assert_eq!(out.len(), 1, "{out:?}");
    assert!(out[0].contains("text | value | count"), "{out:?}");
    let out = rendered(&repl.step("assert count role Button").await);
    assert_eq!(out.len(), 1, "{out:?}");
    assert!(out[0].contains("`is`"), "{out:?}");
    let out = rendered(&repl.step("assert count role Button is = 4").await);
    assert_eq!(out.len(), 1, "{out:?}");
    assert!(out[0].contains("> <N>"), "{out:?}");
    assert!(out[0].contains("< <N>"), "{out:?}");
    // The range form names its grammar when it is malformed too: a
    // missing `and` falls to the usage line (the survival rule).
    let out = rendered(&repl.step("assert count role Button is between 3 and").await);
    assert_eq!(out.len(), 1, "{out:?}");
    assert!(out[0].contains("between <A> and <B>"), "{out:?}");
    assert_eq!(rendered(&repl.step("ping").await), vec!["pong"]);
}

/// A spent budget prints the typed timeout — the seam's state word
/// (`have text` / `have count`), the locator and the last evaluation
/// (expected and found; the failures-name-names discipline).
async fn assert_rows_print_the_typed_timeout(repl: &mut Repl) {
    assert_eq!(
        rendered(&repl.step("timeout 150").await)[0],
        "timeout = 150 ms"
    );
    let out = rendered(
        &repl
            .step(r#"assert text role Button Save is "Ghost""#)
            .await,
    );
    assert_eq!(out.len(), 1, "{out:?}");
    assert!(
        out[0].contains("wait have text timed out after 150 ms"),
        "{out:?}"
    );
    assert!(out[0].contains(r#"expected "Ghost""#), "{out:?}");
    let out = rendered(&repl.step(r#"assert text testid ghost is "Ghost""#).await);
    assert_eq!(out.len(), 1, "{out:?}");
    assert!(
        out[0].contains("no match yet (the set is empty)"),
        "{out:?}"
    );
    let out = rendered(&repl.step("assert count role Button is > 9").await);
    assert_eq!(out.len(), 1, "{out:?}");
    assert!(
        out[0].contains("wait have count timed out after 150 ms"),
        "{out:?}"
    );
    assert!(out[0].contains("count is 4, expected > 9"), "{out:?}");
    let out = rendered(&repl.step("assert count role Button is < 2").await);
    assert_eq!(out.len(), 1, "{out:?}");
    assert!(out[0].contains("count is 4, expected < 2"), "{out:?}");
    let out = rendered(&repl.step("assert role role Button Save is TextInput").await);
    assert_eq!(out.len(), 1, "{out:?}");
    assert!(
        out[0].contains("wait have role timed out after 150 ms"),
        "{out:?}"
    );
    assert!(out[0].contains(r#"role is "Button""#), "{out:?}");
    assert!(out[0].contains(r#"expected "TextInput""#), "{out:?}");
    assert_eq!(
        rendered(&repl.step("timeout 5000").await)[0],
        "timeout = 5000 ms"
    );
}

/// The wake-and-re-read conversation: the assertion stays pending until
/// the scripted update joins a fifth button — event-driven, no polling —
/// and the assertion's subscription window restores the `events on`
/// filter afterwards (the m43 restore rule).
async fn assert_rows_wake_and_re_read(repl: &mut Repl, scripts: &Arc<Mutex<Vec<TreeUpdate>>>) {
    let scripts_for_push = Arc::clone(scripts);
    std::thread::spawn(move || {
        std::thread::sleep(Duration::from_millis(150));
        scripts_for_push
            .lock()
            .expect("script lock")
            .push(Fixture::buttons().add_button_update("Later"));
    });
    let out = rendered(&repl.step("assert count role Button is 5").await);
    assert_eq!(out, vec!["assert count — found 5 (Button)"], "{out:?}");

    rendered(&repl.step("events on").await);
    rendered(&repl.step("assert count role Button is 5").await);
    // The restored filter arms the server's frame-cadence pump (§7, M12);
    // give it a few ticks so the next drain has something honest to flush.
    tokio::time::sleep(std::time::Duration::from_millis(80)).await;
    let out = rendered(&repl.step("ping").await);
    assert!(
        out.iter().any(|l| l.starts_with("event ")),
        "the `events on` stream keeps flowing after an assertion: {out:?}"
    );
    rendered(&repl.step("events off").await);
}

/// The vocabulary is discoverable (the help lists the rows) and the
/// append-only rule held: the legacy `expect` row is untouched.
async fn assert_rows_discoverable_and_append_only(repl: &mut Repl) {
    let help_text = rendered(&repl.step("help").await);
    assert!(
        help_text.iter().any(|l| l.contains("assert text")),
        "{help_text:?}"
    );
    assert!(
        help_text.iter().any(|l| l.contains("assert count")),
        "{help_text:?}"
    );

    let out = rendered(&repl.step("expect role Button Save").await);
    assert!(out[0].starts_with("resolved "), "{out:?}");
}

/// The REPL description-assertion row (m64 — the m38
/// `to_have_accessible_description` vocabulary's interactive half, the
/// m62 grammar's third identity fact): `assert description <get-args…>
/// is <expected>` rides the `ClientConn::expect_description` seam over a
/// real socket — the satisfying-row render naming the description fact,
/// the typed timeout naming `have description` (found and expected), and
/// the missing fact named on undescribed nodes plus the grammar's usage
/// line. Its own described-fixture session — the base buttons fixture
/// stays byte-stable for the assertion rows above. (The m66 clippy body
/// budget split the conversation's halves: the wake-and-re-read rides
/// `repl_description_rows_wake_on_the_restatement` below.)
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn repl_description_rows_wait_on_the_client_seam() {
    let path = socket_path("repl-description.sock");
    let handle = guiwright_driver::spawn_session_server_with(
        path.clone(),
        || MockAdapter::with_fixture(&Fixture::with_description()),
        guiwright_driver::ServerOptions::default(),
    )
    .expect("server binds");
    let mut repl = Repl::connect(&ConnectTarget::Uds(path))
        .await
        .expect("repl attaches");

    // Satisfied on entry: the matcher rides the REPL's posture
    // (substring, case-insensitive), the satisfying row renders the m37
    // facts with the description fact named.
    let out = rendered(
        &repl
            .step(r#"assert description role Button Install is "Installs""#)
            .await,
    );
    assert_eq!(out.len(), 1, "{out:?}");
    assert!(out[0].starts_with("assert description — "), "{out:?}");
    assert!(
        out[0].contains("Button \"Install\""),
        "the head row's facts: {out:?}"
    );
    assert!(
        out[0].contains("Installs the latest build"),
        "the fact the assertion speaks: {out:?}"
    );

    // The exact posture rides the same read (the quoted form).
    let out = rendered(
        &repl
            .step(r#"assert description role Button Install is "Installs the latest build""#)
            .await,
    );
    assert_eq!(out.len(), 1, "{out:?}");

    // A spent budget prints the typed timeout — `have description`, the
    // found description and the wanted matcher.
    assert_eq!(
        rendered(&repl.step("timeout 150").await)[0],
        "timeout = 150 ms"
    );
    let out = rendered(
        &repl
            .step(r#"assert description role Button Install is "Ghost""#)
            .await,
    );
    assert_eq!(out.len(), 1, "{out:?}");
    assert!(
        out[0].contains("wait have description timed out after 150 ms"),
        "{out:?}"
    );
    assert!(
        out[0].contains(r#"description is "Installs the latest build""#),
        "found side: {out:?}"
    );
    assert!(
        out[0].contains(r#"expected "Ghost""#),
        "wanted side: {out:?}"
    );

    // The missing fact is named on an undescribed node (the Save button
    // has no description — the m38 pending rule at the prompt).
    let out = rendered(
        &repl
            .step(r#"assert description role Button Save is "Anything""#)
            .await,
    );
    assert_eq!(out.len(), 1, "{out:?}");
    assert!(out[0].contains("no accessible description"), "{out:?}");

    // The vocabulary is discoverable: the kinds usage line and the help
    // row list the description word.
    let out = rendered(&repl.step("assert shiny role Button is 1").await);
    assert_eq!(out.len(), 1, "{out:?}");
    assert!(out[0].contains("description"), "{out:?}");

    handle.shutdown();
}

/// The description assertion is waitable (m64's wake-and-re-read half):
/// the Save button gains its description a moment after attach — the
/// first evaluation is pending, the pushed `TreeChanged` wakes the
/// re-read, and the restated row satisfies. Event-driven, no polling
/// (§15.3 on both ends) — and the `events on` filter survives the
/// assertion's subscription window (the m43 rule).
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn repl_description_rows_wake_on_the_restatement() {
    let scripts: Arc<Mutex<Vec<TreeUpdate>>> = Arc::new(Mutex::new(Vec::new()));
    let scripts_for_app = Arc::clone(&scripts);
    let path = socket_path("repl-description-wake.sock");
    let handle = guiwright_driver::spawn_session_server_with(
        path.clone(),
        move || {
            MockAdapter::with_fixture(&Fixture::with_description())
                .with_shared_scripts(scripts_for_app)
        },
        guiwright_driver::ServerOptions {
            log_tail: true,
            ..guiwright_driver::ServerOptions::default()
        },
    )
    .expect("server binds");
    let mut repl = Repl::connect(&ConnectTarget::Uds(path))
        .await
        .expect("repl attaches");

    let scripts_for_push = Arc::clone(&scripts);
    std::thread::spawn(move || {
        std::thread::sleep(Duration::from_millis(150));
        scripts_for_push
            .lock()
            .expect("script lock")
            .push(Fixture::with_description().describe_save_update());
    });
    assert_eq!(
        rendered(&repl.step("timeout 5000").await)[0],
        "timeout = 5000 ms"
    );
    let out = rendered(
        &repl
            .step(r#"assert description role Button Save is "Saves every change""#)
            .await,
    );
    assert!(
        out[0].contains("assert description — "),
        "the restatement satisfies: {out:?}"
    );

    rendered(&repl.step("events on").await);
    rendered(
        &repl
            .step(r#"assert description role Button Install is "Installs""#)
            .await,
    );
    tokio::time::sleep(std::time::Duration::from_millis(80)).await;
    let out = rendered(&repl.step("ping").await);
    assert!(
        out.iter().any(|l| l.starts_with("event ")),
        "the `events on` stream keeps flowing after an assertion: {out:?}"
    );
    rendered(&repl.step("events off").await);

    handle.shutdown();
}

/// The `describe` row rides the identity read (m66 — the m64 record's
/// named standing gap closed at the prompt): the M36 facts render with
/// the description fact named when the driver answers the appended
/// `DescribeIdentity` domain — one handle-addressed round trip, no
/// whole-set walk. A node without the fact renders the m37 shape
/// unchanged (the absent fact renders nothing, never `null`).
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn repl_describe_row_rides_the_identity_read() {
    let path = socket_path("repl-describe-identity.sock");
    let handle = guiwright_driver::spawn_session_server_with(
        path.clone(),
        || MockAdapter::with_fixture(&Fixture::with_description()),
        guiwright_driver::ServerOptions::default(),
    )
    .expect("server binds");
    let mut repl = Repl::connect(&ConnectTarget::Uds(path))
        .await
        .expect("repl attaches");

    // The described row: the m37 facts plus the fact named.
    let out = rendered(&repl.step("describe role Button Install").await);
    assert_eq!(out.len(), 1, "{out:?}");
    assert!(out[0].contains("Button \"Install\""), "{out:?}");
    assert!(
        out[0].contains(r#"description "Installs the latest build""#),
        "the description fact named at the prompt: {out:?}"
    );

    // The undescribed row: the m37 shape, unchanged (the absent fact
    // renders nothing — the name and the value never answer a
    // description read, the m38 rule).
    let out = rendered(&repl.step("describe role Button Save").await);
    assert_eq!(out.len(), 1, "{out:?}");
    assert!(out[0].contains("Button \"Save\""), "{out:?}");
    assert!(!out[0].contains("description"), "{out:?}");

    handle.shutdown();
}

/// The REPL state-assertion rows (m74 — the m73 seam assertions'
/// interactive half, the m43/m61/m62 pattern): `assert checked <get-args…>
/// is <word>` / `assert enabled <get-args…> is enabled|disabled` /
/// `assert focused <get-args…>` ride the `ClientConn::expect_checked` /
/// `expect_enabled` / `expect_focused` seam over a real socket — the
/// four-way checked word demanded exactly, the satisfying m68 row
/// rendered with the state facts named, the typed timeout naming the
/// seam's state word and the fact the last evaluation found, and the
/// grammar's usage lines. Its own checkbox-trio session — the base
/// buttons fixture stays byte-stable for the assertion rows above.
/// (The m66 body-budget split: the wake-and-re-read halves ride
/// `repl_state_assert_rows_wake_on_the_push` below.)
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn repl_state_assert_rows_wait_on_the_client_seam() {
    let path = socket_path("repl-assert-state.sock");
    let handle = guiwright_driver::spawn_session_server_with(
        path.clone(),
        || MockAdapter::with_fixture(&Fixture::with_checkboxes()),
        guiwright_driver::ServerOptions::default(),
    )
    .expect("server binds");
    let mut repl = Repl::connect(&ConnectTarget::Uds(path))
        .await
        .expect("repl attaches");

    assert_state_rows_satisfied_on_entry(&mut repl).await;
    assert_state_rows_validate_their_grammar(&mut repl).await;
    assert_state_rows_print_the_typed_timeout(&mut repl).await;
    assert_state_rows_discoverable_and_read_not_store(&mut repl).await;

    handle.shutdown();
}

/// The satisfied forms: the four-way checked word demanded exactly (a
/// mixed checkbox is not an unchecked one; a not-checkable role is the
/// total fact, not an error), the enabled boolean both ways, the seeded
/// focus answering the window row — each satisfying row rendered as the
/// m68 facts with the state three named.
async fn assert_state_rows_satisfied_on_entry(repl: &mut Repl) {
    // The checked row: the fixture's "Notifications" is toggled True
    // from the start — the satisfying m68 row renders the facts.
    let out = rendered(
        &repl
            .step("assert checked role CheckBox Notifications is checked")
            .await,
    );
    assert_eq!(out.len(), 1, "{out:?}");
    assert!(out[0].starts_with("assert checked — "), "{out:?}");
    assert!(out[0].contains(r#"CheckBox "Notifications""#), "{out:?}");
    assert!(
        out[0].contains("state unfocused enabled checked"),
        "{out:?}"
    );

    // The unchecked word answers the same row set (the second checkbox).
    let out = rendered(
        &repl
            .step("assert checked role CheckBox \"Dark mode\" is unchecked")
            .await,
    );
    assert_eq!(out.len(), 1, "{out:?}");
    assert!(out[0].starts_with("assert checked — "), "{out:?}");

    // The tri-state demanded exactly: the mixed word satisfies the mixed
    // checkbox — and would never satisfy an unchecked one (the m73 rule).
    let out = rendered(
        &repl
            .step("assert checked role CheckBox \"Partially installed\" is mixed")
            .await,
    );
    assert_eq!(out.len(), 1, "{out:?}");
    assert!(
        out[0].contains("state unfocused enabled mixed-checked"),
        "{out:?}"
    );

    // The four-way word's total fact: a not-checkable role answers
    // `not-checkable` — a fact, never an error (the m68 rule at the
    // prompt).
    let out = rendered(
        &repl
            .step("assert checked role Button Save is not-checkable")
            .await,
    );
    assert_eq!(out.len(), 1, "{out:?}");
    assert!(
        out[0].contains("state unfocused enabled not checkable"),
        "{out:?}"
    );

    // The enabled row, both ways: the live checkbox answers `enabled`,
    // the base fixture's disabled `Confirm` answers `disabled`.
    let out = rendered(
        &repl
            .step("assert enabled role CheckBox Notifications is enabled")
            .await,
    );
    assert_eq!(out.len(), 1, "{out:?}");
    assert!(out[0].starts_with("assert enabled — "), "{out:?}");
    let out = rendered(
        &repl
            .step("assert enabled role Button Confirm is disabled")
            .await,
    );
    assert_eq!(out.len(), 1, "{out:?}");
    assert!(
        out[0].contains("state unfocused disabled not checkable"),
        "{out:?}"
    );

    // The focus row: the fixture seeds the focus at the window root, so
    // the window row answers — the fact the walk carries.
    let out = rendered(&repl.step(r#"assert focused role Window "Test App""#).await);
    assert_eq!(out.len(), 1, "{out:?}");
    assert!(out[0].starts_with("assert focused — "), "{out:?}");
    assert!(
        out[0].contains("state focused enabled not checkable"),
        "{out:?}"
    );
}

/// The grammar validation: one error line naming the grammar per
/// mistake, the session usable after (the survival rule).
async fn assert_state_rows_validate_their_grammar(repl: &mut Repl) {
    // A missing tail names the checked grammar.
    let out = rendered(&repl.step("assert checked").await);
    assert_eq!(out.len(), 1, "{out:?}");
    assert!(out[0].contains("`assert checked` needs"), "{out:?}");
    assert!(
        out[0].contains("checked | unchecked | mixed | not-checkable"),
        "{out:?}"
    );

    // A missing separator names the same grammar (the `is` delimiter).
    let out = rendered(
        &repl
            .step("assert checked role CheckBox Notifications")
            .await,
    );
    assert_eq!(out.len(), 1, "{out:?}");
    assert!(
        out[0].contains("checked | unchecked | mixed | not-checkable"),
        "{out:?}"
    );

    // An unknown checked word names the four-way vocabulary.
    let out = rendered(
        &repl
            .step("assert checked role CheckBox Notifications is bogus")
            .await,
    );
    assert_eq!(out.len(), 1, "{out:?}");
    assert!(out[0].contains("unknown checked word `bogus`"), "{out:?}");

    // An unknown enabled word names the boolean pair.
    let out = rendered(&repl.step("assert enabled role Button Save is maybe").await);
    assert_eq!(out.len(), 1, "{out:?}");
    assert!(out[0].contains("unknown enabled word `maybe`"), "{out:?}");
    assert!(out[0].contains("enabled | disabled"), "{out:?}");

    // The focused row takes no expectation: the fact itself is the
    // demand (the seam's typed timeout is the honest negative).
    let out = rendered(
        &repl
            .step("assert focused role Button Save is focused")
            .await,
    );
    assert_eq!(out.len(), 1, "{out:?}");
    assert!(
        out[0].contains("`assert focused` takes no expectation"),
        "{out:?}"
    );

    // The kinds usage line teaches the whole grammar: the state kinds
    // ride beside the m61/m62/m64 words.
    let out = rendered(&repl.step("assert shiny role Button is 1").await);
    assert_eq!(out.len(), 1, "{out:?}");
    assert!(out[0].contains("checked | enabled | focused"), "{out:?}");
    assert_eq!(rendered(&repl.step("ping").await), vec!["pong"]);
}

/// A spent budget prints the typed timeout — the seam's state word
/// (`be checked` / `be enabled` / `be focused`), the locator and the
/// fact the last evaluation found (the failures-name-names discipline),
/// and the empty set stays pending (waitable — nodes stream in, the
/// m54 empty-content rule's shape).
async fn assert_state_rows_print_the_typed_timeout(repl: &mut Repl) {
    assert_eq!(
        rendered(&repl.step("timeout 150").await)[0],
        "timeout = 150 ms"
    );
    let out = rendered(
        &repl
            .step("assert checked role CheckBox Notifications is unchecked")
            .await,
    );
    assert_eq!(out.len(), 1, "{out:?}");
    assert!(
        out[0].contains("wait be checked timed out after 150 ms"),
        "{out:?}"
    );
    assert!(
        out[0].contains("checked is Checked, expected Unchecked"),
        "{out:?}"
    );

    let out = rendered(
        &repl
            .step("assert enabled role CheckBox Notifications is disabled")
            .await,
    );
    assert_eq!(out.len(), 1, "{out:?}");
    assert!(
        out[0].contains("wait be enabled timed out after 150 ms"),
        "{out:?}"
    );
    assert!(
        out[0].contains("enabled is true, expected false"),
        "{out:?}"
    );

    // The focus never arrives on the checkbox (the seeded focus stays at
    // the window root) — the budget names the fact.
    let out = rendered(
        &repl
            .step("assert focused role CheckBox Notifications")
            .await,
    );
    assert_eq!(out.len(), 1, "{out:?}");
    assert!(
        out[0].contains("wait be focused timed out after 150 ms"),
        "{out:?}"
    );
    assert!(
        out[0].contains("focused is false, expected true"),
        "{out:?}"
    );

    // An empty set stays pending (the m54 empty-content rule's shape):
    // the spent budget names the empty set, not a found fact.
    let out = rendered(&repl.step("assert checked testid ghost is checked").await);
    assert_eq!(out.len(), 1, "{out:?}");
    assert!(
        out[0].contains("no match yet (the set is empty)"),
        "{out:?}"
    );

    assert_eq!(
        rendered(&repl.step("timeout 5000").await)[0],
        "timeout = 5000 ms"
    );
}

/// The vocabulary is discoverable (the help lists the rows) and the
/// read-not-store rule held: `last` keeps the node `get` aimed at.
async fn assert_state_rows_discoverable_and_read_not_store(repl: &mut Repl) {
    let help_text = rendered(&repl.step("help").await);
    assert!(
        help_text.iter().any(|l| l.contains("assert checked")),
        "{help_text:?}"
    );
    assert!(
        help_text.iter().any(|l| l.contains("assert focused")),
        "{help_text:?}"
    );

    rendered(&repl.step("get role Button Cancel").await);
    rendered(
        &repl
            .step("assert checked role Button Save is not-checkable")
            .await,
    );
    assert!(ok_line(&repl.step("last").await).contains("\"Cancel\""));
}

/// The state assertions are waitable (m73's wake-and-re-read half at the
/// prompt): the "Dark mode" checkbox flips checked a moment after attach
/// and the focus moves to "Notifications" later still — each assertion
/// stays pending until its pushed `TreeChanged` wakes the re-read.
/// Event-driven, no polling (§15.3) — and the `events on` filter
/// survives the assertions' subscription windows (the m43 rule).
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn repl_state_assert_rows_wake_on_the_push() {
    let scripts: Arc<Mutex<Vec<TreeUpdate>>> = Arc::new(Mutex::new(Vec::new()));
    let scripts_for_app = Arc::clone(&scripts);
    let path = socket_path("repl-assert-state-wake.sock");
    let handle = guiwright_driver::spawn_session_server_with(
        path.clone(),
        move || {
            MockAdapter::with_fixture(&Fixture::with_checkboxes())
                .with_shared_scripts(scripts_for_app)
        },
        guiwright_driver::ServerOptions {
            log_tail: true,
            ..guiwright_driver::ServerOptions::default()
        },
    )
    .expect("server binds");
    let mut repl = Repl::connect(&ConnectTarget::Uds(path))
        .await
        .expect("repl attaches");

    // The app checks "Dark mode" a moment after attach: the assertion
    // subscribes, evaluates (Unchecked — pending), and wakes on the
    // pushed TreeChanged (the m61 scripted shape at state width).
    let scripts_for_flip = Arc::clone(&scripts);
    std::thread::spawn(move || {
        std::thread::sleep(Duration::from_millis(150));
        if let Some(update) = Fixture::with_checkboxes()
            .checkbox_toggle_update(accesskit::NodeId(10), accesskit::Toggled::True)
        {
            scripts_for_flip.lock().expect("script lock").push(update);
        }
    });
    assert_eq!(
        rendered(&repl.step("timeout 5000").await)[0],
        "timeout = 5000 ms"
    );
    let out = rendered(
        &repl
            .step("assert checked role CheckBox \"Dark mode\" is checked")
            .await,
    );
    assert_eq!(out.len(), 1, "{out:?}");
    assert!(
        out[0].contains("state unfocused enabled checked"),
        "{out:?}"
    );

    // The app focuses "Notifications" later still: the focus rides the
    // scripted update's `focus` word (the same field a real toolkit's
    // focus change carries), the wake fires on the pushed TreeChanged.
    let scripts_for_focus = Arc::clone(&scripts);
    std::thread::spawn(move || {
        std::thread::sleep(Duration::from_millis(150));
        scripts_for_focus
            .lock()
            .expect("script lock")
            .push(accesskit::TreeUpdate {
                nodes: vec![],
                tree: None,
                tree_id: accesskit::TreeId::ROOT,
                focus: accesskit::NodeId(9),
            });
    });
    let out = rendered(
        &repl
            .step("assert focused role CheckBox Notifications")
            .await,
    );
    assert_eq!(out.len(), 1, "{out:?}");
    assert!(
        out[0].contains("state focused enabled checked"),
        "the satisfying row carries the arrived focus: {out:?}"
    );

    // The `events on` filter survives both assertion windows (the m43
    // restore rule).
    rendered(&repl.step("events on").await);
    rendered(
        &repl
            .step("assert enabled role CheckBox Notifications is enabled")
            .await,
    );
    tokio::time::sleep(Duration::from_millis(80)).await;
    let out = rendered(&repl.step("ping").await);
    assert!(
        out.iter().any(|l| l.starts_with("event ")),
        "the `events on` stream keeps flowing after an assertion: {out:?}"
    );
    rendered(&repl.step("events off").await);

    handle.shutdown();
}

/// The editable/read-only assertion rows at the prompt (m28's deferred
/// half's interactive half — the m74 state rows' shape carried to the
/// effective-editable fact): the `Bio` input answers `editable`, the
/// flagged `Serial` input and the role-rule read-only buttons answer
/// `readonly`, each satisfying row rendered as the m68 facts with the
/// editable fact named.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn repl_editable_assert_rows_wait_on_the_client_seam() {
    let path = socket_path("repl-assert-editable.sock");
    let handle = guiwright_driver::spawn_session_server_with(
        path.clone(),
        || MockAdapter::with_fixture(&Fixture::with_readonly()),
        guiwright_driver::ServerOptions::default(),
    )
    .expect("server binds");
    let mut repl = Repl::connect(&ConnectTarget::Uds(path))
        .await
        .expect("repl attaches");

    editable_rows_satisfied_on_entry(&mut repl).await;
    editable_rows_validate_their_grammar(&mut repl).await;
    editable_rows_print_the_typed_timeout(&mut repl).await;
    editable_rows_discoverable_and_read_not_store(&mut repl).await;

    handle.shutdown();
}

/// The satisfied forms: the editable boolean both ways (the `Bio` input
/// answers `editable`, the flagged `Serial` input answers `readonly`),
/// the pair-member spelling riding the `assert readonly` row (the fact
/// itself the demand — the focused shape), and the role-rule read-only
/// buttons answering without any flag (the M28 effective fact, never
/// the raw flag).
async fn editable_rows_satisfied_on_entry(repl: &mut Repl) {
    // The editable row: the `Bio` input carries no read-only flag — the
    // satisfying row renders the m68 facts with the editable fact named.
    let out = rendered(
        &repl
            .step("assert editable role TextInput Bio is editable")
            .await,
    );
    assert_eq!(out.len(), 1, "{out:?}");
    assert!(out[0].starts_with("assert editable — "), "{out:?}");
    assert!(out[0].contains(r#"TextInput "Bio""#), "{out:?}");
    assert!(
        out[0].contains("state unfocused enabled not checkable editable"),
        "{out:?}"
    );

    // The inverted word answers the flagged input through the same row
    // kind (the `not()` negative's positive form — one kind, two words).
    let out = rendered(
        &repl
            .step("assert editable role TextInput Serial is readonly")
            .await,
    );
    assert_eq!(out.len(), 1, "{out:?}");
    assert!(
        out[0].contains("state unfocused enabled not checkable read-only"),
        "{out:?}"
    );

    // The pair-member spelling: the fact itself is the demand, the
    // seam's typed timeout the honest negative (the focused shape).
    let out = rendered(&repl.step("assert readonly role TextInput Serial").await);
    assert_eq!(out.len(), 1, "{out:?}");
    assert!(out[0].starts_with("assert readonly — "), "{out:?}");
    assert!(
        out[0].contains("state unfocused enabled not checkable read-only"),
        "{out:?}"
    );

    // The effective fact folds the role rules: a button carries no
    // read-only flag yet answers read-only (the M28 rule at the prompt).
    let out = rendered(&repl.step("assert readonly role Button Save").await);
    assert_eq!(out.len(), 1, "{out:?}");
    assert!(
        out[0].contains("state unfocused enabled not checkable read-only"),
        "{out:?}"
    );
}

/// The grammar validation: one error line naming the grammar per
/// mistake, the session usable after (the survival rule).
async fn editable_rows_validate_their_grammar(repl: &mut Repl) {
    // A missing tail names the editable grammar.
    let out = rendered(&repl.step("assert editable").await);
    assert_eq!(out.len(), 1, "{out:?}");
    assert!(out[0].contains("`assert editable` needs"), "{out:?}");
    assert!(out[0].contains("editable | readonly"), "{out:?}");

    // A missing separator names the same grammar (the `is` delimiter).
    let out = rendered(&repl.step("assert editable role TextInput Bio").await);
    assert_eq!(out.len(), 1, "{out:?}");
    assert!(out[0].contains("editable | readonly"), "{out:?}");

    // An unknown editable word names the boolean pair.
    let out = rendered(
        &repl
            .step("assert editable role TextInput Bio is maybe")
            .await,
    );
    assert_eq!(out.len(), 1, "{out:?}");
    assert!(out[0].contains("unknown editable word `maybe`"), "{out:?}");
    assert!(out[0].contains("editable | readonly"), "{out:?}");

    // The readonly row takes no expectation: the fact itself is the
    // demand (the seam's typed timeout is the honest negative).
    let out = rendered(
        &repl
            .step("assert readonly role TextInput Bio is editable")
            .await,
    );
    assert_eq!(out.len(), 1, "{out:?}");
    assert!(
        out[0].contains("`assert readonly` takes no expectation"),
        "{out:?}"
    );

    // The kinds usage line teaches the whole grammar: the editable pair
    // rides beside the m61/m62/m64/m74 words.
    let out = rendered(&repl.step("assert shiny role Button is 1").await);
    assert_eq!(out.len(), 1, "{out:?}");
    assert!(out[0].contains("editable | readonly"), "{out:?}");
    assert_eq!(rendered(&repl.step("ping").await), vec!["pong"]);
}

/// A spent budget prints the typed timeout — the seam's state word
/// (`be editable` / `be read-only`), the locator and the fact the last
/// evaluation found (the failures-name-names discipline), and the empty
/// set stays pending (waitable — nodes stream in, the m54 empty-content
/// rule's shape).
async fn editable_rows_print_the_typed_timeout(repl: &mut Repl) {
    assert_eq!(
        rendered(&repl.step("timeout 150").await)[0],
        "timeout = 150 ms"
    );
    let out = rendered(
        &repl
            .step("assert editable role TextInput Serial is editable")
            .await,
    );
    assert_eq!(out.len(), 1, "{out:?}");
    assert!(
        out[0].contains("wait be editable timed out after 150 ms"),
        "{out:?}"
    );
    assert!(
        out[0].contains("editable is false, expected true"),
        "{out:?}"
    );

    let out = rendered(&repl.step("assert readonly role TextInput Bio").await);
    assert_eq!(out.len(), 1, "{out:?}");
    assert!(
        out[0].contains("wait be read-only timed out after 150 ms"),
        "{out:?}"
    );
    assert!(
        out[0].contains("editable is true, expected false"),
        "{out:?}"
    );

    // An empty set stays pending (the m54 empty-content rule's shape):
    // the spent budget names the empty set, not a found fact.
    let out = rendered(&repl.step("assert editable testid ghost is editable").await);
    assert_eq!(out.len(), 1, "{out:?}");
    assert!(
        out[0].contains("no match yet (the set is empty)"),
        "{out:?}"
    );

    assert_eq!(
        rendered(&repl.step("timeout 5000").await)[0],
        "timeout = 5000 ms"
    );
}

/// The vocabulary is discoverable (the help lists the rows) and the
/// read-not-store rule held: `last` keeps the node `get` aimed at.
async fn editable_rows_discoverable_and_read_not_store(repl: &mut Repl) {
    let help_text = rendered(&repl.step("help").await);
    assert!(
        help_text.iter().any(|l| l.contains("assert editable")),
        "{help_text:?}"
    );
    assert!(
        help_text.iter().any(|l| l.contains("assert readonly")),
        "{help_text:?}"
    );

    rendered(&repl.step("get role Button Cancel").await);
    rendered(&repl.step("assert readonly role Button Save").await);
    assert!(ok_line(&repl.step("last").await).contains("\"Cancel\""));
}

/// The editable assertions are waitable (the m74 wake-and-re-read half
/// at effective-state width): the `Bio` input flips read-only a moment
/// after attach and the pending `readonly` demand wakes on the pushed
/// `TreeChanged`. Event-driven, no polling (§15.3) — and the `events on`
/// filter survives the assertion's subscription window (the m43 rule).
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn repl_editable_assert_rows_wake_on_the_push() {
    let scripts: Arc<Mutex<Vec<TreeUpdate>>> = Arc::new(Mutex::new(Vec::new()));
    let scripts_for_app = Arc::clone(&scripts);
    let path = socket_path("repl-assert-editable-wake.sock");
    let handle = guiwright_driver::spawn_session_server_with(
        path.clone(),
        move || {
            MockAdapter::with_fixture(&Fixture::with_readonly())
                .with_shared_scripts(scripts_for_app)
        },
        guiwright_driver::ServerOptions {
            log_tail: true,
            ..guiwright_driver::ServerOptions::default()
        },
    )
    .expect("server binds");
    let mut repl = Repl::connect(&ConnectTarget::Uds(path))
        .await
        .expect("repl attaches");

    // The app flags the `Bio` input read-only a moment after attach:
    // the assertion subscribes, evaluates (editable — pending), and
    // wakes on the pushed TreeChanged (the m61 scripted shape at
    // effective-state width, the M28 flip the fixture carries).
    let scripts_for_flip = Arc::clone(&scripts);
    std::thread::spawn(move || {
        std::thread::sleep(Duration::from_millis(150));
        if let Some(update) =
            Fixture::with_readonly().input_readonly_update(accesskit::NodeId(12), true)
        {
            scripts_for_flip.lock().expect("script lock").push(update);
        }
    });
    assert_eq!(
        rendered(&repl.step("timeout 5000").await)[0],
        "timeout = 5000 ms"
    );
    let out = rendered(
        &repl
            .step("assert editable role TextInput Bio is readonly")
            .await,
    );
    assert_eq!(out.len(), 1, "{out:?}");
    assert!(
        out[0].contains("state unfocused enabled not checkable read-only"),
        "the satisfying row carries the arrived flag: {out:?}"
    );

    // The `events on` filter survives the assertion window (the m43
    // restore rule).
    rendered(&repl.step("events on").await);
    rendered(&repl.step("assert readonly role TextInput Serial").await);
    tokio::time::sleep(Duration::from_millis(80)).await;
    let out = rendered(&repl.step("ping").await);
    assert!(
        out.iter().any(|l| l.starts_with("event ")),
        "the `events on` stream keeps flowing after an assertion: {out:?}"
    );
    rendered(&repl.step("events off").await);

    handle.shutdown();
}

/// The m89 select vocabulary at the prompt (the m19 record's named §16
/// follow-on): the `select` row rides the wire's appended
/// `SelectOption` variant — the option by accessible name, the
/// `ActionDone` detail rendered verbatim.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn repl_select_row_applies_the_option() {
    let path = socket_path("repl-select.sock");
    let handle = spawn_session_server(path.clone(), || {
        MockAdapter::with_fixture(&Fixture::with_combobox())
    })
    .expect("server binds");

    let mut repl = Repl::connect(&ConnectTarget::Uds(path))
        .await
        .expect("repl attaches over uds");

    assert_eq!(
        ok_line(&repl.step("get role ComboBox Country").await),
        "resolved ComboBox \"Country\" (generation 0) rect=[16,204 → 176,236]"
    );
    let out = rendered(&repl.step(r#"select "France""#).await);
    assert_eq!(out.len(), 1, "{out:?}");
    assert!(
        out[0].starts_with(r#"ComboBox "Country": select_option("France") (frame "#),
        "{out:?}"
    );

    // Missing arguments are single error lines (the m61 grammar rule).
    assert_eq!(
        rendered(&repl.step("select").await),
        vec!["error: `select <option>` needs an argument"]
    );

    handle.shutdown();
}

/// The m90 scroll-into-view vocabulary at the prompt: the
/// `scrollintoview` row rides the wire's appended `ScrollIntoView`
/// variant, the `ActionDone` detail rendered verbatim.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn repl_scroll_into_view_row_applies() {
    let path = socket_path("repl-scroll-view.sock");
    let handle = spawn_session_server(path.clone(), || {
        MockAdapter::with_fixture(&Fixture::buttons())
    })
    .expect("server binds");

    let mut repl = Repl::connect(&ConnectTarget::Uds(path))
        .await
        .expect("repl attaches over uds");

    assert_eq!(
        ok_line(&repl.step("get role button Save").await),
        "resolved Button \"Save\" (generation 0) rect=[16,16 → 136,48]"
    );
    let out = rendered(&repl.step("scrollintoview").await);
    assert_eq!(out.len(), 1, "{out:?}");
    assert!(
        out[0].starts_with(r#"Button "Save": scroll_into_view_if_needed (frame "#),
        "{out:?}"
    );

    // The verb takes no arguments (the m61 grammar rule).
    assert_eq!(
        rendered(&repl.step("scrollintoview now").await),
        vec!["error: `scrollintoview` takes no arguments"]
    );

    handle.shutdown();
}

// The m11 record's named CLI milestone (docs/m11-full-tree-snapshot.md §5,
// the m13 note standing): *"The REPL prints text; a `--json` output mode
// for machine consumers rides the CLI's output-formatting milestones."*
// The machine-readable mode: every step renders as **one JSON document**
// — the lines carry their kind word (`ok`/`info`/`warn`/`err`) and raw
// text beside the rendered form's `error: ` prefix, the exit flag rides
// the document, and a dump's rows stay machine-readable end to end over
// the real UDS session.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn repl_json_output_mode_is_machine_readable() {
    let path = socket_path("repl-json.sock");
    let handle = spawn_session_server(path.clone(), || {
        MockAdapter::with_fixture(&Fixture::buttons())
    })
    .expect("server binds");

    let mut repl = Repl::connect(&ConnectTarget::Uds(path))
        .await
        .expect("repl attaches over uds");

    // A dump step: one JSON document, `ok` lines with raw text, no exit.
    let doc = repl.step("snapshot full").await.to_json_string();
    let parsed: serde_json::Value =
        serde_json::from_str(&doc).expect("each step answers one JSON document");
    assert_eq!(parsed["exit"], serde_json::Value::Bool(false));
    let lines = parsed["lines"].as_array().expect("lines ride the document");
    assert!(!lines.is_empty(), "{parsed:?}");
    assert!(
        lines
            .iter()
            .all(|l| l["kind"].is_string() && l["text"].is_string()),
        "every line carries kind + text: {parsed:?}"
    );
    assert_eq!(lines[0]["kind"], "ok", "{parsed:?}");
    let text = lines[0]["text"].as_str().expect("raw text");
    assert!(
        text.contains("windows") || text.contains("nodes"),
        "the dump's summary row stays machine-readable: {text}"
    );

    // A failed step: the kind word is `err` and the text is the raw
    // message (no `error: ` prefix — the front-end's text-mode decoration
    // stays out of the machine document).
    let doc = repl.step("get role button Ghost").await.to_json_string();
    let parsed: serde_json::Value = serde_json::from_str(&doc).expect("one JSON document");
    let lines = parsed["lines"].as_array().expect("lines array");
    assert_eq!(lines[0]["kind"], "err", "{parsed:?}");
    assert!(
        !lines[0]["text"]
            .as_str()
            .expect("raw text")
            .starts_with("error: "),
        "the prefix stays text-mode only: {parsed:?}"
    );

    // The exit flag rides the document (`bye`).
    let doc = repl.step("bye").await.to_json_string();
    let parsed: serde_json::Value = serde_json::from_str(&doc).expect("one JSON document");
    assert_eq!(parsed["exit"], serde_json::Value::Bool(true));

    handle.shutdown();
}

/// The REPL filter grammar (m93 — the m91/m92 records' named standing
/// gap: "the REPL's get-args vocabulary speaks no filter rows (`has_not`
/// included)"). The §8.1 narrowing words ride the shared get-args parse
/// as postfix words — `has_text <text…>`, `has_not <get-args…>`,
/// `has <get-args…>`, `first` / `last` / `nth <N>` — composed in order
/// (source first, narrowing after, the kit locator DSL's composition
/// order), so every get-args command speaks them: the reads, the strict
/// `get`, the assertion rows. No wire change (the `Filter`/`Has` rows
/// shipped with M34/m91 and the resolver nests them already).
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn repl_filter_rows_in_get_args() {
    let path = socket_path("repl-filter.sock");
    let handle = spawn_session_server(path.clone(), || {
        MockAdapter::with_fixture(&Fixture::buttons())
    })
    .expect("server binds");
    let mut repl = Repl::connect(&ConnectTarget::Uds(path))
        .await
        .expect("repl attaches");

    // `has_text`: the positive text probe over the set read — the fuzzy
    // default (substring, case-insensitive) is the TextMatch default the
    // kit sugar and the m92 TS helper speak.
    assert_eq!(
        rendered(&repl.step("count role Button has_text Save").await),
        vec!["1 match (Button has_text \"Save\")"],
    );
    assert_eq!(
        rendered(&repl.step("count role Button has_text save").await),
        vec!["1 match (Button has_text \"save\")"],
    );
    assert_eq!(
        rendered(&repl.step("count role Button has_text Ghost").await),
        vec!["0 matches (Button has_text \"Ghost\")"],
    );

    // `has`: the m91 positive selector filter — the ancestor keeps
    // itself (the group whose subtree holds a button answers; the
    // `All` chain answers the buttons, the m91 record's distinction).
    assert_eq!(
        rendered(&repl.step("count role Group has role Button").await),
        vec!["1 match (Group has Button)"],
    );

    // `has_not`: the m34 inverted filter — the buttons that hold no
    // text "Confirm" (Save, Cancel, Invisible), and the leaf rule: a
    // button's subtree is itself, so `has_not role Button` excludes
    // every button (the m34 leaf pin at the prompt).
    assert_eq!(
        rendered(&repl.step("count role Button has_not text Confirm").await),
        vec!["3 matches (Button has_not text \"Confirm\")"],
    );
    assert_eq!(
        rendered(&repl.step("count role Button has_not role Button").await),
        vec!["0 matches (Button has_not Button)"],
    );

    // The nth forms: document order (Save, Cancel, Invisible, Confirm),
    // 0-based `nth N` (the resolver's pick — `ordered.nth(i)`).
    assert_eq!(
        rendered(&repl.step("count role Button first").await),
        vec!["1 match (Button first)"],
    );
    assert_eq!(
        rendered(&repl.step("count role Button last").await),
        vec!["1 match (Button last)"],
    );
    assert_eq!(
        rendered(&repl.step("count role Button nth 1").await),
        vec!["1 match (Button nth 1)"],
    );

    // The fold composes in order — the `has_text` probe first, the nth
    // pick after (the kit's `.has_text(..).first()` composition order).
    let out = rendered(&repl.step("all role Button has_text Save first").await);
    assert_eq!(out.len(), 1, "{out:?}");
    assert!(
        out[0].starts_with("Button \"Save\" (generation 0)"),
        "{out:?}"
    );

    // The strict `get` rides the grammar: the filtered resolve stores
    // the current node and the action vocabulary aims it — the full
    // click-what-you-see loop speaks filters.
    let get = repl.step("get role Button has_text Save").await;
    assert!(
        ok_line(&get).starts_with("resolved Button has_text \"Save\" (generation 0)"),
        "{get:?}"
    );
    let click = repl.step("click").await;
    // The action row renders the stored describe — the composed form the
    // filtered get resolved (what you aimed with is what it prints).
    assert!(
        ok_line(&click).starts_with(r#"Button has_text "Save": clicked (frame "#),
        "{click:?}"
    );

    // The assertion rows ride the same grammar (the m61 family): the
    // count assert's locator resolves through the filter words.
    assert_eq!(
        rendered(
            &repl
                .step("assert count role Button has_text Save is 1")
                .await
        ),
        vec!["assert count — found 1 (Button has_text \"Save\")"],
    );

    // Error honesty: every filter word demands its argument, a reserved
    // word alone is not a locator, and a non-numeric index names the
    // usage (the grammar's own words, not the base locator's).
    assert_eq!(
        rendered(&repl.step("count role Button has_text").await),
        vec!["error: `has_text` needs text — e.g. `count role Button has_text Save`"],
    );
    assert_eq!(
        rendered(&repl.step("count role Button nth").await),
        vec!["error: `nth` needs a 0-based index — e.g. `count role Button nth 1`"],
    );
    assert_eq!(
        rendered(&repl.step("count role Button nth soon").await),
        vec!["error: not an index value: soon"],
    );
    assert_eq!(
        rendered(&repl.step("count role Button has").await),
        vec!["error: `has` needs a locator — e.g. `count role Group has role Button`"],
    );
    assert_eq!(
        rendered(&repl.step("count role Button has_not").await),
        vec!["error: `has_not` needs a locator — e.g. `count role Button has_not text Confirm`"],
    );
    assert_eq!(
        rendered(&repl.step("count first").await),
        vec!["error: needs a locator — role | text | label | testid | value"],
    );

    // Discoverability: the help carries the filter words (one row).
    let help = rendered(&repl.step("help").await).join("\n");
    assert!(
        help.contains("has_text"),
        "the help lists the filter vocabulary: {help}"
    );

    handle.shutdown();
}

/// The REPL chain tokens (the m93 record's honest-list gap): *"the REPL
/// renders a pasted chain row (`a >> b`) but speaks no syntax for
/// building one — the narrowing words are the prompt's vocabulary, the
/// chain is the DSL's."* The `>>` binder joins full locator segments
/// into the wire's `All` chain — composition order, source first and the
/// descendants after (the kit `locator(child)` shape, M34), every
/// segment speaking the m93 filter words, no wire change
/// (`SelectorV1::All` shipped with M34 and the resolver walks it
/// already). The m93 one-pass-per-surface rule carries: the chain split
/// lives in the shared get-args parse, so every command speaks it.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn repl_chain_rows_in_get_args() {
    let path = socket_path("repl-chain.sock");
    let handle = spawn_session_server(path.clone(), || {
        MockAdapter::with_fixture(&Fixture::buttons())
    })
    .expect("server binds");
    let mut repl = Repl::connect(&ConnectTarget::Uds(path))
        .await
        .expect("repl attaches");

    // The chain answers the descendants — the m91 record's distinction
    // at the prompt: the ancestor `has` keeps the group, the `>>` chain
    // answers the buttons inside its subtree.
    assert_eq!(
        rendered(&repl.step("count role Group has role Button").await),
        vec!["1 match (Group has Button)"],
    );
    assert_eq!(
        rendered(&repl.step("count role Group >> role Button").await),
        vec!["4 matches (Group >> Button)"],
    );

    // Subtree scope at chain width — the leaf rule: a label's subtree is
    // itself, so the chain into it answers nothing (an honest 0, never
    // an error — the m35 read rule).
    assert_eq!(
        rendered(&repl.step("count role Label >> role Button").await),
        vec!["0 matches (Label >> Button)"],
    );

    // Segments speak the m93 narrowing words (the wire nests `Filter`
    // inside `All` already).
    assert_eq!(
        rendered(
            &repl
                .step("count role Group >> role Button has_text Save")
                .await
        ),
        vec!["1 match (Group >> Button has_text \"Save\")"],
    );

    // The `has` filter before the binder: the segment folds first, the
    // chain rides the filtered source (`>>` binds at chain level — a
    // `has`-inner carries no chain, the grammar's documented trade-off).
    assert_eq!(
        rendered(
            &repl
                .step("count role Group has role Button >> role Label")
                .await
        ),
        vec!["1 match (Group has Button >> Label)"],
    );

    // The strict `get` rides the grammar: the chained resolve stores the
    // current node and the action vocabulary aims it — the full
    // click-what-you-see loop speaks chains.
    let get = repl
        .step("get role Group >> role Button has_text Save")
        .await;
    assert!(
        ok_line(&get).starts_with(r#"resolved Group >> Button has_text "Save" (generation 0)"#),
        "{get:?}"
    );
    let click = repl.step("click").await;
    assert!(
        ok_line(&click).starts_with(r#"Group >> Button has_text "Save": clicked (frame "#),
        "{click:?}"
    );

    // The assertion rows ride the same grammar (the m61 family).
    assert_eq!(
        rendered(
            &repl
                .step("assert count role Group >> role Button is 4")
                .await
        ),
        vec!["assert count — found 4 (Group >> Button)"],
    );

    // Error honesty: the binder demands a locator on both sides — a
    // leading, a trailing and a doubled `>>` all name the usage, and the
    // session survives them.
    assert_eq!(
        rendered(&repl.step("count role Button >>").await),
        vec!["error: `>>` needs a locator on both sides — e.g. `count role Group >> role Button`"],
    );
    assert_eq!(
        rendered(&repl.step("count >> role Button").await),
        vec!["error: `>>` needs a locator on both sides — e.g. `count role Group >> role Button`"],
    );
    assert_eq!(
        rendered(&repl.step("count role Button >> >> role Label").await),
        vec!["error: `>>` needs a locator on both sides — e.g. `count role Group >> role Button`"],
    );
    assert_eq!(
        rendered(&repl.step("ping").await),
        vec!["pong"],
        "the session survives the grammar's error paths"
    );

    // Discoverability: the help carries the chain word (one row).
    let help = rendered(&repl.step("help").await).join("\n");
    assert!(
        help.contains(">>"),
        "the help lists the chain binder: {help}"
    );

    handle.shutdown();
}

/// The REPL regex text probes (the m34 record's second standing note,
/// cashed at the prompt — the m93/m94 honest lists' first item: *"No
/// regex `TextPattern` … the REPL's `has_text` word speaks the fuzzy
/// `TextMatch` default only"*). One `/…/` literal — the token form, the
/// `i` flag folding inline — speaks the appended regex rows through the
/// shared get-args parse (the m93/m94 one-seam rule): the base words
/// (`role` name, `text`, `label`, `value`), the `has_text` word, the
/// `>>` chain segments and the `assert` family. The renders speak the
/// literal's own words, the errors are typed at parse time (unclosed,
/// unknown flags, uncompilable — the regex crate's message beside the
/// usage), and the session survives them all.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn repl_regex_text_probes() {
    let path = socket_path("repl-regex.sock");
    let handle = spawn_session_server(path.clone(), || {
        MockAdapter::with_fixture(&Fixture::buttons())
    })
    .expect("server binds");
    let mut repl = Repl::connect(&ConnectTarget::Uds(path))
        .await
        .expect("repl attaches");

    // The text probe: partial by default, case-sensitive until the `i`
    // flag rides — the pattern's own words decide.
    assert_eq!(
        rendered(&repl.step("count text /Save|Cancel/").await),
        vec!["2 matches (text /Save|Cancel/)"],
    );
    assert_eq!(
        rendered(&repl.step("count text /(?i)^save$/").await),
        vec!["1 match (text /(?i)^save$/)"],
    );
    assert_eq!(
        rendered(&repl.step("count text /^save$/").await),
        vec!["0 matches (text /^save$/)"],
        "case-sensitive without the flag — the JS convention the regex family pins"
    );

    // The base words speak the literal too: the role name, the label and
    // the value probes.
    assert_eq!(
        rendered(&repl.step("count role Button /Save|Cancel/").await),
        vec!["2 matches (Button /Save|Cancel/)"],
    );
    assert_eq!(
        rendered(&repl.step("count label /Welcome.*Ada/").await),
        vec!["1 match (label /Welcome.*Ada/)"],
    );
    assert_eq!(
        rendered(&repl.step("count value /ada@example/").await),
        vec!["1 match (value /ada@example/)"],
    );

    // The `has_text` word rides its own appended row (the M64 rule at
    // selector width), the fuzzy form beside it untouched.
    assert_eq!(
        rendered(&repl.step("count role Button has_text /Sav/").await),
        vec!["1 match (Button has_text /Sav/)"],
    );
    assert_eq!(
        rendered(&repl.step("count role Button has_text Save").await),
        vec!["1 match (Button has_text \"Save\")"],
    );

    // The chain segments speak the literal (the m94 vocabulary, the
    // regex probe inside each segment).
    assert_eq!(
        rendered(
            &repl
                .step("count role Group >> role Button /Save|Cancel/")
                .await
        ),
        vec!["2 matches (Group >> Button /Save|Cancel/)"],
    );

    // The assertion rows ride the same grammar (the m61 family).
    assert_eq!(
        rendered(&repl.step("assert count text /Save|Cancel/ is 2").await),
        vec!["assert count — found 2 (text /Save|Cancel/)"],
    );

    // The strict `get` + click loop speaks regex: the composed describe
    // names what resolved, the action aims it.
    let get = repl.step("get role Button /(?i)^cancel$/").await;
    assert!(
        ok_line(&get).starts_with("resolved Button /(?i)^cancel$/ (generation 0)"),
        "{get:?}"
    );
    let click = repl.step("click").await;
    assert!(
        ok_line(&click).starts_with("Button /(?i)^cancel$/: clicked (frame "),
        "{click:?}"
    );

    // Strict mode still refuses through the regex probe — the refusal
    // names the composed render in the core's Playwright words.
    let ambiguous = repl.step("get text /Save|Cancel/").await;
    match ambiguous.lines.first() {
        Some(Line::Err(text)) => {
            assert!(text.contains("resolved to 2 nodes"), "{text}");
            assert!(text.contains("getByText(/Save|Cancel/)"), "{text}");
        }
        other => panic!("expected the strict refusal, got {other:?}"),
    }

    // Error honesty at parse time: an unclosed literal, an unknown flag
    // and an uncompilable pattern all name the usage (and the regex
    // crate's own message when one exists) — the session survives them.
    assert_eq!(
        rendered(&repl.step("count text /unclosed").await),
        vec![
            "error: unclosed regex literal `/unclosed` — a regex literal is one token `/pattern/` with optional `i` flag — e.g. `text /save|cancel/i`"
        ],
    );
    let bad_flags = rendered(&repl.step("count text /save/q").await);
    assert!(
        bad_flags[0].contains("unknown regex flags `q`"),
        "{bad_flags:?}"
    );
    let bad_pattern = rendered(&repl.step("count text /[bad/").await);
    assert!(
        bad_pattern[0].contains("unclosed character class")
            && bad_pattern[0].contains(REGEX_USAGE_TEXT),
        "{bad_pattern:?}"
    );
    assert_eq!(
        rendered(&repl.step("ping").await),
        vec!["pong"],
        "the session survives the grammar's error paths"
    );

    // Discoverability: the help carries the regex row (one line).
    let help = rendered(&repl.step("help").await).join("\n");
    assert!(
        help.contains("/pattern/"),
        "the help lists the regex literal: {help}"
    );

    handle.shutdown();
}

const REGEX_USAGE_TEXT: &str = "a regex literal is one token `/pattern/` with optional `i` flag";
