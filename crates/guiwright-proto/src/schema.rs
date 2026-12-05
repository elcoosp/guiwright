//! Guiwright Protocol (GWP) — wire schema V1 (architecture §7).
//!
//! CDP-inspired: versioned, binary-first (postcard). Every payload enum has
//! an explicit version variant (`GwpRequest::V1`) so old clients get clean
//! errors instead of garbage. Wire types are decoupled from
//! `guiwright-core` types on purpose: the wire schema can evolve
//! independently (AddError-style explicit `V1` variants, §7 "old clients
//! get clean errors").

use serde::{Deserialize, Serialize};

/// Current protocol version. Bumped on breaking schema changes; the `V1`
/// variant stays parseable forever.
pub const PROTO_VERSION: u32 = 1;

/// Maximum encoded frame body size (64 MiB) — guards against corrupt or
/// hostile length prefixes.
pub const MAX_FRAME_BYTES: usize = 64 * 1024 * 1024;

/// Maximum decompressed blob size (256 MiB, the default trace ring cap §12).
pub const MAX_BLOB_BYTES: usize = 256 * 1024 * 1024;

/// Client → driver request.
#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
pub enum GwpRequest {
    V1(RequestV1),
}

/// Driver → client response.
#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
pub enum GwpResponse {
    V1(ResponseV1),
}

/// Server-push events (multiplexed by `seq` per topic, §7).
#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
pub enum GwpEvent {
    V1(EventV1),
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
pub enum RequestV1 {
    /// Handshake (§7). Must be the first request on a connection.
    Hello { proto_version: u32, agent: String },
    /// Liveness/latency probe.
    Ping,
    /// Snapshot of the logical tree (summary in M0; the M11
    /// [`RequestV1::Snapshot`] dump carries the full tree as typed
    /// postcard).
    TreeSnapshot,
    /// Resolve a selector with the strict-mode policy (§8.2).
    Resolve {
        selector: SelectorV1,
        timeout_ms: u64,
    },
    /// Apply a semantic action on a resolved node (§8.4).
    Action {
        node: NodeKeyV1,
        generation: u32,
        action: SemActionV1,
        force: bool,
        timeout_ms: u64,
    },
    /// Inject synthetic input through the real pipeline (§9).
    Input { events: Vec<InputEventV1> },
    /// Virtual clock domain (§7 `Clock` + §14): install/fast-forward/pause.
    Clock(ClockV1),
    /// Mock domain (§7 `Mock` + §14 state seams): install/clear/reset.
    Mock(MockV1),
    /// Inspector domain (§7 `Inspect` + §13): overlay + codegen recording.
    Inspect(InspectV1),
    /// Close the session cleanly.
    Bye,
    /// Video domain (§7 `Video` + §10 "the trace recorder doubles as
    /// video"): start/stop a frame recording of the session.
    ///
    /// Wire discipline: request/response variants are **append-only**
    /// within a `V1` envelope — `Video` follows `Bye` (discriminant 10)
    /// so every pre-M3 client keeps its byte-exact encodings; the
    /// pinning tests below fail the build on any reordering.
    Video(VideoV1),
    /// Window domain (§7 + §16 v0.4 multi-window, M6): enumerate the
    /// session's window targets and aim the calling connection at one of
    /// them — Playwright's "targets per window". Wire discipline: appended
    /// after `Video` (discriminant 11); see [`RequestV1::Video`].
    Window(WindowV1),
    /// Gesture domain (§9 input pipeline, M7): high-level synthetic
    /// gestures — the session synthesizes the raw event sequence
    /// (per-adapter pacing, §18) and injects it through the target
    /// window's real pipeline. Wire discipline: appended after `Window`
    /// (discriminant 12); see [`RequestV1::Video`].
    Gesture(GestureV1),
    /// Render domain (§7 `Screenshot { target }`, M10): pull a PNG shot of
    /// the session's current frame — the whole window, or the crop of one
    /// resolved element (§10 "crop from the window frame by the node's
    /// clip-aware rect — never re-render"). Wire discipline: appended
    /// after `Gesture` (discriminant 13); see [`RequestV1::Video`].
    Screenshot(ScreenshotV1),
    /// Tree-dump domain (§7 `TreeSnapshot` full form, M11): read the
    /// session's whole logical tree as data — the CDP "DOM snapshot"
    /// analog, and the M0 promise this file's `TreeSnapshot` doc carried
    /// ("full snapshot rides the wire once traces land" — traces shipped
    /// in M1; the dump rides as typed postcard, see [`SnapshotV1`]).
    /// Wire discipline: appended after `Screenshot` (discriminant 14);
    /// see [`RequestV1::Video`].
    Snapshot(SnapshotV1),
    /// Event-subscription domain (§7 server-push events, M12): turn this
    /// connection into a subscriber — pushed [`ResponseV1::Event`] frames
    /// flow between responses while the subscription is on (bounded queue,
    /// §15.6). Wire discipline: appended after `Snapshot` (discriminant
    /// 15); see [`RequestV1::Video`].
    Subscribe(SubscribeV1),
    /// Resolve-all domain (§8.2's set read, M30): the non-strict
    /// enumeration of a selector's current match set — the kit's
    /// `count()` / `all()` walk over the wire, the m22/m26/m29 records'
    /// named protocol half. Snapshot semantics: the read never waits
    /// (hence no `timeout_ms` — an empty set answers with an empty list;
    /// a client that wants arrivals waits and re-reads, the way the kit's
    /// snapshot reads compose with `wait_for` and the assertions). The
    /// connection's window scope narrows the walk exactly like
    /// [`RequestV1::Resolve`]. The reply is
    /// [`ResponseV1::ResolvedAll`]. Wire discipline: appended after
    /// `Subscribe` (discriminant 16); see [`RequestV1::Video`].
    ResolveAll { selector: SelectorV1 },
    /// Hit-test read (§8.3's "receives events" mechanism as a public
    /// read, M32): which node occupies the point — window-relative
    /// physical px, the same space the tree's bounds speak (the dump
    /// rows' `bounds`, the resolve rects), so a client can hit inside a
    /// rect it just resolved. A pump runs first (consistency, like
    /// [`RequestV1::Resolve`]); the connection's window scope narrows the
    /// answer exactly like the resolve paths (a hit outside the aimed
    /// window reads `None`); empty space answers `None` — the read is
    /// total, never an error. Hidden nodes cannot answer (the same
    /// `common_filter` the resolution pipeline applies). The reply is
    /// [`ResponseV1::HitTest`]. Wire discipline: appended after
    /// `ResolveAll` (discriminant 17); see [`RequestV1::Video`].
    HitTest { x: f64, y: f64 },
    /// Node-describe read (§8.1's identity facts as a public read, M36 —
    /// the m32 record's standing gap: "role/name would ride a
    /// node-describe domain that does not exist yet"): one node's facts —
    /// role, accessible name, value, bounds — for a handle the client
    /// already holds. The handle is the dump-row form (a resolve row, a
    /// hit row, a dump row — each is directly usable as the `Describe`
    /// node, M11's rule), so the read answers "what IS the node this
    /// handle points at" for REPL rows and viewer-style clients without
    /// a whole-subtree dump. A pump runs first (consistency, like
    /// [`RequestV1::Resolve`]). The read is **handle-addressed, not
    /// scoped**: unlike a point (ambiguous — [`RequestV1::HitTest`]
    /// narrows) or a selector (the tree answers — the resolve paths
    /// narrow), the handle IS the node, so no window scope applies — the
    /// same boundary [`RequestV1::Action`] draws. The generation guard is
    /// the Action boundary's too: a handle minted before the node left
    /// and re-entered the tree is the typed
    /// `Error { code: ErrorCode::StaleGeneration }`, a handle the tree
    /// does not know is `ErrorCode::UnknownNode`. The reply is
    /// [`ResponseV1::Described`]. Wire discipline: appended after
    /// `HitTest` (discriminant 18); see [`RequestV1::Video`].
    Describe(DescribeV1),
    /// Describe-all domain (the §8.2 set read carrying facts, M39 — the
    /// m37 record's standing gap: "enumerating a set's facts would open
    /// one `Describe` round trip per row"): the non-strict
    /// enumeration of a selector's current match set, each row carrying
    /// the identity facts the [`RequestV1::Describe`] read returns —
    /// one round trip instead of N. Snapshot semantics: the read never
    /// waits (hence no `timeout_ms` — an empty set answers with an
    /// empty list; a client that wants arrivals waits and re-reads, the
    /// way the kit's snapshot reads compose with `wait_for` and the
    /// assertions). The connection's window scope narrows the walk
    /// exactly like [`RequestV1::ResolveAll`]. The reply is
    /// [`ResponseV1::DescribedAll`]. Wire discipline: appended after
    /// `Describe` (discriminant 19); see [`RequestV1::Video`].
    DescribeAll(DescribeAllV1),
    /// Describe-all identity read (§8.1's identity fact set over the
    /// §8.2 walk, M64 — the m62/m63 records' reserved wire change, the
    /// m63 record's "the wire design is the next milestone's first
    /// decision"): the same non-strict walk as [`RequestV1::DescribeAll`]
    /// answering rows that carry the description fact beside the
    /// identity four — the fact the M38 identity family's third
    /// assertion (`to_have_accessible_description`, kit-side since M38)
    /// reads and the M39 rows left out. [`DescribedV1`]'s encoding is
    /// byte-pinned (older clients keep their exact encodings), so the
    /// widening lands as its own appended domain reusing the
    /// [`DescribeAllV1`] payload — the read costs what
    /// [`RequestV1::DescribeAll`] costs. The reply is
    /// [`ResponseV1::DescribedAllIdentity`]. Wire discipline: appended
    /// after `DescribeAll` (discriminant 20); see [`RequestV1::Video`].
    DescribeAllIdentity(DescribeAllV1),
    /// Single-node identity describe (§8.1's identity fact set at handle
    /// width, M66 — the m64 record's named standing gap: "no single-node
    /// describe widening: the `Described` read keeps its M36 encoding;
    /// the description fact rides the identity *set* read only"): one
    /// node's facts — the identity four **plus the accessible
    /// description** — for a handle the client already holds, one round
    /// trip instead of the whole-set walk the
    /// [`RequestV1::DescribeAllIdentity`] read runs. The payloads reuse
    /// the shapes every client already speaks: the request is the M36
    /// [`DescribeV1`] handle pair (the [`RequestV1::Action`] guard's
    /// exact shape), the reply is the M64 [`DescribedIdentityV1`] row —
    /// so a client that can act on a row can describe it at identity
    /// width. Handle-addressed, not scoped, the [`RequestV1::Describe`]
    /// boundary: the generation guard rejects a recycled id
    /// (`ErrorCode::StaleGeneration`) and a dead one
    /// (`ErrorCode::UnknownNode`) as the typed `Error`. A driver older
    /// than M66 cannot decode the appended request at all (the
    /// append-only cost every appended domain has carried since M3).
    /// The reply is [`ResponseV1::DescribedIdentity`]. Wire discipline:
    /// appended after `DescribeAllIdentity` (discriminant 21); see
    /// [`RequestV1::Video`].
    DescribeIdentity(DescribeV1),
    /// Single-node identity-state describe (§8.1's identity fact set
    /// plus the state facts at handle width, M68 — the m67 record's
    /// named standing gap: "no state flags on the identity row: the
    /// checked/focused/enabled facts ride the dump rows and the kit
    /// assertion vocabulary"): one node's facts — the identity four, the
    /// accessible description **plus the state three** (focused /
    /// enabled / checked) — for a handle the client already holds, one
    /// round trip instead of one question per assertion (the kit's
    /// `to_be_checked` / `to_be_focused` vocabulary answers one fact at
    /// a time, and the dump row carries none of them). The payloads
    /// reuse the shapes every client already speaks: the request is the
    /// M36 [`DescribeV1`] handle pair (the [`RequestV1::Action`] guard's
    /// exact shape), the reply is the M68 [`DescribedIdentityStateV1`]
    /// row — the m64 row-widening rule's third link. Handle-addressed,
    /// not scoped, the [`RequestV1::Describe`] boundary: the generation
    /// guard rejects a recycled id (`ErrorCode::StaleGeneration`) and a
    /// dead one (`ErrorCode::UnknownNode`) as the typed `Error`. A
    /// driver older than M68 cannot decode the appended request at all
    /// (the append-only cost every appended domain has carried since
    /// M3). The reply is [`ResponseV1::DescribedIdentityState`]. Wire
    /// discipline: appended after `DescribeIdentity` (discriminant 22);
    /// see [`RequestV1::Video`].
    DescribeIdentityState(DescribeV1),
    /// Describe-all identity-state read (§8.1's state facts over the
    /// §8.2 walk, M70 — the m68/m69 records' named standing gap: "no
    /// state facts at *set* width: the `DescribeAllIdentity` rows stay
    /// identity-row shaped; a state-fact set widening lands when a
    /// consumer asks — the same append-only move, its own domain"): the
    /// same non-strict walk as [`RequestV1::DescribeAll`] answering rows
    /// that carry the state three beside the identity four and the
    /// description fact — the facts the kit's `to_be_checked` /
    /// `to_be_focused` / `to_be_enabled` vocabulary answers one question
    /// at a time, one round trip instead of one
    /// [`RequestV1::DescribeIdentityState`] per row. Snapshot
    /// semantics: the read never waits (hence no `timeout_ms` — an empty
    /// set answers with an empty list; a client that wants arrivals
    /// waits and re-reads, the way the kit's snapshot reads compose with
    /// `wait_for` and the assertions). The connection's window scope
    /// narrows the walk exactly like [`RequestV1::DescribeAll`]. The
    /// encodings are byte-pinned (older clients keep their exact
    /// encodings), so the widening lands as its own appended domain
    /// reusing the [`DescribeAllV1`] payload — the read costs what
    /// [`RequestV1::DescribeAll`] costs. The reply is
    /// [`ResponseV1::DescribedAllIdentityState`]. Wire discipline:
    /// appended after `DescribeIdentityState` (discriminant 23); see
    /// [`RequestV1::Video`].
    DescribeAllIdentityState(DescribeAllV1),
    /// Trace domain (§7 "Domain: trace & inspector", M97): the
    /// archive-control half of the sketch's
    /// `Trace { Start(opts) | Stop | Attach(stream) }` — the **Attach**
    /// arm is the M18 live feed (the §7 event channel + the viewer's
    /// `LiveFeed`, unchanged here); Start/Stop record the §12
    /// `gwtrace/v1` archive on the session side, over any door. The
    /// client owns the artifact dir (Playwright parity, the video rule)
    /// and learns the finalized archive from the [`ResponseV1::TraceFile`]
    /// reply — the same shape the §10 video seam rides. Wire discipline:
    /// appended after the describe family (discriminant 24); see
    /// [`RequestV1::Video`].
    Trace(TraceV1),
    /// Describe-all effective-editable read (§8.1's effective read-only
    /// fact over the §8.2 walk, m28's deferred half — the m54-family
    /// pattern's last uncovered assertion family: "No wire domain / REPL
    /// row — the assertion vocabulary stays client-side by design (the
    /// standing deferred-half shape of the assertion milestones; the
    /// wire's `Resolve`/`Action` domains never carried `expect`)", the
    /// shape the m54/m59/m62/m73 stream cashed for content, count,
    /// identity and the state three): the same non-strict walk as
    /// [`RequestV1::DescribeAll`] answering rows that carry the
    /// effective editable fact beside the M68 identity-state row — the
    /// AccessKit `read_only` flag, the consumer's role rules and the
    /// unsupported-roles set folded into one boolean (the kit's
    /// `to_be_editable` / `to_be_readonly` rows' fact, M28). Snapshot
    /// semantics: the read never waits (hence no `timeout_ms` — an empty
    /// set answers with an empty list; a client that wants arrivals
    /// waits and re-reads, the way the kit's snapshot reads compose with
    /// `wait_for` and the assertions). The connection's window scope
    /// narrows the walk exactly like [`RequestV1::DescribeAll`]. The
    /// encodings are byte-pinned (older clients keep their exact
    /// encodings), so the widening lands as its own appended domain
    /// reusing the [`DescribeAllV1`] payload — the m64 payload-reuse
    /// rule; the fact has no earlier wire row to ride, so this is not a
    /// client-side derivation over existing rows (the m41 fail-fast rule
    /// applies: a driver older than this domain cannot decode the
    /// appended request at all). The reply is
    /// [`ResponseV1::DescribedAllEditable`]. Wire discipline: appended
    /// after `Trace` (discriminant 25); see [`RequestV1::Video`].
    DescribeAllEditable(DescribeAllV1),
}

/// The trace domain's commands (§7, M97): start a session-side
/// `gwtrace/v1` archive, or stop and finalize it.
#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
pub enum TraceV1 {
    /// Start recording the session into a §12 archive.
    Start(TraceOptsV1),
    /// Stop and finalize the archive file.
    Stop,
}

/// Trace recording options (§12 archive options, the client-owned subset).
#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
pub struct TraceOptsV1 {
    /// The test label the archive's `meta.json` carries (§12 "the test
    /// the archive belongs to") — the remote-mode equivalent of the kit's
    /// `App::enable_trace` test name.
    pub test: String,
    /// Output directory for the archive (Playwright-style: the client
    /// owns the artifact dir, the video rule). `None` = the driver's
    /// default (`GUIWRIGHT_TRACE_DIR` or the OS temp dir). Relative paths
    /// resolve against the driver process's cwd. The file itself is the
    /// §12 `guiwright-<test>-<ts>.zip` shape.
    pub dir: Option<String>,
}

/// The describe-all read's request payload (§8.1/§8.2, M39): the
/// selector the set read walks — the [`RequestV1::ResolveAll`] payload's
/// exact shape, so every client that can enumerate a set can describe it.
#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
pub struct DescribeAllV1 {
    /// The selector whose match set is enumerated (non-strict — the
    /// whole set, document order; the m30 rule).
    pub selector: SelectorV1,
}

/// The node-describe read's request payload (§8.1, M36): the handle plus
/// the generation it was minted at — the [`RequestV1::Action`] guard's
/// exact shape, so every client that can act on a row can describe it.
#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
pub struct DescribeV1 {
    /// The node identity (a dump-row handle: directly usable as the
    /// [`RequestV1::Action`] node).
    pub node: NodeKeyV1,
    /// The node's resolve generation at mint time (the ABA guard, §8.2
    /// step 2 — the boundary rejects a recycled id).
    pub generation: u32,
}

/// `Snapshot { Full, Filtered }` (§7 tree domain, M11/M13). Extensible on
/// purpose — new dump forms land behind new variants, never a reshape of
/// the existing ones (the append-only discipline).
#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
pub enum SnapshotV1 {
    /// The whole logical tree, depth-first per window root (§16 v0.4
    /// multi-window: one walk per window target, disjoint by
    /// construction) → [`ResponseV1::TreeDump`].
    Full,
    /// One subtree: resolve `selector` (auto-wait `Attached` within
    /// `timeout_ms`, honoring the connection's window scope — the same
    /// resolve the `Resolve`/`Screenshot::Element` arms run) and dump the
    /// depth-first walk rooted at the match → [`ResponseV1::TreeDump`]
    /// with only that subtree's rows (M13; the m11 "filtered dumps land
    /// behind new variants" note, cashed).
    Filtered {
        selector: SelectorV1,
        timeout_ms: u64,
    },
}

/// One node of a [`ResponseV1::TreeDump`] (M11): the identity plus the
/// facts the REPL/viewer render. `children` + depth-first order rebuild
/// the hierarchy without a parent pointer per node.
#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
pub struct SnapshotNodeV1 {
    /// The node identity (the same vocabulary [`RequestV1::Action`] and
    /// [`RequestV1::Inspect`] take — a dump row is directly usable as a
    /// handle).
    pub key: NodeKeyV1,
    /// AccessKit role `Debug` name (`Button`, `TextInput`, …) — the same
    /// vocabulary [`SelectorV1::Role`] speaks.
    pub role: String,
    /// Accessible name, when the node has one.
    pub name: Option<String>,
    /// Value (inputs), when the node carries one.
    pub value: Option<String>,
    /// Window-relative bounds, physical px (AccessKit convention).
    pub bounds: Option<[f64; 4]>,
    /// Immediate children — DFS order + this count rebuilds the tree.
    pub children: u32,
}

/// `Screenshot { Window | Element { selector, timeout_ms } }` (§7 render
/// domain, M10). The driver renders the window frame once (the §10
/// "prefer `render_frame` headless on-demand" path) and answers with
/// [`ResponseV1::Shot`]; element shots resolve the selector first (§8.2
/// auto-wait over the wire, `Attached` within `timeout_ms`) and crop the
/// frame by the resolved node's physical bounds.
#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
pub enum ScreenshotV1 {
    /// The full window frame (§10 window screenshot).
    Window,
    /// Resolve `selector` (auto-wait `Attached` within `timeout_ms`, like
    /// [`RequestV1::Resolve`]) and crop the window frame by the resolved
    /// node's physical bounds — never a re-render (§10 element rule).
    Element {
        selector: SelectorV1,
        timeout_ms: u64,
    },
}

/// `Clock { InstallVirtual | FastForward(ms) | RunFor(ms) | Pause | Resume |
/// SetTime(t) }` (§7) plus the state probe the kit needs.
#[derive(Clone, Copy, Debug, Serialize, Deserialize, PartialEq, Eq)]
pub enum ClockV1 {
    InstallVirtual,
    FastForward {
        ms: u64,
    },
    RunFor {
        ms: u64,
    },
    Pause,
    Resume,
    /// Absolute virtual time (§7 `SetTime(t)`), milliseconds.
    SetTime {
        ms: u64,
    },
    /// Read the current clock state without mutating it.
    State,
}

/// `Mock { InstallSeam { id, response } | Clear(id) | ResetState { scope } }`
/// (§7) plus `Call` — run a registered seam once from the test side.
#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
pub enum MockV1 {
    /// Install (or re-aim) a seam by its registered id. `response` presets a
    /// canned result for the mock domain (None = run the real hook).
    InstallSeam {
        id: String,
        response: Option<String>,
    },
    /// Remove a seam override; the real hook (if any) runs again.
    Clear { id: String },
    /// Reset app state to a fixture scope (§14 "fixture parity with
    /// Playwright contexts") — runs the session's reset seam.
    ResetState { scope: String },
    /// Execute a registered seam once (arg = scope/fixture tag).
    Call { id: String, scope: String },
}

/// `Inspect { EnableOverlay | Highlight(handle) | StartRecording |
/// StopRecording }` (§7). M2 shipped the codegen recorder half (§13);
/// M8 lands the live highlight handles — the interactive overlay session
/// (`EnableOverlay` / `DisableOverlay` / `Highlight`), composited by the
/// adapter at present time (§13 "Overlay: adapter-level composition").
#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
pub enum InspectV1 {
    /// Start the interaction → code recorder (§13).
    StartRecording,
    /// Stop and fetch the generated kit code.
    StopRecording,
    /// §13 `EnableOverlay` (M8): start the inspector overlay session —
    /// the adapter composites hover outlines + interactive-role badges
    /// from the tree indexes at present time. Wire discipline: appended
    /// after `StopRecording` (discriminant 2); see [`RequestV1::Video`].
    EnableOverlay,
    /// §13 overlay complement (M8): stop compositing and drop the
    /// highlight. Appended after `EnableOverlay` (discriminant 3).
    DisableOverlay,
    /// §13 `Highlight(handle)` (M8): aim the hover outline at a resolved
    /// node (facts ride the caller's own resolution; the reply is
    /// [`ResponseV1::Pong`]). `None` clears the outline and keeps the
    /// overlay session. Wire discipline: appended after `DisableOverlay`
    /// (discriminant 4).
    Highlight { node: Option<NodeKeyV1> },
}

/// `Video { Start(opts) | Stop }` → `VideoFile { path }` (§7, §10). The
/// driver records presented frames between the two calls: hash-equality
/// dedup drops static repetitions (§10 backpressure), fps paces the ring,
/// and the encoder subprocess (ffmpeg) or PNG-sequence fallback finalizes
/// the file at `Stop`.
#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
pub enum VideoV1 {
    /// Start recording with these options (§10).
    Start(VideoOptsV1),
    /// Stop and finalize the recording file.
    Stop,
}

/// Video recording options (§10).
#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
pub struct VideoOptsV1 {
    /// Target frame-rate cap. `0` selects the driver default (25 fps).
    /// Frames presented faster than `1/fps` are collapsed by the
    /// hash-equality dedup — a static UI records to keyframe + no-ops.
    pub fps: u32,
    /// Output directory for the recording (Playwright-style: the client
    /// owns the artifact dir). `None` = the driver's default
    /// (`GUIWRIGHT_VIDEO_DIR` or the OS temp dir). Relative paths resolve
    /// against the driver process's cwd.
    pub dir: Option<String>,
}

impl Default for VideoOptsV1 {
    fn default() -> Self {
        Self {
            fps: VIDEO_DEFAULT_FPS,
            dir: None,
        }
    }
}

/// Driver default frame-rate cap (§10: Playwright records ≈25 fps).
pub const VIDEO_DEFAULT_FPS: u32 = 25;

/// `Window { List | Use { handle } }` (§7 + §16 v0.4, M6). A multi-window
/// app exposes one target per window; `Use` aims the **calling connection**
/// at one target — subsequent `Resolve` requests (and the auto-wait they
/// drive) only see that window's subtree. Other connections keep their own
/// target: per-connection state lives on the server bridge, not in the
/// shared session (§11 "one driver session serves all connections").
#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
pub enum WindowV1 {
    /// List the session's window targets → `Windows`.
    List,
    /// Aim this connection at a window target → `WindowUsed`, or
    /// `Error { UnknownWindow }` when the handle is unknown (never existed
    /// or closed). The node identities of `Action` are already
    /// window-unique (`NodeKey` carries the `TreeId`), so scoping concerns
    /// resolution only.
    Use { handle: String },
}

/// One window target as reported by `Windows` (§16 v0.4, M6). `handle` is
/// the stable target id — the AccessKit subtree `TreeId` for grafted
/// (multi-window) adapters, `"main"` for single-window adapters.
#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
pub struct WindowInfoV1 {
    pub handle: String,
    pub title: String,
    pub focused: bool,
}

/// `Gesture { Click | Drag | Wheel | Key | Type }` (§9 synthesis, M7): the
/// wire-level gesture vocabulary. The **driver** synthesizes the raw
/// `InputEventV1` sequence (click = move→down→up; drag = down→
/// ratchet-interpolated moves→up, §9 "ratchet ~5 px/tick"; key = down→up;
/// type = one text commit) from its adapter's pacing table — synthesis is
/// driver-side so each framework's quirks stay encoded at one place
/// (§18 "per-adapter gesture pacing tables"). Coordinates are logical px
/// **relative to the target window** (the sending connection's active
/// target, defaulting to `main`).
#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
pub enum GestureV1 {
    /// Press and release at a window-relative position. `count` follows
    /// Playwright's clickCount: 1 = click, 2 = double-click (down/up
    /// repeated at the same point).
    Click {
        x: f64,
        y: f64,
        button: PointerButtonV1,
        count: u32,
    },
    /// Drag from one window-relative position to another; the driver
    /// interpolates the moves (§9 ratchet pacing) so hover/drag state
    /// machines see a real pointer path.
    Drag {
        from_x: f64,
        from_y: f64,
        to_x: f64,
        to_y: f64,
        button: PointerButtonV1,
    },
    /// Wheel scroll by logical-px deltas.
    Wheel { dx: f64, dy: f64 },
    /// Press and release a key with modifiers (key names are the §8.4
    /// `Press` vocabulary, e.g. "Enter", "a").
    Key { key: String, modifiers: Vec<String> },
    /// Commit text in one step (adapters translate to IME or per-key
    /// events per §4.2 keyboard fidelity).
    Type { text: String },
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
pub enum ResponseV1 {
    /// Handshake reply (§7 `Welcome`).
    Welcome {
        proto_version: u32,
        session_id: String,
        tree_seq: u64,
        frame_seq: u64,
        adapter: AdapterInfoV1,
    },
    Pong,
    TreeSnapshot {
        tree_seq: u64,
        node_count: usize,
    },
    Resolved {
        node: NodeKeyV1,
        generation: u32,
        /// Window-relative bounds, physical px (AccessKit convention).
        rect: Option<[f64; 4]>,
    },
    ActionDone {
        /// The frame the action was applied at — clients can await exactly
        /// this frame, no polling (§7 multiplexing).
        frame_seq: u64,
        detail: String,
    },
    InputQueued {
        frame_seq: u64,
    },
    /// Clock state reply (§14 `ClockState`), milliseconds on the wire.
    ClockState {
        virtual_time_ms: Option<u64>,
        paused: bool,
        /// Jumps applied by the servicing command (frame-sized steps).
        steps: u64,
    },
    /// Mock domain reply — seam executed or bookkeeping applied.
    MockDone {
        id: String,
        /// Seam result detail (or the canned override response).
        detail: String,
    },
    /// Inspector reply — the generated kit code (§13).
    Codegen {
        code: String,
        /// Strict-mode warnings collected while recording (§13).
        warnings: Vec<String>,
    },
    /// Rejected request: unknown version, bad sequence, adapter error…
    Error {
        code: ErrorCode,
        message: String,
    },
    Bye,
    /// Video domain reply (§10): the finalized recording file. Append-only
    /// wire discipline — see [`RequestV1::Video`]. `dropped` counts frames
    /// shed by the §10 hash-equality backpressure (static UI compresses to
    /// a keyframe + no-ops), `duration_ms` is the wall-clock span the
    /// recording covers.
    VideoFile {
        path: String,
        frames: u64,
        dropped: u64,
        duration_ms: u64,
    },
    /// Window domain reply (§16 v0.4, M6): the session's window targets.
    /// Append-only wire discipline — see [`RequestV1::Video`].
    Windows {
        windows: Vec<WindowInfoV1>,
    },
    /// Window domain reply: this connection is now aimed at the window
    /// target (§16 v0.4). The server bridge records the active handle and
    /// stamps subsequent requests with it.
    WindowUsed {
        handle: String,
    },
    /// Gesture domain reply (§9, M7): the synthesized event batch was
    /// injected through the target window's pipeline and applied inside
    /// the next frame. Append-only wire discipline — see
    /// [`RequestV1::Video`].
    GestureDone {
        /// The frame the gesture was applied at (rendezvous, §15.4).
        frame_seq: u64,
        /// Human-readable synthesis summary (event count, positions).
        detail: String,
    },
    /// Render domain reply (§7 `Shot`, M10): the PNG bytes of the captured
    /// frame — the whole window, or the element crop — with the session
    /// frame they came from and their pixel dimensions. The payload rides
    /// the response frame directly: PNG is already losslessly compressed
    /// (DEFLATE), so the §15.6 LZ4 blob stage would double-encode without
    /// shrinking it; [`MAX_FRAME_BYTES`] bounds hostile sizes. Append-only
    /// wire discipline — see [`RequestV1::Video`].
    Shot {
        /// The session frame the pixels came from (the same seq space
        /// [`ResponseV1::ActionDone`] reports — clients can correlate).
        frame_seq: u64,
        /// Pixel width of `png` (the full frame for `Window`, the crop
        /// width for `Element`).
        width: u32,
        /// Pixel height of `png`.
        height: u32,
        /// PNG-encoded RGBA8 (lossless, §10 "Output: PNG").
        png: Vec<u8>,
    },
    /// Tree-dump domain reply (§7 full `TreeSnapshot`, M11): the whole
    /// logical tree as typed postcard — depth-first per window root, so
    /// `children` counts rebuild the hierarchy. The dump rides the frame
    /// directly (a debugging payload, bounded by [`MAX_FRAME_BYTES`]); the
    /// LZ4 blob stage stays with the trace-frame traffic it was sized for
    /// (§15.6), keeping other-language clients dependency-free.
    /// Append-only wire discipline — see [`RequestV1::Video`].
    TreeDump {
        /// The tree generation the dump was taken at (the same seq space
        /// [`ResponseV1::TreeSnapshot`] reports).
        tree_seq: u64,
        /// Dumped node count (== `nodes.len()`, redundancy for readers).
        node_count: usize,
        /// The focused node, when the tree has one.
        focus: Option<NodeKeyV1>,
        /// Depth-first per window root (§16 v0.4): every window's subtree
        /// appears once, roots in adapter-reported window order.
        nodes: Vec<SnapshotNodeV1>,
    },
    /// Server-push event (§7, M12): an [`EventV1`] the connection is
    /// subscribed to, flushed between responses (bounded queue, §15.6).
    /// Events ride the response envelope so every client demultiplexes
    /// one enum — a connection that never subscribes never sees one
    /// (byte-identical conversations for pre-M12 clients). Append-only
    /// wire discipline — see [`RequestV1::Video`].
    Event(EventV1),
    /// Event-subscription ack (§7, M12): the kinds now active on this
    /// connection (empty after `Off`). Append-only wire discipline — see
    /// [`RequestV1::Video`].
    Subscribed {
        /// The deduplicated, server-honored subscription (a named-but-
        /// unsupported kind fails the whole request instead — the
        /// all-or-nothing filter contract).
        kinds: Vec<EventKindV1>,
    },
    /// Resolve-all reply (§8.2's set read, M30): every current match of
    /// the selector, document order — the same non-strict walk
    /// `resolve_all` runs embedded (no strict mode, no waiting, hidden
    /// nodes included — the `count()`/`all()` set semantics). Each row
    /// is directly usable as an [`RequestV1::Action`] handle (the
    /// dump-row rule, M11). An empty set answers with an empty list —
    /// the set read is total, never an error. Append-only wire
    /// discipline — see [`RequestV1::Video`].
    ResolvedAll {
        /// One row per match, document order (the `all()`/`count()`
        /// ordering).
        matches: Vec<ResolvedMatchV1>,
    },
    /// Hit-test reply (§8.3's mechanism as a public read, M32): the node
    /// occupying the requested point as one [`ResolvedMatchV1`] row —
    /// identity + generation + bounds, directly usable as an
    /// [`RequestV1::Action`] handle (the dump-row rule, M11) — or `None`
    /// for empty space (and for a hit outside the connection's window
    /// scope, §16 v0.4). The read is total: a miss is a valid answer,
    /// never an error. Append-only wire discipline — see
    /// [`RequestV1::Video`].
    HitTest {
        /// The node under the point, `None` on empty space / outside the
        /// aimed window's subtree.
        hit: Option<ResolvedMatchV1>,
    },
    /// Node-describe reply (§8.1's identity facts, M36): the handle's
    /// role, accessible name, value and bounds in one row — the same
    /// facts a [`SnapshotNodeV1`] dump row carries, one node instead of a
    /// walk. The handle echoes the request's (a row is directly usable
    /// as the [`RequestV1::Action`] node, the dump-row rule). Stale and
    /// unknown handles ride the typed `Error` codes, never a partial
    /// row. Append-only wire discipline — see [`RequestV1::Video`].
    Described(DescribedV1),
    /// Describe-all reply (the §8.2 set read carrying facts, M39): one
    /// [`DescribedV1`] row per match, document order (the `all()` /
    /// `count()` ordering) — the resolve-all walk's rows plus the facts
    /// the [`ResponseV1::Described`] read returns, one round trip
    /// instead of N. An empty set answers with an empty list — the set
    /// read is total, never an error. Append-only wire discipline — see
    /// [`RequestV1::Video`].
    DescribedAll {
        /// One row per match, document order (the `all()`/`count()`
        /// ordering).
        rows: Vec<DescribedV1>,
    },
    /// Describe-all identity reply (§8.1's identity fact set over the
    /// walk, M64): one [`DescribedIdentityV1`] row per match, document
    /// order — the [`ResponseV1::DescribedAll`] rows plus the
    /// description fact, the m62/m63 records' reserved wire change. An
    /// empty set answers with an empty list — the set read is total,
    /// never an error. Append-only wire discipline — see
    /// [`RequestV1::Video`].
    DescribedAllIdentity {
        /// One row per match, document order (the `all()`/`count()`
        /// ordering).
        rows: Vec<DescribedIdentityV1>,
    },
    /// Single-node identity describe reply (§8.1's identity fact set at
    /// handle width, M66): the M64 [`DescribedIdentityV1`] row — the
    /// identity four plus the description fact — for the request's
    /// handle, echoed (a row is directly usable as the
    /// [`RequestV1::Action`] node, the dump-row rule). The M36
    /// [`ResponseV1::Described`] encoding stays byte-pinned (the
    /// widening is its own appended domain reusing the M64 row — the
    /// m64 record's payload-reuse rule at handle width). Stale and
    /// unknown handles ride the typed `Error` codes, never a partial
    /// row. Append-only wire discipline — see [`RequestV1::Video`].
    DescribedIdentity(DescribedIdentityV1),
    /// Single-node identity-state describe reply (§8.1's state facts at
    /// handle width, M68): the M68 [`DescribedIdentityStateV1`] row —
    /// the M64 [`DescribedIdentityV1`] row's fields plus the focused /
    /// enabled / checked facts — for the request's handle, echoed (a
    /// row is directly usable as the [`RequestV1::Action`] node, the
    /// dump-row rule). The M64 identity encoding stays byte-pinned (the
    /// widening is its own appended domain — the m64 record's
    /// payload-reuse rule at state width). Stale and unknown handles
    /// ride the typed `Error` codes, never a partial row. Append-only
    /// wire discipline — see [`RequestV1::Video`].
    DescribedIdentityState(DescribedIdentityStateV1),
    /// Describe-all identity-state reply (§8.1's state facts over the
    /// walk, M70): one [`DescribedIdentityStateV1`] row per match,
    /// document order — the [`ResponseV1::DescribedAllIdentity`] rows
    /// plus the state three (the m68/m69 records' named standing gap,
    /// the m64 row-widening rule's fourth link: the narrower set rows
    /// keep their byte-exact M64/M68 encodings, the widening lands as
    /// its own row per match). An empty set answers with an empty list —
    /// the set read is total, never an error. Append-only wire
    /// discipline — see [`RequestV1::Video`].
    DescribedAllIdentityState {
        /// One row per match, document order (the `all()`/`count()`
        /// ordering).
        rows: Vec<DescribedIdentityStateV1>,
    },
    /// Trace domain reply (§7, M97): the finalized `gwtrace/v1` archive —
    /// the path the client-owned dir landed the file at, plus the §12
    /// recorder stats that name what the archive carries (the event rows,
    /// the hash-deduped frame set, the ring pressure the session paid,
    /// the zip size). Append-only wire discipline — see
    /// [`RequestV1::Video`].
    TraceFile {
        /// The archive's path (the §12 `guiwright-<test>-<ts>.zip` shape).
        path: String,
        /// Event rows recorded (`events.ndjson`, §12).
        events: u64,
        /// Frames recorded (the hash-deduped `frames/` set, §12).
        frames: u64,
        /// Records shed by the bounded SPSC ring (§12 backpressure —
        /// dropped records are the design working, never a silent loss:
        /// the count rides the archive's `meta.json` too).
        records_dropped: u64,
        /// The finalized zip's size.
        archive_bytes: u64,
    },
    /// Describe-all effective-editable reply (§8.1's effective read-only
    /// fact over the walk, m28's deferred half — the m54-family
    /// pattern's last uncovered assertion family): one
    /// [`DescribedEditableV1`] row per match, document order — the
    /// [`ResponseV1::DescribedAllIdentityState`] rows plus the effective
    /// editable fact (the m64 row-widening rule's next link: the
    /// narrower set rows keep their byte-exact M39/M64/M68 encodings,
    /// the widening lands as its own row per match). An empty set
    /// answers with an empty list — the set read is total, never an
    /// error. Append-only wire discipline — see [`RequestV1::Video`].
    DescribedAllEditable {
        /// One row per match, document order (the `all()`/`count()`
        /// ordering).
        rows: Vec<DescribedEditableV1>,
    },
}

/// One node's identity facts ([`ResponseV1::Described`], M36) — the
/// one-row read beside the dump's whole-tree walk: role (the
/// [`SelectorV1::Role`] vocabulary), accessible name, value (inputs) and
/// window-relative physical bounds (the resolve rects' space).
#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
pub struct DescribedV1 {
    /// The described node — the request's handle, echoed.
    pub node: NodeKeyV1,
    /// The node's current resolve generation (the handle is live at this
    /// generation — the guard the boundary enforced).
    pub generation: u32,
    /// AccessKit role `Debug` name (`Button`, `TextInput`, …).
    pub role: String,
    /// Accessible name, when the node has one.
    pub name: Option<String>,
    /// Value (inputs), when the node carries one.
    pub value: Option<String>,
    /// Window-relative bounds, physical px (AccessKit convention) — the
    /// same rect [`ResponseV1::Resolved`] reports.
    pub bounds: Option<[f64; 4]>,
}

/// One node's identity facts, description included
/// ([`ResponseV1::DescribedAllIdentity`], M64) — the M39
/// [`DescribedV1`] row's fields plus the accessible description, the
/// fact the M38 identity family's third assertion reads (the m62/m63
/// records' reserved wire change; `DescribedV1` keeps its byte-exact
/// M39 encoding, the append-only rule — the widening lands as its own
/// row rather than a reshape).
#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
pub struct DescribedIdentityV1 {
    /// The described node — the request's handle, echoed (a row is
    /// directly usable as the [`RequestV1::Action`] node, the dump-row
    /// rule).
    pub node: NodeKeyV1,
    /// The node's current resolve generation (the handle is live at this
    /// generation — the guard the boundary enforced).
    pub generation: u32,
    /// AccessKit role `Debug` name (`Button`, `TextInput`, …).
    pub role: String,
    /// Accessible name, when the node has one.
    pub name: Option<String>,
    /// Value (inputs), when the node carries one.
    pub value: Option<String>,
    /// Window-relative bounds, physical px (AccessKit convention) — the
    /// same rect [`ResponseV1::Resolved`] reports.
    pub bounds: Option<[f64; 4]>,
    /// Accessible description, when the node carries one — the m38
    /// read's fact (`description()` only, never the name or the value:
    /// a value never satisfies a description).
    pub description: Option<String>,
}

impl From<&DescribedIdentityV1> for DescribedV1 {
    /// The M39 row shape: the identity four projected off the m64 row —
    /// the projection the content and identity kinds read when they
    /// evaluate over the wider rows (the description fact rides beside
    /// them, never instead of them).
    fn from(row: &DescribedIdentityV1) -> Self {
        Self {
            node: row.node.clone(),
            generation: row.generation,
            role: row.role.clone(),
            name: row.name.clone(),
            value: row.value.clone(),
            bounds: row.bounds,
        }
    }
}

/// The checked-state fact's wire vocabulary ([`DescribedIdentityStateV1`],
/// M68): AccessKit's tri-state beside the not-checkable fact — the m67
/// record's named standing gap, closed as a four-way word. Never
/// squeezed into an `Option<bool>`: a mixed checkbox is not an unchecked
/// one, and squeezing would lie on the wire.
#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
pub enum CheckedStateV1 {
    /// The node exposes no checked state (not a checkable role — the
    /// core `Check::Checked` read's fail-fast shape, a total fact here,
    /// never an error).
    NotCheckable,
    /// The AccessKit `Toggled::False` state.
    Unchecked,
    /// The AccessKit `Toggled::True` state.
    Checked,
    /// The AccessKit `Toggled::Mixed` tri-state.
    Mixed,
}

impl From<accesskit::Toggled> for CheckedStateV1 {
    /// The AccessKit tri-state mapped onto the wire vocabulary — the
    /// one mapping the driver's state read speaks (the core check
    /// vocabulary's shapes, at fact width).
    fn from(toggled: accesskit::Toggled) -> Self {
        match toggled {
            accesskit::Toggled::False => Self::Unchecked,
            accesskit::Toggled::True => Self::Checked,
            accesskit::Toggled::Mixed => Self::Mixed,
        }
    }
}

/// One node's identity facts, description and state facts included
/// ([`ResponseV1::DescribedIdentityState`], M68) — the M64
/// [`DescribedIdentityV1`] row's fields plus the state three, the m67
/// record's named standing gap (the checked/focused/enabled facts rode
/// the dump rows and the kit assertion vocabulary only; the dump row
/// carries none of them and the assertion vocabulary answers one
/// question at a time). `DescribedIdentityV1` keeps its byte-exact M64
/// encoding, the append-only rule — the widening lands as its own row
/// rather than a reshape (the m64 row-widening rule's third link).
#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
pub struct DescribedIdentityStateV1 {
    /// The described node — the request's handle, echoed (a row is
    /// directly usable as the [`RequestV1::Action`] node, the dump-row
    /// rule).
    pub node: NodeKeyV1,
    /// The node's current resolve generation (the handle is live at this
    /// generation — the guard the boundary enforced).
    pub generation: u32,
    /// AccessKit role `Debug` name (`Button`, `TextInput`, …).
    pub role: String,
    /// Accessible name, when the node has one.
    pub name: Option<String>,
    /// Value (inputs), when the node carries one.
    pub value: Option<String>,
    /// Window-relative bounds, physical px (AccessKit convention) — the
    /// same rect [`ResponseV1::Resolved`] reports.
    pub bounds: Option<[f64; 4]>,
    /// Accessible description, when the node carries one — the m38
    /// read's fact (`description()` only, never the name or the value:
    /// a value never satisfies a description).
    pub description: Option<String>,
    /// The focused fact: the node IS the tree's focus right now (the
    /// core `Check::Focused` read's shape, `tree.focus()` equality).
    pub focused: bool,
    /// The enabled fact: false = the AccessKit `Disabled` state flag set
    /// (the core `Check::Enabled` / `Check::Disabled` read's shape).
    pub enabled: bool,
    /// The checked tri-state beside the not-checkable fact — the
    /// [`CheckedStateV1`] vocabulary word, never an `Option<bool>` (a
    /// mixed checkbox is not an unchecked one).
    pub checked: CheckedStateV1,
}

impl From<&DescribedIdentityStateV1> for DescribedIdentityV1 {
    /// The M64 row shape: the identity row projected off the m68 row —
    /// the projection the identity and content kinds read when they
    /// evaluate over the wider row (the state facts ride beside the
    /// row, never instead of it; the m64 `From<&DescribedIdentityV1>`
    /// projection's third link).
    fn from(row: &DescribedIdentityStateV1) -> Self {
        Self {
            node: row.node.clone(),
            generation: row.generation,
            role: row.role.clone(),
            name: row.name.clone(),
            value: row.value.clone(),
            bounds: row.bounds,
            description: row.description.clone(),
        }
    }
}

/// One node's identity facts, state facts and the effective read-only
/// fact ([`ResponseV1::DescribedAllEditable`], m28's deferred half) —
/// the M68 [`DescribedIdentityStateV1`] row's fields plus the effective
/// editable fact the kit's `to_be_editable` / `to_be_readonly` rows
/// read (the AccessKit `read_only` flag, the consumer's role rules and
/// the unsupported-roles set folded into one boolean; the M28 read's
/// effective state, never the raw flag alone). `DescribedIdentityStateV1`
/// keeps its byte-exact M68 encoding, the append-only rule — the
/// widening lands as its own row rather than a reshape.
#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
pub struct DescribedEditableV1 {
    /// The described node — the request's handle, echoed (a row is
    /// directly usable as the [`RequestV1::Action`] node, the dump-row
    /// rule).
    pub node: NodeKeyV1,
    /// The node's current resolve generation (the handle is live at this
    /// generation — the guard the boundary enforced).
    pub generation: u32,
    /// AccessKit role `Debug` name (`Button`, `TextInput`, …).
    pub role: String,
    /// Accessible name, when the node has one.
    pub name: Option<String>,
    /// Value (inputs), when the node carries one.
    pub value: Option<String>,
    /// Window-relative bounds, physical px (AccessKit convention) — the
    /// same rect [`ResponseV1::Resolved`] reports.
    pub bounds: Option<[f64; 4]>,
    /// Accessible description, when the node carries one — the m38
    /// read's fact (`description()` only, never the name or the value:
    /// a value never satisfies a description).
    pub description: Option<String>,
    /// The focused fact: the node IS the tree's focus right now (the
    /// core `Check::Focused` read's shape, `tree.focus()` equality).
    pub focused: bool,
    /// The enabled fact: false = the AccessKit `Disabled` state flag set
    /// (the core `Check::Enabled` / `Check::Disabled` read's shape).
    pub enabled: bool,
    /// The checked tri-state beside the not-checkable fact — the
    /// [`CheckedStateV1`] vocabulary word, never an `Option<bool>` (a
    /// mixed checkbox is not an unchecked one).
    pub checked: CheckedStateV1,
    /// The effective editable fact (M28's read over the door): true
    /// while `!node.is_read_only()` — the AccessKit `read_only` flag
    /// plus the consumer's role rules
    /// (`should_have_read_only_state_by_default` and the read-only-
    /// supported set), the core `Check::Editable` / `Check::ReadOnly`
    /// pair's one fact. A button reads false by the role rules, a
    /// flagged input by the flag — the demand never reads the flag
    /// alone.
    pub editable: bool,
}

impl From<&DescribedEditableV1> for DescribedIdentityStateV1 {
    /// The M68 row shape: the identity-state row projected off the
    /// editable row — the projection the m73 state kinds read when they
    /// evaluate over the wider row (the editable fact rides beside the
    /// row, never instead of it; the m64 projection chain's next link).
    fn from(row: &DescribedEditableV1) -> Self {
        Self {
            node: row.node.clone(),
            generation: row.generation,
            role: row.role.clone(),
            name: row.name.clone(),
            value: row.value.clone(),
            bounds: row.bounds,
            description: row.description.clone(),
            focused: row.focused,
            enabled: row.enabled,
            checked: row.checked.clone(),
        }
    }
}

/// One row of a [`ResponseV1::ResolvedAll`] (M30): the identity facts the
/// set read returns per match — the same three fields
/// [`ResponseV1::Resolved`] carries, one per node of the set.
#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
pub struct ResolvedMatchV1 {
    /// The node identity (a dump-row handle: directly usable as the
    /// [`RequestV1::Action`] node).
    pub node: NodeKeyV1,
    /// The node's resolve generation (the ABA guard, §8.2 step 2).
    pub generation: u32,
    /// Window-relative bounds, physical px (AccessKit convention) — the
    /// same rect [`ResponseV1::Resolved`] reports.
    pub rect: Option<[f64; 4]>,
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
pub enum EventV1 {
    TreeChanged {
        seq: u64,
    },
    FramePresented {
        seq: u64,
        hash: u64,
    },
    Log {
        record: String,
    },
    /// A node's checked fact moved (the m20 record's remaining-gaps
    /// list: *"`setChecked`-state change events (assert via subscription
    /// instead of polling the tree) would ride the M12 event channel
    /// with a new `EventKindV1`"*): the acted-on node and the tri-state
    /// it now carries, published when the wire `Action` path's check
    /// vocabulary lands and the fact actually moved. Discrete (not
    /// coalesced): a state change is a fact, not a position — the same
    /// shape the `Log` records ride.
    StateChange {
        node: NodeKeyV1,
        checked: CheckedStateV1,
    },
}

/// Event-subscription vocabulary (§7 server-push events, M12). The kinds
/// mirror [`EventV1`]'s variant order — appending a future event kind
/// appends here too, never reorders.
#[derive(Clone, Copy, Debug, Serialize, Deserialize, PartialEq, Eq)]
pub enum EventKindV1 {
    /// The logical tree changed (the same seq space
    /// [`ResponseV1::TreeSnapshot`] reports).
    TreeChanged,
    /// A frame was presented (seq + the visual-change hash, the same
    /// vocabulary the trace recorder dedups on, §15.5).
    FramePresented,
    /// A log record (the `tracing`-fed channel, the log-tail milestone):
    /// one `logs.ndjson`-shape JSON line per record (`ts_ns`, `level`,
    /// `target`, `pid`, `message`, plus the event's structured fields —
    /// the §12 vocabulary), streamed from the session thread's per-session
    /// tracing tap. The tap is opt-in: a session spawned without it still
    /// rejects a `Log` subscription with [`ErrorCode::Unsupported`] — the
    /// honest capability answer, never a silent no-op filter.
    Log,
    /// A node's checked fact moved (the m20 record's named event): the
    /// wire `Action` path's check vocabulary landed and the tri-state
    /// actually moved — the subscription answers instead of a tree
    /// poll. The session-side emission is the honest contract's other
    /// half: an action that lands without moving the fact publishes
    /// nothing.
    StateChange,
}

/// The reconnect cursor (§7 resume vocabulary): the seqs a
/// re-attaching client last saw per coalesced topic — the values its
/// previous connection's [`EventV1::TreeChanged`] / `TreeSnapshot` and
/// [`EventV1::FramePresented`] events reported. The session replays the
/// position past these, never the missed history (the events are
/// "the tree/frame is at seq N now", so the current position is the
/// summary of everything in between — §15.6 coalescing).
#[derive(Clone, Copy, Debug, Serialize, Deserialize, PartialEq, Eq, Default)]
pub struct ResumeCursorV1 {
    /// The tree seq the client last observed (`TreeSnapshot.tree_seq` or
    /// the last `TreeChanged` event).
    pub tree_seq: u64,
    /// The frame seq the client last observed (the last `FramePresented`
    /// event; `0` when it never saw one).
    pub frame_seq: u64,
}

/// `Subscribe { On, Off }` (§7 event channel, M12). Re-subscribing
/// replaces the connection's filter; `Off` clears it. Both answer
/// [`ResponseV1::Subscribed`], echoing the kinds now active (empty after
/// `Off`).
#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
pub enum SubscribeV1 {
    /// Subscribe (or re-subscribe) to the named event kinds. An empty
    /// list subscribes to nothing (an acknowledged no-op filter).
    On { kinds: Vec<EventKindV1> },
    /// Drop the connection's subscription.
    Off,
    /// Resume the event stream from a re-attach cursor (the m18 record's
    /// remaining-gaps list — *"the session-side resume vocabulary (a
    /// `Subscribe` replay cursor) stays a §7 follow-on"*): subscribe to
    /// the named kinds and, for each seq topic the filter names, replay
    /// the position the session stands at when it is **past** the
    /// cursor — one coalesced [`EventV1::TreeChanged`] /
    /// [`EventV1::FramePresented`] pushed into this connection's event
    /// queue ahead of the ack. A cursor already naming the current
    /// position replays nothing: the reconnecting viewer skips the
    /// re-dump it used to pay unconditionally. A cursor from the future
    /// (a restarted session's lower seqs) also replays nothing — the
    /// next live change tells the client where the session stands. The
    /// replay rides the same kind filter the live stream does, and the
    /// [`EventKindV1::Log`] kind has no seq to resume from (the tail is
    /// a live tap, never a replay buffer — the log-tail rule).
    Resume {
        kinds: Vec<EventKindV1>,
        cursor: ResumeCursorV1,
    },
}

#[derive(Clone, Copy, Debug, Serialize, Deserialize, PartialEq, Eq)]
pub enum ErrorCode {
    UnsupportedVersion,
    NotHandshaked,
    UnknownNode,
    StaleGeneration,
    StrictModeViolation,
    Timeout,
    Unsupported,
    Internal,
    /// M6 (§16 v0.4): `Window::Use` named a handle the session does not
    /// know (never existed or closed). Append-only — see the pinning test.
    UnknownWindow,
}

/// Adapter self-description reported in `Welcome` (§6.1 `AdapterMeta`).
#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
pub struct AdapterInfoV1 {
    pub name: String,
    pub framework: String,
    pub framework_version: String,
    /// Capability flags (§6.2 capability matrix).
    pub caps: CapsV1,
}

#[derive(Clone, Copy, Debug, Default, Serialize, Deserialize, PartialEq, Eq)]
pub struct CapsV1 {
    pub tree_update: bool,
    pub logical_snapshot: bool,
    pub input: bool,
    pub last_frame: bool,
    pub render_frame: bool,
    pub clock: bool,
}

/// Wire form of [`guiwright_core::NodeKey`] (§6.1, normalized identities).
#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq, Hash)]
pub enum NodeKeyV1 {
    AccessKit {
        /// AccessKit `TreeId` is a Uuid on the wire.
        tree: [u8; 16],
        node: u64,
    },
    Logical {
        adapter: String,
        id: u64,
    },
}

/// Wire form of [`guiwright_core::Selector`] (§8.1 `SelectorV1`).
#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
pub enum SelectorV1 {
    Role {
        /// `accesskit::Role` as u8 discriminant string for forward
        /// compatibility we serialize the Debug-ish name.
        role: String,
        name: Option<TextMatchV1>,
    },
    Label(TextMatchV1),
    Text(TextMatchV1),
    TestId(String),
    Value(TextMatchV1),
    All(Vec<SelectorV1>),
    Filter {
        source: Box<SelectorV1>,
        has_text: Option<TextMatchV1>,
        has_not: Option<Box<SelectorV1>>,
        nth: Option<NthV1>,
    },
    /// The selector-valued **positive** filter (the m34 record's named
    /// follow-on — Playwright's `filter({ has })` shape). Append-only
    /// (§7): the variant rides at the end of the table, so every
    /// encoding the pre-`has` clients pinned is unchanged and an old
    /// client answers an unknown variant with a clean decode error. The
    /// `Filter` row's own encodings stay byte-pinned — the widening is
    /// its own variant, the M64 rule.
    Has {
        source: Box<SelectorV1>,
        has: Box<SelectorV1>,
    },
    /// The regex text probe (the m34 record's second standing note,
    /// cashed — the m93/m94 honest lists' first item: *"No regex
    /// `TextPattern` … the REPL's `has_text` word speaks the fuzzy
    /// `TextMatch` default only"*). Append-only (§7): the five regex
    /// rows ride at the end of the table (the M64 rule at selector
    /// width — the `Text`/`Label`/`Value`/`Role`/`Filter` encodings stay
    /// byte-pinned, the widening is its own variants), so every encoding
    /// the pre-regex clients pinned is unchanged and an old client
    /// answers an unknown variant with a clean decode error. The pattern
    /// is the **source** string only — the matcher compiles it
    /// resolver-side, the case rule rides the pattern's own inline
    /// flags (`(?i)save`), the probe is partial by default (a regex
    /// `test`, Playwright's `getByText(/re/)` shape) and full-match
    /// rules compose the anchors into the pattern itself. The
    /// `HasTextRegex` row is the `Filter`'s regex `has_text` half as its
    /// own variant — a `nth`/`has_not` beside it composes the row as the
    /// *source* of a string-`Filter` (the fold's own composition, no
    /// payload reshape).
    TextRegex {
        pattern: String,
    },
    /// The regex label probe — `getByLabel(/re/)` (the appended regex
    /// family, the `Label` encodings byte-pinned).
    LabelRegex {
        pattern: String,
    },
    /// The regex value probe — `getByValue(/re/)` (the appended regex
    /// family, the `Value` encodings byte-pinned).
    ValueRegex {
        pattern: String,
    },
    /// The regex role-name probe — `getByRole(role, { name: /re/ })`
    /// (the appended regex family, the `Role` encodings byte-pinned).
    RoleNameRegex {
        role: String,
        pattern: String,
    },
    /// The regex `has_text` filter — Playwright's
    /// `filter({ hasText: /re/ })` (the appended regex family, the
    /// `Filter` encodings byte-pinned).
    HasTextRegex {
        source: Box<SelectorV1>,
        pattern: String,
    },
    /// Union combinator (P1.4 — Playwright `locator.or(...)`): matches
    /// that satisfy any inner selector. Append-only (§7): the variant
    /// rides at the end of the table, so every pre-`or` encoding stays
    /// byte-pinned and an old client answers an unknown variant with a
    /// clean decode error.
    Or(Vec<SelectorV1>),
    /// Intersection combinator (P1.4 — Playwright `locator.and(...)`):
    /// matches that satisfy every inner selector. Append-only (§7).
    And(Vec<SelectorV1>),
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
pub struct TextMatchV1 {
    pub text: String,
    pub exact: bool,
    pub ignore_case: bool,
}

#[derive(Clone, Copy, Debug, Serialize, Deserialize, PartialEq, Eq)]
pub enum NthV1 {
    First,
    Last,
    Index(usize),
}

/// Wire form of `guiwright_driver::SemAction` (§8.4).
///
/// Append-only (§7): the m89 `SelectOption` variant rides at the end of
/// the table, so every encoding the pre-m89 clients pinned is unchanged
/// and an old client answers an unknown variant with a clean decode
/// error.
#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
pub enum SemActionV1 {
    Click,
    DoubleClick,
    SetValue {
        text: String,
    },
    Focus,
    Blur,
    Hover,
    Press {
        key: String,
        modifiers: Vec<String>,
    },
    Scroll {
        dx: f64,
        dy: f64,
    },
    Check,
    Uncheck,
    /// The m89 select vocabulary (the m19 record's named §16
    /// follow-on): the option rides by accessible name, the same string
    /// a text locator matches.
    SelectOption {
        option: String,
    },
    /// The m90 scroll-into-view vocabulary (the m19 record's named §16
    /// follow-on — the "scrollable ancestors" form): the a11y-first
    /// request the L1 stacks honor natively.
    ScrollIntoView,
}

/// Wire form of `guiwright_driver::InputEvent` (§9).
#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
pub enum InputEventV1 {
    PointerDown {
        x: f64,
        y: f64,
        button: PointerButtonV1,
    },
    PointerUp {
        x: f64,
        y: f64,
        button: PointerButtonV1,
    },
    PointerMove {
        x: f64,
        y: f64,
    },
    Wheel {
        dx: f64,
        dy: f64,
    },
    KeyDown {
        key: String,
        modifiers: Vec<String>,
    },
    KeyUp {
        key: String,
        modifiers: Vec<String>,
    },
    /// Text commit (IME-backed on some adapters, §4.2 keyboard fidelity).
    TextInput {
        text: String,
    },
}

#[derive(Clone, Copy, Debug, Serialize, Deserialize, PartialEq, Eq)]
pub enum PointerButtonV1 {
    Primary,
    Secondary,
    Middle,
}

impl From<guiwright_core::NodeKey> for NodeKeyV1 {
    fn from(key: guiwright_core::NodeKey) -> Self {
        use guiwright_core::NodeKey;
        match key {
            NodeKey::AccessKit { tree, node } => NodeKeyV1::AccessKit {
                tree: tree.0.as_bytes().to_owned(),
                node: node.0,
            },
            NodeKey::Logical { adapter, id } => NodeKeyV1::Logical {
                adapter: adapter.to_string(),
                id,
            },
        }
    }
}

impl From<NodeKeyV1> for guiwright_core::NodeKey {
    fn from(v: NodeKeyV1) -> Self {
        use guiwright_core::NodeKey;
        match v {
            NodeKeyV1::AccessKit { tree, node } => NodeKey::AccessKit {
                tree: accesskit::TreeId(uuid::Uuid::from_bytes(tree)),
                node: accesskit::NodeId(node),
            },
            NodeKeyV1::Logical { adapter, id } => {
                // Box-leak to a &'static str: adapter names are static
                // registry keys, and NodeKey is Copy. The count of distinct
                // adapters is bounded and tiny.
                NodeKey::Logical {
                    adapter: leak_adapter_name(adapter),
                    id,
                }
            }
        }
    }
}

use std::collections::HashSet;
use std::sync::Mutex;
use std::sync::OnceLock;

fn adapter_registry() -> &'static Mutex<HashSet<&'static str>> {
    static REGISTRY: OnceLock<Mutex<HashSet<&'static str>>> = OnceLock::new();
    REGISTRY.get_or_init(|| Mutex::new(HashSet::new()))
}

fn leak_adapter_name(name: String) -> &'static str {
    // Poison recovery, deliberately: the registry holds plain leaked
    // strings, so a poisoned lock (a panic in some other decoder thread
    // while holding the guard) leaves the data valid — the set is only
    // ever grown with dedup-checked names. Abandoning the conversation
    // over an already-consistent table would trade a recoverable state
    // for a panic in a decode path; errors carry context, panics carry
    // nothing.
    let mut registry = match adapter_registry().lock() {
        Ok(guard) => guard,
        Err(poisoned) => poisoned.into_inner(),
    };
    if let Some(existing) = registry.get(name.as_str()) {
        return existing;
    }
    let leaked: &'static str = Box::leak(name.into_boxed_str());
    registry.insert(leaked);
    leaked
}

#[cfg(test)]
mod tests {
    use super::*;
    use guiwright_core::{NodeKey, Selector, TextMatch};

    #[test]
    fn node_key_roundtrip_accesskit() {
        let key = NodeKey::AccessKit {
            tree: accesskit::TreeId::ROOT,
            node: accesskit::NodeId(42),
        };
        let wire: NodeKeyV1 = key.into();
        let back: NodeKey = wire.into();
        assert_eq!(key, back);
    }

    #[test]
    fn node_key_roundtrip_logical() {
        let key = NodeKey::Logical {
            adapter: "iced",
            id: 7,
        };
        let wire: NodeKeyV1 = key.into();
        let back: NodeKey = wire.into();
        assert_eq!(key, back);
        // Different payload, same adapter name → identical &'static.
        let again: NodeKey = NodeKeyV1::Logical {
            adapter: "iced".into(),
            id: 9,
        }
        .into();
        let NodeKey::Logical { adapter, .. } = again else {
            panic!("logical");
        };
        let NodeKey::Logical { adapter: first, .. } = back else {
            panic!("logical");
        };
        assert!(std::ptr::eq(adapter, first), "interned adapter name");
    }

    #[test]
    fn selector_roundtrip_preserves_matching_semantics() {
        let selector = Selector::role_named(accesskit::Role::Button, "Save").first();
        let wire: SelectorV1 = selector.clone().into();
        let back: Selector = wire.into();
        assert_eq!(selector, back);
    }

    #[test]
    fn text_match_v1_roundtrip() {
        let m = TextMatch::exact("Ada");
        let wire: TextMatchV1 = m.clone().into();
        let back: TextMatch = wire.into();
        assert_eq!(m, back);
    }

    #[test]
    fn postcard_roundtrip_all_requests() {
        let requests = vec![
            GwpRequest::V1(RequestV1::Hello {
                proto_version: PROTO_VERSION,
                agent: "guiwright-kit/0.1".into(),
            }),
            GwpRequest::V1(RequestV1::Ping),
            GwpRequest::V1(RequestV1::TreeSnapshot),
            GwpRequest::V1(RequestV1::Resolve {
                selector: SelectorV1::TestId("save".into()),
                timeout_ms: 5000,
            }),
            GwpRequest::V1(RequestV1::Action {
                node: NodeKeyV1::AccessKit {
                    tree: [0u8; 16],
                    node: 2,
                },
                generation: 0,
                action: SemActionV1::Click,
                force: false,
                timeout_ms: 5000,
            }),
            GwpRequest::V1(RequestV1::Input {
                events: vec![InputEventV1::PointerDown {
                    x: 10.0,
                    y: 20.0,
                    button: PointerButtonV1::Primary,
                }],
            }),
            GwpRequest::V1(RequestV1::Clock(ClockV1::FastForward { ms: 30_000 })),
            GwpRequest::V1(RequestV1::Mock(MockV1::ResetState {
                scope: "seed-42".into(),
            })),
            GwpRequest::V1(RequestV1::Mock(MockV1::InstallSeam {
                id: "reset_db".into(),
                response: None,
            })),
            GwpRequest::V1(RequestV1::Inspect(InspectV1::StartRecording)),
            GwpRequest::V1(RequestV1::Bye),
        ];
        for req in requests {
            let bytes = postcard::to_allocvec(&req).expect("encode");
            let back: GwpRequest = postcard::from_bytes(&bytes).expect("decode");
            assert_eq!(req, back);
        }
    }

    #[test]
    fn postcard_roundtrip_all_responses() {
        let responses = vec![
            GwpResponse::V1(ResponseV1::Welcome {
                proto_version: PROTO_VERSION,
                session_id: "s-1".into(),
                tree_seq: 3,
                frame_seq: 17,
                adapter: AdapterInfoV1 {
                    name: "egui".into(),
                    framework: "egui".into(),
                    framework_version: "0.37.0".into(),
                    caps: CapsV1 {
                        tree_update: true,
                        input: true,
                        clock: true,
                        ..Default::default()
                    },
                },
            }),
            GwpResponse::V1(ResponseV1::Pong),
            GwpResponse::V1(ResponseV1::Resolved {
                node: NodeKeyV1::Logical {
                    adapter: "iced".into(),
                    id: 5,
                },
                generation: 1,
                rect: Some([0.0, 0.0, 100.0, 40.0]),
            }),
            GwpResponse::V1(ResponseV1::ActionDone {
                frame_seq: 18,
                detail: "clicked".into(),
            }),
            GwpResponse::V1(ResponseV1::ClockState {
                virtual_time_ms: Some(30_000),
                paused: false,
                steps: 2,
            }),
            GwpResponse::V1(ResponseV1::MockDone {
                id: "reset_db".into(),
                detail: "reset to seed-42".into(),
            }),
            GwpResponse::V1(ResponseV1::Codegen {
                code: "app.get_by_test_id(\"save\").click()".into(),
                warnings: vec![],
            }),
            GwpResponse::V1(ResponseV1::Error {
                code: ErrorCode::UnsupportedVersion,
                message: "client sent proto 0".into(),
            }),
        ];
        for resp in responses {
            let bytes = postcard::to_allocvec(&resp).expect("encode");
            let back: GwpResponse = postcard::from_bytes(&bytes).expect("decode");
            assert_eq!(resp, back);
        }
    }

    #[test]
    fn events_roundtrip() {
        let events = vec![
            GwpEvent::V1(EventV1::TreeChanged { seq: 9 }),
            GwpEvent::V1(EventV1::FramePresented {
                seq: 10,
                hash: 0xAB,
            }),
            GwpEvent::V1(EventV1::Log {
                record: "hello".into(),
            }),
        ];
        for ev in events {
            let bytes = postcard::to_allocvec(&ev).expect("encode");
            let back: GwpEvent = postcard::from_bytes(&bytes).expect("decode");
            assert_eq!(ev, back);
        }
    }

    /// §7 event-subscription domain round-trip (M12): the `Subscribe`
    /// request vocabulary, the pushed-event reply, and the subscription
    /// acknowledgement survive postcard both ways.
    #[test]
    fn subscribe_and_event_replies_roundtrip() {
        let requests = [
            RequestV1::Subscribe(SubscribeV1::On {
                kinds: vec![EventKindV1::TreeChanged, EventKindV1::FramePresented],
            }),
            RequestV1::Subscribe(SubscribeV1::On {
                kinds: vec![EventKindV1::Log],
            }),
            RequestV1::Subscribe(SubscribeV1::On { kinds: Vec::new() }),
            RequestV1::Subscribe(SubscribeV1::Off),
            RequestV1::Subscribe(SubscribeV1::Resume {
                kinds: vec![EventKindV1::TreeChanged, EventKindV1::FramePresented],
                cursor: ResumeCursorV1 {
                    tree_seq: 12,
                    frame_seq: 34,
                },
            }),
            RequestV1::Subscribe(SubscribeV1::Resume {
                kinds: Vec::new(),
                cursor: ResumeCursorV1::default(),
            }),
        ];
        for req in requests {
            let bytes = postcard::to_allocvec(&req).expect("encode");
            let back: RequestV1 = postcard::from_bytes(&bytes).expect("decode");
            assert_eq!(req, back);
        }
        let responses = [
            GwpResponse::V1(ResponseV1::Event(EventV1::TreeChanged { seq: 4 })),
            GwpResponse::V1(ResponseV1::Event(EventV1::FramePresented {
                seq: 7,
                hash: 0xDEAD_BEEF,
            })),
            // The m20 record's named event: the state change rides the
            // same event envelope, the node and its post-action tri-state.
            GwpResponse::V1(ResponseV1::Event(EventV1::StateChange {
                node: NodeKeyV1::AccessKit {
                    tree: [0u8; 16],
                    node: 10,
                },
                checked: CheckedStateV1::Checked,
            })),
            GwpResponse::V1(ResponseV1::Subscribed {
                kinds: vec![EventKindV1::TreeChanged, EventKindV1::FramePresented],
            }),
            GwpResponse::V1(ResponseV1::Subscribed { kinds: Vec::new() }),
        ];
        for resp in responses {
            let bytes = postcard::to_allocvec(&resp).expect("encode");
            let back: GwpResponse = postcard::from_bytes(&bytes).expect("decode");
            assert_eq!(resp, back);
        }
    }

    /// §7 clock & mock domains round-trip (M2).
    #[test]
    fn clock_and_mock_domains_roundtrip() {
        let clocks = [
            ClockV1::InstallVirtual,
            ClockV1::FastForward { ms: 16 },
            ClockV1::RunFor { ms: 500 },
            ClockV1::Pause,
            ClockV1::Resume,
            ClockV1::SetTime { ms: 120_000 },
            ClockV1::State,
        ];
        for cmd in clocks {
            let bytes = postcard::to_allocvec(&cmd).expect("encode");
            let back: ClockV1 = postcard::from_bytes(&bytes).expect("decode");
            assert_eq!(cmd, back);
        }
        let mocks = [
            MockV1::InstallSeam {
                id: "reset_db".into(),
                response: Some("fixture-ok".into()),
            },
            MockV1::Clear {
                id: "reset_db".into(),
            },
            MockV1::ResetState {
                scope: "seed-42".into(),
            },
            MockV1::Call {
                id: "seed_users".into(),
                scope: "smoke".into(),
            },
        ];
        for cmd in mocks {
            let bytes = postcard::to_allocvec(&cmd).expect("encode");
            let back: MockV1 = postcard::from_bytes(&bytes).expect("decode");
            assert_eq!(cmd, back);
        }
    }

    /// §7 `Video` domain round-trip (M3, §10).
    #[test]
    fn video_domain_roundtrip() {
        let requests = [
            GwpRequest::V1(RequestV1::Video(VideoV1::Start(VideoOptsV1 {
                fps: 30,
                dir: Some("test-results/videos".into()),
            }))),
            GwpRequest::V1(RequestV1::Video(VideoV1::Start(VideoOptsV1::default()))),
            GwpRequest::V1(RequestV1::Video(VideoV1::Stop)),
        ];
        for req in requests {
            let bytes = postcard::to_allocvec(&req).expect("encode");
            let back: GwpRequest = postcard::from_bytes(&bytes).expect("decode");
            assert_eq!(req, back);
        }
        let resp = GwpResponse::V1(ResponseV1::VideoFile {
            path: "guiwright-smoke-1730889600.webm".into(),
            frames: 42,
            dropped: 7,
            duration_ms: 1680,
        });
        let bytes = postcard::to_allocvec(&resp).expect("encode");
        let back: GwpResponse = postcard::from_bytes(&bytes).expect("decode");
        assert_eq!(resp, back);
    }

    /// §7 `Window` domain round-trip (M6, §16 v0.4 multi-window).
    #[test]
    fn window_domain_roundtrip() {
        let requests = [
            GwpRequest::V1(RequestV1::Window(WindowV1::List)),
            GwpRequest::V1(RequestV1::Window(WindowV1::Use {
                handle: "a6000000-0000-0000-0000-000000000001".into(),
            })),
        ];
        for req in requests {
            let bytes = postcard::to_allocvec(&req).expect("encode");
            let back: GwpRequest = postcard::from_bytes(&bytes).expect("decode");
            assert_eq!(req, back);
        }
        let responses = [
            GwpResponse::V1(ResponseV1::Windows {
                windows: vec![WindowInfoV1 {
                    handle: "a6000000-0000-0000-0000-000000000001".into(),
                    title: "Editor".into(),
                    focused: true,
                }],
            }),
            GwpResponse::V1(ResponseV1::WindowUsed {
                handle: "a6000000-0000-0000-0000-000000000001".into(),
            }),
        ];
        for resp in responses {
            let bytes = postcard::to_allocvec(&resp).expect("encode");
            let back: GwpResponse = postcard::from_bytes(&bytes).expect("decode");
            assert_eq!(resp, back);
        }
    }

    /// §7 `Gesture` domain round-trip (M7, §9 input pipeline): the
    /// high-level synthetic gestures and the `GestureDone` reply.
    #[test]
    fn gesture_domain_roundtrip() {
        let requests = [
            GwpRequest::V1(RequestV1::Gesture(GestureV1::Click {
                x: 12.5,
                y: 30.0,
                button: PointerButtonV1::Primary,
                count: 1,
            })),
            GwpRequest::V1(RequestV1::Gesture(GestureV1::Click {
                x: 4.0,
                y: 8.0,
                button: PointerButtonV1::Secondary,
                count: 2,
            })),
            GwpRequest::V1(RequestV1::Gesture(GestureV1::Drag {
                from_x: 10.0,
                from_y: 10.0,
                to_x: 110.0,
                to_y: 60.0,
                button: PointerButtonV1::Primary,
            })),
            GwpRequest::V1(RequestV1::Gesture(GestureV1::Wheel {
                dx: 0.0,
                dy: -120.0,
            })),
            GwpRequest::V1(RequestV1::Gesture(GestureV1::Key {
                key: "Enter".into(),
                modifiers: vec!["Shift".into()],
            })),
            GwpRequest::V1(RequestV1::Gesture(GestureV1::Type {
                text: "héllo wörld".into(),
            })),
        ];
        for req in requests {
            let bytes = postcard::to_allocvec(&req).expect("encode");
            let back: GwpRequest = postcard::from_bytes(&bytes).expect("decode");
            assert_eq!(req, back);
        }
        let responses = [GwpResponse::V1(ResponseV1::GestureDone {
            frame_seq: 20,
            detail: "clicked at (12.5, 30) — 3 events".into(),
        })];
        for resp in responses {
            let bytes = postcard::to_allocvec(&resp).expect("encode");
            let back: GwpResponse = postcard::from_bytes(&bytes).expect("decode");
            assert_eq!(resp, back);
        }
    }

    /// §7 render domain round-trip (M10): the `Screenshot` requests and
    /// the `Shot` reply (PNG payload survives postcard verbatim).
    #[test]
    fn screenshot_domain_roundtrip() {
        let requests = [
            GwpRequest::V1(RequestV1::Screenshot(ScreenshotV1::Window)),
            GwpRequest::V1(RequestV1::Screenshot(ScreenshotV1::Element {
                selector: SelectorV1::Role {
                    role: "Button".into(),
                    name: Some(TextMatchV1 {
                        text: "Save".into(),
                        exact: false,
                        ignore_case: true,
                    }),
                },
                timeout_ms: 5000,
            })),
        ];
        for req in requests {
            let bytes = postcard::to_allocvec(&req).expect("encode");
            let back: GwpRequest = postcard::from_bytes(&bytes).expect("decode");
            assert_eq!(req, back);
        }
        let responses = [GwpResponse::V1(ResponseV1::Shot {
            frame_seq: 7,
            width: 120,
            height: 32,
            png: vec![0x89, b'P', b'N', b'G', 0, 1, 2, 3],
        })];
        for resp in responses {
            let bytes = postcard::to_allocvec(&resp).expect("encode");
            let back: GwpResponse = postcard::from_bytes(&bytes).expect("decode");
            assert_eq!(resp, back);
        }
    }

    /// §7 tree-dump domain round-trip (M11): the `Snapshot::Full` request
    /// and the `TreeDump` reply (nested `SnapshotNodeV1` rows survive
    /// postcard verbatim).
    #[test]
    fn tree_dump_domain_roundtrip() {
        let requests = [GwpRequest::V1(RequestV1::Snapshot(SnapshotV1::Full))];
        for req in requests {
            let bytes = postcard::to_allocvec(&req).expect("encode");
            let back: GwpRequest = postcard::from_bytes(&bytes).expect("decode");
            assert_eq!(req, back);
        }
        let responses = [GwpResponse::V1(ResponseV1::TreeDump {
            tree_seq: 3,
            node_count: 2,
            focus: Some(NodeKeyV1::AccessKit {
                tree: [0u8; 16],
                node: 0,
            }),
            nodes: vec![SnapshotNodeV1 {
                key: NodeKeyV1::AccessKit {
                    tree: [0u8; 16],
                    node: 0,
                },
                role: "Window".into(),
                name: Some("Test App".into()),
                value: None,
                bounds: Some([0.0, 0.0, 480.0, 240.0]),
                children: 1,
            }],
        })];
        for resp in responses {
            let bytes = postcard::to_allocvec(&resp).expect("encode");
            let back: GwpResponse = postcard::from_bytes(&bytes).expect("decode");
            assert_eq!(resp, back);
        }
    }

    /// §7 hit-test read round-trip (M32): the point request and the
    /// `HitTest` reply (a `ResolvedMatchV1` row on a hit, `None` on a
    /// miss) survive postcard both ways.
    #[test]
    fn hit_test_domain_roundtrip() {
        let requests = [GwpRequest::V1(RequestV1::HitTest { x: 76.0, y: 32.0 })];
        for req in requests {
            let bytes = postcard::to_allocvec(&req).expect("encode");
            let back: GwpRequest = postcard::from_bytes(&bytes).expect("decode");
            assert_eq!(req, back);
        }
        let responses = [
            GwpResponse::V1(ResponseV1::HitTest {
                hit: Some(ResolvedMatchV1 {
                    node: NodeKeyV1::AccessKit {
                        tree: [0u8; 16],
                        node: 2,
                    },
                    generation: 0,
                    rect: Some([16.0, 16.0, 136.0, 48.0]),
                }),
            }),
            GwpResponse::V1(ResponseV1::HitTest { hit: None }),
        ];
        for resp in responses {
            let bytes = postcard::to_allocvec(&resp).expect("encode");
            let back: GwpResponse = postcard::from_bytes(&bytes).expect("decode");
            assert_eq!(resp, back);
        }
    }

    /// postcard encodes enum variants as a varint of the variant index, so
    /// **variant order is the wire format**. §7 "old clients get clean
    /// errors" → within a `V1` envelope variants are append-only: pre-M3
    /// requests keep discriminants 0–9 (`Bye` = 9), `Video` appends at
    /// 10, the M6 `Window` domain at 11, the M7 `Gesture` domain at 12,
    /// the M10 render domain at 13, the M11 tree-dump domain at 14 and
    /// the M12 event-subscription domain at 15; responses keep 0–10
    /// (`Bye` = 10), `VideoFile` appends at 11, the M6 window replies at
    /// 12–13, the M7 `GestureDone` reply at 14, the M10 `Shot` reply at
    /// 15, the M11 `TreeDump` reply at 16 and the M12 event replies
    /// (`Event`, `Subscribed`) at 17–18.
    /// Reordering or inserting mid-enum fails this test — add new variants
    /// at the end and extend the pin list instead.
    #[test]
    fn wire_discriminants_are_append_only() {
        request_pins();
        response_pins();
        service_pins();
        nested_domain_pins();
    }

    /// Request variant indices, pinned for other-language clients.
    fn request_pins() {
        fn discriminant<T: serde::Serialize>(value: &T) -> u64 {
            // The first byte(s) of a postcard enum are the varint variant
            // index; every variant index pinned here is < 128 (single byte).
            let bytes = postcard::to_allocvec(value).expect("encode");
            u64::from(bytes[0])
        }
        assert_eq!(
            discriminant(&RequestV1::Hello {
                proto_version: 1,
                agent: String::new()
            }),
            0
        );
        assert_eq!(discriminant(&RequestV1::Ping), 1);
        assert_eq!(discriminant(&RequestV1::TreeSnapshot), 2);
        assert_eq!(
            discriminant(&RequestV1::Resolve {
                selector: SelectorV1::TestId(String::new()),
                timeout_ms: 0
            }),
            3
        );
        assert_eq!(
            discriminant(&RequestV1::Action {
                node: NodeKeyV1::Logical {
                    adapter: String::new(),
                    id: 0
                },
                generation: 0,
                action: SemActionV1::Click,
                force: false,
                timeout_ms: 0
            }),
            4
        );
        assert_eq!(discriminant(&RequestV1::Input { events: Vec::new() }), 5);
        assert_eq!(discriminant(&RequestV1::Clock(ClockV1::State)), 6);
        assert_eq!(
            discriminant(&RequestV1::Mock(MockV1::Clear { id: String::new() })),
            7
        );
        assert_eq!(
            discriminant(&RequestV1::Inspect(InspectV1::StartRecording)),
            8
        );
        assert_eq!(discriminant(&RequestV1::Bye), 9);
        assert_eq!(discriminant(&RequestV1::Video(VideoV1::Stop)), 10);
        assert_eq!(discriminant(&RequestV1::Window(WindowV1::List)), 11);
        // M7 (§9): the gesture domain appends after Window.
        assert_eq!(
            discriminant(&RequestV1::Gesture(GestureV1::Wheel { dx: 0.0, dy: 0.0 })),
            12
        );
        // M10 (§7 render domain): the screenshot domain appends after Gesture.
        assert_eq!(
            discriminant(&RequestV1::Screenshot(ScreenshotV1::Window)),
            13
        );
        // M11 (§7 tree domain): the tree-dump domain appends after Screenshot.
        assert_eq!(discriminant(&RequestV1::Snapshot(SnapshotV1::Full)), 14);
        // M12 (§7 event channel): the subscription domain appends after Snapshot.
        assert_eq!(
            discriminant(&RequestV1::Subscribe(SubscribeV1::On { kinds: Vec::new() })),
            15
        );
        // M30 (§8.2's set read): the resolve-all domain appends after Subscribe.
        assert_eq!(
            discriminant(&RequestV1::ResolveAll {
                selector: SelectorV1::TestId(String::new()),
            }),
            16
        );
        // M32 (the hit-test read): the hit-test domain appends after ResolveAll.
        assert_eq!(discriminant(&RequestV1::HitTest { x: 0.0, y: 0.0 }), 17);
        // M36 (the node-describe read): the describe request appends after HitTest.
        assert_eq!(
            discriminant(&RequestV1::Describe(DescribeV1 {
                node: NodeKeyV1::Logical {
                    adapter: String::new(),
                    id: 0
                },
                generation: 0
            })),
            18
        );
    }

    /// Response variant indices, pinned for other-language clients.
    fn response_pins() {
        fn discriminant<T: serde::Serialize>(value: &T) -> u64 {
            // The first byte(s) of a postcard enum are the varint variant
            // index; every variant index pinned here is < 128 (single byte).
            let bytes = postcard::to_allocvec(value).expect("encode");
            u64::from(bytes[0])
        }
        assert_eq!(
            discriminant(&ResponseV1::Welcome {
                proto_version: 1,
                session_id: String::new(),
                tree_seq: 0,
                frame_seq: 0,
                adapter: AdapterInfoV1 {
                    name: String::new(),
                    framework: String::new(),
                    framework_version: String::new(),
                    caps: CapsV1::default()
                }
            }),
            0
        );
        assert_eq!(discriminant(&ResponseV1::Pong), 1);
        assert_eq!(
            discriminant(&ResponseV1::TreeSnapshot {
                tree_seq: 0,
                node_count: 0
            }),
            2
        );
        assert_eq!(
            discriminant(&ResponseV1::Resolved {
                node: NodeKeyV1::Logical {
                    adapter: String::new(),
                    id: 0
                },
                generation: 0,
                rect: None
            }),
            3
        );
        assert_eq!(
            discriminant(&ResponseV1::ActionDone {
                frame_seq: 0,
                detail: String::new()
            }),
            4
        );
    }

    /// Clock / mock / codegen / error / video service replies, in wire order.
    fn service_pins() {
        fn discriminant<T: serde::Serialize>(value: &T) -> u64 {
            // The first byte(s) of a postcard enum are the varint variant
            // index; every variant index pinned here is < 128 (single byte).
            let bytes = postcard::to_allocvec(value).expect("encode");
            u64::from(bytes[0])
        }
        assert_eq!(discriminant(&ResponseV1::InputQueued { frame_seq: 0 }), 5);
        assert_eq!(
            discriminant(&ResponseV1::ClockState {
                virtual_time_ms: None,
                paused: false,
                steps: 0
            }),
            6
        );
        assert_eq!(
            discriminant(&ResponseV1::MockDone {
                id: String::new(),
                detail: String::new()
            }),
            7
        );
        assert_eq!(
            discriminant(&ResponseV1::Codegen {
                code: String::new(),
                warnings: Vec::new()
            }),
            8
        );
        assert_eq!(
            discriminant(&ResponseV1::Error {
                code: ErrorCode::Internal,
                message: String::new()
            }),
            9
        );
        assert_eq!(discriminant(&ResponseV1::Bye), 10);
        assert_eq!(
            discriminant(&ResponseV1::VideoFile {
                path: String::new(),
                frames: 0,
                dropped: 0,
                duration_ms: 0
            }),
            11
        );
        assert_eq!(
            discriminant(&ResponseV1::Windows {
                windows: Vec::new()
            }),
            12
        );
        assert_eq!(
            discriminant(&ResponseV1::WindowUsed {
                handle: String::new()
            }),
            13
        );
        assert_eq!(
            discriminant(&ResponseV1::GestureDone {
                frame_seq: 0,
                detail: String::new()
            }),
            14
        );
        // M10 (§7 render domain): the Shot reply appends after GestureDone.
        assert_eq!(
            discriminant(&ResponseV1::Shot {
                frame_seq: 0,
                width: 0,
                height: 0,
                png: Vec::new()
            }),
            15
        );
        // M11 (§7 tree domain): the TreeDump reply appends after Shot.
        assert_eq!(
            discriminant(&ResponseV1::TreeDump {
                tree_seq: 0,
                node_count: 0,
                focus: None,
                nodes: Vec::new()
            }),
            16
        );
        // M12 (§7 event channel): pushed events ride the response envelope
        // (`Event`), the subscription ack appends after it.
        assert_eq!(
            discriminant(&ResponseV1::Event(EventV1::TreeChanged { seq: 0 })),
            17
        );
        assert_eq!(
            discriminant(&ResponseV1::Subscribed { kinds: Vec::new() }),
            18
        );
        // M30 (§8.2's set read): the resolve-all reply appends after Subscribed.
        assert_eq!(
            discriminant(&ResponseV1::ResolvedAll {
                matches: Vec::new()
            }),
            19
        );
        // M32 (the hit-test read): the hit-test reply appends after ResolvedAll.
        assert_eq!(discriminant(&ResponseV1::HitTest { hit: None }), 20);
    }

    /// The M39 describe-all pins — one statement per milestone keeps the
    /// append-only sequence a readable table (the m36 pin split's rule).
    #[test]
    fn m39_describe_all_pins() {
        fn discriminant<T: serde::Serialize>(value: &T) -> u64 {
            let bytes = postcard::to_allocvec(value).expect("encode");
            u64::from(bytes[0])
        }
        // M39 (the describe-all read): the domain appends after Describe.
        assert_eq!(
            discriminant(&RequestV1::DescribeAll(DescribeAllV1 {
                selector: SelectorV1::TestId(String::new()),
            })),
            19
        );
        assert_eq!(
            discriminant(&ResponseV1::DescribedAll { rows: Vec::new() }),
            22
        );
        assert_eq!(discriminant(&ResponseV1::Described(described_shell())), 21);
    }

    /// The M64 describe-all identity pins — the m62/m63 records'
    /// reserved wire change, appended after the M39 domain (one
    /// statement per milestone keeps the append-only sequence a readable
    /// table, the m36 pin split's rule).
    #[test]
    fn m64_describe_all_identity_pins() {
        fn discriminant<T: serde::Serialize>(value: &T) -> u64 {
            let bytes = postcard::to_allocvec(value).expect("encode");
            u64::from(bytes[0])
        }
        // M64 (the identity-fact widening): the domain appends after
        // DescribeAll, reusing its payload.
        assert_eq!(
            discriminant(&RequestV1::DescribeAllIdentity(DescribeAllV1 {
                selector: SelectorV1::TestId(String::new()),
            })),
            20
        );
        assert_eq!(
            discriminant(&ResponseV1::DescribedAllIdentity { rows: Vec::new() }),
            23
        );
    }

    /// The M64 identity row round-trips (the widening fact rides the
    /// struct, `postcard` both ways — the m11 pin shape at row width).
    #[test]
    fn described_identity_rows_round_trip() {
        let row = DescribedIdentityV1 {
            node: NodeKeyV1::Logical {
                adapter: "test".into(),
                id: 9,
            },
            generation: 4,
            role: "Button".into(),
            name: Some("Install".into()),
            value: None,
            bounds: Some([16.0, 204.0, 136.0, 236.0]),
            description: Some("Installs the latest build".into()),
        };
        let bytes = postcard::to_allocvec(&row).expect("encode");
        let back: DescribedIdentityV1 = postcard::from_bytes(&bytes).expect("decode");
        assert_eq!(back, row);
        // The M39 projection: the identity four, the description dropped
        // (the wider row's view beside the byte-pinned M39 encoding).
        let projected = DescribedV1::from(&row);
        assert_eq!(projected.name.as_deref(), Some("Install"));
        assert_eq!(projected.value, None);
    }

    /// The M66 single-node identity describe pins — the m64 record's
    /// named standing gap, appended after the M64 domain (one statement
    /// per milestone keeps the append-only sequence a readable table,
    /// the m36 pin split's rule).
    #[test]
    fn m66_describe_identity_pins() {
        fn discriminant<T: serde::Serialize>(value: &T) -> u64 {
            let bytes = postcard::to_allocvec(value).expect("encode");
            u64::from(bytes[0])
        }
        // M66 (the identity read at handle width): the domain appends
        // after DescribeAllIdentity, reusing the M36 request payload and
        // the M64 row — the m64 payload-reuse rule at handle width.
        assert_eq!(
            discriminant(&RequestV1::DescribeIdentity(DescribeV1 {
                node: NodeKeyV1::Logical {
                    adapter: String::new(),
                    id: 0
                },
                generation: 0,
            })),
            21
        );
        assert_eq!(
            discriminant(&ResponseV1::DescribedIdentity(DescribedIdentityV1 {
                node: NodeKeyV1::Logical {
                    adapter: String::new(),
                    id: 0
                },
                generation: 0,
                role: String::new(),
                name: None,
                value: None,
                bounds: None,
                description: None,
            })),
            24
        );
    }

    /// §7 single-node identity describe round-trip (M66): the M36 handle
    /// request and the M64 identity-fact reply (the description fact
    /// riding beside the identity four) survive postcard both ways.
    #[test]
    fn describe_identity_domain_roundtrip() {
        let requests = [GwpRequest::V1(RequestV1::DescribeIdentity(DescribeV1 {
            node: NodeKeyV1::AccessKit {
                tree: [0u8; 16],
                node: 2,
            },
            generation: 0,
        }))];
        for req in requests {
            let bytes = postcard::to_allocvec(&req).expect("encode");
            let back: GwpRequest = postcard::from_bytes(&bytes).expect("decode");
            assert_eq!(req, back);
        }
        let responses = [GwpResponse::V1(ResponseV1::DescribedIdentity(
            DescribedIdentityV1 {
                node: NodeKeyV1::AccessKit {
                    tree: [0u8; 16],
                    node: 2,
                },
                generation: 0,
                role: "Button".into(),
                name: Some("Install".into()),
                value: None,
                bounds: Some([16.0, 204.0, 136.0, 236.0]),
                description: Some("Installs the latest build".into()),
            },
        ))];
        for resp in responses {
            let bytes = postcard::to_allocvec(&resp).expect("encode");
            let back: GwpResponse = postcard::from_bytes(&bytes).expect("decode");
            assert_eq!(resp, back);
        }
    }

    /// M68 (the identity read's state facts at handle width): the domain
    /// appends after `DescribeIdentity`, reusing the M36 request payload;
    /// the reply is the m64 row-widening rule's third link — the state
    /// three riding beside the identity row, never a reshape of it (the
    /// m67 record's named standing gap).
    #[test]
    fn m68_describe_identity_state_pins() {
        fn discriminant<T: serde::Serialize>(value: &T) -> u64 {
            let bytes = postcard::to_allocvec(value).expect("encode");
            u64::from(bytes[0])
        }
        assert_eq!(
            discriminant(&RequestV1::DescribeIdentityState(DescribeV1 {
                node: NodeKeyV1::Logical {
                    adapter: String::new(),
                    id: 0
                },
                generation: 0,
            })),
            22
        );
        assert_eq!(
            discriminant(&ResponseV1::DescribedIdentityState(
                DescribedIdentityStateV1 {
                    node: NodeKeyV1::Logical {
                        adapter: String::new(),
                        id: 0
                    },
                    generation: 0,
                    role: String::new(),
                    name: None,
                    value: None,
                    bounds: None,
                    description: None,
                    focused: false,
                    enabled: true,
                    checked: CheckedStateV1::NotCheckable,
                }
            )),
            25
        );
        // The checked vocabulary is its own pinned enum (a mixed checkbox
        // is not an unchecked one — never squeezed into an Option<bool>).
        let checked = |c: CheckedStateV1| discriminant(&c);
        assert_eq!(checked(CheckedStateV1::NotCheckable), 0);
        assert_eq!(checked(CheckedStateV1::Unchecked), 1);
        assert_eq!(checked(CheckedStateV1::Checked), 2);
        assert_eq!(checked(CheckedStateV1::Mixed), 3);
    }

    /// §7 single-node identity-state describe round-trip (M68): the M36
    /// handle request and the M68 identity-plus-state reply (the state
    /// three riding beside the M64 row's fields) survive postcard both
    /// ways.
    #[test]
    fn describe_identity_state_domain_roundtrip() {
        let requests = [GwpRequest::V1(RequestV1::DescribeIdentityState(
            DescribeV1 {
                node: NodeKeyV1::AccessKit {
                    tree: [0u8; 16],
                    node: 2,
                },
                generation: 0,
            },
        ))];
        for req in requests {
            let bytes = postcard::to_allocvec(&req).expect("encode");
            let back: GwpRequest = postcard::from_bytes(&bytes).expect("decode");
            assert_eq!(req, back);
        }
        let responses = [GwpResponse::V1(ResponseV1::DescribedIdentityState(
            DescribedIdentityStateV1 {
                node: NodeKeyV1::AccessKit {
                    tree: [0u8; 16],
                    node: 9,
                },
                generation: 0,
                role: "CheckBox".into(),
                name: Some("Subscribe".into()),
                value: None,
                bounds: Some([16.0, 276.0, 136.0, 308.0]),
                description: None,
                focused: true,
                enabled: true,
                checked: CheckedStateV1::Mixed,
            },
        ))];
        for resp in responses {
            let bytes = postcard::to_allocvec(&resp).expect("encode");
            let back: GwpResponse = postcard::from_bytes(&bytes).expect("decode");
            assert_eq!(resp, back);
        }
    }

    /// M70 (the identity read's state facts at set width): the domain
    /// appends after `DescribeIdentityState`, reusing the M39/m64
    /// `DescribeAllV1` walk payload — the m64 payload-reuse rule at set
    /// width; the reply carries the M68 row per match, never a reshape of
    /// the narrower set rows (the m68/m69 records' named standing gap).
    #[test]
    fn m70_describe_all_identity_state_pins() {
        fn discriminant<T: serde::Serialize>(value: &T) -> u64 {
            let bytes = postcard::to_allocvec(value).expect("encode");
            u64::from(bytes[0])
        }
        assert_eq!(
            discriminant(&RequestV1::DescribeAllIdentityState(DescribeAllV1 {
                selector: SelectorV1::TestId(String::new()),
            })),
            23
        );
        assert_eq!(
            discriminant(&ResponseV1::DescribedAllIdentityState { rows: Vec::new() }),
            26
        );
    }

    /// §7 trace domain (M97): the archive-control half of the sketch's
    /// `Trace { Start(opts) | Stop | Attach(stream) }` — the Attach arm is
    /// the M18 live feed; Start/Stop append after the describe family,
    /// the `TraceFile` reply after the describe-all state reply.
    #[test]
    fn m97_trace_domain_pins() {
        fn discriminant<T: serde::Serialize>(value: &T) -> u64 {
            let bytes = postcard::to_allocvec(value).expect("encode");
            u64::from(bytes[0])
        }
        assert_eq!(
            discriminant(&RequestV1::Trace(TraceV1::Start(TraceOptsV1 {
                test: String::new(),
                dir: None,
            }))),
            24
        );
        assert_eq!(discriminant(&RequestV1::Trace(TraceV1::Stop)), 24);
        assert_eq!(
            discriminant(&TraceV1::Start(TraceOptsV1 {
                test: String::new(),
                dir: None,
            })),
            0
        );
        assert_eq!(discriminant(&TraceV1::Stop), 1);
        assert_eq!(
            discriminant(&ResponseV1::TraceFile {
                path: String::new(),
                events: 0,
                frames: 0,
                records_dropped: 0,
                archive_bytes: 0
            }),
            27
        );
        // m28's deferred half (the m54-family pattern's last uncovered
        // assertion family): the effective-editable walk appends at 25,
        // the reply at 28 — the M39/M64/M68/M70/M97 encodings stay
        // byte-pinned ahead of it.
        assert_eq!(
            discriminant(&RequestV1::DescribeAllEditable(DescribeAllV1 {
                selector: SelectorV1::TestId(String::new()),
            })),
            25
        );
        assert_eq!(
            discriminant(&ResponseV1::DescribedAllEditable { rows: Vec::new() }),
            28
        );
    }

    /// The effective-editable set read round-trip (m28's deferred half):
    /// the M39 walk request and the M68 row flattened beside the
    /// effective editable fact survive postcard both ways.
    #[test]
    fn describe_all_editable_roundtrip() {
        let req = GwpRequest::V1(RequestV1::DescribeAllEditable(DescribeAllV1 {
            selector: SelectorV1::Role {
                role: "TextInput".into(),
                name: None,
            },
        }));
        let bytes = postcard::to_allocvec(&req).expect("encode");
        let back: GwpRequest = postcard::from_bytes(&bytes).expect("decode");
        assert_eq!(req, back);
        let resp = GwpResponse::V1(ResponseV1::DescribedAllEditable {
            rows: vec![DescribedEditableV1 {
                node: NodeKeyV1::Logical {
                    adapter: "test".into(),
                    id: 12,
                },
                generation: 0,
                role: "TextInput".into(),
                name: Some("Bio".into()),
                value: Some("hello".into()),
                bounds: Some([16.0, 236.0, 136.0, 268.0]),
                description: None,
                focused: false,
                enabled: true,
                checked: CheckedStateV1::NotCheckable,
                editable: true,
            }],
        });
        let bytes = postcard::to_allocvec(&resp).expect("encode");
        let back: GwpResponse = postcard::from_bytes(&bytes).expect("decode");
        assert_eq!(resp, back);
    }

    /// §7 trace domain round-trip (M97): the Start/Stop requests and the
    /// `TraceFile` reply survive postcard both ways.
    #[test]
    fn trace_domain_roundtrip() {
        let requests = [
            GwpRequest::V1(RequestV1::Trace(TraceV1::Start(TraceOptsV1 {
                test: "trace roundtrip".into(),
                dir: Some("/tmp/gw-trace".into()),
            }))),
            GwpRequest::V1(RequestV1::Trace(TraceV1::Stop)),
        ];
        for req in requests {
            let bytes = postcard::to_allocvec(&req).expect("encode");
            let back: GwpRequest = postcard::from_bytes(&bytes).expect("decode");
            assert_eq!(req, back);
        }
        let resp = GwpResponse::V1(ResponseV1::TraceFile {
            path: "/tmp/gw-trace/guiwright-trace-1.zip".into(),
            events: 3,
            frames: 2,
            records_dropped: 0,
            archive_bytes: 128,
        });
        let bytes = postcard::to_allocvec(&resp).expect("encode");
        let back: GwpResponse = postcard::from_bytes(&bytes).expect("decode");
        assert_eq!(resp, back);
    }

    /// §7 set-width identity-state describe round-trip (M70): the M39
    /// walk request and the M70 identity-plus-state rows (the M68 row
    /// riding per match) survive postcard both ways, and the M64
    /// projection keeps the narrower row readable off the wider one.
    #[test]
    fn describe_all_identity_state_domain_roundtrip() {
        let requests = [GwpRequest::V1(RequestV1::DescribeAllIdentityState(
            DescribeAllV1 {
                selector: SelectorV1::TestId("subscribe-all".into()),
            },
        ))];
        for req in requests {
            let bytes = postcard::to_allocvec(&req).expect("encode");
            let back: GwpRequest = postcard::from_bytes(&bytes).expect("decode");
            assert_eq!(req, back);
        }
        let responses = [GwpResponse::V1(ResponseV1::DescribedAllIdentityState {
            rows: vec![DescribedIdentityStateV1 {
                node: NodeKeyV1::AccessKit {
                    tree: [0u8; 16],
                    node: 9,
                },
                generation: 0,
                role: "CheckBox".into(),
                name: Some("Subscribe".into()),
                value: None,
                bounds: Some([16.0, 276.0, 136.0, 308.0]),
                description: None,
                focused: false,
                enabled: true,
                checked: CheckedStateV1::Mixed,
            }],
        })];
        for resp in responses {
            let bytes = postcard::to_allocvec(&resp).expect("encode");
            let back: GwpResponse = postcard::from_bytes(&bytes).expect("decode");
            assert_eq!(resp, back);
            let GwpResponse::V1(ResponseV1::DescribedAllIdentityState { rows }) = back else {
                continue;
            };
            let projected = DescribedIdentityV1::from(&rows[0]);
            assert_eq!(
                projected.name.as_deref(),
                Some("Subscribe"),
                "the identity row projects off the state row"
            );
            assert_eq!(
                projected.description, None,
                "the absent fact rides the projection too"
            );
        }
    }

    /// The M36 describe pin's payload — a `DescribedV1` shell whose fields
    /// carry no information (the discriminant is the pinned fact; the
    /// payload shape rides the struct itself). Split out of the pin list
    /// so the append-only sequence stays one statement per milestone.
    fn described_shell() -> DescribedV1 {
        DescribedV1 {
            node: NodeKeyV1::Logical {
                adapter: String::new(),
                id: 0,
            },
            generation: 0,
            role: String::new(),
            name: None,
            value: None,
            bounds: None,
        }
    }

    /// Nested domain + `ErrorCode` indices, pinned for other-language clients.
    fn nested_domain_pins() {
        fn discriminant<T: serde::Serialize>(value: &T) -> u64 {
            // The first byte(s) of a postcard enum are the varint variant
            // index; every variant index pinned here is < 128 (single byte).
            let bytes = postcard::to_allocvec(value).expect("encode");
            u64::from(bytes[0])
        }
        // hard-code these tables (clients/typescript).
        assert_eq!(discriminant(&VideoV1::Start(VideoOptsV1::default())), 0);
        assert_eq!(discriminant(&VideoV1::Stop), 1);
        assert_eq!(discriminant(&ClockV1::InstallVirtual), 0);
        assert_eq!(discriminant(&ClockV1::State), 6);
        assert_eq!(
            discriminant(&MockV1::InstallSeam {
                id: String::new(),
                response: None
            }),
            0
        );
        assert_eq!(
            discriminant(&MockV1::Call {
                id: String::new(),
                scope: String::new()
            }),
            3
        );
        assert_eq!(discriminant(&InspectV1::StartRecording), 0);
        assert_eq!(discriminant(&InspectV1::StopRecording), 1);
        // M8 (§13): the overlay/highlight half of the Inspect domain —
        // appended, never reordered (clients/typescript/src/schema.ts).
        assert_eq!(discriminant(&InspectV1::EnableOverlay), 2);
        assert_eq!(discriminant(&InspectV1::DisableOverlay), 3);
        assert_eq!(
            discriminant(&InspectV1::Highlight {
                node: Some(NodeKeyV1::Logical {
                    adapter: String::new(),
                    id: 0
                })
            }),
            4
        );
        assert_eq!(discriminant(&WindowV1::List), 0);
        assert_eq!(
            discriminant(&WindowV1::Use {
                handle: String::new()
            }),
            1
        );
        assert_eq!(
            discriminant(&GestureV1::Click {
                x: 0.0,
                y: 0.0,
                button: PointerButtonV1::Primary,
                count: 1
            }),
            0
        );
        assert_eq!(
            discriminant(&GestureV1::Drag {
                from_x: 0.0,
                from_y: 0.0,
                to_x: 0.0,
                to_y: 0.0,
                button: PointerButtonV1::Primary
            }),
            1
        );
        assert_eq!(discriminant(&GestureV1::Wheel { dx: 0.0, dy: 0.0 }), 2);
        assert_eq!(
            discriminant(&GestureV1::Key {
                key: String::new(),
                modifiers: Vec::new()
            }),
            3
        );
        assert_eq!(
            discriminant(&GestureV1::Type {
                text: String::new()
            }),
            4
        );
        // M10 (§7 render domain): the Screenshot element arm appends after
        // the Window arm (clients/typescript/src/schema.ts).
        assert_eq!(
            discriminant(&RequestV1::Screenshot(ScreenshotV1::Element {
                selector: SelectorV1::TestId(String::new()),
                timeout_ms: 0
            })),
            13
        );
        assert_eq!(
            discriminant(&ScreenshotV1::Element {
                selector: SelectorV1::TestId(String::new()),
                timeout_ms: 0
            }),
            1
        );
        subscribe_pins();
    }

    /// The M12 subscription + M13 filtered-dump vocabulary, pinned for
    /// other-language clients (appended after the M11 snapshot table,
    /// `clients/typescript/src/schema.ts`).
    fn subscribe_pins() {
        fn discriminant<T: serde::Serialize>(value: &T) -> u64 {
            // The first byte(s) of a postcard enum are the varint variant
            // index; every variant index pinned here is < 128 (single byte).
            let bytes = postcard::to_allocvec(value).expect("encode");
            u64::from(bytes[0])
        }
        assert_eq!(
            discriminant(&SubscribeV1::On {
                kinds: vec![EventKindV1::TreeChanged]
            }),
            0
        );
        assert_eq!(discriminant(&SubscribeV1::Off), 1);
        // The resume vocabulary (the m18 record's named §7 follow-on): the
        // reconnect cursor appends after `Off` — never reorders the pair
        // every pre-m18 client speaks.
        assert_eq!(
            discriminant(&SubscribeV1::Resume {
                kinds: Vec::new(),
                cursor: ResumeCursorV1::default(),
            }),
            2
        );
        // The event-kind vocabulary mirrors `EventV1`'s variant order —
        // appended, never reordered.
        assert_eq!(discriminant(&EventKindV1::TreeChanged), 0);
        assert_eq!(discriminant(&EventKindV1::FramePresented), 1);
        assert_eq!(discriminant(&EventKindV1::Log), 2);
        // The m20 record's named event: the state-change kind appends
        // after `Log` — never reorders the pair every pre-m20 client
        // speaks.
        assert_eq!(discriminant(&EventKindV1::StateChange), 3);
        // M13 (§7 tree domain): the filtered-dump arm appends after `Full`.
        assert_eq!(
            discriminant(&SnapshotV1::Filtered {
                selector: SelectorV1::TestId(String::new()),
                timeout_ms: 0
            }),
            1
        );
        // ErrorCode is flat on the wire (u8 in Error payloads) — appending
        // UnknownWindow keeps the pre-M6 codes byte-identical.
        assert_eq!(discriminant(&ErrorCode::Internal), 7);
        assert_eq!(discriminant(&ErrorCode::UnknownWindow), 8);
    }
}
