//! Published GWP schema (§16 "Other-language clients — GWP over the wire;
//! schema-published", M3): a machine-readable JSON description of the V1
//! wire contract — framing, codec rules, transport list, and the
//! **append-only variant tables** other-language clients hard-code.
//!
//! [`gwp_schema_json`] is the single source of truth. The golden test
//! (`tests/schema_golden.rs`) pins the emitted document byte-for-byte
//! against `tests/schema-golden.json` (bless: `GUIWRIGHT_BLESS=1`), so a
//! variant reorder — not just an append — fails the build, exactly like
//! `wire_discriminants_are_append_only`. The committed copy published to
//! `clients/typescript/gwp-schema.json` is regenerated from this function.

use crate::schema::{MAX_BLOB_BYTES, MAX_FRAME_BYTES, PROTO_VERSION, VIDEO_DEFAULT_FPS};

/// A wire variant: its postcard discriminant (the varint variant index)
/// and a human-readable payload shape.
struct Variant {
    index: u64,
    name: &'static str,
    payload: &'static str,
}

const fn v(index: u64, name: &'static str, payload: &'static str) -> Variant {
    Variant {
        index,
        name,
        payload,
    }
}

/// The request table, in wire order (§7). Append-only: `Video` follows
/// `Bye` (M3), `Window` follows `Video` (M6, §16 v0.4 multi-window),
/// `Gesture` follows `Window` (M7, §9 input pipeline), `Screenshot`
/// follows `Gesture` (M10, §7 render domain), `Snapshot` follows
/// `Screenshot` (M11, tree dump), `Subscribe` follows `Snapshot`
/// (M12, event channel), `ResolveAll` follows `Subscribe`
/// (M30, §8.2's set read), `HitTest` follows `ResolveAll`
/// (M32, the hit-test read) and `Describe` follows `HitTest`
/// (M36, the node-describe read), `DescribeAll` follows `Describe`
/// (M39, the describe-all read), `DescribeAllIdentity` follows
/// `DescribeAll` (M64, the description fact's widening),
/// `DescribeIdentity` follows `DescribeAllIdentity` (M66, the same
/// fact set at handle width), `DescribeIdentityState` follows
/// `DescribeIdentity` (M68, the state facts' widening) and
/// `DescribeAllIdentityState` follows `DescribeIdentityState` (M70,
/// the state facts at set width) and `DescribeAllEditable` follows
/// `DescribeAllIdentityState` (m28's deferred half, the effective
/// read-only fact at set width); `Trace` follows the describe family
/// (M97, the §7 archive-control arms); the pinning tests enforce the
/// order.
const REQUESTS: &[Variant] = &[
    v(0, "Hello", "{ proto_version: u32 varint, agent: string }"),
    v(1, "Ping", "—"),
    v(2, "TreeSnapshot", "—"),
    v(
        3,
        "Resolve",
        "{ selector: SelectorV1, timeout_ms: u64 varint }",
    ),
    v(
        4,
        "Action",
        "{ node: NodeKeyV1, generation: u32 varint, action: SemActionV1, force: bool, timeout_ms: u64 varint }",
    ),
    v(
        5,
        "Input",
        "{ events: seq<InputEventV1> } — injected into the sending connection's active window target (M7) → InputQueued",
    ),
    v(6, "Clock", "ClockV1 (see domains.clock)"),
    v(7, "Mock", "MockV1 (see domains.mock)"),
    v(8, "Inspect", "InspectV1 (see domains.inspect)"),
    v(9, "Bye", "—"),
    v(10, "Video", "VideoV1 (see domains.video)"),
    v(11, "Window", "WindowV1 (see domains.window)"),
    v(12, "Gesture", "GestureV1 (see domains.gesture)"),
    v(13, "Screenshot", "ScreenshotV1 (see domains.screenshot)"),
    v(14, "Snapshot", "SnapshotV1 (see domains.snapshot)"),
    v(15, "Subscribe", "SubscribeV1 (see domains.subscribe)"),
    v(
        16,
        "ResolveAll",
        "{ selector: SelectorV1 } — the §8.2 set read (the kit's count()/all() walk, non-strict, never waits) → ResolvedAll; the connection's window scope narrows the walk exactly like Resolve (M30)",
    ),
    v(
        17,
        "HitTest",
        "{ x: f64, y: f64 } — the §8.3 hit-test read: which node occupies the point (physical px, the tree's bounds space — the dump rows' bounds, the resolve rects) → HitTest; the connection's window scope narrows the answer like the resolve paths, empty space answers None (the read is total, M32)",
    ),
    v(
        18,
        "Describe",
        "{ node: NodeKeyV1, generation: u32 varint } — the §8.1 node-describe read (M36): one node's identity facts for a handle the client already holds (a resolve/hit/dump row, the dump-row rule) → Described; handle-addressed, so no window scope applies (the Action boundary), and the generation guard is the Action boundary's — a stale handle is Error { StaleGeneration }, an unknown one Error { UnknownNode }",
    ),
    v(
        19,
        "DescribeAll",
        "{ selector: SelectorV1 } — the §8.2 set read carrying facts (M39, the m37 record's standing gap): the resolve-all walk's rows plus the Described identity facts, one round trip instead of one Describe per row → DescribedAll; the connection's window scope narrows the walk exactly like ResolveAll (M30)",
    ),
    v(
        20,
        "DescribeAllIdentity",
        "{ selector: SelectorV1 } — the same walk carrying the description fact beside the identity four (M64, the m62/m63 records' reserved wire change: the M38 identity family's third assertion rides the door) → DescribedAllIdentity; the M39 encodings stay byte-pinned, the widening is its own domain reusing the DescribeAll payload",
    ),
    v(
        21,
        "DescribeIdentity",
        "{ node: NodeKeyV1, generation: u32 varint } — the identity fact set at handle width (M66, the m64 record's named standing gap): the M36 Describe handle pair in, the M64 identity row out — the identity four plus the description fact, one round trip instead of the whole-set walk → DescribedIdentity; handle-addressed, the Action boundary's generation guard (StaleGeneration / UnknownNode)",
    ),
    v(
        22,
        "DescribeIdentityState",
        "{ node: NodeKeyV1, generation: u32 varint } — the identity fact set plus the state facts at handle width (M68, the m67 record's named standing gap): the M36 Describe handle pair in, the M68 identity-state row out — the identity four, the description fact plus the state three (focused / enabled / checked, see domains.checked_state), one round trip instead of one question per assertion → DescribedIdentityState; handle-addressed, the Action boundary's generation guard (StaleGeneration / UnknownNode)",
    ),
    v(
        23,
        "DescribeAllIdentityState",
        "{ selector: SelectorV1 } — the same walk carrying the state three beside the identity four and the description fact (M70, the m68/m69 records' named standing gap: the state facts at set width) → DescribedAllIdentityState; the M64/M68 encodings stay byte-pinned, the widening is its own domain reusing the DescribeAll payload — one round trip instead of one DescribeIdentityState per row",
    ),
    v(
        24,
        "Trace",
        "TraceV1 (see domains.trace) — the §7 archive-control Start/Stop arms (M97); the Attach arm is the M18 live feed (domains.subscribe + the viewer's LiveFeed), unchanged",
    ),
    v(
        25,
        "DescribeAllEditable",
        "{ selector: SelectorV1 } — the same walk carrying the effective editable fact beside the identity four, the description fact and the state three (m28's deferred half — the m54-family pattern's last uncovered assertion family: the kit's to_be_editable / to_be_readonly rows over the door) → DescribedAllEditable; the M39/M64/M68 encodings stay byte-pinned, the widening is its own domain reusing the DescribeAll payload — one round trip instead of one editable question per row",
    ),
];

/// The response table, in wire order. Append-only: `VideoFile` follows
/// `Bye` (M3), the M6 window replies append at 12–13, the M7
/// `GestureDone` reply at 14, the M10 `Shot` reply at 15, the M11
/// `TreeDump` reply at 16, the M12 event replies (`Event`,
/// `Subscribed`) at 17–18, the M30 `ResolvedAll` reply at 19, the
/// M32 `HitTest` reply at 20, the M36 `Described` reply at 21, the
/// M39 `DescribedAll` reply at 22, the M64 `DescribedAllIdentity`
/// reply at 23, the M66 `DescribedIdentity` reply at 24, the M68
/// `DescribedIdentityState` reply at 25, the M70
/// `DescribedAllIdentityState` reply at 26, the M97 `TraceFile`
/// reply at 27 and the m28-deferred-half `DescribedAllEditable`
/// reply at 28.
const RESPONSES: &[Variant] = &[
    v(
        0,
        "Welcome",
        "{ proto_version: u32 varint, session_id: string, tree_seq: u64 varint, frame_seq: u64 varint, adapter: AdapterInfoV1 }",
    ),
    v(1, "Pong", "—"),
    v(
        2,
        "TreeSnapshot",
        "{ tree_seq: u64 varint, node_count: u64 varint }",
    ),
    v(
        3,
        "Resolved",
        "{ node: NodeKeyV1, generation: u32 varint, rect: option<[f64; 4]> }",
    ),
    v(4, "ActionDone", "{ frame_seq: u64 varint, detail: string }"),
    v(5, "InputQueued", "{ frame_seq: u64 varint }"),
    v(
        6,
        "ClockState",
        "{ virtual_time_ms: option<u64 varint>, paused: bool, steps: u64 varint }",
    ),
    v(7, "MockDone", "{ id: string, detail: string }"),
    v(8, "Codegen", "{ code: string, warnings: seq<string> }"),
    v(9, "Error", "{ code: ErrorCode (u8), message: string }"),
    v(10, "Bye", "—"),
    v(
        11,
        "VideoFile",
        "{ path: string, frames: u64 varint, dropped: u64 varint, duration_ms: u64 varint }",
    ),
    v(12, "Windows", "{ windows: seq<WindowInfoV1> }"),
    v(13, "WindowUsed", "{ handle: string }"),
    v(
        14,
        "GestureDone",
        "{ frame_seq: u64 varint, detail: string }",
    ),
    v(
        15,
        "Shot",
        "{ frame_seq: u64 varint, width: u32 varint, height: u32 varint, png: seq<u8> (PNG-encoded RGBA8) } — PNG rides the frame directly (already DEFLATE-compressed; the LZ4 blob stage would double-encode)",
    ),
    v(
        16,
        "TreeDump",
        "{ tree_seq: u64 varint, node_count: u64 varint, focus: option<NodeKeyV1>, nodes: seq<SnapshotNodeV1 { key: NodeKeyV1, role: string, name: option<string>, value: option<string>, bounds: option<[f64; 4]>, children: u32 varint }> } — depth-first per window root; children counts rebuild the hierarchy",
    ),
    v(
        17,
        "Event",
        "EventV1 (see events) — a server-push event for a subscribed connection, flushed between responses (§15.6 bounded queue); connections that never subscribe never receive one",
    ),
    v(
        18,
        "Subscribed",
        "{ kinds: seq<EventKindV1> } — the subscription ack, echoing the deduplicated kinds now active on this connection (empty after Off)",
    ),
    v(
        19,
        "ResolvedAll",
        "{ matches: seq<ResolvedMatchV1 { node: NodeKeyV1, generation: u32 varint, rect: option<[f64; 4]> }> } — every current match, document order (the count()/all() ordering); each row is directly usable as an Action handle (the dump-row rule, M11); an empty set answers with an empty list (M30)",
    ),
    v(
        20,
        "HitTest",
        "{ hit: option<ResolvedMatchV1 { node: NodeKeyV1, generation: u32 varint, rect: option<[f64; 4]> }> } — the node under the point, None on empty space / outside the aimed window's subtree (the read is total, never an error); the hit row is directly usable as an Action handle (M32)",
    ),
    v(
        21,
        "Described",
        "{ node: NodeKeyV1, generation: u32 varint, role: string, name: option<string>, value: option<string>, bounds: option<[f64; 4]> } — the handle's identity facts (the dump row's facts, one node instead of a walk, M36); the handle echoes the request's and is directly usable as an Action handle",
    ),
    v(
        22,
        "DescribedAll",
        "{ rows: seq<DescribedV1> } — the set read carrying facts (the resolve-all walk's rows plus the Described identity facts, one round trip instead of N, M39); document order, an empty set answers with an empty list",
    ),
    v(
        23,
        "DescribedAllIdentity",
        "{ rows: seq<DescribedIdentityV1 { node: NodeKeyV1, generation: u32 varint, role: string, name: option<string>, value: option<string>, bounds: option<[f64; 4]>, description: option<string> }> } — the same walk's rows carrying the description fact beside the identity four (M64); document order, an empty set answers with an empty list",
    ),
    v(
        24,
        "DescribedIdentity",
        "{ node: NodeKeyV1, generation: u32 varint, role: string, name: option<string>, value: option<string>, bounds: option<[f64; 4]>, description: option<string> } — the M64 identity row at handle width (M66): the request's handle echoed, the identity four plus the description fact; stale and unknown handles ride the typed Error codes",
    ),
    v(
        25,
        "DescribedIdentityState",
        "{ node: NodeKeyV1, generation: u32 varint, role: string, name: option<string>, value: option<string>, bounds: option<[f64; 4]>, description: option<string>, focused: bool, enabled: bool, checked: CheckedStateV1 (see domains.checked_state) } — the identity row's state facts at handle width (M68, the m67 record's named standing gap): the request's handle echoed, the M64 identity row's fields plus the state three (the core Check::Focused / Check::Enabled / Check::Checked reads' shapes at fact width); stale and unknown handles ride the typed Error codes",
    ),
    v(
        26,
        "DescribedAllIdentityState",
        "{ rows: seq<DescribedIdentityStateV1 { node: NodeKeyV1, generation: u32 varint, role: string, name: option<string>, value: option<string>, bounds: option<[f64; 4]>, description: option<string>, focused: bool, enabled: bool, checked: CheckedStateV1 (see domains.checked_state) }> } — the same walk's rows carrying the state three beside the identity four and the description fact (M70, the m68/m69 records' named standing gap); document order, an empty set answers with an empty list",
    ),
    v(
        27,
        "TraceFile",
        "{ path: string, events: u64 varint, frames: u64 varint, records_dropped: u64 varint, archive_bytes: u64 varint } — the finalized gwtrace/v1 archive (M97, §12): the path the client-owned dir landed the file at plus the recorder stats naming what the archive carries (the event rows, the hash-deduped frame set, the ring pressure, the zip size)",
    ),
    v(
        28,
        "DescribedAllEditable",
        "{ rows: seq<DescribedEditableV1 { node: NodeKeyV1, generation: u32 varint, role: string, name: option<string>, value: option<string>, bounds: option<[f64; 4]>, description: option<string>, focused: bool, enabled: bool, checked: CheckedStateV1 (see domains.checked_state), editable: bool }> } — the same walk's rows carrying the effective editable fact beside the identity four, the description fact and the state three (m28's deferred half, the m54-family pattern's last uncovered assertion family); document order, an empty set answers with an empty list",
    ),
];

/// Server-push events (multiplexed by `seq` per topic, §7).
const EVENTS: &[Variant] = &[
    v(0, "TreeChanged", "{ seq: u64 varint }"),
    v(1, "FramePresented", "{ seq: u64 varint, hash: u64 varint }"),
    v(2, "Log", "{ record: string }"),
    v(
        3,
        "StateChange",
        "{ node: NodeKeyV1, checked: CheckedStateV1 } — a node's checked fact moved (the m20 record's named event): the wire Action path's check vocabulary landed and the tri-state actually moved — the subscription answers instead of a tree poll; an action that lands without moving the fact publishes nothing",
    ),
];

fn variants(table: &[Variant]) -> serde_json::Value {
    serde_json::Value::Array(
        table
            .iter()
            .map(|vr| {
                serde_json::json!({
                    "index": vr.index,
                    "name": vr.name,
                    "payload": vr.payload,
                })
            })
            .collect(),
    )
}

/// Domain enums, in wire order (nested one level under their request).
fn domain_table(name: &str, rows: &[(u64, &str, &str)]) -> serde_json::Value {
    serde_json::json!({
        "name": name,
        "variants": rows.iter().map(|(i, n, p)| serde_json::json!({
            "index": i, "name": n, "payload": p,
        })).collect::<Vec<_>>(),
    })
}

/// The domain tables (nested one level under their requests, in wire
/// order) — extracted so [`gwp_schema_json`] stays a single readable
/// document assembly.
fn domains_json() -> serde_json::Value {
    serde_json::json!({
            "clock": domain_table("ClockV1", &[
                (0, "InstallVirtual", "—"),
                (1, "FastForward", "{ ms: u64 varint }"),
                (2, "RunFor", "{ ms: u64 varint }"),
                (3, "Pause", "—"),
                (4, "Resume", "—"),
                (5, "SetTime", "{ ms: u64 varint }"),
                (6, "State", "—"),
            ]),
            "mock": domain_table("MockV1", &[
                (0, "InstallSeam", "{ id: string, response: option<string> }"),
                (1, "Clear", "{ id: string }"),
                (2, "ResetState", "{ scope: string }"),
                (3, "Call", "{ id: string, scope: string }"),
            ]),
            "inspect": domain_table("InspectV1", &[
                (0, "StartRecording", "— → Codegen"),
                (1, "StopRecording", "— → Codegen"),
                (2, "EnableOverlay", "— → Pong; the §13 live overlay session composites hover outlines + interactive-role badges at present time (M8)"),
                (3, "DisableOverlay", "— → Pong; drops the overlay + highlight"),
                (4, "Highlight", "{ node: option<NodeKeyV1> } → Pong; aims the hover outline (None clears it); implies EnableOverlay — Unsupported without an overlay surface (§6.2)"),
            ]),
            "video": domain_table("VideoV1", &[
                (0, "Start", "{ opts: VideoOptsV1 { fps: u32 varint (0 = driver default), dir: option<string> (client-owned artifact dir) } }"),
                (1, "Stop", "—"),
            ]),
            "trace": domain_table("TraceV1", &[
                (0, "Start", "{ opts: TraceOptsV1 { test: string (the §12 meta.json test label), dir: option<string> (client-owned artifact dir, null = GUIWRIGHT_TRACE_DIR or the OS temp dir) } } → Pong; the session records the gwtrace/v1 archive from its own taps (tree diffs, presented frames, protocol calls, the clock ledger folded at stop); the connection's window scope tags the stream (the m6 §5 handle vocabulary); single-slot — a second Start is the typed rejection"),
                (1, "Stop", "— → TraceFile { path, events, frames, records_dropped, archive_bytes }; one final pump lands the last frame before the zip closes; stopping with no recording is the typed rejection"),
            ]),
            "window": domain_table("WindowV1", &[
                (0, "List", "— → Windows"),
                (1, "Use", "{ handle: string (WindowInfoV1.handle) } → WindowUsed | Error { UnknownWindow }; aims the CALLING connection at the target — subsequent Resolves only see that window's subtree (per-connection state, §16 v0.4)"),
            ]),
            "gesture": domain_table("GestureV1", &[
                (0, "Click", "{ x: f64, y: f64, button: PointerButtonV1, count: u32 varint (Playwright clickCount: 1 = click, 2 = double-click) } → GestureDone; synthesized as move→down→up ×count (§9)"),
                (1, "Drag", "{ from_x: f64, from_y: f64, to_x: f64, to_y: f64, button: PointerButtonV1 } → GestureDone; down→ratchet-interpolated moves (adapter pacing, ~5 px/tick)→up (§9)"),
                (2, "Wheel", "{ dx: f64, dy: f64 } → GestureDone; logical-px deltas"),
                (3, "Key", "{ key: string, modifiers: seq<string> } → GestureDone; synthesized as down→up (§8.4 key-name vocabulary)"),
                (4, "Type", "{ text: string } → GestureDone; one TextInput commit — adapters translate to IME or per-key events (§4.2)"),
            ]),
            "screenshot": domain_table("ScreenshotV1", &[
                (0, "Window", "— → Shot; the full window frame, rendered once (§10 render-on-demand path)"),
                (1, "Element", "{ selector: SelectorV1, timeout_ms: u64 varint } → Shot; resolve the node (auto-wait Attached within timeout_ms, §8.2) and crop the window frame by the resolved physical bounds — never a re-render (§10 element rule)"),
            ]),
            "snapshot": domain_table("SnapshotV1", &[
                (0, "Full", "— → TreeDump; the whole logical tree, depth-first per window root (§16 v0.4), each row carrying key/role/name/value/bounds/children — the CDP 'DOM snapshot' analog (M11)"),
                (1, "Filtered", "{ selector: SelectorV1, timeout_ms: u64 varint } → TreeDump; resolve the node (auto-wait Attached within timeout_ms, §8.2, honoring the connection's window scope) and dump only the depth-first walk rooted at the match (M13)"),
            ]),
            "subscribe": domain_table("SubscribeV1", &[
                (0, "On", "{ kinds: seq<EventKindV1> } → Subscribed; subscribe (or re-subscribe) this connection to the named event kinds — all-or-nothing: naming an unsupported kind fails the whole request with Error { Unsupported } (M12)"),
                (1, "Off", "— → Subscribed { kinds: [] }; drop the connection's subscription"),
                (2, "Resume", "{ kinds: seq<EventKindV1>, cursor: ResumeCursorV1 { tree_seq: u64 varint, frame_seq: u64 varint } } → Subscribed after a position replay; resume the event stream from a re-attach cursor (the m18 record's named §7 follow-on): for each seq topic the filter names, the session pushes the coalesced current-seq event when it stands past the cursor — a current cursor replays nothing (the reconnecting viewer skips the re-dump); the Log kind has no seq to resume from (the tail is a live tap, never a replay buffer)"),
            ]),
            "event_kind": domain_table("EventKindV1", &[
                (0, "TreeChanged", "the logical tree changed (the seq space TreeSnapshot/TreeDump report)"),
                (1, "FramePresented", "a frame was presented { seq, hash } — the same vocabulary the trace recorder dedups on (§15.5)"),
                (2, "Log", "a log record — one logs.ndjson-shape JSON line per record, streamed from the session thread's per-session tracing tap; the tap is opt-in (ServerOptions::log_tail), and a session spawned without it still rejects the kind with Error { Unsupported } (the log-tail milestone)"),
                (3, "StateChange", "a node's checked fact moved (the m20 record's named event) — the wire Action path's check vocabulary landed and the tri-state actually moved; the subscription answers instead of a tree poll, and an action that lands without moving the fact publishes nothing"),
            ]),
            "checked_state": domain_table("CheckedStateV1", &[
                (0, "NotCheckable", "the node exposes no checked state (not a checkable role) — a total fact on the M68 identity-state row, never an Error"),
                (1, "Unchecked", "the AccessKit Toggled::False state (the M20 to_be_unchecked vocabulary)"),
                (2, "Checked", "the AccessKit Toggled::True state (the M20 to_be_checked vocabulary)"),
                (3, "Mixed", "the AccessKit Toggled::Mixed tri-state — its own word, never squeezed into an Option<bool> (a mixed checkbox is not an unchecked one)"),
            ]),
    })
}

/// Emit the published GWP schema document (`gwp-schema/v1`).
///
/// The document is hand-authored (not derived via a reflection macro) on
/// purpose: it is the reviewed contract other-language clients implement,
/// and the golden test pins it against silent drift. Every variant table
/// mirrors the Rust enums in [`crate::schema`] — the discriminant-pinning
/// test there and the golden test here fail the build together if the
/// two ever disagree.
pub fn gwp_schema_json() -> serde_json::Value {
    // The table-vs-enum consistency proof lives in the golden test
    // (`tests/schema_golden.rs`): it asserts the Rust enums' variant
    // counts against these tables AND pins the emitted document
    // byte-for-byte, so any drift (reorder, rename, new variant) fails
    // the build together with `wire_discriminants_are_append_only`.

    serde_json::json!({
        "schema": "gwp-schema/v1",
        "protocol_version": PROTO_VERSION,
        "title": "Guiwright Protocol (GWP) wire schema",
        "description": "Binary-first CDP-style protocol: sessions -> targets (windows) -> domains; request/response + server-push events. This document is the contract for non-Rust clients (§16).",
        "framing": {
            "prefix": "4-byte little-endian u32 body length",
            "body": "postcard-encoded payload",
            "max_frame_bytes": MAX_FRAME_BYTES,
            "envelope": {
                "requests": "GwpRequest { V1 = 0 } (one variant)",
                "responses": "GwpResponse { V1 = 0 } (one variant)",
                "events": "GwpEvent { V1 = 0 } (one variant)"
            }
        },
        "blob_side_channel": {
            "encoding": "lz4_flex::compress_prepend_size over postcard bytes",
            "decode": "lz4_flex::decompress_size_prepended",
            "max_decompressed_bytes": MAX_BLOB_BYTES
        },
        "transports": [
            { "name": "uds", "role": "default (same-host apps)", "server": "GwpServerHandle::spawn_with_seams / spawn_session_server (uds://path)" },
            { "name": "tcp", "role": "CI containers + other-language clients (M3)", "server": "GwpServerHandle::spawn_tcp (host:port)" }
        ],
        "codec": {
            "name": "postcard",
            "rules": [
                "enum variants are the varint (LEB128, u32) of the variant index — tables below are the pinning contract",
                "unsigned ints (u32/u64/usize) are LEB128 varints",
                "signed ints (i16/i32/i64) are zigzag-varints (none appear in V1 payloads)",
                "f32/f64 are 4/8 raw little-endian bytes",
                "bool is one byte (0x00/0x01)",
                "option<T> is a 0x00/0x01 tag byte followed by T when present",
                "string and seq<T> are a varint length prefix followed by the items",
                "structs encode fields in declaration order"
            ]
        },
        "conversation": [
            "client connects, sends Hello { proto_version, agent } as the FIRST frame",
            "driver replies Welcome { proto_version, session_id, tree_seq, frame_seq, adapter } or Error { UnsupportedVersion }",
            "any other first frame is rejected with Error { NotHandshaked }",
            "each subsequent request is answered by exactly one response frame; pushed Event frames may be flushed between responses (M12: subscribe with the Subscribe domain; a connection that never subscribes never receives one)",
            "Bye is answered by Bye and closes the connection"
        ],
        "requests": variants(REQUESTS),
        "responses": variants(RESPONSES),
        "events": variants(EVENTS),
        "error_codes": ["UnsupportedVersion", "NotHandshaked", "UnknownNode", "StaleGeneration", "StrictModeViolation", "Timeout", "Unsupported", "Internal", "UnknownWindow"],
        "domains": domains_json(),
        "window_info": {
            "name": "WindowInfoV1",
            "fields": "{ handle: string (stable target id: the AccessKit subtree TreeId for multi-window adapters, 'main' for single-window), title: string, focused: bool }",
        },
        "video_default_fps": VIDEO_DEFAULT_FPS,
    })
}
